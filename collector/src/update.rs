use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

const DOMAIN: &[u8] = b"AmadeusCollector/windows-x64/group/v1\n";
const PUBLIC: &[u8; 32] = include_bytes!("release.pub");
const MAX: usize = 10 << 20;
struct Release {
    number: String,
    size: usize,
    hash: [u8; 32],
}
fn version(s: &str) -> Option<[u32; 3]> {
    let parts: Vec<_> = s
        .split('.')
        .map(|n| n.parse::<u32>())
        .collect::<Result<_, _>>()
        .ok()?;
    parts.try_into().ok()
}
fn signed(data: &[u8], key: &[u8; 32]) -> Option<Release> {
    let (signature, message) = data.split_at_checked(64)?;
    VerifyingKey::from_bytes(key)
        .ok()?
        .verify_strict(message, &Signature::from_slice(signature).ok()?)
        .ok()?;
    let payload = message.strip_prefix(DOMAIN)?;
    let (meta, hash) = payload.split_at_checked(payload.len().checked_sub(32)?)?;
    let (new, size) = std::str::from_utf8(meta).ok()?.split_once('\n')?;
    let size = size.parse().ok()?;
    version(new)?;
    if !(1..=MAX).contains(&size) {
        return None;
    }
    Some(Release {
        number: new.to_owned(),
        size,
        hash: hash.try_into().ok()?,
    })
}
fn verify(data: &[u8], key: &[u8; 32], current: &str) -> std::io::Result<Option<Release>> {
    let invalid = || std::io::Error::other("invalid release");
    let release = signed(data, key).ok_or_else(invalid)?;
    let newer =
        version(&release.number).ok_or_else(invalid)? > version(current).ok_or_else(invalid)?;
    Ok(newer.then_some(release))
}
impl Release {
    fn matches(&self, data: &[u8]) -> bool {
        data.len() == self.size && data.starts_with(b"MZ") && Sha256::digest(data)[..] == self.hash
    }
}

#[cfg(windows)]
pub enum Outcome {
    Current,
    Cancelled,
    Started,
}

#[cfg(windows)]
pub fn attempt(
    dir: &std::path::Path,
    approve: impl FnOnce(&str) -> bool,
) -> std::io::Result<Outcome> {
    use crate::https::Client;
    use std::{
        fs,
        io::{Error, Write},
        os::windows::{fs::OpenOptionsExt, process::CommandExt},
        process::{Command, Stdio},
    };
    let channel = channel().ok_or_else(|| Error::other("missing channel"))?;
    let _update = crate::app::lock(&dir.join("update.lock"))?;
    let stamp = dir.join("update-state");
    let mark = |value: &str| {
        let _ = fs::write(&stamp, value);
    };
    let file = dir.join("collector-update.exe");
    if file.try_exists()? {
        fs::remove_file(&file)?;
    }
    let root = format!("/share/collector-{channel}");
    mark("checking");
    let data =
        Client::download(&format!("{root}/release.bin"), 512).inspect_err(|_| mark("network"))?;
    let Some(release) =
        verify(&data, PUBLIC, env!("CARGO_PKG_VERSION")).inspect_err(|_| mark("invalid"))?
    else {
        mark("current");
        return Ok(Outcome::Current);
    };
    if !approve(&release.number) {
        mark("cancelled");
        return Ok(Outcome::Cancelled);
    }
    mark("download");
    let setup = Client::download(&format!("{root}/AmadeusCollector.exe"), release.size)
        .inspect_err(|_| mark("download_failed"))?;
    if !release.matches(&setup) {
        mark("invalid");
        return Err(Error::other("update integrity"));
    }
    mark("write_failed");
    let mut out = fs::File::create_new(&file)?;
    out.write_all(&setup)?;
    out.sync_all()?;
    drop(out);
    // Deny sharing for writes or deletes between the final verification and process creation.
    let _guard = fs::File::options().read(true).share_mode(1).open(&file)?;
    if !release.matches(&fs::read(&file)?)
        || dir.join("stop").exists()
        || !dir.join("device.dpapi").is_file()
    {
        return Err(Error::other("update cancelled"));
    }
    fs::write(&stamp, &release.number)?;
    Command::new(&file)
        .arg("/S")
        .current_dir(dir)
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .inspect_err(|_| mark("install_failed"))?;
    Ok(Outcome::Started)
}

#[cfg(windows)]
fn channel() -> Option<&'static str> {
    let channel = option_env!("AMADEUS_UPDATE_CHANNEL")?;
    (channel.len() == 32
        && channel.bytes().all(|b| b.is_ascii_hexdigit())
        && option_env!("AMADEUS_COLLECTOR_HOST") == Some("share.nyannyan.top"))
    .then_some(channel)
}

#[cfg(any(test, windows))]
fn decode_update(value: &str, age: u64) -> usize {
    match value {
        "checking" if age <= 120 => 1,
        "current" => 2,
        "checking" | "network" => 3,
        "invalid" => 4,
        "download" if age <= 180 => 5,
        "download" | "download_failed" => 6,
        "write_failed" => 7,
        "install_failed" => 8,
        "cancelled" => 9,
        v if version(v).is_some() => {
            if v == env!("CARGO_PKG_VERSION") {
                10
            } else if age <= 180 {
                11
            } else {
                12
            }
        }
        _ => 0,
    }
}

#[cfg(windows)]
pub fn status(dir: &std::path::Path) -> usize {
    let path = dir.join("update-state");
    let value = std::fs::read_to_string(&path).unwrap_or_default();
    let age = path
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map_or(0, |t| t.as_secs());
    if dir.join("updates-off").is_file() {
        13
    } else {
        decode_update(&value, age)
    }
}

#[cfg(windows)]
pub fn schedule(dir: &std::path::Path) {
    use std::{thread, time::Duration};
    if channel().is_none() {
        return;
    }
    let dir = dir.to_owned();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(90));
        loop {
            if !dir.join("updates-off").exists() {
                let _ = attempt(&dir, |_| true);
            }
            thread::sleep(Duration::from_secs(6 * 3600));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};
    #[test]
    fn signature_product_upgrade_and_hash() {
        let key = SigningKey::from_bytes(&[7; 32]);
        let pk = key.verifying_key().to_bytes();
        let data = b"MZdemo";
        let msg = [DOMAIN, b"0.1.10\n6", Sha256::digest(data).as_ref()].concat();
        let mut raw = [key.sign(&msg).to_bytes().as_slice(), &msg].concat();
        let rel = verify(&raw, &pk, "0.1.9").unwrap().unwrap();
        assert_eq!(rel.number, "0.1.10");
        assert!(rel.matches(data));
        assert!(!rel.matches(b"MZhack"));
        assert!(!rel.matches(b"MZ"));
        assert!(verify(&raw, PUBLIC, "0.1.9").is_err());
        for installed in ["0.1.10", "1.0.0"] {
            assert!(verify(&raw, &pk, installed).unwrap().is_none());
        }
        assert!(verify(&raw, &pk, "broken").is_err());
        raw[67] ^= 1;
        assert!(verify(&raw, &pk, "0.1.9").is_err());
        assert!(verify(&raw[..20], &pk, "0.1.9").is_err());
    }
    #[test]
    fn pending_is_not_success_until_version_matches() {
        assert_eq!(decode_update("99.0.0", 1), 11);
        assert_eq!(decode_update("99.0.0", 181), 12);
        assert_eq!(decode_update(env!("CARGO_PKG_VERSION"), 1), 10);
        assert_eq!(decode_update("invalid", 1), 4);
    }
    #[test]
    fn published_file() {
        if let Some(folder) = std::env::var_os("AMADEUS_VERIFY_RELEASE") {
            let path = std::path::PathBuf::from(folder);
            let raw = std::fs::read(path.join("release.bin")).unwrap();
            let file = std::fs::read(path.join("AmadeusCollector.exe")).unwrap();
            assert!(
                verify(&raw, PUBLIC, "0.1.5")
                    .unwrap()
                    .unwrap()
                    .matches(&file)
            );
            assert!(
                verify(&raw, PUBLIC, env!("CARGO_PKG_VERSION"))
                    .unwrap()
                    .is_none()
            );
        }
    }
}
