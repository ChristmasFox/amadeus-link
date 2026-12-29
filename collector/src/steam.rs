// The first range belongs to the legacy game catalog and remains stable.
const OFFSET: u32 = 1_000_000_000;
fn resolve<'a>(
    bits: &[u8],
    folder: &str,
    installs: impl Iterator<Item = (u32, &'a str)>,
) -> Option<u32> {
    let mut found = None;
    for (id, name) in installs {
        if id == 0
            || id >= 10_000_000
            || !folder.eq_ignore_ascii_case(name)
            || !bits
                .get((id / 8) as usize)
                .is_some_and(|v| v & (1 << (id % 8)) != 0)
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(OFFSET + id);
    }
    found
}
fn manifest(path: &std::path::Path) -> Option<(u32, String)> {
    let filename = path
        .file_name()?
        .to_str()?
        .strip_prefix("appmanifest_")?
        .strip_suffix(".acf")?;
    let id = filename.parse::<u32>().ok()?;
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 2_000_000 {
        return None;
    }
    let body = std::fs::read_to_string(path).ok()?;
    let data = keyvalues_parser::parse(body.trim_start_matches('\u{feff}'))
        .map(keyvalues_parser::Vdf::from)
        .ok()?;
    let obj = data.value.get_obj()?;
    let field = |key: &str| obj.get(key)?.first()?.get_str();
    if field("appid")?.parse::<u32>().ok()? != id {
        return None;
    }
    Some((id, field("installdir")?.to_owned()))
}

// The image path points to its own library. A global library list can be stale,
// and unrelated fields in appmanifest can vary between Steam client releases.
fn lookup(path: &std::path::Path, bits: &[u8]) -> Option<u32> {
    let common = path.ancestors().find(|dir| {
        dir.file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("common"))
            && dir
                .parent()
                .and_then(std::path::Path::file_name)
                .is_some_and(|s| s.eq_ignore_ascii_case("steamapps"))
    })?;
    let mut rest = path.strip_prefix(common).ok()?.iter();
    let folder = rest.next()?.to_str()?;
    rest.next()?;
    let installs: Vec<_> = std::fs::read_dir(common.parent()?)
        .ok()?
        .flatten()
        .filter_map(|f| manifest(&f.path()))
        .collect();
    resolve(
        bits,
        folder,
        installs.iter().map(|(id, dir)| (*id, dir.as_str())),
    )
}

fn unique_running(bits: &[u8], ids: impl Iterator<Item = u32>) -> Option<u32> {
    let mut games = ids.filter(|&id| {
        id > 0
            && id < 10_000_000
            && bits
                .get((id / 8) as usize)
                .is_some_and(|v| v & (1 << (id % 8)) != 0)
    });
    let id = games.next()?;
    games.next().is_none().then_some(id + OFFSET)
}
#[cfg(windows)]
pub(super) mod windows {
    use std::{
        ffi::OsString,
        os::windows::{
            ffi::OsStringExt,
            io::{AsRawHandle, FromRawHandle, OwnedHandle},
        },
        path::PathBuf,
        time::{Duration, Instant},
    };
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    static GAMES: std::sync::LazyLock<Vec<u8>> = std::sync::LazyLock::new(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| std::fs::read(p.with_file_name("steam.bin")).ok())
            .unwrap_or_default()
    });

    fn running() -> Option<u32> {
        let steam = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey(r"Software\Valve\Steam")
            .ok()?;
        let pid = steam
            .open_subkey("ActiveProcess")
            .ok()?
            .get_value::<u32, _>("pid")
            .ok()?;
        if pid == 0 || !image(pid)?.file_name()?.eq_ignore_ascii_case("steam.exe") {
            return None;
        }
        let apps = steam.open_subkey("Apps").ok()?;
        super::unique_running(
            &GAMES,
            apps.enum_keys().flatten().filter_map(|key| {
                let id = key.parse::<u32>().ok()?;
                let app = apps.open_subkey(&key).ok()?;
                (app.get_value::<u32, _>("Running").ok() == Some(1)).then_some(id)
            }),
        )
    }
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    fn image(pid: u32) -> Option<PathBuf> {
        let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            return None;
        }
        let process = unsafe { OwnedHandle::from_raw_handle(h) };
        let mut buf = [0u16; 4096];
        let mut len = buf.len() as u32;
        if unsafe {
            QueryFullProcessImageNameW(process.as_raw_handle(), 0, buf.as_mut_ptr(), &mut len)
        } == 0
        {
            return None;
        }
        Some(OsString::from_wide(&buf[..len as usize]).into())
    }
    #[derive(Default)]
    pub struct Cache {
        path: Option<(PathBuf, Instant, Option<u32>)>,
        active: Option<(Instant, Option<u32>)>,
    }
    impl Cache {
        pub fn running(&mut self) -> Option<u32> {
            if let Some((at, id)) = self.active
                && at.elapsed() < Duration::from_secs(5)
            {
                return id;
            }
            let id = running();
            self.active = Some((Instant::now(), id));
            id
        }
        pub fn running_image(&mut self, filename: &str) -> Option<u32> {
            let encoded = self.running()?;
            let app = RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey(format!(
                    r"Software\Valve\Steam\Apps\{}",
                    encoded - super::OFFSET
                ))
                .ok()?;
            let title = app.get_value::<String, _>("Name").ok()?;
            let stem = std::path::Path::new(filename).file_stem()?.to_str()?;
            (!title.is_empty() && title.eq_ignore_ascii_case(stem)).then_some(encoded)
        }
        pub fn game(&mut self, pid: u32) -> Option<u32> {
            let path = image(pid)?;
            if let Some((prev, at, result)) = &self.path
                && prev == &path
                && at.elapsed() < Duration::from_secs(if result.is_some() { 300 } else { 12 })
            {
                return *result;
            }
            let id = super::lookup(&path, &GAMES);
            self.path = Some((path, Instant::now(), id));
            id
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_executable_matches_installed_game_without_global_library_list() {
        let root =
            std::env::temp_dir().join(format!("collector-steam-test-{}", std::process::id()));
        let apps = root.join("steamapps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join("appmanifest_10.acf"),
            r#""AppState" { "appid" "10" "installdir" "My Game" }"#,
        )
        .unwrap();
        let resolve = |name: &str| lookup(&apps.join(name), &[0, 4]);
        assert_eq!(
            resolve("common/My Game/Binaries/Win64/demo.exe"),
            Some(OFFSET + 10)
        );
        assert_eq!(resolve("common/My Game Tool/demo.exe"), None);
        assert_eq!(resolve("workshop/My Game/demo.exe"), None);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn running_fallback_requires_one_recognized_game() {
        assert_eq!(unique_running(&[6], [1, 3].into_iter()), Some(OFFSET + 1));
        assert_eq!(unique_running(&[6], [1, 2].into_iter()), None);
        assert_eq!(unique_running(&[6], [0, 3].into_iter()), None);
    }
    #[test]
    fn game_only_unique_folder() {
        let apps = [(1, "Game"), (2, "Other Software"), (10, "Nested")];
        let test = |name| resolve(&[2, 4], name, apps.into_iter());
        assert_eq!(test("GAME"), Some(OFFSET + 1));
        assert_eq!(test("Other Software"), None);
        assert_eq!(test("Game2"), None);
        assert_eq!(test("Nested"), Some(OFFSET + 10));
        assert_eq!(
            resolve(&[6], "Game", [(1, "game"), (2, "Game")].into_iter()),
            None
        );
    }
}
