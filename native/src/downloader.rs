#![allow(dead_code)]

use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::config::{atomic_replace_file, crabb_data_dir};
use crate::win32::{
    wide, BCryptCloseAlgorithmProvider, BCryptCreateHash, BCryptDestroyHash, BCryptFinishHash,
    BCryptHashData, BCryptOpenAlgorithmProvider, PostMessageW, WinHttpAddRequestHeaders,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts, DWORD, HWND,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_FLAG_SECURE, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_STATUS_CODE,
};

#[derive(Clone, Debug)]
pub struct ModelCatalogEntry {
    pub id: &'static str,
    pub display_name: &'static str,
    pub approx_mb: u32,
    pub est_ram_mb: u32,
    pub base_url: &'static str,
    pub files: &'static [(&'static str, Option<&'static str>)],
}

const MOONSHINE_FILES: &[(&str, Option<&str>)] = &[
    ("frontend.onnx", None),
    ("encoder_int8.onnx", None),
    ("adapter_int8.onnx", None),
    ("cross_kv_int8.onnx", None),
    ("decoder_kv_int8.onnx", None),
    ("streaming_config.json", None),
    ("tokenizer.json", None),
];

pub const MODEL_CATALOG: &[ModelCatalogEntry] = &[
    ModelCatalogEntry {
        id: "moonshine-v2-tiny",
        display_name: "Moonshine v2 Tiny (INT8 · 2GB Tier)",
        approx_mb: 72,
        est_ram_mb: 165,
        base_url: "https://huggingface.co/Masterx/moonshine-streaming-tiny-ONNX/resolve/main",
        files: MOONSHINE_FILES,
    },
    ModelCatalogEntry {
        id: "moonshine-v2-small",
        display_name: "Moonshine v2 Small (INT8 · Balanced)",
        approx_mb: 208,
        est_ram_mb: 340,
        base_url: "https://huggingface.co/Masterx/moonshine-streaming-small-ONNX/resolve/main",
        files: MOONSHINE_FILES,
    },
    ModelCatalogEntry {
        id: "moonshine-v2-medium",
        display_name: "Moonshine v2 Medium (INT8 · High Accuracy)",
        approx_mb: 285,
        est_ram_mb: 460,
        base_url: "https://huggingface.co/Masterx/moonshine-streaming-medium-ONNX/resolve/main",
        files: MOONSHINE_FILES,
    },
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DownloadState {
    Idle,
    Downloading {
        model_id: String,
        file_name: String,
        file_idx: usize,
        total_files: usize,
        bytes_done: u64,
        bytes_total: u64,
    },
    Completed(String),
    Failed(String),
}

static DOWNLOAD_STATE: Mutex<DownloadState> = Mutex::new(DownloadState::Idle);
static DOWNLOAD_CANCEL: AtomicBool = AtomicBool::new(false);
static DOWNLOAD_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn current_download_state() -> DownloadState {
    DOWNLOAD_STATE
        .lock()
        .map(|g| g.clone())
        .unwrap_or(DownloadState::Idle)
}

pub fn cancel_active_download() {
    DOWNLOAD_CANCEL.store(true, Ordering::Release);
}

pub fn is_model_installed(id: &str) -> bool {
    crate::ort::find_model_asset(id)
        .map(|p| {
            p.is_dir()
                && p.join("frontend.onnx").is_file()
                && p.join("encoder_int8.onnx").is_file()
                && p.join("adapter_int8.onnx").is_file()
                && p.join("decoder_kv_int8.onnx").is_file()
        })
        .unwrap_or(false)
}

pub fn delete_installed_model(id: &str) -> Result<(), String> {
    let Some(base) = crabb_data_dir() else {
        return Err("LOCALAPPDATA not set".to_string());
    };
    let dir = base.join("models").join(id);
    if dir.is_dir() {
        fs::remove_dir_all(&dir).map_err(|e| format!("Failed deleting {id}: {e}"))?;
        Ok(())
    } else {
        Err(format!("{id} is bundled read-only or not in AppData\\Crabb\\models"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedHttpsUrl {
    pub host: String,
    pub port: u16,
    pub path: String,
    pub secure: bool,
}

pub fn parse_https_url(url: &str) -> Result<ParsedHttpsUrl, String> {
    let (secure, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("URL must begin with https:// or http://".to_string());
    };

    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if host_port.is_empty() {
        return Err("Missing host in URL".to_string());
    }
    let (host, port) = match host_port.rsplit_once(':') {
        Some((h, p)) => (
            h.to_string(),
            p.parse::<u16>()
                .map_err(|_| "Invalid port in URL".to_string())?,
        ),
        None => (host_port.to_string(), if secure { 443 } else { 80 }),
    };

    Ok(ParsedHttpsUrl {
        host,
        port,
        path: path.to_string(),
        secure,
    })
}

/// Computes lowercase hex SHA-256 of an in-memory buffer using Windows BCrypt.
pub fn sha256_bytes(data: &[u8]) -> Result<String, String> {
    unsafe {
        let alg_id = wide("SHA256");
        let mut h_alg: *mut c_void = null_mut();
        let st = BCryptOpenAlgorithmProvider(&mut h_alg, alg_id.as_ptr(), null(), 0);
        if st < 0 || h_alg.is_null() {
            return Err(format!("BCryptOpenAlgorithmProvider failed (0x{st:08x})"));
        }
        let mut h_hash: *mut c_void = null_mut();
        let st2 = BCryptCreateHash(h_alg, &mut h_hash, null_mut(), 0, null_mut(), 0, 0);
        if st2 < 0 || h_hash.is_null() {
            BCryptCloseAlgorithmProvider(h_alg, 0);
            return Err(format!("BCryptCreateHash failed (0x{st2:08x})"));
        }

        let st3 = if data.is_empty() {
            0
        } else {
            BCryptHashData(h_hash, data.as_ptr() as *mut u8, data.len() as DWORD, 0)
        };
        let mut digest = [0u8; 32];
        let st4 = if st3 >= 0 {
            BCryptFinishHash(h_hash, digest.as_mut_ptr(), 32, 0)
        } else {
            st3
        };
        BCryptDestroyHash(h_hash);
        BCryptCloseAlgorithmProvider(h_alg, 0);
        if st4 < 0 {
            return Err(format!("BCrypt hash failed (0x{st4:08x})"));
        }
        Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
    }
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| format!("Failed opening {}: {e}", path.display()))?;
    unsafe {
        let alg_id = wide("SHA256");
        let mut h_alg: *mut c_void = null_mut();
        let st = BCryptOpenAlgorithmProvider(&mut h_alg, alg_id.as_ptr(), null(), 0);
        if st < 0 || h_alg.is_null() {
            return Err(format!("BCryptOpenAlgorithmProvider failed (0x{st:08x})"));
        }
        let mut h_hash: *mut c_void = null_mut();
        let st2 = BCryptCreateHash(h_alg, &mut h_hash, null_mut(), 0, null_mut(), 0, 0);
        if st2 < 0 || h_hash.is_null() {
            BCryptCloseAlgorithmProvider(h_alg, 0);
            return Err(format!("BCryptCreateHash failed (0x{st2:08x})"));
        }

        let mut buf = vec![0u8; 65_536];
        let mut err_msg: Option<String> = None;
        loop {
            match f.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let st_h = BCryptHashData(h_hash, buf.as_mut_ptr(), n as DWORD, 0);
                    if st_h < 0 {
                        err_msg = Some(format!("BCryptHashData failed (0x{st_h:08x})"));
                        break;
                    }
                }
                Err(e) => {
                    err_msg = Some(format!("File read error: {e}"));
                    break;
                }
            }
        }

        let mut digest = [0u8; 32];
        let st4 = if err_msg.is_none() {
            BCryptFinishHash(h_hash, digest.as_mut_ptr(), 32, 0)
        } else {
            -1
        };
        BCryptDestroyHash(h_hash);
        BCryptCloseAlgorithmProvider(h_alg, 0);

        if let Some(e) = err_msg {
            return Err(e);
        }
        if st4 < 0 {
            return Err(format!("BCryptFinishHash failed (0x{st4:08x})"));
        }
        Ok(digest.iter().map(|b| format!("{b:02x}")).collect())
    }
}

fn download_file_resumable(
    url: &str,
    dst: &Path,
    expected_sha256: Option<&str>,
    on_progress: &dyn Fn(u64, u64),
) -> Result<(), String> {
    if dst.is_file() {
        if let Some(exp) = expected_sha256 {
            if let Ok(got) = sha256_file(dst) {
                if got.eq_ignore_ascii_case(exp) {
                    return Ok(());
                }
            }
        }
    }

    let parsed = parse_https_url(url)?;
    let part = PathBuf::from(format!("{}.part", dst.display()));
    let existing_len = part.metadata().map(|m| m.len()).unwrap_or(0);

    unsafe {
        let agent = wide("Crabb/0.1");
        let h_sess = WinHttpOpen(agent.as_ptr(), WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null(), null(), 0);
        if h_sess.is_null() {
            return Err("WinHttpOpen failed".to_string());
        }
        let host_w = wide(&parsed.host);
        let h_conn = WinHttpConnect(h_sess, host_w.as_ptr(), parsed.port, 0);
        if h_conn.is_null() {
            WinHttpCloseHandle(h_sess);
            return Err("WinHttpConnect failed".to_string());
        }
        let verb = wide("GET");
        let path_w = wide(&parsed.path);
        let flags = if parsed.secure { WINHTTP_FLAG_SECURE } else { 0 };
        let h_req = WinHttpOpenRequest(h_conn, verb.as_ptr(), path_w.as_ptr(), null(), null(), null(), flags);
        if h_req.is_null() {
            WinHttpCloseHandle(h_conn);
            WinHttpCloseHandle(h_sess);
            return Err("WinHttpOpenRequest failed".to_string());
        }
        WinHttpSetTimeouts(h_req, 5000, 10_000, 10_000, 30_000);

        if existing_len > 0 {
            let hdr = wide(&format!("Range: bytes={existing_len}-\r\n"));
            WinHttpAddRequestHeaders(
                h_req,
                hdr.as_ptr(),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }

        let sent = WinHttpSendRequest(h_req, null(), 0, null_mut(), 0, 0, 0);
        let recvd = if sent != 0 {
            WinHttpReceiveResponse(h_req, null_mut())
        } else {
            0
        };
        if recvd == 0 {
            WinHttpCloseHandle(h_req);
            WinHttpCloseHandle(h_conn);
            WinHttpCloseHandle(h_sess);
            return Err("HTTPS request failed (offline or blocked)".to_string());
        }

        let mut status: DWORD = 0;
        let mut status_sz = std::mem::size_of::<DWORD>() as DWORD;
        WinHttpQueryHeaders(
            h_req,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut status as *mut DWORD as *mut c_void,
            &mut status_sz,
            null_mut(),
        );

        let mut content_len: DWORD = 0;
        let mut cl_sz = std::mem::size_of::<DWORD>() as DWORD;
        let has_cl = WinHttpQueryHeaders(
            h_req,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            &mut content_len as *mut DWORD as *mut c_void,
            &mut cl_sz,
            null_mut(),
        ) != 0;

        let resuming = status == 206 && existing_len > 0;
        if status == 416 && existing_len > 0 {
            WinHttpCloseHandle(h_req);
            WinHttpCloseHandle(h_conn);
            WinHttpCloseHandle(h_sess);
            return atomic_replace_file(&part, dst);
        }
        if status != 200 && status != 206 {
            WinHttpCloseHandle(h_req);
            WinHttpCloseHandle(h_conn);
            WinHttpCloseHandle(h_sess);
            return Err(format!("HTTP {status} downloading {}", parsed.path));
        }

        let mut file = if resuming {
            OpenOptions::new()
                .append(true)
                .open(&part)
                .map_err(|e| format!("Failed opening part file: {e}"))?
        } else {
            File::create(&part).map_err(|e| format!("Failed creating part file: {e}"))?
        };

        let mut done = if resuming { existing_len } else { 0 };
        let total = if has_cl {
            done + content_len as u64
        } else {
            0
        };
        let mut buf = vec![0u8; 32_768];
        let mut dl_err: Option<String> = None;

        loop {
            if DOWNLOAD_CANCEL.load(Ordering::Acquire) {
                dl_err = Some("Cancelled".to_string());
                break;
            }
            let mut avail: DWORD = 0;
            let ok = WinHttpReadData(
                h_req,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as DWORD,
                &mut avail,
            );
            if ok == 0 {
                dl_err = Some("WinHttpReadData failed".to_string());
                break;
            }
            if avail == 0 {
                break;
            }
            if let Err(e) = file.write_all(&buf[..avail as usize]) {
                dl_err = Some(format!("Disk write error: {e}"));
                break;
            }
            done += avail as u64;
            on_progress(done, total);
        }

        let _ = file.sync_all();
        drop(file);
        WinHttpCloseHandle(h_req);
        WinHttpCloseHandle(h_conn);
        WinHttpCloseHandle(h_sess);

        if let Some(e) = dl_err {
            return Err(e);
        }
    }

    if let Some(exp) = expected_sha256 {
        let got = sha256_file(&part)?;
        if !got.eq_ignore_ascii_case(exp) {
            let _ = fs::remove_file(&part);
            return Err(format!("SHA-256 mismatch (got {got}, expected {exp})"));
        }
    }
    atomic_replace_file(&part, dst)
}

pub fn start_model_download(model_id: &'static str, notify_hwnd: HWND, notify_msg: u32) -> bool {
    if DOWNLOAD_ACTIVE.swap(true, Ordering::AcqRel) {
        return false;
    }
    let Some(entry) = MODEL_CATALOG.iter().find(|m| m.id == model_id).cloned() else {
        DOWNLOAD_ACTIVE.store(false, Ordering::Release);
        return false;
    };
    DOWNLOAD_CANCEL.store(false, Ordering::Release);

    let set_state = move |st: DownloadState| {
        if let Ok(mut g) = DOWNLOAD_STATE.lock() {
            *g = st;
        }
        if notify_hwnd != 0 {
            unsafe {
                PostMessageW(notify_hwnd, notify_msg, 0, 0);
            }
        }
    };

    thread::spawn(move || {
        let res = (|| -> Result<(), String> {
            let base = crabb_data_dir().ok_or_else(|| "LOCALAPPDATA not set".to_string())?;
            let model_dir = base.join("models").join(entry.id);
            fs::create_dir_all(&model_dir)
                .map_err(|e| format!("Failed creating model dir: {e}"))?;

            let total_files = entry.files.len();
            for (idx, (fname, sha)) in entry.files.iter().enumerate() {
                let url = format!("{}/{}", entry.base_url, fname);
                let dst = model_dir.join(fname);
                let fname_arc = Arc::new((*fname).to_string());
                let mid = entry.id.to_string();
                set_state(DownloadState::Downloading {
                    model_id: mid.clone(),
                    file_name: (*fname_arc).clone(),
                    file_idx: idx + 1,
                    total_files,
                    bytes_done: 0,
                    bytes_total: 0,
                });
                download_file_resumable(&url, &dst, *sha, &|done, total| {
                    set_state(DownloadState::Downloading {
                        model_id: mid.clone(),
                        file_name: (*fname_arc).clone(),
                        file_idx: idx + 1,
                        total_files,
                        bytes_done: done,
                        bytes_total: total,
                    });
                })?;
            }
            Ok(())
        })();

        match res {
            Ok(()) => set_state(DownloadState::Completed(entry.id.to_string())),
            Err(e) => set_state(DownloadState::Failed(e)),
        }
        DOWNLOAD_ACTIVE.store(false, Ordering::Release);
    });

    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_https_urls_accurately() {
        let p = parse_https_url("https://huggingface.co/Masterx/model/resolve/main/frontend.onnx")
            .unwrap();
        assert_eq!(p.host, "huggingface.co");
        assert_eq!(p.port, 443);
        assert!(p.secure);
        assert_eq!(p.path, "/Masterx/model/resolve/main/frontend.onnx");
    }

    #[test]
    fn bcrypt_sha256_matches_nist_vector() {
        let digest = sha256_bytes(b"abc").expect("bcrypt sha256 should succeed");
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
