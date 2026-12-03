use crate::catalog::*;
use crate::storage::CleanupSummary;
use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SourceStatus {
    #[ts(type = "number")]
    pub revision: u64,
    #[ts(type = "number | null")]
    pub attempted_at: Option<u64>,
    pub attempted_revision: Option<SourceRevision>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize, TS)]
pub struct CatalogView {
    pub snapshot: Option<CatalogSnapshot>,
    pub source: SourceStatus,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "lowercase")]
pub enum InstallArchitecture {
    X64,
    X86,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DownloadJob {
    pub id: String,
    pub variant_id: String,
    pub product_id: String,
    pub edition_id: String,
    pub install_architecture: InstallArchitecture,
    pub variant: Variant,
    pub catalog_revision: SourceRevision,
    pub job_dir: String,
    pub file_name: String,
    #[serde(default)]
    pub selected_apps: Option<Vec<String>>,
    pub phase: DownloadPhase,
    #[ts(type = "number")]
    pub downloaded_bytes: u64,
    #[ts(type = "number | null")]
    pub total_bytes: Option<u64>,
    #[ts(type = "number | null")]
    pub bytes_per_sec: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub error: Option<String>,
    #[ts(type = "number")]
    pub created_at: u64,
    #[ts(type = "number")]
    pub updated_at: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DownloadPhase {
    Queued,
    Downloading,
    Paused,
    RestartRequired,
    Completed,
    Cancelled,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum Observation {
    Unknown,
    Confirmed,
    Absent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProductObservation {
    pub product_id: String,
    pub edition_id: Option<String>,
    pub sku: Option<String>,
    pub architecture: Option<InstallArchitecture>,
    pub locale: Option<String>,
    pub install_path: Option<String>,
    pub package_version: Option<String>,
    pub version_to_report: Option<String>,
    pub included_in_suite: Option<String>,
    pub installation: Observation,
    pub license: Observation,
    pub evidence: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WindowsEditionInfo {
    pub product_name: Option<String>,
    pub edition_id: Option<String>,
    pub display_version: Option<String>,
    pub build_number: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    #[ts(type = "number | null")]
    pub observed_at: Option<u64>,
    pub products: Vec<ProductObservation>,
    pub windows: Option<WindowsEditionInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InstallConflict {
    pub reason: String,
    pub installed_skus: Vec<String>,
    pub installed_architecture: Option<InstallArchitecture>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum OperationKind {
    Install,
    OfficeOhook,
    WindowsHwid,
    CasDiagnosis,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ProcessOutcome {
    Pending,
    Running,
    Exited,
    FailedToStart,
    Cancelled,
    UnobservedAfterExit,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Operation {
    pub id: String,
    pub kind: OperationKind,
    pub job_id: Option<String>,
    pub edition_id: Option<String>,
    pub install_architecture: Option<InstallArchitecture>,
    pub process_outcome: ProcessOutcome,
    pub exit_code: Option<i32>,
    pub installation_confirmed: bool,
    pub awaiting_inventory: bool,
    pub mount_image_path: Option<String>,
    pub mount_letter: Option<String>,
    pub error: Option<String>,
    #[ts(type = "number")]
    pub started_at: u64,
    #[ts(type = "number | null")]
    pub completed_at: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ReconciliationSummary {
    pub updated_operations: usize,
    pub dismounted_images: usize,
    pub cleaned_jobs: usize,
    pub warnings: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ActivationTarget {
    Office,
    Windows,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ArtifactProvenance {
    pub artifact_id: String,
    pub repository: String,
    pub path: String,
    pub url: String,
    pub commit: String,
    pub sha256: String,
    #[ts(type = "number")]
    pub bytes: u64,
    pub authors: Vec<String>,
    pub license: String,
    pub adapter_version: u32,
    pub allowed_operations: Vec<String>,
    pub cached_present: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticMethodEvidence {
    pub ohook_detected: bool,
    pub hwid_detected: bool,
    pub vnext_detected: bool,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticInstallationRef {
    pub name: String,
    pub architecture: Option<String>,
    pub reported_license: Observation,
    pub raw_status: Option<String>,
    pub product_family: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticObservation {
    pub id: String,
    pub artifact_id: String,
    pub commit: String,
    pub adapter_version: u32,
    pub process_outcome: ProcessOutcome,
    pub exit_code: Option<i32>,
    pub overall_license: Observation,
    pub windows_license: Observation,
    pub office_license: Observation,
    pub method_evidence: DiagnosticMethodEvidence,
    pub installations: Vec<DiagnosticInstallationRef>,
    pub warnings: Vec<String>,
    #[ts(type = "number")]
    pub observed_at: u64,
    pub report_ref: String,
    pub raw_excerpt: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UserPreferences {
    pub theme: String,
    pub language: String,
    pub downloads_dir: String,
    pub custom_downloads_override: bool,
}

#[derive(Clone, Debug, Serialize, TS)]
pub struct Change<T> {
    #[ts(type = "number")]
    pub revision: u64,
    #[ts(type = "number")]
    pub timestamp: u64,
    pub data: T,
}

pub fn typescript() -> String {
    let mut output = String::from(
        "// Generated by cargo run --manifest-path src-tauri/Cargo.toml --example generate_contracts\n",
    );
    for declaration in [
        SourceRevision::decl(),
        Product::decl(),
        Edition::decl(),
        Media::decl(),
        Architecture::decl(),
        InstallArchitecture::decl(),
        Variant::decl(),
        MatrixCell::decl(),
        WithheldLink::decl(),
        CatalogSnapshot::decl(),
        SourceStatus::decl(),
        CatalogView::decl(),
        DownloadJob::decl(),
        DownloadPhase::decl(),
        Observation::decl(),
        ProductObservation::decl(),
        WindowsEditionInfo::decl(),
        Inventory::decl(),
        InstallConflict::decl(),
        OperationKind::decl(),
        ProcessOutcome::decl(),
        Operation::decl(),
        ReconciliationSummary::decl(),
        ActivationTarget::decl(),
        ArtifactProvenance::decl(),
        DiagnosticMethodEvidence::decl(),
        DiagnosticInstallationRef::decl(),
        DiagnosticObservation::decl(),
        UserPreferences::decl(),
        CleanupSummary::decl(),
        Change::<()>::decl(),
    ] {
        output.push_str("export ");
        output.push_str(&declaration);
        output.push('\n');
    }
    output
}
