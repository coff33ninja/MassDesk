import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type {
  ArtifactProvenance,
  CatalogView,
  Change,
  CleanupSummary,
  DiagnosticObservation,
  DownloadJob,
  InstallArchitecture,
  InstallConflict,
  Inventory,
  Operation,
  ReconciliationSummary,
  SourceStatus,
  UserPreferences,
} from "./contracts";

export function getCatalog(): Promise<CatalogView> {
  return invoke<CatalogView>("get_catalog");
}

export function refreshCatalog(): Promise<CatalogView> {
  return invoke<CatalogView>("refresh_catalog");
}

export function listDownloads(): Promise<DownloadJob[]> {
  return invoke<DownloadJob[]>("list_downloads");
}

export function startDownload(
  variantId: string,
  installArchitecture: InstallArchitecture,
): Promise<DownloadJob> {
  return invoke<DownloadJob>("start_download", {
    variantId,
    installArchitecture,
  });
}

export function saveDownloadSelection(
  jobId: string,
  selectedApps: string[],
): Promise<DownloadJob> {
  return invoke<DownloadJob>("save_download_selection", { jobId, selectedApps });
}

export function pauseDownload(jobId: string): Promise<DownloadJob> {
  return invoke<DownloadJob>("pause_download", { jobId });
}

export function resumeDownload(jobId: string): Promise<DownloadJob> {
  return invoke<DownloadJob>("resume_download", { jobId });
}

export function restartDownload(jobId: string): Promise<DownloadJob> {
  return invoke<DownloadJob>("restart_download", { jobId });
}

export function cancelDownload(
  jobId: string,
  deleteFiles: boolean,
): Promise<DownloadJob> {
  return invoke<DownloadJob>("cancel_download", { jobId, deleteFiles });
}

export function getInventory(): Promise<Inventory> {
  return invoke<Inventory>("get_inventory");
}

export function checkInstallConflict(
  jobId: string,
): Promise<InstallConflict | null> {
  return invoke<InstallConflict | null>("check_install_conflict", { jobId });
}

export function checkSelectionConflict(
  editionId: string,
  installArchitecture: InstallArchitecture,
): Promise<InstallConflict | null> {
  return invoke<InstallConflict | null>("check_selection_conflict", { editionId, installArchitecture });
}

export function installJob(
  jobId: string,
  acknowledgeConflict: boolean,
): Promise<Operation> {
  return invoke<Operation>("install", { jobId, acknowledgeConflict });
}

export function listOperations(): Promise<Operation[]> {
  return invoke<Operation[]>("list_operations");
}

export function reconcileOperations(): Promise<ReconciliationSummary> {
  return invoke<ReconciliationSummary>("reconcile_operations");
}

export function getArtifactProvenance(): Promise<ArtifactProvenance[]> {
  return invoke<ArtifactProvenance[]>("get_artifact_provenance");
}

export function getLatestDiagnostic(): Promise<DiagnosticObservation | null> {
  return invoke<DiagnosticObservation | null>("get_latest_diagnostic");
}

export function diagnose(): Promise<DiagnosticObservation> {
  return invoke<DiagnosticObservation>("diagnose");
}

export function activateOffice(): Promise<Operation> {
  return invoke<Operation>("activate_office");
}

export function activateWindows(): Promise<Operation> {
  return invoke<Operation>("activate_windows");
}

export function exportRedactedReport(reportRef: string): Promise<string> {
  return invoke<string>("export_redacted_report", { reportRef });
}

export function getPreferences(): Promise<UserPreferences> {
  return invoke<UserPreferences>("get_preferences");
}

export function setPreferences(
  theme: string,
  language: string,
): Promise<UserPreferences> {
  return invoke<UserPreferences>("set_preferences", { theme, language });
}

export function chooseDownloadsFolder(): Promise<UserPreferences | null> {
  return invoke<UserPreferences | null>("choose_downloads_folder");
}

export function resetDownloadsFolder(): Promise<UserPreferences> {
  return invoke<UserPreferences>("reset_downloads_folder");
}

export function cleanupDownloadFiles(): Promise<CleanupSummary> {
  return invoke<CleanupSummary>("cleanup_download_files");
}

export function openWindowsAppsSettings(): Promise<void> {
  return invoke<void>("open_windows_apps_settings");
}

export function openExternalUrl(url: string): Promise<void> {
  return invoke<void>("open_external_url", { url });
}

export function onJobChanged(
  handler: (event: Change<DownloadJob>) => void,
): Promise<UnlistenFn> {
  return listen<Change<DownloadJob>>("jobChanged", (event) => {
    handler(event.payload);
  });
}

export function onOperationChanged(
  handler: (event: Change<Operation>) => void,
): Promise<UnlistenFn> {
  return listen<Change<Operation>>("operationChanged", (event) => {
    handler(event.payload);
  });
}

export function onInventoryChanged(
  handler: (event: Change<Inventory>) => void,
): Promise<UnlistenFn> {
  return listen<Change<Inventory>>("inventoryChanged", (event) => {
    handler(event.payload);
  });
}

export function onSourceChanged(
  handler: (event: Change<SourceStatus>) => void,
): Promise<UnlistenFn> {
  return listen<Change<SourceStatus>>("sourceChanged", (event) => {
    handler(event.payload);
  });
}
