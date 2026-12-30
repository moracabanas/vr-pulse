use std::env;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::ptr;
use vr_pulse_core::error::DomainError;
use vr_pulse_core::updater::{
    RELEASE_PUBLIC_KEY_HEX, UpdateAvailability, UpdateManifest, evaluate_signed_manifest,
    latest_manifest_url, latest_signature_url, verify_sha256,
};
use windows::Win32::Networking::WinHttp::{
    URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_FLAG_SECURE,
    WINHTTP_INTERNET_SCHEME, WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS,
    WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    WinHttpCloseHandle, WinHttpConnect, WinHttpCrackUrl, WinHttpOpen, WinHttpOpenRequest,
    WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption,
};
use windows::core::{PCWSTR, PWSTR, w};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_MANIFEST_BYTES: usize = 256 * 1024;
const MAX_INSTALLER_BYTES: usize = 64 * 1024 * 1024;

struct WinHttpGuard(*mut core::ffi::c_void);

impl Drop for WinHttpGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }
}

fn to_wide_null(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

struct ParsedUrl {
    host: String,
    path: String,
    port: u16,
    is_https: bool,
}

fn parse_url(url: &str) -> Result<ParsedUrl, DomainError> {
    let wide = to_wide_null(url);
    let mut host_buf = vec![0u16; 256];
    let mut path_buf = vec![0u16; 2048];
    let mut comps = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: PWSTR(host_buf.as_mut_ptr()),
        dwHostNameLength: host_buf.len() as u32,
        lpszUrlPath: PWSTR(path_buf.as_mut_ptr()),
        dwUrlPathLength: path_buf.len() as u32,
        ..Default::default()
    };
    unsafe { WinHttpCrackUrl(&wide[..wide.len().saturating_sub(1)], 0, &mut comps) }
        .map_err(|err| DomainError::Update(format!("WinHttpCrackUrl failed: {err}")))?;
    let host_len = comps.dwHostNameLength as usize;
    let path_len = comps.dwUrlPathLength as usize;
    let host = String::from_utf16_lossy(
        host_buf
            .get(..host_len)
            .ok_or_else(|| DomainError::Update("invalid host slice".to_owned()))?,
    );
    let path = String::from_utf16_lossy(
        path_buf
            .get(..path_len)
            .ok_or_else(|| DomainError::Update("invalid path slice".to_owned()))?,
    );
    let is_https = comps.nScheme == WINHTTP_INTERNET_SCHEME(2);
    Ok(ParsedUrl {
        host,
        path,
        port: comps.nPort,
        is_https,
    })
}

pub fn http_get_bytes<F>(
    url: &str,
    max_bytes: usize,
    mut on_progress: F,
) -> Result<Vec<u8>, DomainError>
where
    F: FnMut(u64, u64),
{
    let parsed = parse_url(url)?;
    if !parsed.is_https {
        return Err(DomainError::Update(
            "only HTTPS downloads are permitted".to_owned(),
        ));
    }

    let session = unsafe {
        WinHttpOpen(
            w!("vr-pulse/0.1"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        )
    };
    if session.is_null() {
        return Err(DomainError::Update("WinHttpOpen failed".to_owned()));
    }
    let session_guard = WinHttpGuard(session);

    let host_w = to_wide_null(&parsed.host);
    let conn = unsafe { WinHttpConnect(session_guard.0, PCWSTR(host_w.as_ptr()), parsed.port, 0) };
    if conn.is_null() {
        return Err(DomainError::Update("WinHttpConnect failed".to_owned()));
    }
    let conn_guard = WinHttpGuard(conn);

    let path_w = to_wide_null(&parsed.path);
    let req = unsafe {
        WinHttpOpenRequest(
            conn_guard.0,
            w!("GET"),
            PCWSTR(path_w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            ptr::null(),
            WINHTTP_FLAG_SECURE,
        )
    };
    if req.is_null() {
        return Err(DomainError::Update("WinHttpOpenRequest failed".to_owned()));
    }
    let req_guard = WinHttpGuard(req);

    let policy = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS.to_ne_bytes();
    let _ = unsafe {
        WinHttpSetOption(
            Some(req_guard.0),
            WINHTTP_OPTION_REDIRECT_POLICY,
            Some(&policy),
        )
    };

    unsafe { WinHttpSendRequest(req_guard.0, None, None, 0, 0, 0) }
        .map_err(|err| DomainError::Update(format!("WinHttpSendRequest failed: {err}")))?;
    unsafe { WinHttpReceiveResponse(req_guard.0, ptr::null_mut()) }
        .map_err(|err| DomainError::Update(format!("WinHttpReceiveResponse failed: {err}")))?;

    let mut status_code = 0u32;
    let mut status_len = std::mem::size_of::<u32>() as u32;
    unsafe {
        WinHttpQueryHeaders(
            req_guard.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(ptr::addr_of_mut!(status_code).cast()),
            &mut status_len,
            ptr::null_mut(),
        )
    }
    .map_err(|err| DomainError::Update(format!("WinHttpQueryHeaders status failed: {err}")))?;
    if status_code != 200 {
        return Err(DomainError::Update(format!(
            "HTTP {status_code} downloading {url}"
        )));
    }

    let mut content_len = 0u32;
    let mut cl_size = std::mem::size_of::<u32>() as u32;
    let total_bytes = if unsafe {
        WinHttpQueryHeaders(
            req_guard.0,
            WINHTTP_QUERY_CONTENT_LENGTH | WINHTTP_QUERY_FLAG_NUMBER,
            PCWSTR::null(),
            Some(ptr::addr_of_mut!(content_len).cast()),
            &mut cl_size,
            ptr::null_mut(),
        )
    }
    .is_ok()
    {
        u64::from(content_len)
    } else {
        0u64
    };

    let mut output = Vec::new();
    let mut buf = vec![0u8; 32 * 1024];
    loop {
        let mut available = 0u32;
        unsafe { WinHttpQueryDataAvailable(req_guard.0, &mut available) }.map_err(|err| {
            DomainError::Update(format!("WinHttpQueryDataAvailable failed: {err}"))
        })?;
        if available == 0 {
            break;
        }
        let to_read = (available as usize).min(buf.len());
        let mut read = 0u32;
        unsafe {
            WinHttpReadData(
                req_guard.0,
                buf.as_mut_ptr().cast(),
                to_read as u32,
                &mut read,
            )
        }
        .map_err(|err| DomainError::Update(format!("WinHttpReadData failed: {err}")))?;
        if read == 0 {
            break;
        }
        if output.len().saturating_add(read as usize) > max_bytes {
            return Err(DomainError::Update(
                "download exceeded size limit".to_owned(),
            ));
        }
        if let Some(chunk) = buf.get(..read as usize) {
            output.extend_from_slice(chunk);
        }
        on_progress(output.len() as u64, total_bytes);
    }

    Ok(output)
}

pub fn check_github_update(current_version: &str) -> Result<UpdateAvailability, DomainError> {
    let manifest_bytes = http_get_bytes(&latest_manifest_url(), MAX_MANIFEST_BYTES, |_, _| {})?;
    let sig_bytes = http_get_bytes(&latest_signature_url(), 4096, |_, _| {})?;
    let sig_str = String::from_utf8(sig_bytes)
        .map_err(|err| DomainError::Update(format!("invalid utf-8 signature: {err}")))?;
    evaluate_signed_manifest(
        current_version,
        &manifest_bytes,
        &sig_str,
        RELEASE_PUBLIC_KEY_HEX,
    )
}

pub fn download_and_verify_installer<F>(
    manifest: &UpdateManifest,
    on_progress: F,
) -> Result<PathBuf, DomainError>
where
    F: FnMut(u64, u64),
{
    let bytes = http_get_bytes(&manifest.installer_url, MAX_INSTALLER_BYTES, on_progress)?;
    verify_sha256(&bytes, &manifest.installer_sha256)?;
    let safe_ver: String = manifest
        .version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
        .collect();
    let dest = env::temp_dir().join(format!("vr-pulse-setup-{safe_ver}.exe"));
    fs::write(&dest, &bytes)
        .map_err(|err| DomainError::Update(format!("failed writing installer: {err}")))?;
    Ok(dest)
}

pub fn launch_silent_installer_upgrade(installer_path: &PathBuf) -> Result<(), DomainError> {
    Command::new(installer_path)
        .args([
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/CLOSEAPPLICATIONS",
            "/RESTARTAPPLICATIONS",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|err| DomainError::Update(format!("failed starting installer: {err}")))?;
    Ok(())
}
