use massdesk_core::catalog::{
    refresh_from_html, Architecture, CatalogSnapshot, Edition, Media, Product, SourceRevision,
    Variant, CATALOG_URL,
};
use massdesk_core::contracts::{
    DiagnosticObservation, DownloadJob, DownloadPhase, InstallArchitecture, Observation, Operation,
    OperationKind, ProcessOutcome,
};
use massdesk_core::downloads::http::OriginPolicy;
use massdesk_core::downloads::manager::{DownloadManager, NoopSink};
use massdesk_core::install::runner::{reconcile_startup_operations, NoopInstallSink};
use massdesk_core::lifecycle::{prepare_exit, CloseCleanupOutcome, ExitReady};
use massdesk_core::storage::db::RefreshUpdate;
use massdesk_core::storage::{resolve_app_paths, Database, DownloadFile};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(name: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!("massdesk-life-test-{name}-{nonce}"));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn prepare_exit_pauses_downloads_respects_cleanup_prompt_and_flushes_db() {
    let temp = TempDirGuard::new("prepare-exit");
    let paths = resolve_app_paths(Some(&temp.path), None).unwrap();
    fs::create_dir_all(&paths.data_dir).unwrap();
    fs::create_dir_all(&paths.downloads_dir).unwrap();
    let db = Arc::new(Mutex::new(
        Database::open(&paths.data_dir.join("massdesk.sqlite3")).unwrap(),
    ));

    let mgr = DownloadManager::with_origin_policy(
        Arc::clone(&db),
        paths.downloads_dir.clone(),
        OriginPolicy::Production,
        Arc::new(NoopSink),
    );

    let file = DownloadFile::new("job-exit", "OfficeSetup.exe").unwrap();
    let job_dir = paths.downloads_dir.join("job-exit");
    fs::create_dir_all(&job_dir).unwrap();
    fs::write(job_dir.join("OfficeSetup.exe"), b"setup").unwrap();
    {
        let guard = db.lock().unwrap();
        guard
            .register_download_file(&paths.downloads_dir, &file)
            .unwrap();
    }

    // Cancelling the prompt prevents exit and preserves files.
    let cancelled =
        prepare_exit(&db, &mgr, &paths.downloads_dir, &HashSet::new(), |_| None).unwrap();
    assert_eq!(cancelled, ExitReady::Cancelled);
    assert!(job_dir.join("OfficeSetup.exe").exists());

    // Confirming deletion removes files and reports Ready with Cleaned outcome.
    let ready = prepare_exit(&db, &mgr, &paths.downloads_dir, &HashSet::new(), |count| {
        assert_eq!(count, 1);
        Some(true)
    })
    .unwrap();
    assert!(matches!(
        ready,
        ExitReady::Ready(CloseCleanupOutcome::Cleaned(_))
    ));
    assert!(!job_dir.join("OfficeSetup.exe").exists());
}

#[test]
fn reopen_marks_external_operation_unobserved_after_exit_and_preserves_appdata_across_exe_update() {
    let temp = TempDirGuard::new("reopen-update");
    let paths = resolve_app_paths(Some(&temp.path), None).unwrap();
    fs::create_dir_all(&paths.data_dir).unwrap();
    fs::create_dir_all(&paths.downloads_dir).unwrap();
    let db_path = paths.data_dir.join("massdesk.sqlite3");

    let source = SourceRevision::from_body(CATALOG_URL, 100, b"html");
    let mut products = BTreeMap::new();
    products.insert(
        "office-2024".into(),
        Product {
            id: "office-2024".into(),
            family: "Office".into(),
            generation: "2024".into(),
        },
    );
    let mut editions = BTreeMap::new();
    editions.insert(
        "office-2024-proplus".into(),
        Edition {
            id: "office-2024-proplus".into(),
            product_id: "office-2024".into(),
            sku: "ProPlus2024Retail".into(),
            channel: "Current".into(),
            included_apps: vec!["Word".into()],
            locales: BTreeSet::from(["pt-pt".into()]),
        },
    );
    let mut variants = BTreeMap::new();
    variants.insert(
        "v-1".into(),
        Variant {
            id: "v-1".into(),
            edition_id: "office-2024-proplus".into(),
            locale: "pt-pt".into(),
            architecture: Architecture::X64,
            media: Media::Online,
            url: "https://c2rsetup.officeapps.live.com/c2r/download.aspx".into(),
            source_sha256: source.sha256.clone(),
        },
    );
    let snap = CatalogSnapshot {
        source: source.clone(),
        locales: BTreeMap::from([("pt-pt".into(), "Portuguese (Portugal)".into())]),
        products,
        editions,
        variants,
        unresolved: BTreeSet::new(),
        resolved_matrix_cells: BTreeSet::new(),
        withheld: Vec::new(),
    };

    {
        let mut db = Database::open(&db_path).unwrap();
        db.save_refresh(RefreshUpdate::Accepted(snap.clone()), 101)
            .unwrap();
        db.set_setting("language", "pt-PT").unwrap();
        db.save_operation(&Operation {
            id: "op-running".into(),
            kind: OperationKind::Install,
            job_id: None,
            edition_id: Some("office-2024-proplus".into()),
            install_architecture: Some(InstallArchitecture::X64),
            process_outcome: ProcessOutcome::Running,
            exit_code: None,
            installation_confirmed: false,
            awaiting_inventory: true,
            mount_image_path: None,
            mount_letter: None,
            error: None,
            started_at: 102,
            completed_at: None,
        })
        .unwrap();
        db.save_diagnostic(&DiagnosticObservation {
            id: "diag-partial".into(),
            artifact_id: "cas-powershell".into(),
            commit: "5d2f48b18af15719a289c3de860af87ce2063838".into(),
            adapter_version: 1,
            process_outcome: ProcessOutcome::UnobservedAfterExit,
            exit_code: None,
            overall_license: Observation::Unknown,
            windows_license: Observation::Unknown,
            office_license: Observation::Unknown,
            method_evidence: Default::default(),
            installations: Vec::new(),
            warnings: vec!["Encerrado antes da conclusão".into()],
            observed_at: 103,
            report_ref: "reports/partial.txt".into(),
            raw_excerpt: Some("partial".into()),
        })
        .unwrap();
        db.flush().unwrap();
    }

    // Reopen after simulated EXE replacement + offline catalog failure -> cache, prefs, and partial report survive!
    let mut reopened = Database::open(&db_path).unwrap();
    let bad = refresh_from_html(
        Some(&snap),
        "<html>invalid</html>",
        &SourceRevision::from_body(CATALOG_URL, 200, b"<html>invalid</html>"),
    );
    reopened.save_refresh(bad.into(), 201).unwrap();
    let cat = reopened.catalog().unwrap();
    assert_eq!(cat.snapshot, Some(snap));
    assert!(cat.source.error.is_some());
    assert_eq!(
        reopened.get_setting("language").unwrap().as_deref(),
        Some("pt-PT")
    );

    let diag = reopened.latest_diagnostic().unwrap().unwrap();
    assert_eq!(diag.process_outcome, ProcessOutcome::UnobservedAfterExit);
    assert!(diag.exit_code.is_none());

    let db_arc = Arc::new(Mutex::new(reopened));
    let sink: Arc<dyn massdesk_core::install::runner::InstallSink> = Arc::new(NoopInstallSink);
    let _summary = reconcile_startup_operations(&db_arc, &paths.downloads_dir, &sink).unwrap();

    let op = db_arc
        .lock()
        .unwrap()
        .get_operation("op-running")
        .unwrap()
        .unwrap();
    assert_eq!(op.process_outcome, ProcessOutcome::UnobservedAfterExit);
    assert!(op.exit_code.is_none());
}

#[test]
fn prepare_exit_skips_cleanup_prompt_for_paused_downloads_and_preserves_part_files() {
    let temp = TempDirGuard::new("paused-exit");
    let paths = resolve_app_paths(Some(&temp.path), None).unwrap();
    fs::create_dir_all(&paths.data_dir).unwrap();
    fs::create_dir_all(&paths.downloads_dir).unwrap();
    let db = Arc::new(Mutex::new(
        Database::open(&paths.data_dir.join("massdesk.sqlite3")).unwrap(),
    ));

    let mgr = DownloadManager::with_origin_policy(
        Arc::clone(&db),
        paths.downloads_dir.clone(),
        OriginPolicy::Production,
        Arc::new(NoopSink),
    );

    let source = SourceRevision::from_body(CATALOG_URL, 100, b"html");
    let variant = Variant {
        id: "v1".into(),
        edition_id: "office-2024-proplus".into(),
        locale: "pt-pt".into(),
        architecture: Architecture::X64,
        media: Media::Offline,
        url: "https://officecdn.microsoft.com/db/492350f6-3a01-4f97-b9c0-c7c6ddf67d60/media/pt-pt/ProPlus2024Retail.img".into(),
        source_sha256: source.sha256.clone(),
    };

    let paused_job = DownloadJob {
        id: "dl-paused".into(),
        variant_id: variant.id.clone(),
        product_id: "office-2024".into(),
        edition_id: "office-2024-proplus".into(),
        install_architecture: InstallArchitecture::X64,
        variant: variant.clone(),
        catalog_revision: source.clone(),
        job_dir: "job-paused".into(),
        file_name: "ProPlus2024Retail.img".into(),
        selected_apps: None,
        phase: DownloadPhase::Paused,
        downloaded_bytes: 512,
        total_bytes: Some(2048),
        bytes_per_sec: None,
        etag: None,
        last_modified: None,
        error: None,
        created_at: 100,
        updated_at: 100,
    };
    let paused_part = DownloadFile::new("job-paused", "ProPlus2024Retail.img.part").unwrap();
    let paused_dir = paths.downloads_dir.join("job-paused");
    fs::create_dir_all(&paused_dir).unwrap();
    fs::write(paused_dir.join("ProPlus2024Retail.img.part"), b"partial-data").unwrap();
    {
        let guard = db.lock().unwrap();
        guard.save_download_job(&paused_job).unwrap();
        guard
            .register_download_file(&paths.downloads_dir, &paused_part)
            .unwrap();
    }

    // With only a paused download on disk, prepare_exit must not prompt and must keep the .part file.
    let mut prompted = false;
    let ready = prepare_exit(&db, &mgr, &paths.downloads_dir, &HashSet::new(), |_| {
        prompted = true;
        Some(true)
    })
    .unwrap();
    assert_eq!(ready, ExitReady::Ready(CloseCleanupOutcome::NoPendingFiles));
    assert!(!prompted);
    assert!(paused_dir.join("ProPlus2024Retail.img.part").exists());
    assert_eq!(mgr.get_job("dl-paused").unwrap().phase, DownloadPhase::Paused);

    // When a completed download also exists, prompt counts only the completed download and preserves paused state.
    let completed_job = DownloadJob {
        id: "dl-completed".into(),
        variant_id: "v2".into(),
        product_id: "visio-2024".into(),
        edition_id: "visio-2024-pro".into(),
        install_architecture: InstallArchitecture::X64,
        variant,
        catalog_revision: source,
        job_dir: "job-completed".into(),
        file_name: "VisioSetup.exe".into(),
        selected_apps: None,
        phase: DownloadPhase::Completed,
        downloaded_bytes: 1024,
        total_bytes: Some(1024),
        bytes_per_sec: None,
        etag: None,
        last_modified: None,
        error: None,
        created_at: 101,
        updated_at: 101,
    };
    let completed_file = DownloadFile::new("job-completed", "VisioSetup.exe").unwrap();
    let completed_dir = paths.downloads_dir.join("job-completed");
    fs::create_dir_all(&completed_dir).unwrap();
    fs::write(completed_dir.join("VisioSetup.exe"), b"setup").unwrap();
    {
        let guard = db.lock().unwrap();
        guard.save_download_job(&completed_job).unwrap();
        guard
            .register_download_file(&paths.downloads_dir, &completed_file)
            .unwrap();
    }

    let mixed_ready = prepare_exit(&db, &mgr, &paths.downloads_dir, &HashSet::new(), |count| {
        assert_eq!(count, 1);
        Some(true)
    })
    .unwrap();
    assert!(matches!(
        mixed_ready,
        ExitReady::Ready(CloseCleanupOutcome::Cleaned(_))
    ));
    assert!(!completed_dir.join("VisioSetup.exe").exists());
    assert_eq!(
        mgr.get_job("dl-completed").unwrap().phase,
        DownloadPhase::Cancelled
    );
    assert!(paused_dir.join("ProPlus2024Retail.img.part").exists());
    assert_eq!(mgr.get_job("dl-paused").unwrap().phase, DownloadPhase::Paused);
}
