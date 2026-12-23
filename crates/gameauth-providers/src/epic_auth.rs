use gameauth_core::diag::Diagnostics;
use gameauth_core::vault::CredentialVault;
use gameauth_core::{now_unix_ms, GameAuthError, Result};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::ptr;
use windows_sys::Win32::Networking::WinHttp::{
    WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest, WinHttpQueryDataAvailable,
    WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse, WinHttpSendRequest,
    WinHttpSetTimeouts, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
};

pub const VAULT_SESSION_KEY: &str = "epic_oauth_session";

const EPIC_ACCOUNT_HOST: &str = "account-public-service-prod.ol.epicgames.com";
const EPIC_TOKEN_PATH: &str = "/account/api/oauth/token";
const EPIC_EXCHANGE_PATH: &str = "/account/api/oauth/exchange";
const EPIC_DEVICE_AUTH_PATH: &str = "/account/api/oauth/deviceAuthorization";
const EPIC_KILL_SESSION_PREFIX: &str = "/account/api/oauth/sessions/kill/";

// Official public launcherAppClient2 OAuth client identifier embedded in Epic Games Launcher.
// Can be overridden via GAMEAUTH_EPIC_CLIENT_ID / GAMEAUTH_EPIC_CLIENT_SECRET.
const DEFAULT_CLIENT_ID: &str = "34a02cf8f4414e29b15921876da36f9a";
const DEFAULT_CLIENT_SECRET: &str = "daafbccc737745039dffe53d94fc76cf";

const ACCESS_REFRESH_MARGIN_MS: u64 = 120_000;

/// Stored exclusively inside Windows DPAPI vault (`epic_oauth_session`).
/// Custom `Debug` intentionally redacts all secrets and identifiers.
#[derive(Clone, Serialize, Deserialize)]
pub struct EpicOAuthSession {
    pub access_token: String,
    pub refresh_token: String,
    pub token_type: String,
    pub expires_at_ms: u64,
    pub refresh_expires_at_ms: u64,
    pub account_id: String,
    #[serde(default)]
    pub display_name: Option<String>,
}

impl fmt::Debug for EpicOAuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EpicOAuthSession")
            .field("access_token", &"[REDACTED]")
            .field("refresh_token", &"[REDACTED]")
            .field("token_type", &self.token_type)
            .field("expires_at_ms", &self.expires_at_ms)
            .field("refresh_expires_at_ms", &self.refresh_expires_at_ms)
            .field("account_id", &mask_identifier(&self.account_id))
            .field(
                "display_name",
                &self.display_name.as_deref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// Privacy-safe summary of the stored Epic OAuth session (no tokens, no email, masked ID).
#[derive(Debug, Clone, Serialize)]
pub struct EpicAuthStatus {
    pub present: bool,
    pub access_valid: bool,
    pub refresh_valid: bool,
    pub access_expires_in_s: i64,
    pub refresh_expires_in_s: i64,
    pub account_id_masked: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceAuthStart {
    pub user_code: String,
    pub device_code: String,
    pub verification_uri: String,
    #[serde(default)]
    pub verification_uri_complete: Option<String>,
    #[serde(default = "default_expires_in")]
    pub expires_in: u64,
    #[serde(default = "default_interval")]
    pub interval: u64,
}

fn default_expires_in() -> u64 {
    600
}

fn default_interval() -> u64 {
    5
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
    #[serde(default = "default_token_type")]
    token_type: String,
    #[serde(default)]
    expires_in: u64,
    #[serde(default)]
    refresh_expires_in: u64,
    account_id: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(rename = "displayName", default)]
    display_name_camel: Option<String>,
}

fn default_token_type() -> String {
    "bearer".to_string()
}

#[derive(Deserialize)]
struct ExchangeResponse {
    code: String,
    #[serde(rename = "expiresInSeconds", default)]
    _expires_in_seconds: u64,
}

#[derive(Deserialize)]
struct EpicApiError {
    #[serde(rename = "errorCode", default)]
    error_code: Option<String>,
    #[serde(rename = "errorMessage", default)]
    error_message: Option<String>,
    #[serde(default)]
    error: Option<String>,
}

fn client_id() -> String {
    std::env::var("GAMEAUTH_EPIC_CLIENT_ID")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_CLIENT_ID.to_string())
}

fn client_secret() -> String {
    std::env::var("GAMEAUTH_EPIC_CLIENT_SECRET")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_CLIENT_SECRET.to_string())
}

fn basic_auth_header() -> String {
    let raw = format!("{}:{}", client_id(), client_secret());
    format!("Basic {}", base64_encode(raw.as_bytes()))
}

/// Official Epic Games interactive login URL returning an authorization code JSON page.
pub fn authorization_url() -> String {
    let redirect = format!(
        "https://www.epicgames.com/id/api/redirect?clientId={}&responseType=code",
        url_encode(&client_id())
    );
    format!(
        "https://www.epicgames.com/id/login?redirectUrl={}",
        url_encode(&redirect)
    )
}

/// Accepts a raw authorization code, the full JSON page printed by Epic's redirect endpoint,
/// or a redirect URL containing `?code=...`.
pub fn extract_authorization_code(input: &str) -> Result<String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(GameAuthError::InvalidInput(
            "empty authorization code".to_string(),
        ));
    }

    // 1. JSON body from https://www.epicgames.com/id/api/redirect
    if trimmed.starts_with('{') {
        let val: serde_json::Value = serde_json::from_str(trimmed).map_err(|_| {
            GameAuthError::InvalidInput("invalid JSON pasted for authorization code".to_string())
        })?;
        if let Some(code) = val
            .get("authorizationCode")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
        {
            return Ok(code.trim().to_string());
        }
        if let Some(redirect) = val.get("redirectUrl").and_then(|v| v.as_str()) {
            if let Some(code) = parse_code_from_query(redirect) {
                return Ok(code);
            }
        }
        return Err(GameAuthError::InvalidInput(
            "JSON did not contain a non-empty 'authorizationCode'".to_string(),
        ));
    }

    // 2. Full URL with ?code=...
    if let Some(code) = parse_code_from_query(trimmed) {
        return Ok(code);
    }

    // 3. Raw code (validate no whitespace or control chars)
    let cleaned = trimmed.trim_matches('"').trim_matches('\'');
    if cleaned.len() < 8
        || cleaned
            .chars()
            .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(GameAuthError::InvalidInput(
            "input does not look like a valid Epic authorization code".to_string(),
        ));
    }
    Ok(cleaned.to_string())
}

fn parse_code_from_query(url: &str) -> Option<String> {
    let (_, query) = url.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == "code" && !v.is_empty() {
                return Some(v.to_string());
            }
        }
    }
    None
}

pub fn load_session(vault: &CredentialVault) -> Result<EpicOAuthSession> {
    let raw = vault.get(VAULT_SESSION_KEY)?;
    let session: EpicOAuthSession = serde_json::from_slice(&raw)?;
    Ok(session)
}

pub fn save_session(vault: &CredentialVault, session: &EpicOAuthSession) -> Result<()> {
    let bytes = serde_json::to_vec(session)?;
    vault.set(VAULT_SESSION_KEY, &bytes)
}

pub fn auth_status(vault: &CredentialVault) -> EpicAuthStatus {
    let Ok(session) = load_session(vault) else {
        return EpicAuthStatus {
            present: false,
            access_valid: false,
            refresh_valid: false,
            access_expires_in_s: 0,
            refresh_expires_in_s: 0,
            account_id_masked: None,
        };
    };
    let now = now_unix_ms();
    let access_ms = session.expires_at_ms as i128 - now as i128;
    let refresh_ms = session.refresh_expires_at_ms as i128 - now as i128;
    EpicAuthStatus {
        present: true,
        access_valid: access_ms > 0,
        refresh_valid: refresh_ms > 0,
        access_expires_in_s: (access_ms / 1000) as i64,
        refresh_expires_in_s: (refresh_ms / 1000) as i64,
        account_id_masked: Some(mask_identifier(&session.account_id)),
    }
}

pub fn exchange_authorization_code(
    code: &str,
    vault: &CredentialVault,
    diag: &Diagnostics,
) -> Result<EpicOAuthSession> {
    let body = format!(
        "grant_type=authorization_code&code={}&token_type=eg1",
        url_encode(code)
    );
    let session = request_token(&body, diag, "authorization_code")?;
    save_session(vault, &session)?;
    diag.info(
        "epic_auth",
        "stored DPAPI-encrypted Epic OAuth session",
        Some(serde_json::json!({
            "grant": "authorization_code",
            "expires_in_s": session.expires_at_ms.saturating_sub(now_unix_ms()) / 1000,
        })),
    );
    Ok(session)
}

pub fn start_device_auth(diag: &Diagnostics) -> Result<DeviceAuthStart> {
    // Obtain a client_credentials bearer token first (required by Epic's deviceAuthorization endpoint).
    let auth_header = basic_auth_header();
    let cc_body = "grant_type=client_credentials";
    let (status, resp_body) = winhttp_request(
        "POST",
        EPIC_ACCOUNT_HOST,
        EPIC_TOKEN_PATH,
        &[
            ("Authorization", &auth_header),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ],
        Some(cc_body.as_bytes()),
    )?;
    if !(200..300).contains(&status) {
        let err = parse_safe_error(status, &resp_body);
        diag.warn("epic_auth", "device auth client_credentials failed", Some(serde_json::json!({ "status": status })));
        return Err(GameAuthError::Auth(format!("client_credentials failed: {err}")));
    }
    #[derive(Deserialize)]
    struct ClientCreds {
        access_token: String,
    }
    let cc: ClientCreds = serde_json::from_slice(&resp_body).map_err(|_| {
        GameAuthError::Auth("invalid JSON in client_credentials response".to_string())
    })?;

    let bearer = format!("bearer {}", cc.access_token);
    let (dev_status, dev_body) = winhttp_request(
        "POST",
        EPIC_ACCOUNT_HOST,
        EPIC_DEVICE_AUTH_PATH,
        &[
            ("Authorization", &bearer),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ],
        Some(b"prompt=login"),
    )?;
    if !(200..300).contains(&dev_status) {
        let err = parse_safe_error(dev_status, &dev_body);
        diag.warn("epic_auth", "device authorization request failed", Some(serde_json::json!({ "status": dev_status })));
        return Err(GameAuthError::Auth(format!(
            "deviceAuthorization failed ({err}). Use standard browser authorization_code flow instead."
        )));
    }
    let start: DeviceAuthStart = serde_json::from_slice(&dev_body).map_err(|_| {
        GameAuthError::Auth("invalid JSON in deviceAuthorization response".to_string())
    })?;
    diag.info("epic_auth", "initiated Epic device authorization flow", None);
    Ok(start)
}

pub fn poll_device_auth(
    start: &DeviceAuthStart,
    vault: &CredentialVault,
    diag: &Diagnostics,
) -> Result<EpicOAuthSession> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(start.expires_in.max(30));
    let interval = std::time::Duration::from_secs(start.interval.clamp(3, 30));
    let body = format!(
        "grant_type=device_code&device_code={}&token_type=eg1",
        url_encode(&start.device_code)
    );
    let auth_header = basic_auth_header();

    while std::time::Instant::now() < deadline {
        std::thread::sleep(interval);
        let (status, resp_body) = winhttp_request(
            "POST",
            EPIC_ACCOUNT_HOST,
            EPIC_TOKEN_PATH,
            &[
                ("Authorization", &auth_header),
                ("Content-Type", "application/x-www-form-urlencoded"),
            ],
            Some(body.as_bytes()),
        )?;
        if (200..300).contains(&status) {
            let session = session_from_response(&resp_body)?;
            save_session(vault, &session)?;
            diag.info("epic_auth", "stored DPAPI-encrypted Epic OAuth session via device_code", None);
            return Ok(session);
        }
        let code = serde_json::from_slice::<EpicApiError>(&resp_body)
            .ok()
            .and_then(|e| e.error_code)
            .unwrap_or_default();
        if code.contains("pending") || code.contains("authorization_pending") {
            continue;
        }
        let err = parse_safe_error(status, &resp_body);
        return Err(GameAuthError::Auth(format!("device code polling failed: {err}")));
    }
    Err(GameAuthError::Auth("device authorization timed out".to_string()))
}

/// Returns a valid OAuth session, refreshing automatically if access token expires soon.
pub fn ensure_valid_session(
    vault: &CredentialVault,
    diag: &Diagnostics,
) -> Result<EpicOAuthSession> {
    let session = load_session(vault)?;
    let now = now_unix_ms();
    if session.expires_at_ms > now.saturating_add(ACCESS_REFRESH_MARGIN_MS) {
        return Ok(session);
    }
    if session.refresh_expires_at_ms <= now {
        return Err(GameAuthError::Auth(
            "Epic refresh token expired; run `gameauth auth epic` to sign in again".to_string(),
        ));
    }

    diag.info("epic_auth", "access token expiring soon; refreshing OAuth session", None);
    let body = format!(
        "grant_type=refresh_token&refresh_token={}&token_type=eg1",
        url_encode(&session.refresh_token)
    );
    let refreshed = request_token(&body, diag, "refresh_token")?;
    save_session(vault, &refreshed)?;
    diag.info(
        "epic_auth",
        "Epic OAuth session refreshed and persisted to DPAPI vault",
        Some(serde_json::json!({
            "expires_in_s": refreshed.expires_at_ms.saturating_sub(now_unix_ms()) / 1000,
        })),
    );
    Ok(refreshed)
}

/// Requests a short-lived single-use exchange code from Epic's OAuth exchange endpoint.
/// NEVER log or persist the returned value.
pub fn request_exchange_code(session: &EpicOAuthSession) -> Result<String> {
    let bearer = format!("bearer {}", session.access_token);
    let (status, resp_body) = winhttp_request(
        "GET",
        EPIC_ACCOUNT_HOST,
        EPIC_EXCHANGE_PATH,
        &[("Authorization", &bearer)],
        None,
    )?;
    if !(200..300).contains(&status) {
        let err = parse_safe_error(status, &resp_body);
        return Err(GameAuthError::Auth(format!(
            "exchange code request failed: {err}"
        )));
    }
    let ex: ExchangeResponse = serde_json::from_slice(&resp_body).map_err(|_| {
        GameAuthError::Auth("invalid JSON in exchange code response".to_string())
    })?;
    if ex.code.trim().is_empty() {
        return Err(GameAuthError::Auth("empty exchange code returned".to_string()));
    }
    Ok(ex.code)
}

/// Best-effort revocation of active Epic OAuth token + removal from DPAPI vault.
pub fn logout(vault: &CredentialVault, diag: &Diagnostics) -> Result<bool> {
    if let Ok(session) = load_session(vault) {
        let path = format!("{EPIC_KILL_SESSION_PREFIX}{}", url_encode(&session.access_token));
        let bearer = format!("bearer {}", session.access_token);
        let _ = winhttp_request(
            "DELETE",
            EPIC_ACCOUNT_HOST,
            &path,
            &[("Authorization", &bearer)],
            None,
        );
    }
    let removed = vault.delete(VAULT_SESSION_KEY)?;
    diag.info(
        "epic_auth",
        "Epic OAuth session cleared from DPAPI vault",
        Some(serde_json::json!({ "removed": removed })),
    );
    Ok(removed)
}

fn request_token(
    form_body: &str,
    diag: &Diagnostics,
    grant_label: &str,
) -> Result<EpicOAuthSession> {
    let auth_header = basic_auth_header();
    let (status, resp_body) = winhttp_request(
        "POST",
        EPIC_ACCOUNT_HOST,
        EPIC_TOKEN_PATH,
        &[
            ("Authorization", &auth_header),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ],
        Some(form_body.as_bytes()),
    )?;
    if !(200..300).contains(&status) {
        let err = parse_safe_error(status, &resp_body);
        diag.warn(
            "epic_auth",
            "Epic OAuth token request failed",
            Some(serde_json::json!({ "grant": grant_label, "status": status })),
        );
        return Err(GameAuthError::Auth(format!(
            "Epic token request ({grant_label}) failed: {err}"
        )));
    }
    session_from_response(&resp_body)
}

fn session_from_response(resp_body: &[u8]) -> Result<EpicOAuthSession> {
    let tok: TokenResponse = serde_json::from_slice(resp_body).map_err(|_| {
        GameAuthError::Auth("invalid JSON in Epic token response".to_string())
    })?;
    let now = now_unix_ms();
    let expires_in = if tok.expires_in > 0 { tok.expires_in } else { 3600 };
    let refresh_in = if tok.refresh_expires_in > 0 {
        tok.refresh_expires_in
    } else {
        86_400
    };
    Ok(EpicOAuthSession {
        access_token: tok.access_token,
        refresh_token: tok.refresh_token,
        token_type: tok.token_type,
        expires_at_ms: now.saturating_add(expires_in.saturating_mul(1000)),
        refresh_expires_at_ms: now.saturating_add(refresh_in.saturating_mul(1000)),
        account_id: tok.account_id,
        display_name: tok.display_name.or(tok.display_name_camel),
    })
}

/// Extracts only non-sensitive error code/status from Epic error responses.
fn parse_safe_error(status: u32, body: &[u8]) -> String {
    if let Ok(e) = serde_json::from_slice::<EpicApiError>(body) {
        if let Some(code) = e.error_code.or(e.error) {
            let msg = e.error_message.unwrap_or_default();
            if msg.is_empty() {
                return format!("HTTP {status} ({code})");
            }
            return format!("HTTP {status} ({code}: {msg})");
        }
    }
    format!("HTTP {status}")
}

pub fn mask_identifier(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let prefix: String = chars[..4].iter().collect();
    let suffix: String = chars[chars.len() - 4..].iter().collect();
    format!("{prefix}...{suffix}")
}

struct WinHttpHandle(*mut core::ffi::c_void);

impl Drop for WinHttpHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn winhttp_request(
    method: &str,
    host: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
) -> Result<(u32, Vec<u8>)> {
    let ua = to_wide("GameAuth/0.1 (Windows Native WinHTTP)");
    let session = WinHttpHandle(unsafe {
        WinHttpOpen(
            ua.as_ptr(),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            ptr::null(),
            ptr::null(),
            0,
        )
    });
    if session.0.is_null() {
        return Err(last_win32("WinHttpOpen"));
    }

    unsafe {
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 15_000, 15_000);
    }

    let host_w = to_wide(host);
    let conn = WinHttpHandle(unsafe { WinHttpConnect(session.0, host_w.as_ptr(), 443, 0) });
    if conn.0.is_null() {
        return Err(last_win32("WinHttpConnect"));
    }

    let method_w = to_wide(method);
    let path_w = to_wide(path);
    let req = WinHttpHandle(unsafe {
        WinHttpOpenRequest(
            conn.0,
            method_w.as_ptr(),
            path_w.as_ptr(),
            ptr::null(),
            ptr::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    });
    if req.0.is_null() {
        return Err(last_win32("WinHttpOpenRequest"));
    }

    let header_block = if headers.is_empty() {
        None
    } else {
        let mut s = String::new();
        for (k, v) in headers {
            s.push_str(k);
            s.push_str(": ");
            s.push_str(v);
            s.push_str("\r\n");
        }
        Some(to_wide(&s))
    };

    let (hdr_ptr, hdr_len) = match &header_block {
        Some(w) => (w.as_ptr(), (w.len() - 1) as u32),
        None => (ptr::null(), 0),
    };
    let (body_ptr, body_len) = match body {
        Some(b) if !b.is_empty() => (b.as_ptr() as *const core::ffi::c_void, b.len() as u32),
        _ => (ptr::null(), 0),
    };

    let sent = unsafe {
        WinHttpSendRequest(
            req.0,
            hdr_ptr,
            hdr_len,
            body_ptr,
            body_len,
            body_len,
            0,
        )
    };
    if sent == 0 {
        return Err(last_win32("WinHttpSendRequest"));
    }

    let received = unsafe { WinHttpReceiveResponse(req.0, ptr::null_mut()) };
    if received == 0 {
        return Err(last_win32("WinHttpReceiveResponse"));
    }

    let mut status_code: u32 = 0;
    let mut status_size: u32 = std::mem::size_of::<u32>() as u32;
    let q_ok = unsafe {
        WinHttpQueryHeaders(
            req.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            ptr::null(),
            &mut status_code as *mut u32 as *mut core::ffi::c_void,
            &mut status_size,
            ptr::null_mut(),
        )
    };
    if q_ok == 0 {
        return Err(last_win32("WinHttpQueryHeaders"));
    }

    let mut response = Vec::new();
    loop {
        let mut avail: u32 = 0;
        let ok = unsafe { WinHttpQueryDataAvailable(req.0, &mut avail) };
        if ok == 0 {
            return Err(last_win32("WinHttpQueryDataAvailable"));
        }
        if avail == 0 {
            break;
        }
        let mut chunk = vec![0u8; avail as usize];
        let mut read: u32 = 0;
        let r_ok = unsafe {
            WinHttpReadData(
                req.0,
                chunk.as_mut_ptr() as *mut core::ffi::c_void,
                avail,
                &mut read,
            )
        };
        if r_ok == 0 {
            return Err(last_win32("WinHttpReadData"));
        }
        chunk.truncate(read as usize);
        response.extend_from_slice(&chunk);
    }

    Ok((status_code, response))
}

fn last_win32(op: &'static str) -> GameAuthError {
    let code = unsafe { windows_sys::Win32::Foundation::GetLastError() };
    GameAuthError::Win32 { op, code }
}

pub fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 3 / 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push('%');
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 0x0f) as usize] as char);
            }
        }
    }
    out
}

pub fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn url_encodes_reserved_chars() {
        assert_eq!(
            url_encode("https://example.com/?a=1&b=2"),
            "https%3A%2F%2Fexample.com%2F%3Fa%3D1%26b%3D2"
        );
    }

    #[test]
    fn extracts_authorization_code_variants() {
        assert_eq!(
            extract_authorization_code("abcdef1234567890").unwrap(),
            "abcdef1234567890"
        );
        let json = r#"{"redirectUrl":"https://localhost/launcher/authorized?code=xyz987654","authorizationCode":"xyz987654","exchangeCode":null,"sid":null}"#;
        assert_eq!(extract_authorization_code(json).unwrap(), "xyz987654");
        assert_eq!(
            extract_authorization_code("https://localhost/cb?foo=1&code=codeval99").unwrap(),
            "codeval99"
        );
        assert!(extract_authorization_code("   ").is_err());
        assert!(extract_authorization_code(r#"{"authorizationCode":null}"#).is_err());
    }

    #[test]
    fn session_debug_redacts_secrets() {
        let s = EpicOAuthSession {
            access_token: "eg1~SUPER_SECRET_ACCESS".to_string(),
            refresh_token: "eg1~SUPER_SECRET_REFRESH".to_string(),
            token_type: "bearer".to_string(),
            expires_at_ms: 1000,
            refresh_expires_at_ms: 2000,
            account_id: "1234567890abcdef".to_string(),
            display_name: Some("PlayerSecretName".to_string()),
        };
        let dbg = format!("{s:?}");
        assert!(!dbg.contains("SUPER_SECRET_ACCESS"));
        assert!(!dbg.contains("SUPER_SECRET_REFRESH"));
        assert!(!dbg.contains("PlayerSecretName"));
        assert!(!dbg.contains("1234567890abcdef"));
        assert!(dbg.contains("1234...cdef"));
    }
}
