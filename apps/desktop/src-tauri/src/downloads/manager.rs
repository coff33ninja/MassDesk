use super::http::{
    execute_transfer, finalize_part_file, OriginPolicy, ResumeExpectation, TransferMeta,
    TransferOutcome, WORKER_CANCEL, WORKER_PAUSE, WORKER_RUN,
};
use super::state::{
    derive_safe_filename, is_active_phase, job_owned_files, make_job_dir_name, part_filename,
    validate_install_architecture, verify_partial_for_resume,
};
use crate::contracts::{DownloadJob, DownloadPhase, InstallArchitecture};
use crate::events::{unix_timestamp_secs, EventBus, ProgressLimiter, EVENT_JOB_CHANGED};
use crate::storage::{cleanup_download_files, Database, DirectoryGuard};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;
use tauri::AppHandle;

pub trait JobSink: Send + Sync {
    fn emit_job(&self, job: &DownloadJob);
}

#[derive(Default)]
pub struct NoopSink;

impl JobSink for NoopSink {
    fn emit_job(&self, _job: &DownloadJob) {}
}

pub struct TauriJobSink {
    app: AppHandle,
    events: Arc<EventBus>,
}

impl TauriJobSink {
    pub fn new(app: AppHandle, events: Arc<EventBus>) -> Self {
        Self { app, events }
    }
}

impl JobSink for TauriJobSink {
    fn emit_job(&self, job: &DownloadJob) {
        self.events
            .emit_main(&self.app, EVENT_JOB_CHANGED, job.clone());
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DownloadError {
    #[error("variante não encontrada no catálogo guardado: {0}")]
    VariantNotFound(String),
    #[error("edição não encontrada no catálogo guardado: {0}")]
    EditionNotFound(String),
    #[error("arquitetura {requested:?} incompatível com variante {variant_id}")]
    IncompatibleArchitecture {
        variant_id: String,
        requested: InstallArchitecture,
    },
    #[error("já existe uma transferência ativa ou concluída para esta variante ({0})")]
    DuplicateActiveJob(String),
    #[error("transferência não encontrada: {0}")]
    JobNotFound(String),
    #[error("a transferência não está num estado compatível com esta ação")]
    InvalidState(String),
    #[error("destino de transferências indisponível: {0}")]
    DestinationUnavailable(String),
    #[error("erro interno de persistência: {0}")]
    Persistence(String),
}

struct ActiveWorker {
    control: Arc<AtomicU8>,
    join: Option<JoinHandle<()>>,
}

pub struct DownloadManager {
    db: Arc<Mutex<Database>>,
    downloads_dir: PathBuf,
    origin_policy: OriginPolicy,
    sink: Arc<dyn JobSink>,
    workers: Mutex<HashMap<String, ActiveWorker>>,
    next_id: AtomicU64,
}

impl DownloadManager {
    pub fn new(db: Arc<Mutex<Database>>, downloads_dir: PathBuf, sink: Arc<dyn JobSink>) -> Self {
        Self::with_origin_policy(db, downloads_dir, OriginPolicy::Production, sink)
    }

    pub fn with_origin_policy(
        db: Arc<Mutex<Database>>,
        downloads_dir: PathBuf,
        origin_policy: OriginPolicy,
        sink: Arc<dyn JobSink>,
    ) -> Self {
        if let Ok(guard) = db.lock() {
            if let Ok(jobs) = guard.load_download_jobs() {
                let now = unix_timestamp_secs();
                for mut job in jobs {
                    if matches!(
                        job.phase,
                        DownloadPhase::Queued | DownloadPhase::Downloading
                    ) {
                        job.phase = DownloadPhase::Paused;
                        job.bytes_per_sec = None;
                        job.updated_at = now;
                        let _ = guard.save_download_job(&job);
                    }
                }
            }
        }
        Self {
            db,
            downloads_dir,
            origin_policy,
            sink,
            workers: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn list_jobs(&self) -> Result<Vec<DownloadJob>, DownloadError> {
        let guard = self
            .db
            .lock()
            .map_err(|_| DownloadError::Persistence("database lock poisoned".to_owned()))?;
        guard
            .load_download_jobs()
            .map_err(|error| DownloadError::Persistence(error.to_string()))
    }

    pub fn get_job(&self, job_id: &str) -> Result<DownloadJob, DownloadError> {
        let guard = self
            .db
            .lock()
            .map_err(|_| DownloadError::Persistence("database lock poisoned".to_owned()))?;
        guard
            .get_download_job(job_id)
            .map_err(|error| DownloadError::Persistence(error.to_string()))?
            .ok_or_else(|| DownloadError::JobNotFound(job_id.to_owned()))
    }

    pub fn start_download(
        &self,
        variant_id: &str,
        install_architecture: InstallArchitecture,
    ) -> Result<DownloadJob, DownloadError> {
        let (variant, edition, snapshot_source, existing_jobs) = {
            let guard = self
                .db
                .lock()
                .map_err(|_| DownloadError::Persistence("database lock poisoned".to_owned()))?;
            let catalog = guard
                .catalog()
                .map_err(|error| DownloadError::Persistence(error.to_string()))?;
            let snapshot = catalog
                .snapshot
                .ok_or_else(|| DownloadError::VariantNotFound(variant_id.to_owned()))?;
            let variant = snapshot
                .variants
                .get(variant_id)
                .cloned()
                .ok_or_else(|| DownloadError::VariantNotFound(variant_id.to_owned()))?;
            let edition = snapshot
                .editions
                .get(&variant.edition_id)
                .cloned()
                .ok_or_else(|| DownloadError::EditionNotFound(variant.edition_id.clone()))?;
            let jobs = guard
                .load_download_jobs()
                .map_err(|error| DownloadError::Persistence(error.to_string()))?;
            (variant, edition, snapshot.source, jobs)
        };

        if validate_install_architecture(&variant, install_architecture).is_err() {
            return Err(DownloadError::IncompatibleArchitecture {
                variant_id: variant_id.to_owned(),
                requested: install_architecture,
            });
        }

        if let Some(dup) = existing_jobs.iter().find(|job| {
            job.variant_id == variant_id
                && job.install_architecture == install_architecture
                && is_active_phase(job.phase)
        }) {
            return Err(DownloadError::DuplicateActiveJob(dup.id.clone()));
        }

        self.origin_policy
            .validate_url(&variant.url)
            .map_err(DownloadError::InvalidState)?;

        let _root_guard = DirectoryGuard::open(&self.downloads_dir, true)
            .map_err(|error| DownloadError::DestinationUnavailable(error.to_string()))?;

        let now = unix_timestamp_secs();
        let seq = self.next_id.fetch_add(1, Ordering::AcqRel);
        let id = format!("dl-{now}-{seq}");
        let job_dir = make_job_dir_name(&id);
        let file_name = derive_safe_filename(&edition, &variant);

        let job = DownloadJob {
            id: id.clone(),
            variant_id: variant.id.clone(),
            product_id: edition.product_id.clone(),
            edition_id: edition.id.clone(),
            install_architecture,
            variant,
            catalog_revision: snapshot_source,
            job_dir,
            file_name,
            selected_apps: None,
            phase: DownloadPhase::Queued,
            downloaded_bytes: 0,
            total_bytes: None,
            bytes_per_sec: None,
            etag: None,
            last_modified: None,
            error: None,
            created_at: now,
            updated_at: now,
        };

        let (part_entry, final_entry) =
            job_owned_files(&job).map_err(DownloadError::DestinationUnavailable)?;
        let job_path = self.downloads_dir.join(&job.job_dir);
        fs::create_dir_all(&job_path)
            .map_err(|error| DownloadError::DestinationUnavailable(error.to_string()))?;
        let _job_guard = DirectoryGuard::open(&job_path, false)
            .map_err(|error| DownloadError::DestinationUnavailable(error.to_string()))?;

        {
            let guard = self
                .db
                .lock()
                .map_err(|_| DownloadError::Persistence("database lock poisoned".to_owned()))?;
            guard
                .register_download_file(&self.downloads_dir, &part_entry)
                .map_err(|error| DownloadError::Persistence(error.to_string()))?;
            guard
                .register_download_file(&self.downloads_dir, &final_entry)
                .map_err(|error| DownloadError::Persistence(error.to_string()))?;
            guard
                .save_download_job(&job)
                .map_err(|error| DownloadError::Persistence(error.to_string()))?;
        }

        self.sink.emit_job(&job);
        self.spawn_worker(job.clone(), false);
        Ok(job)
    }

    pub fn pause_download(&self, job_id: &str) -> Result<DownloadJob, DownloadError> {
        self.stop_worker(job_id, WORKER_PAUSE);
        let mut job = self.get_job(job_id)?;
        if matches!(
            job.phase,
            DownloadPhase::Queued | DownloadPhase::Downloading
        ) {
            job.phase = DownloadPhase::Paused;
            job.bytes_per_sec = None;
            job.updated_at = unix_timestamp_secs();
            let guard = self
                .db
                .lock()
                .map_err(|_| DownloadError::Persistence("database lock poisoned".to_owned()))?;
            guard
                .save_download_job(&job)
                .map_err(|error| DownloadError::Persistence(error.to_string()))?;
            self.sink.emit_job(&job);
        }
        Ok(job)
    }

    pub fn resume_download(&self, job_id: &str) -> Result<DownloadJob, DownloadError> {
        let mut job = self.get_job(job_id)?;
        if matches!(
            job.phase,
            DownloadPhase::Downloading | DownloadPhase::Queued
        ) {
            return Ok(job);
        }
        if matches!(
            job.phase,
            DownloadPhase::Completed | DownloadPhase::Cancelled
        ) {
            return Err(DownloadError::InvalidState(
                "não é possível retomar uma transferência concluída ou cancelada".to_owned(),
            ));
        }

        if job.downloaded_bytes == 0 {
            job.phase = DownloadPhase::Queued;
            job.error = None;
            job.updated_at = unix_timestamp_secs();
            self.persist_and_emit(&job)?;
            self.spawn_worker(job.clone(), false);
            return Ok(job);
        }

        if let Err(reason) = verify_partial_for_resume(&self.downloads_dir, &job) {
            job.phase = DownloadPhase::RestartRequired;
            job.bytes_per_sec = None;
            job.error = Some(reason);
            job.updated_at = unix_timestamp_secs();
            self.persist_and_emit(&job)?;
            return Ok(job);
        }

        job.phase = DownloadPhase::Queued;
        job.error = None;
        job.updated_at = unix_timestamp_secs();
        self.persist_and_emit(&job)?;
        self.spawn_worker(job.clone(), true);
        Ok(job)
    }

    pub fn restart_download(&self, job_id: &str) -> Result<DownloadJob, DownloadError> {
        self.stop_worker(job_id, WORKER_PAUSE);
        let mut job = self.get_job(job_id)?;
        if matches!(
            job.phase,
            DownloadPhase::Completed | DownloadPhase::Cancelled
        ) {
            return Err(DownloadError::InvalidState(
                "não é possível reiniciar uma transferência já concluída ou cancelada".to_owned(),
            ));
        }
        let part_path = self
            .downloads_dir
            .join(&job.job_dir)
            .join(part_filename(&job.file_name));
        if part_path.exists() {
            let _ = fs::remove_file(&part_path);
        }
        job.phase = DownloadPhase::Queued;
        job.downloaded_bytes = 0;
        job.total_bytes = None;
        job.bytes_per_sec = None;
        job.etag = None;
        job.last_modified = None;
        job.error = None;
        job.updated_at = unix_timestamp_secs();
        self.persist_and_emit(&job)?;
        self.spawn_worker(job.clone(), false);
        Ok(job)
    }

    pub fn cancel_download(
        &self,
        job_id: &str,
        delete_files: bool,
    ) -> Result<DownloadJob, DownloadError> {
        self.stop_worker(job_id, WORKER_CANCEL);
        let mut job = self.get_job(job_id)?;
        if delete_files {
            let (part_entry, final_entry) =
                job_owned_files(&job).map_err(DownloadError::DestinationUnavailable)?;
            if self.downloads_dir.exists() {
                cleanup_download_files(
                    &self.downloads_dir,
                    &[part_entry.clone(), final_entry.clone()],
                )
                .map_err(|error| DownloadError::DestinationUnavailable(error.to_string()))?;
            }
            let guard = self
                .db
                .lock()
                .map_err(|_| DownloadError::Persistence("database lock poisoned".to_owned()))?;
            guard
                .remove_download_file(&self.downloads_dir, &part_entry)
                .map_err(|error| DownloadError::Persistence(error.to_string()))?;
            guard
                .remove_download_file(&self.downloads_dir, &final_entry)
                .map_err(|error| DownloadError::Persistence(error.to_string()))?;
            job.downloaded_bytes = 0;
        }
        job.phase = DownloadPhase::Cancelled;
        job.bytes_per_sec = None;
        job.updated_at = unix_timestamp_secs();
        self.persist_and_emit(&job)?;
        Ok(job)
    }

    pub fn pause_all_and_wait(&self) {
        let ids: Vec<String> = {
            let workers = self.workers.lock().expect("workers lock poisoned");
            for worker in workers.values() {
                worker.control.store(WORKER_PAUSE, Ordering::Release);
            }
            workers.keys().cloned().collect()
        };
        for id in ids {
            self.stop_worker(&id, WORKER_PAUSE);
        }
    }

    pub fn mark_cleaned_for_destination(&self, downloads_dir: &Path) -> Result<(), DownloadError> {
        self.mark_cleaned_except(downloads_dir, &HashSet::new())
    }

    pub fn mark_cleaned_except(
        &self,
        downloads_dir: &Path,
        protected_jobs: &HashSet<String>,
    ) -> Result<(), DownloadError> {
        if downloads_dir != self.downloads_dir {
            return Ok(());
        }
        let jobs = self.list_jobs()?;
        let now = unix_timestamp_secs();
        for mut job in jobs {
            if protected_jobs.contains(&job.id) {
                continue;
            }
            if !matches!(job.phase, DownloadPhase::Cancelled) {
                job.phase = DownloadPhase::Cancelled;
                job.downloaded_bytes = 0;
                job.bytes_per_sec = None;
                job.updated_at = now;
                self.persist_and_emit(&job)?;
            }
        }
        Ok(())
    }

    fn persist_and_emit(&self, job: &DownloadJob) -> Result<(), DownloadError> {
        let guard = self
            .db
            .lock()
            .map_err(|_| DownloadError::Persistence("database lock poisoned".to_owned()))?;
        guard
            .save_download_job(job)
            .map_err(|error| DownloadError::Persistence(error.to_string()))?;
        self.sink.emit_job(job);
        Ok(())
    }

    fn stop_worker(&self, job_id: &str, signal: u8) {
        let handle = {
            let mut workers = self.workers.lock().expect("workers lock poisoned");
            if let Some(worker) = workers.get_mut(job_id) {
                worker.control.store(signal, Ordering::Release);
                worker.join.take()
            } else {
                None
            }
        };
        if let Some(join) = handle {
            let _ = join.join();
            let mut workers = self.workers.lock().expect("workers lock poisoned");
            workers.remove(job_id);
        }
    }

    fn spawn_worker(&self, mut job: DownloadJob, resume: bool) {
        let control = Arc::new(AtomicU8::new(WORKER_RUN));
        let worker_control = Arc::clone(&control);
        let db = Arc::clone(&self.db);
        let sink = Arc::clone(&self.sink);
        let policy = self.origin_policy.clone();
        let downloads_dir = self.downloads_dir.clone();
        let job_id = job.id.clone();

        let join = thread::spawn(move || {
            let job_path = downloads_dir.join(&job.job_dir);
            let part_path = job_path.join(part_filename(&job.file_name));
            let final_path = job_path.join(&job.file_name);

            job.phase = DownloadPhase::Downloading;
            job.updated_at = unix_timestamp_secs();
            if let Ok(guard) = db.lock() {
                let _ = guard.save_download_job(&job);
            }
            sink.emit_job(&job);

            let mut limiter = ProgressLimiter::default();
            let prev_etag = job.etag.clone();
            let prev_lm = job.last_modified.clone();
            let prev_downloaded = job.downloaded_bytes;
            let prev_total = job.total_bytes;
            let url = job.variant.url.clone();
            let job_cell = std::cell::RefCell::new(job);
            let outcome = {
                let resume_expect = if resume {
                    Some(ResumeExpectation {
                        offset: prev_downloaded,
                        total_bytes: prev_total,
                        etag: prev_etag.as_deref(),
                        last_modified: prev_lm.as_deref(),
                    })
                } else {
                    None
                };

                execute_transfer(
                    &policy,
                    &url,
                    &part_path,
                    resume_expect,
                    &worker_control,
                    |meta: TransferMeta| {
                        let mut job = job_cell.borrow_mut();
                        job.total_bytes = meta.total_bytes;
                        job.etag = meta.etag;
                        job.last_modified = meta.last_modified;
                        job.updated_at = unix_timestamp_secs();
                        if let Ok(guard) = db.lock() {
                            let _ = guard.save_download_job(&job);
                        }
                    },
                    |downloaded, total, speed| {
                        let mut job = job_cell.borrow_mut();
                        job.downloaded_bytes = downloaded;
                        if total.is_some() {
                            job.total_bytes = total;
                        }
                        job.bytes_per_sec = speed;
                        if limiter.admit(Instant::now()) {
                            job.updated_at = unix_timestamp_secs();
                            if let Ok(guard) = db.lock() {
                                let _ = guard.save_download_job(&job);
                            }
                            sink.emit_job(&job);
                        }
                    },
                )
            };
            let mut job = job_cell.into_inner();

            match outcome {
                TransferOutcome::Completed {
                    downloaded_bytes,
                    total_bytes,
                } => match finalize_part_file(&part_path, &final_path) {
                    Ok(()) => {
                        job.downloaded_bytes = downloaded_bytes;
                        job.total_bytes = total_bytes;
                        job.bytes_per_sec = None;
                        job.phase = DownloadPhase::Completed;
                        job.error = None;
                    }
                    Err(err) => {
                        job.downloaded_bytes = downloaded_bytes;
                        job.bytes_per_sec = None;
                        job.phase = DownloadPhase::Failed;
                        job.error = Some(err);
                    }
                },
                TransferOutcome::Paused { downloaded_bytes } => {
                    job.downloaded_bytes = downloaded_bytes;
                    job.bytes_per_sec = None;
                    job.phase = DownloadPhase::Paused;
                }
                TransferOutcome::Cancelled { downloaded_bytes } => {
                    job.downloaded_bytes = downloaded_bytes;
                    job.bytes_per_sec = None;
                    job.phase = DownloadPhase::Cancelled;
                }
                TransferOutcome::RestartRequired {
                    downloaded_bytes,
                    reason,
                } => {
                    job.downloaded_bytes = downloaded_bytes;
                    job.bytes_per_sec = None;
                    job.phase = DownloadPhase::RestartRequired;
                    job.error = Some(reason);
                }
                TransferOutcome::Failed {
                    downloaded_bytes,
                    reason,
                } => {
                    job.downloaded_bytes = downloaded_bytes;
                    job.bytes_per_sec = None;
                    job.phase = DownloadPhase::Failed;
                    job.error = Some(reason);
                }
            }

            job.updated_at = unix_timestamp_secs();
            if let Ok(guard) = db.lock() {
                let _ = guard.save_download_job(&job);
                let _ = guard.flush();
            }
            sink.emit_job(&job);
        });

        let mut workers = self.workers.lock().expect("workers lock poisoned");
        workers.insert(
            job_id,
            ActiveWorker {
                control,
                join: Some(join),
            },
        );
    }
}
