use super::inventory::{
    check_install_conflict, correlate_inventory, is_edition_installed, scan_inventory_with,
    RegistryReader, WindowsRegistryReader,
};
use super::mount::{resolve_img_setup, MountError, VolumeMounter, WindowsVolumeMounter};
use super::odt::{self, OdtError};
use crate::catalog::{CatalogSnapshot, Media};
use crate::contracts::{
    DownloadJob, DownloadPhase, InstallArchitecture, InstallConflict, Inventory, Observation,
    Operation, OperationKind, ProcessOutcome, ReconciliationSummary,
};
use crate::events::{
    unix_timestamp_secs, EventBus, EVENT_INVENTORY_CHANGED, EVENT_JOB_CHANGED,
    EVENT_OPERATION_CHANGED,
};
use crate::install::inventory::scan_system_inventory;
use crate::storage::{cleanup_download_files, Database, DirectoryGuard, DownloadFile};
use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use tauri::AppHandle;

pub trait InstallSink: Send + Sync {
    fn emit_operation(&self, op: &Operation);
    fn emit_inventory(&self, inv: &Inventory);
    fn emit_job(&self, job: &DownloadJob);
}

#[derive(Default)]
pub struct NoopInstallSink;

impl InstallSink for NoopInstallSink {
    fn emit_operation(&self, _op: &Operation) {}
    fn emit_inventory(&self, _inv: &Inventory) {}
    fn emit_job(&self, _job: &DownloadJob) {}
}

pub struct TauriInstallSink {
    app: AppHandle,
    events: Arc<EventBus>,
}

impl TauriInstallSink {
    pub fn new(app: AppHandle, events: Arc<EventBus>) -> Self {
        Self { app, events }
    }
}

impl InstallSink for TauriInstallSink {
    fn emit_operation(&self, op: &Operation) {
        self.events
            .emit_main(&self.app, EVENT_OPERATION_CHANGED, op.clone());
    }

    fn emit_inventory(&self, inv: &Inventory) {
        self.events
            .emit_main(&self.app, EVENT_INVENTORY_CHANGED, inv.clone());
    }

    fn emit_job(&self, job: &DownloadJob) {
        self.events
            .emit_main(&self.app, EVENT_JOB_CHANGED, job.clone());
    }
}

#[derive(Debug, Clone)]
pub struct SpawnedExit {
    pub pid: u32,
    pub exit_code: Option<i32>,
}

pub trait ProcessRunner: Send + Sync {
    fn spawn_and_wait_detached(
        &self,
        exe_path: &Path,
        args: &[OsString],
        on_spawned: Box<dyn FnOnce(u32) + Send>,
        on_exit: Box<dyn FnOnce(Result<Option<i32>, String>) + Send>,
    ) -> Result<(), String>;
}

#[derive(Default)]
pub struct MockProcessRunner {
    exits: Mutex<VecDeque<SpawnedExit>>,
    spawned_paths: Mutex<Vec<PathBuf>>,
    spawned_args: Mutex<Vec<Vec<OsString>>>,
}

impl MockProcessRunner {
    pub fn push_exit(&self, exit: SpawnedExit) {
        self.exits.lock().unwrap().push_back(exit);
    }

    pub fn spawned_paths(&self) -> Vec<PathBuf> {
        self.spawned_paths.lock().unwrap().clone()
    }

    pub fn spawned_args(&self) -> Vec<Vec<OsString>> {
        self.spawned_args.lock().unwrap().clone()
    }
}

impl ProcessRunner for MockProcessRunner {
    fn spawn_and_wait_detached(
        &self,
        exe_path: &Path,
        args: &[OsString],
        on_spawned: Box<dyn FnOnce(u32) + Send>,
        on_exit: Box<dyn FnOnce(Result<Option<i32>, String>) + Send>,
    ) -> Result<(), String> {
        self.spawned_paths
            .lock()
            .unwrap()
            .push(exe_path.to_path_buf());
        self.spawned_args.lock().unwrap().push(args.to_vec());
        let next = self
            .exits
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or(SpawnedExit {
                pid: 1,
                exit_code: Some(0),
            });
        on_spawned(next.pid);
        thread::spawn(move || {
            thread::sleep(std::time::Duration::from_millis(25));
            on_exit(Ok(next.exit_code));
        });
        Ok(())
    }
}

#[derive(Default)]
pub struct WindowsProcessRunner;

impl ProcessRunner for WindowsProcessRunner {
    fn spawn_and_wait_detached(
        &self,
        exe_path: &Path,
        args: &[OsString],
        on_spawned: Box<dyn FnOnce(u32) + Send>,
        on_exit: Box<dyn FnOnce(Result<Option<i32>, String>) + Send>,
    ) -> Result<(), String> {
        // Spawn directly without any shell or kill-on-close job object so the
        // Microsoft installer survives independently if the user closes MassDesk.
        let mut child = Command::new(exe_path)
            .args(args)
            .spawn()
            .map_err(|error| error.to_string())?;
        let pid = child.id();
        on_spawned(pid);
        thread::spawn(move || match child.wait() {
            Ok(status) => on_exit(Ok(status.code())),
            Err(err) => on_exit(Err(err.to_string())),
        });
        Ok(())
    }
}

pub trait Notifier: Send + Sync {
    fn notify_install_ready_for_activation(&self, title: &str, body: &str);
}

#[derive(Default)]
pub struct MockNotifier {
    messages: Mutex<Vec<(String, String)>>,
}

impl MockNotifier {
    pub fn messages(&self) -> Vec<(String, String)> {
        self.messages.lock().unwrap().clone()
    }
}

impl Notifier for MockNotifier {
    fn notify_install_ready_for_activation(&self, title: &str, body: &str) {
        self.messages
            .lock()
            .unwrap()
            .push((title.to_owned(), body.to_owned()));
    }
}

#[derive(Default)]
pub struct WindowsToastNotifier;

const TOAST_AUMID: &str = "MassDesk";
const TOAST_ICON_FILE_NAME: &str = "toast-icon.png";
const TOAST_ICON_PNG: &[u8] = include_bytes!("../../icons/toast-icon.png");

fn escape_xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn escape_ps_single_quoted(value: &str) -> String {
    value.replace('\'', "''")
}

/// Ensures the embedded MassDesk PNG icon exists inside `dir` for Windows toast attribution.
fn ensure_toast_icon_in(dir: &Path) -> Option<PathBuf> {
    if std::fs::create_dir_all(dir).is_err() {
        return None;
    }
    let icon_path = dir.join(TOAST_ICON_FILE_NAME);
    let needs_write = match std::fs::read(&icon_path) {
        Ok(existing) => existing != TOAST_ICON_PNG,
        Err(_) => true,
    };
    if needs_write && std::fs::write(&icon_path, TOAST_ICON_PNG).is_err() {
        return None;
    }
    Some(icon_path)
}

fn ensure_toast_icon() -> Option<PathBuf> {
    let paths = crate::storage::appdata::resolve_system_app_paths(None).ok()?;
    ensure_toast_icon_in(&paths.data_dir)
}

fn build_toast_xml(title: &str, body: &str, icon_uri: Option<&str>) -> String {
    let t = escape_xml(title);
    let b = escape_xml(body);
    let image = icon_uri
        .map(|uri| {
            format!(
                "<image placement=\"appLogoOverride\" src=\"{}\"/>",
                escape_xml(uri)
            )
        })
        .unwrap_or_default();
    format!(
        "<toast><visual><binding template=\"ToastGeneric\">{image}<text>{t}</text><text>{b}</text></binding></visual></toast>"
    )
}

fn build_toast_script(title: &str, body: &str, icon_path: Option<&Path>) -> String {
    let icon_uri_attr = icon_path
        .and_then(|p| url::Url::from_file_path(p).ok())
        .map(|u| u.to_string());
    let xml_payload =
        escape_ps_single_quoted(&build_toast_xml(title, body, icon_uri_attr.as_deref()));
    let icon_registry_stmt = icon_path
        .map(|p| {
            let escaped = escape_ps_single_quoted(&p.to_string_lossy());
            format!(
                "New-ItemProperty -Path $aumidPath -Name 'IconUri' -Value '{escaped}' -PropertyType String -Force | Out-Null; "
            )
        })
        .unwrap_or_default();

    format!(
        "$aumidPath = 'HKCU:\\Software\\Classes\\AppUserModelId\\{TOAST_AUMID}'; \
         if (-not (Test-Path $aumidPath)) {{ New-Item -Path $aumidPath -Force | Out-Null }}; \
         New-ItemProperty -Path $aumidPath -Name 'DisplayName' -Value 'MassDesk' -PropertyType String -Force | Out-Null; \
         {icon_registry_stmt}\
         [Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] > $null; \
         [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] > $null; \
         $xml = New-Object Windows.Data.Xml.Dom.XmlDocument; \
         $xml.LoadXml('{xml_payload}'); \
         $toast = [Windows.UI.Notifications.ToastNotification]::new($xml); \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{TOAST_AUMID}').Show($toast)"
    )
}

impl WindowsToastNotifier {
    /// Registers the MassDesk AUMID and icon on Windows at startup.
    #[cfg(windows)]
    pub fn register_aumid() {
        use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;

        let aumid_wide: Vec<u16> = TOAST_AUMID
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            let _ = SetCurrentProcessExplicitAppUserModelID(aumid_wide.as_ptr());
        }
        let _ = ensure_toast_icon();
    }

    #[cfg(not(windows))]
    pub fn register_aumid() {}

    /// Displays a Windows toast notification with the MassDesk application logo.
    #[cfg(windows)]
    pub fn notify(&self, title: &str, body: &str) {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

        let icon_path = ensure_toast_icon();
        let script = build_toast_script(title, body, icon_path.as_deref());
        let _ = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &script,
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }

    #[cfg(not(windows))]
    pub fn notify(&self, _title: &str, _body: &str) {}
}

impl Notifier for WindowsToastNotifier {
    fn notify_install_ready_for_activation(&self, title: &str, body: &str) {
        self.notify(title, body);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("transferência não encontrada: {0}")]
    JobNotFound(String),
    #[error("a transferência ainda não está concluída")]
    JobNotCompleted,
    #[error("já existe uma instalação em curso para esta transferência")]
    AlreadyRunning,
    #[error("conflito prévio detetado: {0}")]
    ConflictDetected(String),
    #[error("ficheiro de instalação não encontrado no destino esperado")]
    InstallerMissing,
    #[error(transparent)]
    Mount(#[from] MountError),
    #[error("falha ao iniciar o instalador Microsoft: {0}")]
    LaunchFailed(String),
    #[error("erro interno de persistência: {0}")]
    Persistence(String),
    #[error(transparent)]
    Odt(#[from] OdtError),
    #[error("catálogo indisponível para validar a seleção de aplicações")]
    CatalogUnavailable,
    #[error("app_selection_existing_office")]
    ExistingOfficeWithPartialSelection,
}

pub struct InstallManager {
    db: Arc<Mutex<Database>>,
    downloads_dir: PathBuf,
    data_dir: PathBuf,
    registry: Arc<Mutex<dyn RegistryReader>>,
    mounter: Arc<dyn VolumeMounter>,
    runner: Arc<dyn ProcessRunner>,
    notifier: Arc<dyn Notifier>,
    sink: Arc<dyn InstallSink>,
}

impl InstallManager {
    pub fn new(
        db: Arc<Mutex<Database>>,
        downloads_dir: PathBuf,
        data_dir: PathBuf,
        sink: Arc<dyn InstallSink>,
    ) -> Self {
        Self {
            db,
            downloads_dir,
            data_dir,
            registry: Arc::new(Mutex::new(WindowsRegistryReader)),
            mounter: Arc::new(WindowsVolumeMounter),
            runner: Arc::new(WindowsProcessRunner),
            notifier: Arc::new(WindowsToastNotifier),
            sink,
        }
    }

    pub fn with_adapters<R: RegistryReader + 'static>(
        db: Arc<Mutex<Database>>,
        downloads_dir: PathBuf,
        registry: Arc<Mutex<R>>,
        mounter: Arc<dyn VolumeMounter>,
        runner: Arc<dyn ProcessRunner>,
        notifier: Arc<dyn Notifier>,
    ) -> Self {
        let data_dir = downloads_dir
            .parent()
            .unwrap_or(&downloads_dir)
            .join("Data");
        Self {
            db,
            downloads_dir,
            data_dir,
            registry,
            mounter,
            runner,
            notifier,
            sink: Arc::new(NoopInstallSink),
        }
    }

    pub fn scan_inventory(&self) -> Result<Inventory, InstallError> {
        let snapshot = self.load_snapshot()?;
        let now = unix_timestamp_secs();
        let inv = {
            let reg = self
                .registry
                .lock()
                .map_err(|_| InstallError::Persistence("registry lock poisoned".to_owned()))?;
            scan_inventory_with(&*reg, snapshot.as_ref(), now)
        };
        Ok(inv)
    }

    pub fn check_conflict(&self, job_id: &str) -> Result<Option<InstallConflict>, InstallError> {
        let job = self.load_job(job_id)?;
        self.check_selection_conflict(&job.edition_id, job.install_architecture)
    }

    pub fn save_selected_apps(
        &self,
        job_id: &str,
        selected_apps: &[String],
    ) -> Result<DownloadJob, InstallError> {
        let mut job = self.load_job(job_id)?;
        if job.phase != DownloadPhase::Completed {
            return Err(InstallError::JobNotCompleted);
        }
        let snapshot = self
            .load_snapshot()?
            .ok_or(InstallError::CatalogUnavailable)?;
        let edition = snapshot
            .editions
            .get(&job.edition_id)
            .ok_or_else(|| InstallError::Odt(OdtError::NoAvailableApps))?;
        job.selected_apps = Some(odt::validate_selection(
            &edition.included_apps,
            selected_apps,
        )?);
        job.updated_at = unix_timestamp_secs();
        {
            let guard = self
                .db
                .lock()
                .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))?;
            guard
                .save_download_job(&job)
                .map_err(|error| InstallError::Persistence(error.to_string()))?;
        }
        self.sink.emit_job(&job);
        Ok(job)
    }

    pub fn check_selection_conflict(
        &self,
        edition_id: &str,
        architecture: InstallArchitecture,
    ) -> Result<Option<InstallConflict>, InstallError> {
        let snapshot = self.load_snapshot()?;
        let inv = self.scan_inventory()?;
        Ok(check_install_conflict(
            edition_id,
            architecture,
            &inv,
            snapshot.as_ref(),
        ))
    }

    pub fn list_operations(&self) -> Result<Vec<Operation>, InstallError> {
        let guard = self
            .db
            .lock()
            .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))?;
        guard
            .load_operations()
            .map_err(|error| InstallError::Persistence(error.to_string()))
    }

    pub fn get_operation(&self, id: &str) -> Result<Operation, InstallError> {
        let guard = self
            .db
            .lock()
            .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))?;
        guard
            .get_operation(id)
            .map_err(|error| InstallError::Persistence(error.to_string()))?
            .ok_or_else(|| InstallError::JobNotFound(id.to_owned()))
    }

    pub fn mounted_job_ids(&self) -> Result<HashSet<String>, InstallError> {
        let guard = self
            .db
            .lock()
            .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))?;
        let records = guard
            .load_mount_records()
            .map_err(|error| InstallError::Persistence(error.to_string()))?;
        Ok(records
            .into_iter()
            .map(|(job_id, _, _, _)| job_id)
            .collect())
    }

    pub fn install(
        &self,
        job_id: &str,
        acknowledge_conflict: bool,
    ) -> Result<Operation, InstallError> {
        let job = self.load_job(job_id)?;
        if job.phase != DownloadPhase::Completed {
            return Err(InstallError::JobNotCompleted);
        }

        {
            let existing = self.list_operations()?;
            if existing.iter().any(|op| {
                op.kind == OperationKind::Install
                    && op.job_id.as_deref() == Some(job_id)
                    && matches!(
                        op.process_outcome,
                        ProcessOutcome::Pending | ProcessOutcome::Running
                    )
            }) {
                return Err(InstallError::AlreadyRunning);
            }
        }

        if !acknowledge_conflict {
            if let Some(conflict) = self.check_conflict(job_id)? {
                return Err(InstallError::ConflictDetected(conflict.reason));
            }
        }

        let _root_guard = DirectoryGuard::open(&self.downloads_dir, false)
            .map_err(|_| InstallError::InstallerMissing)?;
        let job_path = self.downloads_dir.join(&job.job_dir);
        let _job_guard =
            DirectoryGuard::open(&job_path, false).map_err(|_| InstallError::InstallerMissing)?;
        let owned = DownloadFile::new(&job.job_dir, &job.file_name)
            .map_err(|_| InstallError::InstallerMissing)?;
        let installer_path = self
            .downloads_dir
            .join(owned.components().0)
            .join(owned.components().1);
        if !installer_path.is_file() {
            return Err(InstallError::InstallerMissing);
        }

        let deployment = if let Some(selected_apps) = job.selected_apps.as_deref() {
            let snapshot = self
                .load_snapshot()?
                .ok_or(InstallError::CatalogUnavailable)?;
            let edition = snapshot
                .editions
                .get(&job.edition_id)
                .ok_or_else(|| InstallError::Odt(OdtError::NoAvailableApps))?;
            let selected_apps = odt::validate_selection(&edition.included_apps, selected_apps)?;
            if selected_apps.len() < edition.included_apps.len() {
                let inventory = self.scan_inventory()?;
                if inventory
                    .products
                    .iter()
                    .any(|product| product.installation == Observation::Confirmed)
                {
                    return Err(InstallError::ExistingOfficeWithPartialSelection);
                }
                Some((
                    edition.sku.clone(),
                    edition.channel.clone(),
                    edition.included_apps.clone(),
                    selected_apps,
                    odt::ensure_setup(&self.data_dir)?,
                ))
            } else {
                None
            }
        } else {
            None
        };

        let now = unix_timestamp_secs();
        let (mut launch_exe, mount_image_path, mount_letter, source_path) = match job.variant.media
        {
            Media::Online => (installer_path.clone(), None, None, None),
            Media::Offline => {
                let mount_root = self.mounter.mount_read_only(&installer_path)?;
                let setup = if let Some(deployment) = deployment.as_ref() {
                    if !mount_root.join("Office").join("Data").is_dir() {
                        let _ = self.mounter.dismount(&installer_path);
                        return Err(OdtError::OfflineSourceUnavailable.into());
                    }
                    deployment.4.clone()
                } else {
                    match resolve_img_setup(&mount_root, job.install_architecture) {
                        Ok(path) => path,
                        Err(err) => {
                            let _ = self.mounter.dismount(&installer_path);
                            return Err(err.into());
                        }
                    }
                };
                let img_str = installer_path.to_string_lossy().into_owned();
                let root_str = mount_root.to_string_lossy().into_owned();
                (setup, Some(img_str), Some(root_str), Some(mount_root))
            }
        };

        let mut launch_args = Vec::new();
        if let Some((sku, channel, included_apps, selected_apps, setup_path)) = deployment {
            if job.variant.media == Media::Online {
                launch_exe = setup_path;
            }
            let config_path = job_path.join("massdesk-office-deployment.xml");
            let config = match odt::build_configuration(
                &sku,
                &channel,
                &job.variant.locale,
                job.install_architecture,
                &included_apps,
                &selected_apps,
                source_path.as_deref(),
            ) {
                Ok(config) => config,
                Err(error) => {
                    if job.variant.media == Media::Offline {
                        let _ = self.mounter.dismount(&installer_path);
                        if let Ok(guard) = self.db.lock() {
                            let _ = guard.delete_mount_record(&job.id);
                        }
                    }
                    return Err(error.into());
                }
            };
            if let Err(error) = std::fs::write(&config_path, config) {
                if job.variant.media == Media::Offline {
                    let _ = self.mounter.dismount(&installer_path);
                    if let Ok(guard) = self.db.lock() {
                        let _ = guard.delete_mount_record(&job.id);
                    }
                }
                return Err(InstallError::Persistence(error.to_string()));
            }
            launch_args.push(OsString::from("/configure"));
            launch_args.push(config_path.into_os_string());
            let config_file = DownloadFile::new(&job.job_dir, "massdesk-office-deployment.xml")
                .map_err(|error| InstallError::Persistence(error.to_string()))?;
            let registration = self
                .db
                .lock()
                .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))
                .and_then(|guard| {
                    guard
                        .register_download_file(&self.downloads_dir, &config_file)
                        .map_err(|error| InstallError::Persistence(error.to_string()))
                });
            if let Err(error) = registration {
                let _ = std::fs::remove_file(job_path.join("massdesk-office-deployment.xml"));
                if job.variant.media == Media::Offline {
                    let _ = self.mounter.dismount(&installer_path);
                }
                return Err(error);
            }
        }

        if let (Some(image_path), Some(root_path)) = (&mount_image_path, &mount_letter) {
            let mount_record = self
                .db
                .lock()
                .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))
                .and_then(|guard| {
                    guard
                        .save_mount_record(&job.id, image_path, root_path, now)
                        .map_err(|error| InstallError::Persistence(error.to_string()))
                });
            if let Err(error) = mount_record {
                let _ = self.mounter.dismount(&installer_path);
                return Err(error);
            }
        }

        let op_id = format!("inst-{now}-{}", job.id);
        let mut op = Operation {
            id: op_id.clone(),
            kind: OperationKind::Install,
            job_id: Some(job.id.clone()),
            edition_id: Some(job.edition_id.clone()),
            install_architecture: Some(job.install_architecture),
            process_outcome: ProcessOutcome::Pending,
            exit_code: None,
            installation_confirmed: false,
            awaiting_inventory: true,
            mount_image_path,
            mount_letter,
            error: None,
            started_at: now,
            completed_at: None,
        };

        {
            let guard = self
                .db
                .lock()
                .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))?;
            guard
                .save_operation(&op)
                .map_err(|error| InstallError::Persistence(error.to_string()))?;
        }
        self.sink.emit_operation(&op);

        let db_spawn = Arc::clone(&self.db);
        let op_id_spawn = op_id.clone();
        let sink_spawn = Arc::clone(&self.sink);

        let db_exit = Arc::clone(&self.db);
        let op_id_exit = op_id.clone();
        let downloads_dir_exit = self.downloads_dir.clone();
        let reg_exit = Arc::clone(&self.registry);
        let mounter_exit = Arc::clone(&self.mounter);
        let notifier_exit = Arc::clone(&self.notifier);
        let sink_exit = Arc::clone(&self.sink);

        let launch_res = self.runner.spawn_and_wait_detached(
            &launch_exe,
            &launch_args,
            Box::new(move |_pid| {
                if let Ok(guard) = db_spawn.lock() {
                    if let Ok(Some(mut current)) = guard.get_operation(&op_id_spawn) {
                        current.process_outcome = ProcessOutcome::Running;
                        let _ = guard.save_operation(&current);
                        sink_spawn.emit_operation(&current);
                    }
                }
            }),
            Box::new(move |exit_result| {
                let completed_at = unix_timestamp_secs();
                if let Ok(guard) = db_exit.lock() {
                    if let Ok(Some(mut current)) = guard.get_operation(&op_id_exit) {
                        match exit_result {
                            Ok(Some(code)) => {
                                current.process_outcome = ProcessOutcome::Exited;
                                current.exit_code = Some(code);
                            }
                            Ok(None) => {
                                current.process_outcome = ProcessOutcome::UnobservedAfterExit;
                            }
                            Err(err) => {
                                current.process_outcome = ProcessOutcome::FailedToStart;
                                current.error = Some(err);
                            }
                        }
                        current.completed_at = Some(completed_at);
                        let _ = guard.save_operation(&current);
                        sink_exit.emit_operation(&current);
                    }
                }
                let _ = reconcile_with_parts(
                    &db_exit,
                    &downloads_dir_exit,
                    &reg_exit,
                    &mounter_exit,
                    &notifier_exit,
                    &sink_exit,
                    false,
                );
            }),
        );

        if let Err(err) = launch_res {
            op.process_outcome = ProcessOutcome::FailedToStart;
            op.awaiting_inventory = false;
            op.error = Some(err.clone());
            op.completed_at = Some(unix_timestamp_secs());
            let guard = self
                .db
                .lock()
                .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))?;
            let _ = guard.save_operation(&op);
            self.sink.emit_operation(&op);
            return Err(InstallError::LaunchFailed(err));
        }

        Ok(op)
    }

    pub fn reconcile_operations(&self) -> Result<ReconciliationSummary, InstallError> {
        reconcile_with_parts(
            &self.db,
            &self.downloads_dir,
            &self.registry,
            &self.mounter,
            &self.notifier,
            &self.sink,
            true,
        )
    }

    pub fn reconcile_live_operations(&self) -> Result<ReconciliationSummary, InstallError> {
        reconcile_with_parts(
            &self.db,
            &self.downloads_dir,
            &self.registry,
            &self.mounter,
            &self.notifier,
            &self.sink,
            false,
        )
    }

    pub fn has_pending_reconciliation(&self) -> bool {
        let Ok(guard) = self.db.lock() else {
            return false;
        };
        let has_awaiting_op = guard
            .load_operations()
            .map(|ops| {
                ops.iter()
                    .any(|op| op.kind == OperationKind::Install && op.awaiting_inventory)
            })
            .unwrap_or(false);
        if has_awaiting_op {
            return true;
        }
        guard
            .load_download_jobs()
            .map(|jobs| jobs.iter().any(|j| j.phase == DownloadPhase::Completed))
            .unwrap_or(false)
    }

    pub fn needs_reconciliation_for_inventory(&self, inv: &Inventory) -> bool {
        let Ok(guard) = self.db.lock() else {
            return false;
        };
        let snapshot = guard.catalog().ok().and_then(|c| c.snapshot);
        let ops = guard.load_operations().unwrap_or_default();
        let active_op_jobs: HashSet<String> = ops
            .iter()
            .filter(|op| {
                op.kind == OperationKind::Install
                    && matches!(
                        op.process_outcome,
                        ProcessOutcome::Pending | ProcessOutcome::Running
                    )
            })
            .filter_map(|op| op.job_id.clone())
            .collect();

        let op_ready = ops.iter().any(|op| {
            op.kind == OperationKind::Install
                && !op.installation_confirmed
                && op
                    .edition_id
                    .as_deref()
                    .zip(op.install_architecture)
                    .is_some_and(|(ed_id, arch)| {
                        is_edition_installed(ed_id, arch, inv, snapshot.as_ref())
                    })
        });
        if op_ready {
            return true;
        }

        guard
            .load_download_jobs()
            .unwrap_or_default()
            .iter()
            .any(|job| {
                job.phase == DownloadPhase::Completed
                    && !active_op_jobs.contains(&job.id)
                    && is_edition_installed(
                        &job.edition_id,
                        job.install_architecture,
                        inv,
                        snapshot.as_ref(),
                    )
            })
    }

    fn load_job(&self, job_id: &str) -> Result<crate::contracts::DownloadJob, InstallError> {
        let guard = self
            .db
            .lock()
            .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))?;
        guard
            .get_download_job(job_id)
            .map_err(|error| InstallError::Persistence(error.to_string()))?
            .ok_or_else(|| InstallError::JobNotFound(job_id.to_owned()))
    }

    fn load_snapshot(&self) -> Result<Option<CatalogSnapshot>, InstallError> {
        let guard = self
            .db
            .lock()
            .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))?;
        Ok(guard
            .catalog()
            .map_err(|error| InstallError::Persistence(error.to_string()))?
            .snapshot)
    }
}

pub fn reconcile_startup_operations(
    db: &Arc<Mutex<Database>>,
    downloads_dir: &Path,
    sink: &Arc<dyn InstallSink>,
) -> Result<ReconciliationSummary, InstallError> {
    let registry: Arc<Mutex<dyn RegistryReader>> = Arc::new(Mutex::new(WindowsRegistryReader));
    let mounter: Arc<dyn VolumeMounter> = Arc::new(WindowsVolumeMounter);
    let notifier: Arc<dyn Notifier> = Arc::new(WindowsToastNotifier);
    reconcile_with_parts(
        db,
        downloads_dir,
        &registry,
        &mounter,
        &notifier,
        sink,
        true,
    )
}

fn reconcile_installed_job(
    db: &Arc<Mutex<Database>>,
    downloads_dir: &Path,
    mounter: &Arc<dyn VolumeMounter>,
    notifier: &Arc<dyn Notifier>,
    sink: &Arc<dyn InstallSink>,
    mount_map: &std::collections::HashMap<String, (String, String)>,
    job_id: &str,
    now: u64,
    summary: &mut ReconciliationSummary,
) {
    let mut ready_to_clean = true;
    if let Some((img_path_str, root_str)) = mount_map.get(job_id) {
        let img_path = Path::new(img_path_str);
        let mount_root = Path::new(root_str);
        if mounter.is_volume_in_use(img_path, mount_root) {
            ready_to_clean = false;
            summary.warnings.push(format!(
                "A imagem {img_path_str} ainda está em uso; será desmontada quando ficar livre."
            ));
        } else {
            match mounter.dismount(img_path) {
                Ok(()) => {
                    if let Ok(guard) = db.lock() {
                        let _ = guard.delete_mount_record(job_id);
                    }
                    summary.dismounted_images += 1;
                }
                Err(err) => {
                    ready_to_clean = false;
                    summary.warnings.push(err.to_string());
                }
            }
        }
    }

    if !ready_to_clean {
        return;
    }

    let maybe_job = db
        .lock()
        .ok()
        .and_then(|g| g.get_download_job(job_id).ok().flatten());
    let Some(mut job) = maybe_job else {
        return;
    };
    if job.phase != DownloadPhase::Completed {
        return;
    }

    let Ok(owned) = DownloadFile::new(&job.job_dir, &job.file_name) else {
        return;
    };
    let part_owned = DownloadFile::new(&job.job_dir, &format!("{}.part", job.file_name)).ok();
    let config_owned = DownloadFile::new(&job.job_dir, "massdesk-office-deployment.xml").ok();
    let mut files = vec![owned.clone()];
    if let Some(p) = &part_owned {
        files.push(p.clone());
    }
    if let Some(config) = &config_owned {
        files.push(config.clone());
    }

    let file_exists = downloads_dir
        .join(&job.job_dir)
        .join(&job.file_name)
        .exists();
    if file_exists && cleanup_download_files(downloads_dir, &files).is_err() {
        return;
    }

    if let Ok(guard) = db.lock() {
        if file_exists {
            let _ = guard.remove_download_file(downloads_dir, &owned);
            if let Some(p) = &part_owned {
                let _ = guard.remove_download_file(downloads_dir, p);
            }
            if let Some(config) = &config_owned {
                let _ = guard.remove_download_file(downloads_dir, config);
            }
        }
        job.phase = DownloadPhase::Cancelled;
        job.downloaded_bytes = 0;
        job.updated_at = now;
        let _ = guard.save_download_job(&job);
    }
    sink.emit_job(&job);
    summary.cleaned_jobs += 1;
    notifier.notify_install_ready_for_activation(
        "Instalação concluída",
        "Podes ativar agora no MassDesk.",
    );
}

fn reconcile_with_parts(
    db: &Arc<Mutex<Database>>,
    downloads_dir: &Path,
    registry: &Arc<Mutex<dyn RegistryReader>>,
    mounter: &Arc<dyn VolumeMounter>,
    notifier: &Arc<dyn Notifier>,
    sink: &Arc<dyn InstallSink>,
    mark_lost_running_unobserved: bool,
) -> Result<ReconciliationSummary, InstallError> {
    let mut summary = ReconciliationSummary::default();
    let (snapshot, mut operations, mounts, latest_diag) = {
        let guard = db
            .lock()
            .map_err(|_| InstallError::Persistence("database lock poisoned".to_owned()))?;
        let snap = guard
            .catalog()
            .map_err(|error| InstallError::Persistence(error.to_string()))?
            .snapshot;
        let ops = guard
            .load_operations()
            .map_err(|error| InstallError::Persistence(error.to_string()))?;
        let mounts = guard
            .load_mount_records()
            .map_err(|error| InstallError::Persistence(error.to_string()))?;
        let diag = guard.latest_diagnostic().ok().flatten();
        (snap, ops, mounts, diag)
    };

    let now = unix_timestamp_secs();
    let inv = {
        let reg = registry
            .lock()
            .map_err(|_| InstallError::Persistence("registry lock poisoned".to_owned()))?;
        scan_inventory_with(&*reg, snapshot.as_ref(), now)
    };
    let correlated_inv = correlate_inventory(inv.clone(), latest_diag.as_ref());
    sink.emit_inventory(&correlated_inv);

    let mount_map: std::collections::HashMap<String, (String, String)> = mounts
        .into_iter()
        .map(|(job_id, img, root, _)| (job_id, (img, root)))
        .collect();

    for op in &mut operations {
        if op.kind != OperationKind::Install {
            continue;
        }
        let mut changed = false;

        if mark_lost_running_unobserved
            && matches!(
                op.process_outcome,
                ProcessOutcome::Pending | ProcessOutcome::Running
            )
        {
            op.process_outcome = ProcessOutcome::UnobservedAfterExit;
            changed = true;
        }

        if !op.installation_confirmed {
            if let (Some(ed_id), Some(arch)) = (op.edition_id.as_deref(), op.install_architecture) {
                if is_edition_installed(ed_id, arch, &inv, snapshot.as_ref()) {
                    op.installation_confirmed = true;
                    op.awaiting_inventory = false;
                    changed = true;
                }
            }
        }

        if op.installation_confirmed {
            if let Some(job_id) = op.job_id.as_deref() {
                reconcile_installed_job(
                    db,
                    downloads_dir,
                    mounter,
                    notifier,
                    sink,
                    &mount_map,
                    job_id,
                    now,
                    &mut summary,
                );
            }
        }

        if changed {
            if let Ok(guard) = db.lock() {
                let _ = guard.save_operation(op);
            }
            sink.emit_operation(op);
            summary.updated_operations += 1;
        }
    }

    // Reconcile completed download jobs whose product was installed externally (e.g. running the .exe directly).
    let active_op_jobs: HashSet<String> = operations
        .iter()
        .filter(|op| {
            op.kind == OperationKind::Install
                && matches!(
                    op.process_outcome,
                    ProcessOutcome::Pending | ProcessOutcome::Running
                )
        })
        .filter_map(|op| op.job_id.clone())
        .collect();

    let completed_jobs: Vec<DownloadJob> = db
        .lock()
        .ok()
        .and_then(|g| g.load_download_jobs().ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|job| job.phase == DownloadPhase::Completed && !active_op_jobs.contains(&job.id))
        .collect();

    for job in completed_jobs {
        if is_edition_installed(
            &job.edition_id,
            job.install_architecture,
            &inv,
            snapshot.as_ref(),
        ) {
            reconcile_installed_job(
                db,
                downloads_dir,
                mounter,
                notifier,
                sink,
                &mount_map,
                &job.id,
                now,
                &mut summary,
            );
        }
    }

    Ok(summary)
}

pub fn system_scan_inventory(catalog: Option<&CatalogSnapshot>) -> Inventory {
    scan_system_inventory(catalog, unix_timestamp_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ensure_toast_icon_in_writes_embedded_png_and_is_idempotent() {
        let temp = tempfile::tempdir().unwrap();
        let path = ensure_toast_icon_in(temp.path()).expect("icon path");
        assert_eq!(path, temp.path().join(TOAST_ICON_FILE_NAME));
        assert_eq!(std::fs::read(&path).unwrap(), TOAST_ICON_PNG);

        // Overwrite with stale bytes and verify it restores the embedded icon.
        std::fs::write(&path, b"stale").unwrap();
        let restored = ensure_toast_icon_in(temp.path()).expect("restored icon path");
        assert_eq!(restored, path);
        assert_eq!(std::fs::read(&path).unwrap(), TOAST_ICON_PNG);
    }

    #[test]
    fn build_toast_xml_includes_logo_and_escapes_text() {
        let with_icon = build_toast_xml(
            "Ativação & <Teste>",
            "O'Brien \"ok\"",
            Some("file:///C:/Users/Test/toast-icon.png"),
        );
        assert!(with_icon.contains(
            "<image placement=\"appLogoOverride\" src=\"file:///C:/Users/Test/toast-icon.png\"/>"
        ));
        assert!(with_icon.contains("<text>Ativação &amp; &lt;Teste&gt;</text>"));
        assert!(with_icon.contains("<text>O&apos;Brien &quot;ok&quot;</text>"));

        let without_icon = build_toast_xml("Titulo", "Corpo", None);
        assert!(!without_icon.contains("appLogoOverride"));
        assert!(without_icon.contains("<text>Titulo</text><text>Corpo</text>"));
    }

    #[test]
    fn build_toast_script_sets_icon_uri_and_escapes_single_quotes() {
        let temp = tempfile::tempdir().unwrap();
        let icon_dir = temp.path().join("O'Connor");
        let icon_path = ensure_toast_icon_in(&icon_dir).unwrap();
        let script = build_toast_script("Instalação 'OK'", "Corpo", Some(&icon_path));
        assert!(script.contains("-Name 'IconUri'"));
        assert!(script.contains("O''Connor"));
        assert!(script.contains("appLogoOverride"));
        assert!(script.contains("Instalação &apos;OK&apos;"));
    }
}
