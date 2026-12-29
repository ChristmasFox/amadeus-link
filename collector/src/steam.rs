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
fn lookup(
    path: &std::path::Path,
    source: impl FnOnce() -> Option<(steamlocate::SteamDir, Vec<u8>)>,
) -> Option<u32> {
    let common = path.ancestors().find(|dir| {
        dir.file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("common"))
            && dir
                .parent()
                .and_then(std::path::Path::file_name)
                .is_some_and(|s| s.eq_ignore_ascii_case("steamapps"))
    })?;
    let folder = path.strip_prefix(common).ok()?.iter().next()?.to_str()?;
    let (steam, bits) = source()?;
    let root = common.parent()?.parent()?.canonicalize().ok()?;

    let library = steam
        .libraries()
        .ok()?
        .flatten()
        .find(|l| l.path().canonicalize().ok().as_ref() == Some(&root))?;
    let apps: Vec<_> = library.apps().flatten().collect();
    resolve(
        &bits,
        folder,
        apps.iter().map(|a| (a.app_id, a.install_dir.as_str())),
    )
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
    use steamlocate::SteamDir;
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
    pub struct Cache(Option<(PathBuf, Instant, Option<u32>)>);
    impl Cache {
        pub fn game(&mut self, pid: u32) -> Option<u32> {
            let path = image(pid)?;
            if let Some((prev, at, result)) = &self.0
                && prev == &path
                && at.elapsed() < Duration::from_secs(300)
            {
                return *result;
            }
            let id = super::lookup(&path, || {
                Some((
                    SteamDir::locate().ok()?,
                    std::fs::read(std::env::current_exe().ok()?.with_file_name("steam.bin"))
                        .ok()?,
                ))
            });
            self.0 = Some((path, Instant::now(), id));
            id
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_executable_matches_only_installed_game_in_registered_library() {
        let root =
            std::env::temp_dir().join(format!("collector-steam-test-{}", std::process::id()));
        let apps = root.join("steamapps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join("libraryfolders.vdf"),
            format!(
                r#""libraryfolders" {{ "0" {{ "path" "{}" }} }}"#,
                root.display().to_string().replace('\\', "/")
            ),
        )
        .unwrap();
        std::fs::write(
            apps.join("appmanifest_10.acf"),
            r#""AppState" { "appid" "10" "installdir" "My Game" }"#,
        )
        .unwrap();
        let resolve = |name: &str| {
            lookup(&apps.join(name), || {
                Some((steamlocate::SteamDir::from_dir(&root).ok()?, vec![0, 4]))
            })
        };
        assert_eq!(
            resolve("common/My Game/Binaries/Win64/demo.exe"),
            Some(OFFSET + 10)
        );
        assert_eq!(resolve("common/My Game Tool/demo.exe"), None);
        assert_eq!(resolve("workshop/My Game/demo.exe"), None);
        std::fs::remove_dir_all(root).unwrap();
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
