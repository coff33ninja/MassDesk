use super::state::{is_strong_etag, parse_content_range};
use reqwest::blocking::Client;
use reqwest::header::{
    CONTENT_ENCODING, CONTENT_LENGTH, CONTENT_RANGE, ETAG, IF_RANGE, LAST_MODIFIED, RANGE,
};
use reqwest::redirect::Policy;
use reqwest::{StatusCode, Url};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::{Duration, Instant};

const APPROVED_PRODUCTION_HOSTS: &[&str] = &[
    "c2rsetup.officeapps.live.com",
    "officecdn.microsoft.com",
    "officecdn.microsoft.com.edgesuite.net",
    "download.microsoft.com",
    "www.microsoft.com",
];

pub const WORKER_RUN: u8 = 0;
pub const WORKER_PAUSE: u8 = 1;
pub const WORKER_CANCEL: u8 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OriginPolicy {
    Production,
    TestLocalhost { allowed_ports: Vec<u16> },
}

impl OriginPolicy {
    pub fn validate_url(&self, raw: &str) -> Result<Url, String> {
        let url = Url::parse(raw).map_err(|error| format!("URL inválido: {error}"))?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err("URL com credenciais não é permitido".to_owned());
        }
        match self {
            Self::Production => {
                if url.scheme() != "https" || url.port().is_some() {
                    return Err("apenas ligações HTTPS padrão são permitidas".to_owned());
                }
                let host = url.host_str().unwrap_or("");
                if !APPROVED_PRODUCTION_HOSTS
                    .iter()
                    .any(|allowed| host.eq_ignore_ascii_case(allowed))
                {
                    return Err(format!("origem de transferência não aprovada: {host}"));
                }
                Ok(url)
            }
            Self::TestLocalhost { allowed_ports } => {
                if url.scheme() != "http" {
                    return Err("política de teste aceita apenas HTTP local".to_owned());
                }
                if url.host_str() != Some("127.0.0.1") {
                    return Err("política de teste restringe a 127.0.0.1".to_owned());
                }
                let Some(port) = url.port() else {
                    return Err("política de teste requer porta explícita".to_owned());
                };
                if !allowed_ports.contains(&port) {
                    return Err(format!("porta local não autorizada: {port}"));
                }
                Ok(url)
            }
        }
    }
}

pub fn build_client(policy: &OriginPolicy) -> Result<Client, String> {
    build_client_with_timeouts(policy, Duration::from_secs(20), Duration::from_secs(30))
}

pub fn build_client_with_timeouts(
    policy: &OriginPolicy,
    connect_timeout: Duration,
    read_timeout: Duration,
) -> Result<Client, String> {
    let redirect_policy = policy.clone();
    Client::builder()
        .connect_timeout(connect_timeout)
        .timeout(read_timeout)
        .redirect(Policy::custom(move |attempt| {
            if attempt.previous().len() > 5 {
                return attempt.error("demasiados redirecionamentos na transferência");
            }
            if redirect_policy.validate_url(attempt.url().as_str()).is_ok() {
                attempt.follow()
            } else {
                attempt.error("redirecionamento para origem não aprovada")
            }
        }))
        .build()
        .map_err(|error| error.to_string())
}

#[derive(Debug)]
pub struct TransferMeta {
    pub total_bytes: Option<u64>,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Debug)]
pub enum TransferOutcome {
    Completed {
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    Paused {
        downloaded_bytes: u64,
    },
    Cancelled {
        downloaded_bytes: u64,
    },
    RestartRequired {
        downloaded_bytes: u64,
        reason: String,
    },
    Failed {
        downloaded_bytes: u64,
        reason: String,
    },
}

pub struct ResumeExpectation<'a> {
    pub offset: u64,
    pub total_bytes: Option<u64>,
    pub etag: Option<&'a str>,
    pub last_modified: Option<&'a str>,
}

fn header_str(
    response: &reqwest::blocking::Response,
    name: reqwest::header::HeaderName,
) -> Option<String> {
    response
        .headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
}

fn check_identity_encoding(response: &reqwest::blocking::Response) -> Result<(), String> {
    if let Some(enc) = header_str(response, CONTENT_ENCODING) {
        if !enc.eq_ignore_ascii_case("identity") {
            return Err(format!("codificação HTTP não suportada: {enc}"));
        }
    }
    Ok(())
}

pub fn execute_transfer<FMeta, FProgress>(
    policy: &OriginPolicy,
    url: &str,
    part_path: &Path,
    resume: Option<ResumeExpectation<'_>>,
    control: &AtomicU8,
    on_meta: FMeta,
    on_progress: FProgress,
) -> TransferOutcome
where
    FMeta: FnMut(TransferMeta),
    FProgress: FnMut(u64, Option<u64>, Option<u64>),
{
    let client = match build_client(policy) {
        Ok(c) => c,
        Err(err) => {
            return TransferOutcome::Failed {
                downloaded_bytes: resume.as_ref().map(|r| r.offset).unwrap_or(0),
                reason: err,
            }
        }
    };
    execute_transfer_with_client(
        &client,
        policy,
        url,
        part_path,
        resume,
        control,
        on_meta,
        on_progress,
    )
}

pub fn execute_transfer_with_client<FMeta, FProgress>(
    client: &Client,
    policy: &OriginPolicy,
    url: &str,
    part_path: &Path,
    resume: Option<ResumeExpectation<'_>>,
    control: &AtomicU8,
    mut on_meta: FMeta,
    mut on_progress: FProgress,
) -> TransferOutcome
where
    FMeta: FnMut(TransferMeta),
    FProgress: FnMut(u64, Option<u64>, Option<u64>),
{
    if let Err(err) = policy.validate_url(url) {
        return TransferOutcome::Failed {
            downloaded_bytes: resume.as_ref().map(|r| r.offset).unwrap_or(0),
            reason: err,
        };
    }

    let mut request = client.get(url);
    let mut start_offset = 0u64;
    if let Some(ref r) = resume {
        start_offset = r.offset;
        request = request.header(RANGE, format!("bytes={}-", r.offset));
        if let Some(etag) = r.etag.filter(|e| is_strong_etag(e)) {
            request = request.header(IF_RANGE, etag);
        } else if let Some(lm) = r.last_modified {
            request = request.header(IF_RANGE, lm);
        }
    }

    let mut response = match request.send() {
        Ok(resp) => resp,
        Err(err) => {
            return TransferOutcome::Failed {
                downloaded_bytes: start_offset,
                reason: err.to_string(),
            }
        }
    };

    if let Err(err) = check_identity_encoding(&response) {
        return TransferOutcome::Failed {
            downloaded_bytes: start_offset,
            reason: err,
        };
    }

    let status = response.status();
    let resp_etag = header_str(&response, ETAG);
    let strong_resp_etag = resp_etag
        .as_deref()
        .filter(|e| is_strong_etag(e))
        .map(str::to_owned);
    let resp_lm = header_str(&response, LAST_MODIFIED);
    let content_len = header_str(&response, CONTENT_LENGTH).and_then(|v| v.parse::<u64>().ok());

    let (expected_total, expected_remaining, mut file) = match resume {
        None => {
            if status != StatusCode::OK {
                return TransferOutcome::Failed {
                    downloaded_bytes: 0,
                    reason: format!("resposta HTTP inesperada: {status}"),
                };
            }
            on_meta(TransferMeta {
                total_bytes: content_len,
                etag: strong_resp_etag,
                last_modified: resp_lm,
            });
            let f = match OpenOptions::new()
                .create(true)
                .truncate(true)
                .write(true)
                .open(part_path)
            {
                Ok(f) => f,
                Err(err) => {
                    return TransferOutcome::Failed {
                        downloaded_bytes: 0,
                        reason: err.to_string(),
                    }
                }
            };
            (content_len, content_len, f)
        }
        Some(expect) => {
            if status == StatusCode::RANGE_NOT_SATISFIABLE {
                return TransferOutcome::RestartRequired {
                    downloaded_bytes: expect.offset,
                    reason: "o servidor rejeitou o intervalo solicitado (416)".to_owned(),
                };
            }
            if status == StatusCode::OK {
                return TransferOutcome::RestartRequired {
                    downloaded_bytes: expect.offset,
                    reason: "a origem enviou o ficheiro completo em vez de retomar; é necessário reiniciar".to_owned(),
                };
            }
            if status != StatusCode::PARTIAL_CONTENT {
                return TransferOutcome::Failed {
                    downloaded_bytes: expect.offset,
                    reason: format!("resposta HTTP inesperada ao retomar: {status}"),
                };
            }
            // Validate validators match if present.
            if let Some(expected_etag) = expect.etag {
                if strong_resp_etag.as_deref() != Some(expected_etag) {
                    return TransferOutcome::RestartRequired {
                        downloaded_bytes: expect.offset,
                        reason: "identificador ETag alterado na origem; é necessário reiniciar"
                            .to_owned(),
                    };
                }
            } else if let Some(expected_lm) = expect.last_modified {
                if resp_lm.as_deref() != Some(expected_lm) {
                    return TransferOutcome::RestartRequired {
                        downloaded_bytes: expect.offset,
                        reason: "data de modificação alterada na origem; é necessário reiniciar"
                            .to_owned(),
                    };
                }
            }
            let Some(cr_raw) = header_str(&response, CONTENT_RANGE) else {
                return TransferOutcome::RestartRequired {
                    downloaded_bytes: expect.offset,
                    reason: "resposta 206 sem cabeçalho Content-Range válido".to_owned(),
                };
            };
            let Some(cr) = parse_content_range(&cr_raw) else {
                return TransferOutcome::RestartRequired {
                    downloaded_bytes: expect.offset,
                    reason: "Content-Range malformado".to_owned(),
                };
            };
            if cr.start != expect.offset {
                return TransferOutcome::RestartRequired {
                    downloaded_bytes: expect.offset,
                    reason: "offset de retoma devolvido pela origem não coincide".to_owned(),
                };
            }
            if let (Some(prev_total), Some(cr_total)) = (expect.total_bytes, cr.total) {
                if prev_total != cr_total {
                    return TransferOutcome::RestartRequired {
                        downloaded_bytes: expect.offset,
                        reason: "tamanho total do ficheiro alterou na origem".to_owned(),
                    };
                }
            }
            let total = cr.total.or(expect.total_bytes);
            let remaining = (cr.end - cr.start).saturating_add(1);
            let f = match OpenOptions::new().append(true).open(part_path) {
                Ok(f) => f,
                Err(err) => {
                    return TransferOutcome::Failed {
                        downloaded_bytes: expect.offset,
                        reason: err.to_string(),
                    }
                }
            };
            (total, Some(remaining), f)
        }
    };

    stream_body(
        &mut response,
        &mut file,
        start_offset,
        expected_total,
        expected_remaining,
        control,
        &mut on_progress,
    )
}

fn stream_body<FProgress>(
    response: &mut reqwest::blocking::Response,
    file: &mut File,
    start_offset: u64,
    expected_total: Option<u64>,
    expected_remaining: Option<u64>,
    control: &AtomicU8,
    on_progress: &mut FProgress,
) -> TransferOutcome
where
    FProgress: FnMut(u64, Option<u64>, Option<u64>),
{
    let mut buf = [0u8; 64 * 1024];
    let mut written_this_run = 0u64;
    let mut downloaded = start_offset;
    let started = Instant::now();

    loop {
        let state = control.load(Ordering::Acquire);
        if state != WORKER_RUN {
            let _ = file.sync_all();
            return if state == WORKER_PAUSE {
                TransferOutcome::Paused {
                    downloaded_bytes: downloaded,
                }
            } else {
                TransferOutcome::Cancelled {
                    downloaded_bytes: downloaded,
                }
            };
        }

        match response.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if let Some(rem) = expected_remaining {
                    if written_this_run + (n as u64) > rem {
                        let _ = file.sync_all();
                        return TransferOutcome::Failed {
                            downloaded_bytes: downloaded,
                            reason: "a origem enviou mais bytes do que o tamanho declarado"
                                .to_owned(),
                        };
                    }
                }
                if let Err(err) = file.write_all(&buf[..n]) {
                    return TransferOutcome::Failed {
                        downloaded_bytes: downloaded,
                        reason: err.to_string(),
                    };
                }
                written_this_run += n as u64;
                downloaded += n as u64;
                let elapsed = started.elapsed().as_secs_f64();
                let speed = if elapsed >= 0.05 {
                    Some((written_this_run as f64 / elapsed) as u64)
                } else {
                    None
                };
                on_progress(downloaded, expected_total, speed);
            }
            Err(err) => {
                let _ = file.sync_all();
                return TransferOutcome::Failed {
                    downloaded_bytes: downloaded,
                    reason: err.to_string(),
                };
            }
        }
    }

    if let Err(err) = file.sync_all() {
        return TransferOutcome::Failed {
            downloaded_bytes: downloaded,
            reason: err.to_string(),
        };
    }

    if let Some(rem) = expected_remaining {
        if written_this_run < rem {
            return TransferOutcome::Failed {
                downloaded_bytes: downloaded,
                reason: "transferência interrompida antes do fim do ficheiro".to_owned(),
            };
        }
    }
    if let Some(total) = expected_total {
        if downloaded != total {
            return TransferOutcome::Failed {
                downloaded_bytes: downloaded,
                reason: "o tamanho final descarregado não corresponde ao esperado".to_owned(),
            };
        }
    }

    // Close file handle before atomic rename on Windows.
    // (`file` is a mutable borrow, so sync_all already flushed; caller drops or we rename only after File drops?
    // Wait: `file` is borrowed here, so we return Completed or rename via path? No, on Windows renaming an open file fails with sharing violation if not FILE_SHARE_DELETE!)
    // Let's duplicate/close or let caller rename? Wait: `File` was opened inside `execute_transfer`!
    TransferOutcome::Completed {
        downloaded_bytes: downloaded,
        total_bytes: expected_total.or(Some(downloaded)),
    }
}

pub fn finalize_part_file(part_path: &Path, final_path: &Path) -> Result<(), String> {
    if final_path.exists() {
        fs::remove_file(final_path).map_err(|error| error.to_string())?;
    }
    fs::rename(part_path, final_path).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicU8;
    use std::thread;

    #[test]
    fn trickle_transfer_exceeding_read_timeout_total_duration_succeeds() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 60\r\nConnection: close\r\n\r\n")
                .unwrap();
            for _ in 0..6 {
                stream.write_all(b"0123456789").unwrap();
                stream.flush().unwrap();
                thread::sleep(Duration::from_millis(120));
            }
        });

        let policy = OriginPolicy::TestLocalhost {
            allowed_ports: vec![port],
        };
        let client =
            build_client_with_timeouts(&policy, Duration::from_secs(2), Duration::from_millis(350))
                .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("test.img.part");
        let ctrl = AtomicU8::new(WORKER_RUN);
        let outcome = execute_transfer_with_client(
            &client,
            &policy,
            &format!("http://127.0.0.1:{port}/file.img"),
            &part,
            None,
            &ctrl,
            |_| {},
            |_, _, _| {},
        );
        handle.join().unwrap();

        match outcome {
            TransferOutcome::Completed {
                downloaded_bytes: 60,
                ..
            } => {}
            other => panic!("expected Completed(60), got {other:?}"),
        }
    }

    #[test]
    fn stalled_transfer_fails_after_read_timeout_and_preserves_part() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 512];
            let _ = stream.read(&mut buf);
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n")
                .unwrap();
            stream.write_all(b"0123456789").unwrap();
            stream.flush().unwrap();
            thread::sleep(Duration::from_millis(700));
        });

        let policy = OriginPolicy::TestLocalhost {
            allowed_ports: vec![port],
        };
        let client =
            build_client_with_timeouts(&policy, Duration::from_secs(2), Duration::from_millis(250))
                .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("stall.img.part");
        let ctrl = AtomicU8::new(WORKER_RUN);
        let outcome = execute_transfer_with_client(
            &client,
            &policy,
            &format!("http://127.0.0.1:{port}/stall.img"),
            &part,
            None,
            &ctrl,
            |_| {},
            |_, _, _| {},
        );
        handle.join().unwrap();

        match outcome {
            TransferOutcome::Failed {
                downloaded_bytes: 10,
                ..
            } => {}
            other => panic!("expected Failed(10), got {other:?}"),
        }
        assert_eq!(fs::read(&part).unwrap().len(), 10);
    }
}
