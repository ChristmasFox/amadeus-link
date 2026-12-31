// One hybrid Windows shutdown, never an arbitrary executable or argument.
use serde_json::Value;

pub(crate) fn hex64(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

pub fn validate<'a>(data: &'a Value, nonce: &str, now: u64) -> Option<(&'a str, &'a str)> {
    let job = data.as_object()?;
    let id = job.get("id")?.as_str()?;
    let adapter = job.get("adapter")?.as_str()?;
    let expires = job.get("expires")?.as_u64()?;
    (job.len() == 4
        && hex64(id)
        && hex64(adapter)
        && hex64(nonce)
        && job.get("nonce")?.as_str()? == nonce
        && expires > now
        && expires - now <= 16)
        .then_some((id, adapter))
}

#[cfg(windows)]
pub fn nonce() -> Option<String> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    let mut bytes = [0u8; 32];
    if unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            bytes.as_mut_ptr(),
            32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    } != 0
    {
        return None;
    }
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(windows)]
fn matches_adapter(expected: &str) -> bool {
    use sha2::{Digest, Sha256};
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    let mut table = std::ptr::null_mut();
    if unsafe { GetIfTable2(&mut table) } != 0 || table.is_null() {
        return false;
    }
    // GetIfTable2 allocates the table and NumEntries contiguous interface rows.
    unsafe {
        let rows = std::slice::from_raw_parts(
            std::ptr::addr_of!((*table).Table).cast::<MIB_IF_ROW2>(),
            (*table).NumEntries as usize,
        );
        let matched = rows.iter().any(|row| {
            row.PhysicalAddressLength == 6
                && format!("{:x}", Sha256::digest(&row.PhysicalAddress[..6])) == expected
        });
        FreeMibTable(table.cast());
        matched
    }
}

#[cfg(any(windows, test))]
const SHUTDOWN_ARGS: [&str; 4] = ["/s", "/hybrid", "/t", "0"];

#[cfg(windows)]
pub fn request(adapter: Option<&str>) -> bool {
    use std::{
        os::windows::process::CommandExt,
        path::PathBuf,
        process::{Command, Stdio},
    };
    use windows_sys::Win32::System::{
        SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW,
    };
    if adapter.is_some_and(|value| !matches_adapter(value)) {
        return false;
    }
    let mut buf = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 || len >= buf.len() {
        return false;
    }
    let Ok(dir) = String::from_utf16(&buf[..len]) else {
        return false;
    };
    let path = PathBuf::from(dir).join("shutdown.exe");
    path.is_absolute()
        && Command::new(path)
            .args(SHUTDOWN_ARGS)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn immediate_hybrid_shutdown_without_force() {
        assert_eq!(SHUTDOWN_ARGS, ["/s", "/hybrid", "/t", "0"]);
    }

    #[test]
    fn only_fresh_matching_reply() {
        let nonce = "a".repeat(64);
        let mut job = serde_json::json!({"id":"b".repeat(64),"nonce":nonce,"adapter":"c".repeat(64),"expires":115});
        assert!(validate(&job, &nonce, 100).is_some());
        assert!(validate(&job, &nonce, 115).is_none());
        assert!(validate(&job, &nonce, 90).is_none());
        assert!(validate(&job, &"e".repeat(64), 100).is_none());
        job["args"] = serde_json::json!(["/f"]);
        assert!(validate(&job, &nonce, 100).is_none());
    }
}
