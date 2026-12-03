use massdesk_core::{
    contracts::*,
    events::ProgressLimiter,
    lifecycle::{resolve_close_cleanup, CloseCleanupOutcome, CloseGate, RunMode},
    storage::{resolve_data_root, Database, DownloadFile},
};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[test]
fn progress_is_bounded_at_four_emissions_in_one_second() {
    let mut limiter = ProgressLimiter::default();
    let start = Instant::now();
    let times: Vec<_> = (0..1000)
        .filter(|&t| limiter.admit(start + Duration::from_millis(t)))
        .collect();
    assert_eq!(times, vec![0, 250, 500, 750]);
}

#[test]
fn repeated_close_requests_share_one_decision_and_cancellation_reopens_the_gate() {
    let gate = CloseGate::default();
    assert!(gate.begin());
    assert!(!gate.begin());
    assert!(!gate.can_exit());
    gate.cancel();
    assert!(gate.begin());
    gate.finish();
    assert!(gate.can_exit());
    assert!(!gate.begin());
}

#[test]
fn smoke_root_is_isolated_and_external_operations_are_disabled() {
    let smoke = RunMode::smoke().unwrap();
    let paths = smoke.paths().unwrap();
    assert!(paths.root_dir.starts_with(std::env::temp_dir()));
    assert_ne!(paths.root_dir, RunMode::Normal.paths().unwrap().root_dir);
    assert!(smoke.require_external_operation().is_err());
}

#[test]
fn generated_renderer_types_match_the_rust_definitions() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/lib/contracts.ts");
    assert_eq!(
        std::fs::read_to_string(path).unwrap().replace("\r\n", "\n"),
        typescript()
    );
    let job = DownloadJob {
        id: "a".into(),
        variant_id: "v".into(),
        product_id: "office-2024".into(),
        edition_id: "office-2024-proplus".into(),
        install_architecture: InstallArchitecture::X64,
        variant: massdesk_core::catalog::Variant {
            id: "v".into(),
            edition_id: "office-2024-proplus".into(),
            locale: "pt-pt".into(),
            architecture: massdesk_core::catalog::Architecture::X64,
            media: massdesk_core::catalog::Media::Online,
            url: "https://c2rsetup.officeapps.live.com/c2r/download.aspx".into(),
            source_sha256: "0".repeat(64),
        },
        catalog_revision: massdesk_core::catalog::SourceRevision {
            url: "https://massgrave.dev/office_c2r_links".into(),
            fetched_at_unix: 100,
            sha256: "0".repeat(64),
        },
        job_dir: "job-a".into(),
        file_name: "OfficeSetup.exe".into(),
        selected_apps: None,
        phase: DownloadPhase::Downloading,
        downloaded_bytes: 4_294_967_297,
        total_bytes: None,
        bytes_per_sec: None,
        etag: None,
        last_modified: None,
        error: None,
        created_at: 100,
        updated_at: 100,
    };
    let json = serde_json::to_value(job).unwrap();
    assert_eq!(json["downloadedBytes"], 4_294_967_297u64);
    assert!(json["totalBytes"].is_null());
    let mut legacy_job = json.clone();
    legacy_job.as_object_mut().unwrap().remove("selectedApps");
    let legacy_job: DownloadJob = serde_json::from_value(legacy_job).unwrap();
    assert!(legacy_job.selected_apps.is_none());
    let inventory = serde_json::to_value(Inventory::default()).unwrap();
    assert!(inventory["observedAt"].is_null());
}

fn temp_test_dir(name: &str) -> PathBuf {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("massdesk-desktop-test-{name}-{nonce}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn close_cleanup_skips_prompt_when_empty_and_respects_yes_no_cancel() {
    let root = temp_test_dir("close-cleanup");
    let data_dir = root.join("Data");
    let downloads_dir = root.join("Downloads");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&downloads_dir).unwrap();

    let db = Arc::new(Mutex::new(
        Database::open(&data_dir.join("massdesk.sqlite3")).unwrap(),
    ));

    // Empty downloads folder must not trigger prompt.
    let mut prompted = false;
    let empty_outcome = resolve_close_cleanup(&db, &downloads_dir, |_| {
        prompted = true;
        Some(true)
    })
    .unwrap();
    assert_eq!(empty_outcome, CloseCleanupOutcome::NoPendingFiles);
    assert!(!prompted);

    // Register a download file and write it to disk.
    let file = DownloadFile::new("job-1", "OfficeSetup.exe").unwrap();
    let job_dir = downloads_dir.join("job-1");
    fs::create_dir_all(&job_dir).unwrap();
    let target = job_dir.join("OfficeSetup.exe");
    fs::write(&target, b"installer-bytes").unwrap();
    db.lock()
        .unwrap()
        .register_download_file(&downloads_dir, &file)
        .unwrap();

    // Cancel preserves file and DB entry.
    let cancel_outcome = resolve_close_cleanup(&db, &downloads_dir, |count| {
        assert_eq!(count, 1);
        None
    })
    .unwrap();
    assert_eq!(cancel_outcome, CloseCleanupOutcome::Cancelled);
    assert!(target.exists());

    // Keep preserves file and DB entry.
    let keep_outcome = resolve_close_cleanup(&db, &downloads_dir, |count| {
        assert_eq!(count, 1);
        Some(false)
    })
    .unwrap();
    assert_eq!(keep_outcome, CloseCleanupOutcome::KeptFiles);
    assert!(target.exists());

    // Delete removes file and clears DB registration.
    let delete_outcome = resolve_close_cleanup(&db, &downloads_dir, |count| {
        assert_eq!(count, 1);
        Some(true)
    })
    .unwrap();
    assert_eq!(
        delete_outcome,
        CloseCleanupOutcome::Cleaned(massdesk_core::storage::CleanupSummary {
            removed_files: 1,
            reclaimed_bytes: 15,
        })
    );
    assert!(!target.exists());
    assert!(db
        .lock()
        .unwrap()
        .downloads(&downloads_dir)
        .unwrap()
        .is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn alternate_data_root_nests_massdesk_data_and_downloads() {
    let custom = std::path::Path::new(r"D:\AltRoot");
    let resolved = resolve_data_root(Some(custom)).unwrap();
    assert_eq!(resolved.root_dir, PathBuf::from(r"D:\AltRoot\MassDesk"));
    assert_eq!(
        resolved.data_dir,
        PathBuf::from(r"D:\AltRoot\MassDesk\Data")
    );
    assert_eq!(
        resolved.downloads_dir,
        PathBuf::from(r"D:\AltRoot\MassDesk\Downloads")
    );
    assert!(!resolved.custom_downloads_override);
}

#[test]
fn external_url_validation_only_allows_explicit_approved_links() {
    use massdesk_core::commands::validate_external_url;

    assert_eq!(
        validate_external_url("https://github.com/jauzin23").unwrap(),
        "https://github.com/jauzin23"
    );
    assert_eq!(
        validate_external_url("https://massgrave.dev/office_c2r_links").unwrap(),
        "https://massgrave.dev/office_c2r_links"
    );
    assert!(validate_external_url("https://evil.example.com").is_err());
    assert!(validate_external_url("http://github.com/jauzin23").is_err());
    assert!(validate_external_url("javascript:alert(1)").is_err());
}
