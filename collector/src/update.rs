use ed25519_dalek::{Signature, VerifyingKey};
use sha2::{Digest, Sha256};

const DOMAIN: &[u8] = b"AmadeusCollector/windows-x64/group/v1\n";
const PUBLIC: &[u8; 32] = include_bytes!("release.pub");
const MAX: usize = 10 << 20;
struct Release {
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
fn verify(data: &[u8], key: &[u8; 32], current: &str) -> Option<Release> {
    let (signature, message) = data.split_at_checked(64)?;
    VerifyingKey::from_bytes(key)
        .ok()?
        .verify_strict(message, &Signature::from_slice(signature).ok()?)
        .ok()?;
    let payload = message.strip_prefix(DOMAIN)?;
    let (meta, hash) = payload.split_at_checked(payload.len().checked_sub(32)?)?;
    let (new, size) = std::str::from_utf8(meta).ok()?.split_once('\n')?;
    let size = size.parse().ok()?;
    if version(new)? <= version(current)? || !(1..=MAX).contains(&size) {
        return None;
    }
    Some(Release {
        size,
        hash: hash.try_into().ok()?,
    })
}
impl Release {
    fn matches(&self, data: &[u8]) -> bool {
        data.len() == self.size && data.starts_with(b"MZ") && Sha256::digest(data)[..] == self.hash
    }
}

#[cfg(windows)]
fn attempt(dir: &std::path::Path, channel: &str) -> std::io::Result<()> {
    use crate::https::Client;
    use std::{
        fs,
        io::{Error, Write},
        os::windows::{fs::OpenOptionsExt, process::CommandExt},
        process::{Command, Stdio},
    };
    let root = format!("/share/collector-{channel}");
    let data = Client::download(&format!("{root}/release.bin"), 512)?;
    let Some(release) = verify(&data, PUBLIC, env!("CARGO_PKG_VERSION")) else {
        return Ok(());
    };
    let setup = Client::download(&format!("{root}/AmadeusCollector.exe"), release.size)?;
    if !release.matches(&setup) {
        return Err(Error::other("update integrity"));
    }
    let file = dir.join("collector-update.exe");
    if file.try_exists()? {
        fs::remove_file(&file)?;
    }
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
    Command::new(&file)
        .arg("/S")
        .current_dir(dir)
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}

#[cfg(windows)]
pub fn schedule(dir: &std::path::Path) {
    use std::{thread, time::Duration};
    let Some(channel) = option_env!("AMADEUS_UPDATE_CHANNEL") else {
        return;
    };
    if channel.len() != 32
        || !channel.bytes().all(|b| b.is_ascii_hexdigit())
        || option_env!("AMADEUS_COLLECTOR_HOST") != Some("share.nyannyan.top")
    {
        return;
    }
    let dir = dir.to_owned();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(90));
        loop {
            if !dir.join("updates-off").exists() {
                let _ = std::fs::remove_file(dir.join("collector-update.exe"));
                let _ = attempt(&dir, channel);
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
        let rel = verify(&raw, &pk, "0.1.9").unwrap();
        assert!(rel.matches(data));
        assert!(!rel.matches(b"MZhack"));
        assert!(!rel.matches(b"MZ"));
        assert!(verify(&raw, PUBLIC, "0.1.9").is_none());
        for installed in ["0.1.10", "1.0.0", "broken"] {
            assert!(verify(&raw, &pk, installed).is_none());
        }
        raw[67] ^= 1;
        assert!(verify(&raw, &pk, "0.1.9").is_none());
        assert!(verify(&raw[..20], &pk, "0.1.9").is_none());
    }
    #[test]
    fn published_file() {
        if let Some(folder) = std::env::var_os("AMADEUS_VERIFY_RELEASE") {
            let path = std::path::PathBuf::from(folder);
            let raw = std::fs::read(path.join("release.bin")).unwrap();
            let file = std::fs::read(path.join("AmadeusCollector.exe")).unwrap();
            assert!(verify(&raw, PUBLIC, "0.1.5").unwrap().matches(&file));
            assert!(verify(&raw, PUBLIC, env!("CARGO_PKG_VERSION")).is_none());
        }
    }
}
