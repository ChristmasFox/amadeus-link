use super::{Game, listing, parse_manifest};
use std::{
    collections::BTreeSet,
    ffi::OsString,
    fs,
    os::windows::{
        ffi::OsStringExt,
        fs::MetadataExt,
        io::{FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Component, Path, PathBuf, Prefix},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND,
    Storage::FileSystem::{FILE_ATTRIBUTE_REPARSE_POINT, GetDriveTypeW},
    System::{RemoteDesktop::*, StationsAndDesktops::*, Threading::*},
    UI::WindowsAndMessaging::*,
};
use winreg::{RegKey, enums::HKEY_CURRENT_USER};

struct Entry {
    game: Game,
    path: PathBuf,
}
struct Catalog {
    reg: RegKey,
    root: PathBuf,
    games: Vec<Entry>,
}

fn local(path: &Path) -> Option<PathBuf> {
    let Component::Prefix(p) = path.components().next()? else {
        return None;
    };
    let Prefix::Disk(drive) = p.kind() else {
        return None;
    };
    if !path.is_absolute() {
        return None;
    }
    let root = [drive as u16, 58, 92, 0];
    // Only removable and fixed local drives, never UNC or mapped network shares.
    if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3) {
        return None;
    }
    path.canonicalize().ok()
}

fn read(path: &Path) -> Option<String> {
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file()
        || meta.len() > 2_000_000
        || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    {
        return None;
    }
    fs::read_to_string(path).ok()
}

fn running(reg: &RegKey, id: u32) -> bool {
    reg.open_subkey(format!(r"Apps\{id}"))
        .ok()
        .and_then(|app| app.get_value::<u32, _>("Running").ok())
        == Some(1)
}

fn entry(reg: &RegKey, path: &Path, index: &[u8]) -> Option<Entry> {
    let id = path
        .file_name()?
        .to_str()?
        .strip_prefix("appmanifest_")?
        .strip_suffix(".acf")?
        .parse::<u32>()
        .ok()?;
    if id == 0 || id >= 10_000_000 || index.get((id / 8) as usize)? & (1 << (id % 8)) == 0 {
        return None;
    }
    let game = parse_manifest(id, &read(path)?, running(reg, id))?;
    let common = path.parent()?.join("common").canonicalize().ok()?;
    let folder = common.join(&game.folder);
    let meta = folder.symlink_metadata().ok()?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return None;
    }
    let folder = folder.canonicalize().ok()?;
    (folder.parent()? == common).then_some(Entry { game, path: folder })
}

fn steam_client() -> Option<Catalog> {
    let reg = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Valve\Steam")
        .ok()?;
    let root = local(Path::new(&reg.get_value::<String, _>("SteamPath").ok()?))?;
    if !root.join("steam.exe").is_file() {
        return None;
    }
    Some(Catalog {
        reg,
        root,
        games: Vec::new(),
    })
}

fn catalog() -> Option<Catalog> {
    let Catalog { reg, root, .. } = steam_client()?;
    let mut libraries = BTreeSet::from([root.clone()]);
    if let Some(text) = read(&root.join("steamapps/libraryfolders.vdf"))
        && let Ok(vdf) = keyvalues_parser::parse(text.trim_start_matches('\u{feff}'))
            .map(keyvalues_parser::Vdf::from)
        && let Some(list) = vdf.value.get_obj()
    {
        for row in list.values().flatten() {
            if let Some(path) = row
                .get_obj()
                .and_then(|o| o.get("path")?.first()?.get_str())
                && let Some(dir) = local(Path::new(path))
            {
                libraries.insert(dir);
            }
        }
    }
    let bits = fs::read(std::env::current_exe().ok()?.with_file_name("steam.bin")).ok()?;
    if bits.is_empty() {
        return None;
    }
    let mut games = Vec::new();
    for dir in libraries {
        let Ok(files) = fs::read_dir(dir.join("steamapps")) else {
            continue;
        };
        games.extend(
            files
                .flatten()
                .filter_map(|f| entry(&reg, &f.path(), &bits)),
        );
    }
    games.sort_by_key(|e| (e.game.state == "installed", e.game.id));
    Some(Catalog { reg, root, games })
}

fn single(cat: &Catalog, id: u32) -> Result<&Entry, &'static str> {
    let mut found = cat.games.iter().filter(|e| e.game.id == id);
    let first = found.next().ok_or("not_installed")?;
    if found.next().is_some()
        || cat
            .games
            .iter()
            .any(|e| e.game.id != id && e.path == first.path)
    {
        return Err("ambiguous");
    }
    Ok(first)
}

pub fn installed(app_id: u32) -> bool {
    catalog().is_some_and(|cat| single(&cat, app_id).is_ok())
}

fn image(pid: u32) -> Option<PathBuf> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return None;
    }
    let _guard = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut buf = [0u16; 4096];
    let mut len = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) } == 0 {
        return None;
    }
    local(Path::new(&OsString::from_wide(&buf[..len as usize])))
}
fn session(pid: u32) -> Option<u32> {
    let mut sid = 0;
    (unsafe { ProcessIdToSessionId(pid, &mut sid) } != 0 && sid != 0).then_some(sid)
}

fn desktop() -> bool {
    unsafe {
        if session(std::process::id()) != Some(WTSGetActiveConsoleSessionId()) {
            return false;
        }
        let handle = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if handle.is_null() {
            return false;
        }
        let mut name = [0u16; 256];
        let mut bytes = 0;
        let ok =
            GetUserObjectInformationW(handle, UOI_NAME, name.as_mut_ptr().cast(), 512, &mut bytes);
        CloseDesktop(handle);
        ok != 0
            && String::from_utf16_lossy(name.split(|&n| n == 0).next().unwrap_or_default())
                .eq_ignore_ascii_case("Default")
    }
}
fn ready(cat: &Catalog, start: Instant) -> Result<(), &'static str> {
    if start.elapsed() >= Duration::from_secs(10) {
        return Err("timeout");
    }
    if !desktop() {
        return Err("locked");
    }
    let active = cat
        .reg
        .open_subkey("ActiveProcess")
        .map_err(|_| "steam_starting")?;
    let pid = active
        .get_value::<u32, _>("pid")
        .map_err(|_| "steam_starting")?;
    let exe = cat
        .root
        .join("steam.exe")
        .canonicalize()
        .map_err(|_| "steam_starting")?;
    if session(pid) != session(std::process::id()) || image(pid).as_ref() != Some(&exe) {
        return Err("steam_starting");
    }
    if active.get_value::<u32, _>("ActiveUser").unwrap_or_default() == 0 {
        return Err("steam_login");
    }
    Ok(())
}

fn owner(hwnd: HWND) -> Option<u32> {
    let mut pid = 0;
    unsafe {
        (IsWindowVisible(hwnd) != 0
            && GetWindow(hwnd, GW_OWNER).is_null()
            && GetWindowThreadProcessId(hwnd, &mut pid) != 0)
            .then_some(pid)
    }
}
fn close(cat: &Catalog, entry: &Entry) -> Result<&'static str, &'static str> {
    if !running(&cat.reg, entry.game.id) {
        return Err("not_running");
    }
    unsafe extern "system" fn collect(hwnd: HWND, ptr: isize) -> i32 {
        // EnumWindows is synchronous. Its parameter is the stack-owned list below.
        unsafe { (*(ptr as *mut Vec<HWND>)).push(hwnd) };
        1
    }
    let mut windows: Vec<HWND> = Vec::new();
    if unsafe { EnumWindows(Some(collect), (&mut windows as *mut Vec<HWND>) as isize) } == 0 {
        return Err("no_window");
    }
    let mut matches = windows.into_iter().filter_map(|hwnd| {
        let pid = owner(hwnd)?;
        let path = image(pid)?;
        path.starts_with(&entry.path).then_some((hwnd, pid, path))
    });
    let (hwnd, pid, path) = matches.next().ok_or("no_window")?;
    if matches.next().is_some() {
        return Err("ambiguous");
    }
    if !desktop() {
        return Err("locked");
    }
    if !running(&cat.reg, entry.game.id)
        || image(pid) != Some(path)
        || owner(hwnd) != Some(pid)
        || unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) } == 0
    {
        return Err("no_window");
    }
    Ok("close_requested")
}

// Nothing from the message or the manifest is evaluated as program text.
fn download(cat: &Catalog, entry: &Entry, start: Instant) -> Option<&'static str> {
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0
        || len >= buf.len()
        || cat
            .games
            .iter()
            .filter(|e| e.game.title == entry.game.title)
            .count()
            != 1
    {
        return None;
    }
    let dir = PathBuf::from(OsString::from_wide(&buf[..len]));
    let root = cat.root.to_str()?.strip_prefix(r"\\?\")?;
    ready(cat, start).ok()?;
    let mut child = Command::new(dir.join(r"WindowsPowerShell\v1.0\powershell.exe"))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("download.ps1"),
        ])
        .env("AMADEUS_GAME_ROOT", root)
        .env("AMADEUS_GAME_TITLE", &entry.game.title)
        .current_dir(&dir)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return status.success().then_some("update_requested"),
            Ok(None) if start.elapsed() < Duration::from_secs(12) && desktop() => {
                std::thread::sleep(Duration::from_millis(120))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

fn submit(
    cat: &Catalog,
    action: &str,
    id: u32,
    start: Instant,
) -> Result<&'static str, &'static str> {
    let entry = single(cat, id)?;
    if action == "close" {
        return close(cat, entry);
    }
    ready(cat, start)?;
    let mut cmd = Command::new(cat.root.join("steam.exe"));
    cmd.current_dir(&cat.root)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match (action, entry.game.state) {
        ("launch", "installed") => {
            cmd.arg("-applaunch")
                .arg(id.to_string())
                .spawn()
                .map_err(|_| "launch_failed")?;
            Ok("launch_requested")
        }
        ("update", "update_required") => {
            cmd.arg("steam://open/downloads")
                .spawn()
                .map_err(|_| "update_failed")?;
            Ok(download(cat, entry, start).unwrap_or("manual_update"))
        }
        ("update", "installed") => Ok("no_update_pending"),
        ("launch" | "update", state) => Ok(state),
        _ => Err("declined"),
    }
}

pub fn execute(action: &str, app_id: u32) -> (String, String) {
    let start = Instant::now();
    if action == "steam_status" && app_id == 0 {
        let status = match steam_client() {
            Some(cat) => ready(&cat, start).map_or_else(|e| e, |_| "ready"),
            None => "steam_unavailable",
        };
        return (status.into(), String::new());
    }
    let Some(cat) = catalog() else {
        return ("steam_unavailable".into(), String::new());
    };
    if action == "library" {
        return listing(
            cat.games
                .iter()
                .filter(|e| app_id == 0 || e.game.id == app_id)
                .map(|e| &e.game),
        );
    }
    let status = submit(&cat, action, app_id, start).unwrap_or_else(|e| e);
    (status.into(), String::new())
}

pub fn overview(library: bool) -> serde_json::Value {
    let source = if library { catalog() } else { steam_client() };
    let Some(cat) = source else {
        return serde_json::json!({"steam":"不可用","games":[]});
    };
    let status = match ready(&cat, Instant::now()) {
        Ok(()) => "已登录",
        Err("steam_login") => "等待登录",
        Err("locked") => "桌面锁定",
        _ => "未就绪",
    };
    let games: Vec<_>=cat.games.iter().map(|e|serde_json::json!({
        "name":e.game.title,"state":e.game.state,"done":e.game.downloaded,"size":e.game.total
    })).collect();
    serde_json::json!({"steam":status,"games":games})
}

// Report only the presence of LeiGod in the interactive session. No OCR,
// foreground automation or log scanning when the user just opens the panel.
pub fn booster_state() -> &'static str {
    use windows_sys::Win32::{Foundation::INVALID_HANDLE_VALUE, System::Diagnostics::ToolHelp::*};
    let raw = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if raw == INVALID_HANDLE_VALUE {
        return "未确认";
    }
    let _snapshot = unsafe { OwnedHandle::from_raw_handle(raw) };
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut ok = unsafe { Process32FirstW(raw, &mut entry) };

    let Some(sid) = session(std::process::id()) else {
        return "未确认";
    };
    while ok != 0 {
        let name = entry
            .szExeFile
            .split(|n| *n == 0)
            .next()
            .unwrap_or_default();
        if name.len() == "leigod.exe".len()
            && String::from_utf16_lossy(name).eq_ignore_ascii_case("leigod.exe")
            && session(entry.th32ProcessID) == Some(sid)
        {
            return "运行中";
        }
        ok = unsafe { Process32NextW(raw, &mut entry) };
    }
    "未启动"
}
