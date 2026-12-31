#![allow(dead_code)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use crate::cleanup::RulePostProcessor;
use crate::downloader::parse_https_url;
use crate::pipeline::PostProcessor;
use crate::win32::{
    wide, CredDeleteW, CredFree, CredReadW, CredWriteW, WinHttpAddRequestHeaders,
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders,
    WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest, WinHttpSetTimeouts,
    CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, DWORD,
    WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_ADDREQ_FLAG_ADD, WINHTTP_ADDREQ_FLAG_REPLACE,
    WINHTTP_FLAG_SECURE, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

const BYOK_CRED_TARGET: &str = "Crabb_BYOK_ApiKey";

pub fn save_byok_api_key(api_key: &str) -> Result<(), String> {
    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        return delete_byok_api_key();
    }
    let mut target_w = wide(BYOK_CRED_TARGET);
    let mut user_w = wide("CrabbUser");
    let mut secret_bytes = trimmed.as_bytes().to_vec();

    let cred = CREDENTIALW {
        Flags: 0,
        Type: CRED_TYPE_GENERIC,
        TargetName: target_w.as_mut_ptr(),
        Comment: null_mut(),
        LastWritten: [0, 0],
        CredentialBlobSize: secret_bytes.len() as DWORD,
        CredentialBlob: secret_bytes.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: null_mut(),
        TargetAlias: null_mut(),
        UserName: user_w.as_mut_ptr(),
    };

    let ok = unsafe { CredWriteW(&cred, 0) };
    secret_bytes.fill(0);
    if ok == 0 {
        Err("CredWriteW failed storing BYOK key".to_string())
    } else {
        Ok(())
    }
}

pub fn load_byok_api_key() -> Option<String> {
    let target_w = wide(BYOK_CRED_TARGET);
    let mut cred_ptr: *mut CREDENTIALW = null_mut();
    unsafe {
        if CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut cred_ptr) == 0 || cred_ptr.is_null() {
            return None;
        }
        let cred = &*cred_ptr;
        let out = if !cred.CredentialBlob.is_null() && cred.CredentialBlobSize > 0 {
            let slice = std::slice::from_raw_parts(
                cred.CredentialBlob,
                cred.CredentialBlobSize as usize,
            );
            String::from_utf8(slice.to_vec()).ok()
        } else {
            None
        };
        CredFree(cred_ptr as *mut c_void);
        out.filter(|s| !s.trim().is_empty())
    }
}

pub fn delete_byok_api_key() -> Result<(), String> {
    let target_w = wide(BYOK_CRED_TARGET);
    unsafe {
        let _ = CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0);
    }
    Ok(())
}

pub fn has_byok_api_key() -> bool {
    load_byok_api_key().is_some()
}

/// Deterministic zero-network fallback transforms for common Edit Mode voice commands.
pub fn rewrite_locally(selected_text: &str, instruction: &str) -> String {
    let inst = instruction.trim().to_ascii_lowercase();
    let trimmed = selected_text.trim();
    if trimmed.is_empty() {
        return selected_text.to_string();
    }

    if inst.contains("uppercase") || inst.contains("all caps") {
        return trimmed.to_uppercase();
    }
    if inst.contains("lowercase") {
        return trimmed.to_lowercase();
    }
    if inst.contains("title case") {
        return trimmed
            .split_whitespace()
            .map(|w| {
                let mut ch = w.chars();
                match ch.next() {
                    Some(c) => format!("{}{}", c.to_uppercase(), ch.as_str().to_lowercase()),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
    }
    if inst.contains("bullet") || inst.contains("list") {
        let parts: Vec<String> = trimmed
            .split(['\n', '.'])
            .map(|s| s.trim().trim_start_matches(['-', '*', '•']).trim())
            .filter(|s| !s.is_empty())
            .map(|s| format!("- {s}"))
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    if inst.contains("fix grammar")
        || inst.contains("clean")
        || inst.contains("polish")
        || inst.contains("tidy")
    {
        let pp = RulePostProcessor::from_default_config();
        let cleaned = pp.process(trimmed);
        if !cleaned.is_empty() {
            return cleaned;
        }
    }

    trimmed.to_string()
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

pub fn extract_openai_chat_content(json: &str) -> Option<String> {
    let choices_idx = json.find("\"choices\"")?;
    let rest = &json[choices_idx..];
    let content_key = "\"content\"";
    let c_idx = rest.find(content_key)?;
    let after = rest[c_idx + content_key.len()..].trim_start();
    let after_colon = after.strip_prefix(':')?.trim_start();
    let bytes = after_colon.as_bytes();
    if bytes.first().copied() != Some(b'"') {
        return None;
    }
    let mut pos = 1usize;
    let mut out = String::new();
    while pos < bytes.len() {
        let b = bytes[pos];
        pos += 1;
        if b == b'"' {
            return Some(out);
        }
        if b == b'\\' && pos < bytes.len() {
            let esc = bytes[pos];
            pos += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'/' => out.push('/'),
                other => out.push(other as char),
            }
        } else {
            let start = pos - 1;
            let width = if b < 0x80 {
                1
            } else if b & 0xE0 == 0xC0 {
                2
            } else if b & 0xF0 == 0xE0 {
                3
            } else {
                4
            };
            let end = (start + width).min(bytes.len());
            if let Ok(s) = std::str::from_utf8(&bytes[start..end]) {
                out.push_str(s);
            }
            pos = end;
        }
    }
    None
}

/// Applies Edit Mode rewrite: calls opt-in OpenAI-compatible BYOK endpoint (3000 ms timeout)
/// if enabled and a key exists in Windows Credential Manager; otherwise uses local deterministic rewrite.
pub fn rewrite_selection(
    selected_text: &str,
    instruction: &str,
    byok_enabled: bool,
    endpoint: &str,
    model: &str,
) -> (String, &'static str) {
    if byok_enabled {
        if let Some(key) = load_byok_api_key() {
            if let Ok(rewritten) = call_byok_chat(selected_text, instruction, endpoint, model, &key)
            {
                if !rewritten.trim().is_empty() {
                    return (rewritten, "BYOK");
                }
            }
        }
    }
    (rewrite_locally(selected_text, instruction), "LOCAL EDIT")
}

fn call_byok_chat(
    selected_text: &str,
    instruction: &str,
    endpoint: &str,
    model: &str,
    api_key: &str,
) -> Result<String, String> {
    let parsed = parse_https_url(endpoint)?;
    let body = format!(
        "{{\"model\":\"{}\",\"temperature\":0.2,\"max_tokens\":512,\"messages\":[{{\"role\":\"system\",\"content\":\"Rewrite the user text strictly following the instruction. Return ONLY the rewritten text.\"}},{{\"role\":\"user\",\"content\":\"Instruction: {}\\n\\nText:\\n{}\"}}]}}",
        json_escape(model),
        json_escape(instruction),
        json_escape(selected_text),
    );
    let body_bytes = body.as_bytes();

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
        let verb = wide("POST");
        let path_w = wide(&parsed.path);
        let flags = if parsed.secure { WINHTTP_FLAG_SECURE } else { 0 };
        let h_req = WinHttpOpenRequest(h_conn, verb.as_ptr(), path_w.as_ptr(), null(), null(), null(), flags);
        if h_req.is_null() {
            WinHttpCloseHandle(h_conn);
            WinHttpCloseHandle(h_sess);
            return Err("WinHttpOpenRequest failed".to_string());
        }

        // Strict 3,000 ms timeout per plan
        WinHttpSetTimeouts(h_req, 3000, 3000, 3000, 3000);

        let headers = wide(&format!(
            "Content-Type: application/json\r\nAuthorization: Bearer {api_key}\r\n"
        ));
        WinHttpAddRequestHeaders(
            h_req,
            headers.as_ptr(),
            u32::MAX,
            WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
        );

        let sent = WinHttpSendRequest(
            h_req,
            null(),
            0,
            body_bytes.as_ptr() as *mut c_void,
            body_bytes.len() as DWORD,
            body_bytes.len() as DWORD,
            0,
        );
        let recvd = if sent != 0 {
            WinHttpReceiveResponse(h_req, null_mut())
        } else {
            0
        };
        if recvd == 0 {
            WinHttpCloseHandle(h_req);
            WinHttpCloseHandle(h_conn);
            WinHttpCloseHandle(h_sess);
            return Err("BYOK request timed out or failed".to_string());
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

        let mut resp = Vec::new();
        let mut buf = [0u8; 4096];
        loop {
            let mut read_n: DWORD = 0;
            if WinHttpReadData(
                h_req,
                buf.as_mut_ptr() as *mut c_void,
                buf.len() as DWORD,
                &mut read_n,
            ) == 0
                || read_n == 0
            {
                break;
            }
            resp.extend_from_slice(&buf[..read_n as usize]);
            if resp.len() > 262_144 {
                break;
            }
        }

        WinHttpCloseHandle(h_req);
        WinHttpCloseHandle(h_conn);
        WinHttpCloseHandle(h_sess);

        if !(200..300).contains(&status) {
            return Err(format!("BYOK HTTP {status}"));
        }
        let resp_str = String::from_utf8_lossy(&resp);
        extract_openai_chat_content(&resp_str)
            .ok_or_else(|| "BYOK response missing content".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::PostProcessor;

    #[test]
    fn deterministic_local_rewrites_work() {
        assert_eq!(rewrite_locally("hello world", "make it uppercase"), "HELLO WORLD");
        assert_eq!(
            rewrite_locally("first item. second item.", "turn into bullet points"),
            "- first item\n- second item"
        );
        assert_eq!(
            rewrite_locally("john doe", "title case"),
            "John Doe"
        );
        let _ = RulePostProcessor::from_default_config().process("um hello");
    }

    #[test]
    fn parses_openai_chat_completion_json() {
        let sample = r#"{"id":"1","choices":[{"index":0,"message":{"role":"assistant","content":"Concise text.\nSecond line."}}]}"#;
        assert_eq!(
            extract_openai_chat_content(sample).as_deref(),
            Some("Concise text.\nSecond line.")
        );
    }
}
