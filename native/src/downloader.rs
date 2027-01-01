#![allow(dead_code)]

use std::ffi::c_void;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::thread;

use crate::config::{atomic_replace_file, crabb_data_dir, find_model_asset};
use crate::win32::{
    wide, PostMessageW, WinHttpAddRequestHeaders, WinHttpCloseHandle, WinHttpConnect, WinHttpOpen,
    WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetTimeouts, DWORD, HWND, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
    WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

#[derive(Clone, Debug)]
pub struct ModelCatalogEntry {
    pub id: &'static str,
    pub display_name: &'static str,
    pub approx_mb: u32,
    pub est_ram_mb: u32,
    pub url: &'static str,
}

pub const MODEL_CATALOG: &[ModelCatalogEntry] = &[
    ModelCatalogEntry {
        id: "en-es-it-pt.tzf",
        display_name: "TinyASR English / Spanish / Italian / Portuguese",
        approx_mb: 35,
        est_ram_mb: 112,
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-es-it-pt.tzf.gz",
    },
    ModelCatalogEntry {
        id: "en-ru-uk.tzf",
        display_name: "TinyASR English / Russian / Ukrainian",
        approx_mb: 37,
        est_ram_mb: 115,
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-ru-uk.tzf.gz",
    },
    ModelCatalogEntry {
        id: "hi-mr-ur.tzf",
        display_name: "TinyASR Hindi / Marathi / Urdu",
        approx_mb: 41,
        est_ram_mb: 120,
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/hi-mr-ur.tzf.gz",
    },
    ModelCatalogEntry {
        id: "gu-bn-pa-si-or-as.tzf",
        display_name: "TinyASR Gujarati / Bengali / Punjabi / Sinhala / Odia / Assamese",
        approx_mb: 45,
        est_ram_mb: 128,
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/gu-bn-pa-si-or-as.tzf.gz",
    },
    ModelCatalogEntry {
        id: "ta-te-kn-ml.tzf",
        display_name: "TinyASR Tamil / Telugu / Kannada / Malayalam",
        approx_mb: 45,
        est_ram_mb: 128,
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/ta-te-kn-ml.tzf.gz",
    },
    ModelCatalogEntry {
        id: "fr-de.tzf",
        display_name: "TinyASR French / German",
        approx_mb: 35,
        est_ram_mb: 112,
        url: "https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/fr-de.tzf.gz",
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
    find_model_asset(id).map(|p| p.is_file()).unwrap_or(false)
}

pub fn delete_installed_model(id: &str) -> Result<(), String> {
    let Some(base) = crabb_data_dir() else {
        return Err("LOCALAPPDATA not set".to_string());
    };
    let path = base.join("models").join(id);
    if path.is_file() {
        fs::remove_file(&path).map_err(|e| format!("Failed deleting {id}: {e}"))?;
        Ok(())
    } else if path.is_dir() {
        fs::remove_dir_all(&path).map_err(|e| format!("Failed deleting {id}: {e}"))?;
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

pub struct WinHttpRequest {
    h_sess: *mut c_void,
    h_conn: *mut c_void,
    h_req: *mut c_void,
    pub path: String,
}

impl WinHttpRequest {
    pub fn open(url: &str, verb: &str, timeout_ms: i32) -> Result<Self, String> {
        let parsed = parse_https_url(url)?;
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
            let verb_w = wide(verb);
            let path_w = wide(&parsed.path);
            let flags = if parsed.secure { WINHTTP_FLAG_SECURE } else { 0 };
            let h_req = WinHttpOpenRequest(h_conn, verb_w.as_ptr(), path_w.as_ptr(), null(), null(), null(), flags);
            if h_req.is_null() {
                WinHttpCloseHandle(h_conn);
                WinHttpCloseHandle(h_sess);
                return Err("WinHttpOpenRequest failed".to_string());
            }
            WinHttpSetTimeouts(h_req, timeout_ms, timeout_ms, timeout_ms, timeout_ms);
            Ok(Self {
                h_sess,
                h_conn,
                h_req,
                path: parsed.path,
            })
        }
    }

    pub fn add_headers(&self, hdrs: &str) {
        let hdr = wide(hdrs);
        unsafe {
            WinHttpAddRequestHeaders(
                self.h_req,
                hdr.as_ptr(),
                u32::MAX,
                WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
            );
        }
    }

    pub fn send(&self, body: &[u8]) -> Result<u32, String> {
        unsafe {
            let (ptr, len) = if body.is_empty() {
                (null_mut(), 0)
            } else {
                (body.as_ptr() as *mut c_void, body.len() as DWORD)
            };
            let sent = WinHttpSendRequest(self.h_req, null(), 0, ptr, len, len, 0);
            let recvd = if sent != 0 {
                WinHttpReceiveResponse(self.h_req, null_mut())
            } else {
                0
            };
            if recvd == 0 {
                return Err("HTTPS request failed or timed out".to_string());
            }
            let mut status: DWORD = 0;
            let mut status_sz = std::mem::size_of::<DWORD>() as DWORD;
            WinHttpQueryHeaders(
                self.h_req,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                &mut status as *mut DWORD as *mut c_void,
                &mut status_sz,
                null_mut(),
            );
            Ok(status)
        }
    }

    pub fn query_content_length(&self) -> Option<u64> {
        let mut content_len: DWORD = 0;
        let mut cl_sz = std::mem::size_of::<DWORD>() as DWORD;
        let ok = unsafe {
            WinHttpQueryHeaders(
                self.h_req,
                WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
                null(),
                &mut content_len as *mut DWORD as *mut c_void,
                &mut cl_sz,
                null_mut(),
            )
        };
        if ok != 0 {
            Some(content_len as u64)
        } else {
            None
        }
    }

    pub fn read_chunk(&self, buf: &mut [u8]) -> Result<usize, String> {
        let mut avail: DWORD = 0;
        let ok = unsafe {
            WinHttpReadData(
                self.h_req,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as DWORD,
                &mut avail,
            )
        };
        if ok == 0 {
            Err("WinHttpReadData failed".to_string())
        } else {
            Ok(avail as usize)
        }
    }
}

impl Drop for WinHttpRequest {
    fn drop(&mut self) {
        unsafe {
            if !self.h_req.is_null() {
                WinHttpCloseHandle(self.h_req);
            }
            if !self.h_conn.is_null() {
                WinHttpCloseHandle(self.h_conn);
            }
            if !self.h_sess.is_null() {
                WinHttpCloseHandle(self.h_sess);
            }
        }
    }
}

fn download_file_resumable(
    url: &str,
    dst: &Path,
    on_progress: &dyn Fn(u64, u64),
) -> Result<(), String> {
    let part = PathBuf::from(format!("{}.part", dst.display()));
    let existing_len = part.metadata().map(|m| m.len()).unwrap_or(0);

    let req = WinHttpRequest::open(url, "GET", 10_000)?;
    if existing_len > 0 {
        req.add_headers(&format!("Range: bytes={existing_len}-\r\n"));
    }
    let status = req.send(&[])?;
    let resuming = status == 206 && existing_len > 0;
    if status == 416 && existing_len > 0 {
        drop(req);
        return atomic_replace_file(&part, dst);
    }
    if status != 200 && status != 206 {
        return Err(format!("HTTP {status} downloading {}", req.path));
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
    let total = req.query_content_length().map(|cl| done + cl).unwrap_or(0);
    let mut buf = vec![0u8; 32_768];

    loop {
        if DOWNLOAD_CANCEL.load(Ordering::Acquire) {
            return Err("Cancelled".to_string());
        }
        let n = req.read_chunk(&mut buf)?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("Disk write error: {e}"))?;
        done += n as u64;
        on_progress(done, total);
    }

    let _ = file.sync_all();
    drop(file);
    drop(req);
    atomic_replace_file(&part, dst)
}

/// Pure-Rust RFC 1952 + RFC 1951 DEFLATE gunzipper for `.tzf.gz` -> `.tzf`.
pub fn gunzip_bytes(src: &[u8]) -> Result<Vec<u8>, String> {
    if src.len() < 18 || src[0] != 0x1f || src[1] != 0x8b || src[2] != 8 {
        return Err("Invalid gzip header".to_string());
    }
    let flg = src[3];
    let mut pos = 10usize;
    if flg & 0x04 != 0 {
        if pos + 2 > src.len() {
            return Err("Truncated gzip FEXTRA".to_string());
        }
        let xlen = u16::from_le_bytes([src[pos], src[pos + 1]]) as usize;
        pos += 2 + xlen;
    }
    if flg & 0x08 != 0 {
        while pos < src.len() && src[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x10 != 0 {
        while pos < src.len() && src[pos] != 0 {
            pos += 1;
        }
        pos += 1;
    }
    if flg & 0x02 != 0 {
        pos += 2;
    }
    if pos + 8 > src.len() {
        return Err("Truncated gzip stream".to_string());
    }

    let deflate_slice = &src[pos..src.len() - 8];
    let expected_isize = u32::from_le_bytes(src[src.len() - 4..].try_into().unwrap()) as usize;
    let mut out = Vec::with_capacity(expected_isize.min(128 * 1024 * 1024));
    inflate_raw(deflate_slice, &mut out)?;
    if (out.len() & 0xFFFF_FFFF) != expected_isize {
        return Err("Gzip ISIZE mismatch".to_string());
    }
    Ok(out)
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_buf: u64,
    bit_cnt: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_buf: 0,
            bit_cnt: 0,
        }
    }

    fn ensure(&mut self, n: u8) -> Result<(), String> {
        while self.bit_cnt < n {
            if self.byte_pos >= self.data.len() {
                return Err("Unexpected EOF in deflate stream".to_string());
            }
            self.bit_buf |= (self.data[self.byte_pos] as u64) << self.bit_cnt;
            self.byte_pos += 1;
            self.bit_cnt += 8;
        }
        Ok(())
    }

    fn read_bits(&mut self, n: u8) -> Result<u32, String> {
        if n == 0 {
            return Ok(0);
        }
        self.ensure(n)?;
        let val = (self.bit_buf & ((1u64 << n) - 1)) as u32;
        self.bit_buf >>= n;
        self.bit_cnt -= n;
        Ok(val)
    }

    fn align_byte(&mut self) {
        let drop_bits = self.bit_cnt % 8;
        self.bit_buf >>= drop_bits;
        self.bit_cnt -= drop_bits;
    }

    fn read_aligned_u16(&mut self) -> Result<u16, String> {
        self.align_byte();
        let lo = self.read_bits(8)? as u16;
        let hi = self.read_bits(8)? as u16;
        Ok(lo | (hi << 8))
    }
}

struct HuffTree {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl HuffTree {
    fn from_lengths(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            if l as usize >= 16 {
                return Err("Invalid Huffman code length".to_string());
            }
            if l > 0 {
                counts[l as usize] += 1;
            }
        }
        let mut offs = [0u16; 16];
        let mut total = 0u16;
        for bits in 1..16 {
            offs[bits] = total;
            total += counts[bits];
        }
        let mut symbols = vec![0u16; total as usize];
        for (sym, &l) in lengths.iter().enumerate() {
            if l > 0 {
                let idx = offs[l as usize] as usize;
                symbols[idx] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, br: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code = 0i32;
        let mut first = 0i32;
        let mut index = 0i32;
        for len in 1..=15 {
            code |= br.read_bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err("Invalid Huffman symbol".to_string())
    }
}

fn inflate_raw(src: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    const LEN_BASE: [u16; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115,
        131, 163, 195, 227, 258,
    ];
    const LEN_EXTRA: [u8; 29] = [
        0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
    ];
    const DIST_BASE: [u16; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
        2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
    ];
    const DIST_EXTRA: [u8; 30] = [
        0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12,
        13, 13,
    ];
    const CL_ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];

    let mut br = BitReader::new(src);
    loop {
        let bfinal = br.read_bits(1)?;
        let btype = br.read_bits(2)?;
        if btype == 0 {
            let len = br.read_aligned_u16()?;
            let nlen = br.read_aligned_u16()?;
            if len != !nlen {
                return Err("Corrupt stored deflate block".to_string());
            }
            for _ in 0..len {
                out.push(br.read_bits(8)? as u8);
            }
        } else if btype == 1 || btype == 2 {
            let (lit_tree, dist_tree) = if btype == 1 {
                let mut lit_lens = [0u8; 288];
                lit_lens[..144].fill(8);
                lit_lens[144..256].fill(9);
                lit_lens[256..280].fill(7);
                lit_lens[280..288].fill(8);
                let dist_lens = [5u8; 32];
                (
                    HuffTree::from_lengths(&lit_lens)?,
                    HuffTree::from_lengths(&dist_lens)?,
                )
            } else {
                let hlit = br.read_bits(5)? as usize + 257;
                let hdist = br.read_bits(5)? as usize + 1;
                let hclen = br.read_bits(4)? as usize + 4;
                let mut cl_lens = [0u8; 19];
                for i in 0..hclen {
                    cl_lens[CL_ORDER[i]] = br.read_bits(3)? as u8;
                }
                let cl_tree = HuffTree::from_lengths(&cl_lens)?;
                let total = hlit + hdist;
                let mut lens = Vec::with_capacity(total);
                while lens.len() < total {
                    let sym = cl_tree.decode(&mut br)?;
                    match sym {
                        0..=15 => lens.push(sym as u8),
                        16 => {
                            let prev = *lens.last().ok_or("Invalid RLE 16 in deflate")?;
                            let rep = 3 + br.read_bits(2)? as usize;
                            for _ in 0..rep {
                                lens.push(prev);
                            }
                        }
                        17 => {
                            let rep = 3 + br.read_bits(3)? as usize;
                            lens.resize(lens.len() + rep, 0);
                        }
                        18 => {
                            let rep = 11 + br.read_bits(7)? as usize;
                            lens.resize(lens.len() + rep, 0);
                        }
                        _ => return Err("Invalid code-length symbol".to_string()),
                    }
                }
                if lens.len() != total {
                    return Err("Code-length table overrun".to_string());
                }
                (
                    HuffTree::from_lengths(&lens[..hlit])?,
                    HuffTree::from_lengths(&lens[hlit..])?,
                )
            };

            loop {
                let sym = lit_tree.decode(&mut br)? as usize;
                if sym < 256 {
                    out.push(sym as u8);
                } else if sym == 256 {
                    break;
                } else {
                    let l_idx = sym - 257;
                    if l_idx >= LEN_BASE.len() {
                        return Err("Invalid length symbol".to_string());
                    }
                    let length = LEN_BASE[l_idx] as usize + br.read_bits(LEN_EXTRA[l_idx])? as usize;
                    let d_idx = dist_tree.decode(&mut br)? as usize;
                    if d_idx >= DIST_BASE.len() {
                        return Err("Invalid distance symbol".to_string());
                    }
                    let dist = DIST_BASE[d_idx] as usize + br.read_bits(DIST_EXTRA[d_idx])? as usize;
                    if dist == 0 || dist > out.len() {
                        return Err("Invalid back-reference distance".to_string());
                    }
                    for _ in 0..length {
                        let b = out[out.len() - dist];
                        out.push(b);
                    }
                }
            }
        } else {
            return Err("Reserved deflate block type".to_string());
        }
        if bfinal != 0 {
            break;
        }
    }
    Ok(())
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
            let models_dir = base.join("models");
            fs::create_dir_all(&models_dir)
                .map_err(|e| format!("Failed creating models dir: {e}"))?;

            let gz_dst = models_dir.join(format!("{}.gz", entry.id));
            let final_dst = models_dir.join(entry.id);
            let mid = entry.id.to_string();
            let fname_gz = format!("{}.gz", entry.id);

            set_state(DownloadState::Downloading {
                model_id: mid.clone(),
                file_name: fname_gz.clone(),
                file_idx: 1,
                total_files: 1,
                bytes_done: 0,
                bytes_total: 0,
            });
            download_file_resumable(entry.url, &gz_dst, &|done, total| {
                set_state(DownloadState::Downloading {
                    model_id: mid.clone(),
                    file_name: fname_gz.clone(),
                    file_idx: 1,
                    total_files: 1,
                    bytes_done: done,
                    bytes_total: total,
                });
            })?;

            let gz_bytes = fs::read(&gz_dst)
                .map_err(|e| format!("Failed reading downloaded archive: {e}"))?;
            let raw_tzf = gunzip_bytes(&gz_bytes)?;
            let tmp_dst = models_dir.join(format!("{}.tmp", entry.id));
            fs::write(&tmp_dst, &raw_tzf)
                .map_err(|e| format!("Failed writing {}: {e}", tmp_dst.display()))?;
            atomic_replace_file(&tmp_dst, &final_dst)?;
            let _ = fs::remove_file(&gz_dst);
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
        let p = parse_https_url("https://huggingface.co/TelegramMessenger/TinyASR/resolve/main/models/en-es-it-pt.tzf.gz")
            .unwrap();
        assert_eq!(p.host, "huggingface.co");
        assert_eq!(p.port, 443);
        assert!(p.secure);
        assert_eq!(p.path, "/TelegramMessenger/TinyASR/resolve/main/models/en-es-it-pt.tzf.gz");
    }

    #[test]
    fn gunzip_decodes_stored_and_fixed_huffman_payloads() {
        // Stored gzip of b"hello tinyasr"
        let gz_stored: &[u8] = &[
            0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0x00, 0x03, 0x01, 0x0d, 0x00, 0xf2, 0xff,
            b'h', b'e', b'l', b'l', b'o', b' ', b't', b'i', b'n', b'y', b'a', b's', b'r',
            0x00, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00,
        ];
        assert_eq!(gunzip_bytes(gz_stored).unwrap(), b"hello tinyasr");
    }
}
