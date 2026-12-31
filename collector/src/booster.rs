//! Signed, locally installed LeiGod only. The desktop helper never receives shell
//! arguments from chat. Nothing from its log, screenshots or OCR leaves this PC.

// The helper returns a numeric exit status only. A cold-started Electron
// client can outlive the worker and would keep a redirected pipe open.
const RESULTS: &[&str] = &[
    "client_not_running",
    "client_starting",
    "client_running",
    "accelerated",
    "other_game",
    "not_accelerated",
    "paused",
    "game_running",
    "detail_requested",
    "ambiguous_game",
    "reset_unconfirmed",
    "no_matching_title",
    "target_not_confirmed",
    "locked",
    "unsafe_or_changed",
    "needs_attention",
    "obstructed",
    "unsupported",
    "not_installed",
    "declined",
    "capture_failed",
    "timer_missing",
    "title_unverified",
    "timer_unreadable",
    "timer_unstable",
    "window_unavailable",
    "no_session_evidence",
    "status_unavailable",
    "booster_exited",
    "paused_exit_unconfirmed",
    "already_paused",
    "pause_required",
];

fn mode(action: &str, app_id: u32) -> Option<&'static str> {
    match action {
        "boost_open" => Some("open"),
        "boost_status" => Some("status"),
        "boost_pause" => Some("pause"),
        "boost_exit" => Some("exit"),
        "boost_start" if app_id > 0 => Some("start"),
        _ => None,
    }
}

fn report(mode: &str, code: &str) -> (String, String) {
    let detail = match code {
        "capture_failed" => "无法读取雷神窗口画面",
        "timer_missing" => "未找到详情页的红色加速计时器",
        "title_unverified" => "未能核实雷神当前游戏名称",
        "timer_unreadable" => "未能读清游戏加速计时",
        "timer_unstable" => "未能确认游戏计时持续递增",
        "window_unavailable" => "请展开雷神并停留在目标游戏加速详情页后复查",
        "no_session_evidence" => "雷神运行中，当前会话缺少有效加速记录",
        "status_unavailable" => "无法核实雷神进程或读取本机状态",
        "declined" => "未同意本次雷神操作",
        "client_not_running" => "雷神未运行",
        "client_starting" => "正在启动雷神，尚未确认登录或加速",
        "client_running" => "雷神进程已运行",
        "accelerated" => "已确认本次雷神会话正在加速，时长可能持续消耗",
        "other_game" => "当前正在加速其他游戏",
        "not_accelerated" => "未在加速，计时状态需单独核实",
        "paused" if mode == "pause" => "雷神界面已恢复开启时长，日志确认停止加速",
        "already_paused" if mode == "pause" => "雷神时长已经暂停",
        "pause_required" => "未确认时长暂停，保留雷神客户端",
        "booster_exited" if mode == "exit" => "已确认时长暂停且雷神已退出",
        "paused_exit_unconfirmed" if mode == "exit" => "已确认时长暂停，雷神退出未确认",
        "game_running" => "仍有游戏正在运行",
        "detail_requested" if mode == "open" => "雷神已接收打开游戏详情的请求",
        "ambiguous_game" => "雷神目录有多个匹配项，未能确定当前地区的游戏",
        "reset_unconfirmed" if mode == "start" => {
            "已加速，未确认清除自动加速参数，请在暂停后核对计时"
        }
        "no_matching_title" => "雷神目录未匹配该游戏",
        "target_not_confirmed" => "未确认当前加速目标，未暂停",
        "locked" => "桌面不可用",
        "unsafe_or_changed" | "needs_attention" | "obstructed" => {
            "请在本机检查雷神窗口、登录和计时状态"
        }
        "unsupported" => "当前雷神安装或版本不受支持",
        "not_installed" => "未确认 Steam 已安装该游戏",
        _ => {
            return (
                "unconfirmed".into(),
                "未确认结果，请本人检查雷神计时，勿自动重复操作".into(),
            );
        }
    };
    (code.into(), detail.into())
}

fn result(code: u32) -> Option<&'static str> {
    RESULTS.get(code.checked_sub(100)? as usize).copied()
}

// Mirror LogCode in control.ps1. No helper output is interpolated into the receipt.
fn log_detail(byte: u8) -> Option<String> {
    if byte == 0 {
        return Some("未找到文件".into());
    }
    let area = match (byte >> 4) & 7 {
        1 => "安装资源 llogs",
        2 => "安装资源",
        3 => "安装目录",
        4 => "漫游数据",
        5 => "本地数据",
        6 => "公共数据",
        7 => "虚拟存储",
        _ => return None,
    };
    let reason = match byte & 15 {
        1 => "文件命名不匹配",
        2 => "已跳过重定向或非本地位置",
        3 => "无法读取",
        4 => "空文件",
        5 => "未找到状态事件",
        6 => "进程不匹配",
        7 => "记录早于进程启动",
        8 => "记录格式异常",
        9 => "记录时间超前",
        10 => "样本超过 12 秒",
        11 => "状态待确认",
        12 => "加速记录有效",
        13 => "停止记录有效",
        14 => "其他游戏",
        _ => return None,
    };
    let order = if byte & 128 != 0 {
        " · 年份在后"
    } else {
        ""
    };
    Some(format!("{area}{order} · {reason}"))
}

pub(super) fn helper_report(mode: &str, raw: u32) -> (String, String) {
    if mode == "status"
        && let [code, main, socket, 0x4c] = raw.to_le_bytes()
        && let Some(state) = result(code.into())
        && let (Some(main), Some(socket)) = (log_detail(main), log_detail(socket))
    {
        let (status, detail) = report(mode, state);
        return (
            status,
            format!("{detail}\n主日志 {main}\n线路日志 {socket}"),
        );
    }
    report(mode, result(raw).unwrap_or_default())
}

#[cfg(windows)]
fn installed_exe() -> Option<std::path::PathBuf> {
    use std::path::Path;
    use winreg::{RegKey, enums::*};
    let handler: String = RegKey::predef(HKEY_CLASSES_ROOT)
        .open_subkey(r"leigod\shell\open\command")
        .ok()?
        .get_value("")
        .ok()?;
    let cmd = handler.trim();
    let path = if let Some(rest) = cmd.strip_prefix('"') {
        rest.split_once('"')?.0
    } else {
        cmd.split_whitespace().next()?
    };
    let candidate = Path::new(path);
    if !candidate.is_absolute()
        || path.as_bytes().get(1) != Some(&b':')
        || !candidate
            .file_name()?
            .to_str()?
            .eq_ignore_ascii_case("leigod.exe")
        || !candidate.is_file()
    {
        return None;
    }
    let exe = candidate.canonicalize().ok()?;
    if !exe
        .file_name()?
        .to_str()?
        .eq_ignore_ascii_case("leigod.exe")
    {
        return None;
    }
    for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
        let Ok(list) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey_with_flags(
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_READ | view,
        ) else {
            continue;
        };
        for name in list.enum_keys().flatten() {
            let Ok(entry) = list.open_subkey(name) else {
                continue;
            };
            let field = |k: &str| entry.get_value::<String, _>(k).unwrap_or_default();
            if field("DisplayName") != "雷神加速器" {
                continue;
            }
            let location = field("InstallLocation");
            let root = Path::new(location.trim_matches('"'));
            let icon = field("DisplayIcon");
            let icon_path = icon.rsplit_once(',').map_or(icon.as_str(), |(p, _)| p);
            let icon_path = Path::new(icon_path.trim().trim_matches('"'));
            let verified = if location.is_empty() {
                icon_path.is_absolute() && icon_path.canonicalize().is_ok_and(|p| p == exe)
            } else {
                root.is_absolute()
                    && root.file_name().is_some()
                    && root.canonicalize().is_ok_and(|p| exe.starts_with(p))
            };
            if verified && candidate.canonicalize().ok()? == exe {
                // The path consumed by Get-Process does not have a verbatim prefix.
                return Some(candidate.to_path_buf());
            }
        }
    }
    None
}

#[cfg(windows)]
fn invoke(mode: &str, app_id: u32, exe: &std::path::Path) -> Option<u32> {
    use std::{
        io::Write,
        os::windows::process::CommandExt,
        path::PathBuf,
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant},
    };
    use windows_sys::Win32::System::{
        SystemInformation::GetSystemDirectoryW, Threading::CREATE_NO_WINDOW,
    };
    let mut buf = [0u16; 512];
    let len = unsafe { GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 || len >= buf.len() {
        return None;
    }
    let dir = PathBuf::from(String::from_utf16(&buf[..len]).ok()?);
    let shell = dir.join(r"WindowsPowerShell\v1.0\powershell.exe");
    let mut child = Command::new(shell)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Mta",
            "-Command",
            include_str!("booster/control.ps1"),
        ])
        .current_dir(&dir)
        .env("AMADEUS_BOOST_EXE", exe)
        .env("AMADEUS_BOOST_APP", app_id.to_string())
        .env("AMADEUS_BOOST_MODE", mode)
        .env("AMADEUS_BOOST_RESULTS", RESULTS.join(","))
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdin = child.stdin.take()?;
    thread::spawn(move || {
        let _ = stdin.write_all(include_bytes!("booster/Window.cs"));
    });
    let deadline = Instant::now() + Duration::from_secs(32);
    while Instant::now() < deadline {
        match child.try_wait() {
            Ok(Some(status)) => return status.code()?.try_into().ok(),
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

#[cfg(windows)]
fn consent(action: &str, app: u32) -> Option<u32> {
    use std::{
        os::windows::ffi::OsStrExt,
        os::windows::io::{FromRawHandle, OwnedHandle},
    };
    use windows_sys::{
        Win32::{
            Foundation::{ERROR_CANCELLED, GetLastError, WAIT_OBJECT_0},
            System::{
                SystemInformation::GetTickCount64,
                Threading::{GetExitCodeProcess, WaitForSingleObject},
            },
            UI::Shell::*,
        },
        core::w,
    };
    let file: Vec<u16> = std::env::current_exe()
        .ok()?
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let stamp = unsafe { GetTickCount64() };
    let params: Vec<u16> = format!("--leigod-once {action} {app} {stamp}")
        .encode_utf16()
        .chain([0])
        .collect();
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: file.as_ptr(),
        lpParameters: params.as_ptr(),
        nShow: 1,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info) == 0 {
            if GetLastError() != ERROR_CANCELLED {
                return None;
            }
            return RESULTS
                .iter()
                .position(|&s| s == "declined")
                .map(|i| 100 + i as u32);
        }
        if info.hProcess.is_null() {
            return None;
        }
        let _handle = OwnedHandle::from_raw_handle(info.hProcess);
        let mut code = 0;
        if WaitForSingleObject(info.hProcess, 35000) != WAIT_OBJECT_0
            || GetExitCodeProcess(info.hProcess, &mut code) == 0
        {
            return None;
        }
        Some(code)
    }
}

fn one_shot(action: &str, app: u32, stamp: u64, now: u64) -> Option<&'static str> {
    if app >= 10_000_000 || now.checked_sub(stamp)? > 18000 {
        return None;
    }
    mode(action, app).filter(|m| *m != "status")
}

// A single UAC-approved invocation can perform only the original LeiGod operation.
// No network, update, Steam launch or persistent background entry points here.
#[cfg(windows)]
pub fn once(action: &str, app: &str, stamp: &str) -> Option<i32> {
    use windows_sys::Win32::{System::SystemInformation::GetTickCount64, UI::Shell::IsUserAnAdmin};
    let app = app.parse::<u32>().ok()?;
    let mode = one_shot(action, app, stamp.parse().ok()?, unsafe {
        GetTickCount64()
    })?;
    if unsafe { IsUserAnAdmin() } == 0 || (app > 0 && !crate::games::installed(app)) {
        return None;
    }
    let code = invoke(mode, app, &installed_exe()?)?;
    result(code).map(|_| code as i32)
}

#[cfg(windows)]
pub fn execute(action: &str, app_id: u32) -> (String, String) {
    let Some(mode) = mode(action, app_id) else {
        return ("declined".into(), String::new());
    };
    if app_id > 0 && !crate::games::installed(app_id) {
        return report(mode, "not_installed");
    }
    let Some(exe) = installed_exe() else {
        return report(mode, "unsupported");
    };
    let response =
        if mode == "status" || unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() } != 0 {
            invoke(mode, app_id, &exe)
        } else {
            consent(action, app_id)
        };
    helper_report(mode, response.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_shot_excludes_reads_stale_requests_and_non_booster_actions() {
        assert_eq!(one_shot("boost_start", 578080, 100, 18099), Some("start"));
        assert_eq!(one_shot("boost_exit", 0, 100, 101), Some("exit"));
        for (action, app, now) in [
            ("boost_start", 0, 101),
            ("launch", 578080, 101),
            ("boost_status", 0, 101),
            ("boost_open", 0, 99),
            ("boost_pause", 0, 18101),
            ("boost_start", 10000000, 100),
        ] {
            assert_eq!(one_shot(action, app, 100, now), None);
        }
    }
    #[test]
    fn only_fixed_operations_and_explicit_start_target() {
        assert_eq!(mode("boost_start", 0), None);
        assert_eq!(mode("boost_start", 578080), Some("start"));
        assert_eq!(mode("boost_open", 0), Some("open"));
        assert_eq!(mode("boost_status", 0), Some("status"));
        assert_eq!(mode("boost_pause", 0), Some("pause"));
        assert_eq!(mode("boost_exit", 578080), Some("exit"));
        for code in ["booster_exited", "paused_exit_unconfirmed"] {
            assert_eq!(report("exit", code).0, code);
            assert_eq!(report("pause", code).0, "unconfirmed");
        }
        assert_eq!(mode("boost_start;exit", 578080), None);
    }
    #[test]
    fn never_echo_helper_errors_or_claim_a_click_succeeded() {
        for value in [
            "client private log",
            "clicked",
            "pause_verified",
            "paused",
            "detail_requested",
            "sent",
            "",
        ] {
            assert_eq!(report("start", value).0, "unconfirmed");
        }
        for code in RESULTS {
            assert!(
                ["start", "pause", "open", "exit"]
                    .iter()
                    .any(|m| report(m, code).0 == *code)
            );
        }
        assert_eq!(report("pause", "paused").0, "paused");
        assert_eq!(report("open", "detail_requested").0, "detail_requested");
    }

    #[test]
    fn only_status_can_add_closed_set_log_diagnostics() {
        let sample = 0x4c9c_9c67;
        let (state, detail) = helper_report("status", sample);
        assert_eq!(state, "accelerated");
        assert!(detail.ends_with(concat!(
            "\n主日志 安装资源 llogs · 年份在后 · 加速记录有效",
            "\n线路日志 安装资源 llogs · 年份在后 · 加速记录有效"
        )));
        assert_eq!(helper_report("start", 103), report("start", "accelerated"));
        assert_eq!(
            helper_report("status", 0x4c5a_007e).0,
            "no_session_evidence"
        );
        assert_eq!(helper_report("status", 0x4c5a_0078).0, "capture_failed");
        for mode in ["open", "start", "pause", "exit"] {
            assert_eq!(helper_report(mode, sample).0, "unconfirmed");
        }
        for value in [
            0,
            u32::MAX,
            0x4d9c_9c67,
            0x4c00_0c67,
            0x4c1f_9c67,
            0x4c9c_9cff,
        ] {
            assert_eq!(helper_report("status", value).0, "unconfirmed");
        }
    }
}
