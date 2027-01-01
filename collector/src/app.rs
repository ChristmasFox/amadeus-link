use crate::{
    https::Client,
    identity,
    live::Capture,
    protocol::{self, Dialog, State, Transport},
    thermal::helper::Helper,
    windows::Sampler,
};
use std::{
    fs::{self, File},
    io::Result,
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{System::Threading::CREATE_NO_WINDOW, UI::WindowsAndMessaging::*};

const TITLE: &str = concat!("Amadeus Link · 群友版 ", env!("AMADEUS_VERSION"));
const UPDATE: i32 = 1010;
const ACCESS: i32 = 1012;
const POWER: i32 = 1013;

unsafe extern "system" fn dialog_proc(
    hwnd: windows_sys::Win32::Foundation::HWND,
    msg: u32,
    w: usize,
    l: isize,
) -> isize {
    match msg {
        WM_INITDIALOG => unsafe {
            let title: Vec<_> = TITLE.encode_utf16().chain([0]).collect();
            SetWindowTextW(hwnd, title.as_ptr());
            SetDlgItemTextW(hwnd, 1011, l as *const u16);
        },
        WM_COMMAND if matches!(w as i32, IDYES | IDNO | IDCANCEL | UPDATE | ACCESS | POWER) => unsafe {
            EndDialog(hwnd, w as isize);
        },
        WM_CLOSE => unsafe {
            EndDialog(hwnd, IDCANCEL as isize);
        },
        _ => return 0,
    }
    1
}

fn manage(text: &str) -> Result<i32> {
    let wide: Vec<_> = text.encode_utf16().chain([0]).collect();
    // The modal call keeps the UTF-16 buffer alive until WM_INITDIALOG copies it.
    let choice = unsafe {
        DialogBoxParamW(
            windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()),
            101usize as *const u16,
            std::ptr::null_mut(),
            Some(dialog_proc),
            wide.as_ptr() as isize,
        )
    };
    if choice == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(choice as i32)
}

fn check_update(dir: &Path) {
    use crate::update::{Outcome, attempt};
    let outcome = attempt(dir, |number| {
        message(
            &format!(
                "发现新版本 {number}，现在下载并安装吗？安装期间采集会短暂停止，绑定和历史设置将保留。"
            ),
            MB_YESNO | MB_DEFBUTTON2,
        ) == IDYES
    });
    match outcome {
        Ok(Outcome::Current) => {
            message("没有可用的新版本。", MB_OK);
        }
        Ok(Outcome::Cancelled | Outcome::Started) => {}
        Err(_) => {
            message(
                "无法完成更新。请检查网络，或在其他更新结束后重试。",
                MB_OK | MB_ICONWARNING,
            );
        }
    }
}

fn message(text: &str, style: u32) -> i32 {
    let title: Vec<u16> = TITLE.encode_utf16().chain([0]).collect();
    let wide: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe { MessageBoxW(std::ptr::null_mut(), wide.as_ptr(), title.as_ptr(), style) }
}
struct Pairing;
impl Dialog for Pairing {
    fn show_code(&self, code: &str) -> bool {
        message(
            &format!(
                "设备码　{code}　（10 分钟有效）\n\n在 WhatsApp 主群里 @Kurisu，告诉她要绑定自己的电脑，并附上设备码。\n收到 Kurisu 的六位确认码后，点“确定”核对。\n\n可按 Ctrl+C 复制本窗口文字。"
            ),
            MB_OKCANCEL,
        ) == IDOK
    }
    fn confirm(&self, challenge: &str) -> bool {
        message(
            &format!(
                "确认码　{challenge}\n\n请核对 Kurisu 对你本人绑定请求的回复。若请求来自别人、号码不同或无法确定，请选“否”。\n\n绑定本人可通过 Kurisu 直接关机、查询 Steam 库、控制游戏和雷神，可能消耗加速时长。确认绑定并开始上报吗？"
            ),
            MB_YESNO | MB_DEFBUTTON2,
        ) == IDYES
    }
}

pub(crate) fn lock(path: &Path) -> Result<File> {
    let file = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?;
    file.try_lock()?;
    Ok(file)
}
fn stop(dir: &Path) -> Result<()> {
    fs::write(dir.join("stop"), [])?;
    let until = Instant::now() + Duration::from_secs(45);
    loop {
        match lock(&dir.join("worker.lock")) {
            Ok(_worker) => return fs::remove_file(dir.join("stop")),
            Err(e) if Instant::now() >= until => return Err(e),
            _ => thread::sleep(Duration::from_millis(100)),
        }
    }
}
fn start(dir: &Path) -> Result<()> {
    if dir.join("stop").try_exists()? {
        fs::remove_file(dir.join("stop"))?;
    }
    Command::new(std::env::current_exe()?)
        .arg("--background")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    Ok(())
}
fn wait(dir: &Path, seconds: u64) -> bool {
    for _ in 0..(seconds * 4) {
        if dir.join("stop").try_exists().unwrap_or(true) {
            return false;
        }
        thread::sleep(Duration::from_millis(250));
    }
    !dir.join("stop").try_exists().unwrap_or(true)
}
fn background(dir: &Path, path: &Path) -> Result<()> {
    let Ok(_worker) = lock(&dir.join("worker.lock")) else {
        return Ok(());
    };
    if !path.try_exists()? || !wait(dir, 0) {
        return Ok(());
    }
    let key = identity::load(path)?;
    let api = Client::new(&key)?;
    let stopped = std::sync::atomic::AtomicBool::new(false);
    thread::scope(|scope| {
        scope.spawn(|| controls(dir, &key, &stopped));
        let result = telemetry(dir, api);
        stopped.store(true, std::sync::atomic::Ordering::Release);
        result
    })
}

fn controls(dir: &Path, key: &[u8; 32], stopped: &std::sync::atomic::AtomicBool) {
    let disabled = dir.join("disable-shutdown");
    let mut delivered = crate::control::Delivered::default();
    let Ok(api) = Client::new(key) else { return };
    while wait(dir, 3) && !stopped.load(std::sync::atomic::Ordering::Acquire) {
        let enabled = || matches!(disabled.try_exists(), Ok(false)) && wait(dir, 0);
        let nonce = enabled().then(crate::shutdown::nonce).flatten();
        let payload =
            serde_json::json!({"collectorVersion":env!("AMADEUS_VERSION"), "controlNonce":nonce});
        let Ok(bytes) = api.post("push", payload.to_string().as_bytes()) else {
            continue;
        };
        let Some(nonce) = nonce else { continue };
        let Ok(reply) = serde_json::from_slice(&bytes) else {
            continue;
        };
        let Some(task) = delivered.accept(&reply, &nonce) else {
            continue;
        };
        if reply.get("control").is_some() {
            let ack = task.receipt("received", "");
            let key = *key;
            thread::spawn(move || {
                if let Ok(client) = Client::new(&key) {
                    let _ = client.call("status", ack);
                }
            });
        }
        let (result, detail) = if enabled() {
            task.execute()
        } else {
            ("declined".into(), String::new())
        };
        let receipt = task.receipt(&result, &detail);
        for attempt in 0..3 {
            if api.call("status", receipt.clone()).is_ok() || attempt == 2 || !wait(dir, 1) {
                break;
            }
        }
    }
}

fn telemetry(dir: &Path, api: Client) -> Result<()> {
    crate::update::schedule(dir);
    let mut usage = crate::health::process::Usage::new();
    let mut session = crate::health::Session::default();
    let mut reports = crate::link::Reports::default();
    let mut retry = 5;

    loop {
        match api.status() {
            Ok(State::Bound) => {}
            Ok(_) => return Ok(()),
            Err(_) => {
                if !wait(dir, retry) {
                    return Ok(());
                }
                retry = (retry * 2).min(120);
                continue;
            }
        }
        let mut hardware = Sampler::new();
        let mut game = Capture::new();
        let mut helper = Helper::start().ok();
        let mut restart = Instant::now() + Duration::from_secs(60);
        hardware.read();
        let mut due = Instant::now();
        while wait(dir, 2) {
            let mut metrics = hardware.read();
            let fps = game.sample(&mut metrics);
            let cpu = helper.as_mut().map_or(1, |s| s.diagnose(&mut metrics));
            if matches!(cpu, 1..=3) && Instant::now() >= restart {
                drop(helper.take());
                helper = Helper::start().ok();
                restart = Instant::now() + Duration::from_secs(60);
            }
            let uptime = usage.sample(&mut metrics);
            session.sample(uptime, &mut metrics);
            let update = crate::update::status(dir);
            metrics.insert("cpu_sensor_status", cpu as f64);
            metrics.insert("update_status", update as f64);
            if Instant::now() >= due && metrics.contains_key("cpu_busy_percent") {
                let sent = Instant::now();
                let upload = api.push(&metrics, dir.join("history-v1").is_file(), fps);
                let at = Instant::now();
                let wall = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                let fps_label = match fps.status {
                    "ok" => "正常",
                    "idle" => "未检测到游戏",
                    "background" => "游戏未确认在前台",
                    "starting" | "waiting_frames" => "等待帧数据",
                    "etw_denied" => "ETW 访问被拒绝",
                    "etw_failed" => "ETW 会话失败",
                    "no_valid_frames" => "未收到有效帧",
                    "frames_stalled" => "帧数据中断",
                    _ => "采集异常",
                };
                let cpu_label = [
                    "正常",
                    "组件启动失败",
                    "组件已退出",
                    "组件超时",
                    "未检测到 PawnIO",
                    "注册表不可读",
                    "未读到温度",
                ][cpu];
                let update_label = [
                    "等待检查",
                    "检查中",
                    "已是最新版",
                    "检查失败",
                    "校验失败",
                    "下载中",
                    "下载失败",
                    "写入失败",
                    "安装启动失败",
                    "已取消",
                    "已更新",
                    "安装中",
                    "未确认安装成功",
                    "已关闭自动更新",
                ][update];
                let gpu = if metrics.contains_key("gpu_temperature_celsius") {
                    "正常"
                } else {
                    "暂无读数"
                };
                reports.record(at, wall, at.duration_since(sent), upload.is_ok());
                if dir
                    .join("link-open")
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|a| a.as_secs() < 45)
                {
                    let mut snapshot = reports.snapshot(wall, &metrics);
                    snapshot["health"] = serde_json::json!({
                        "fps":fps_label, "cpu":cpu_label, "gpu":gpu, "update":update_label
                    });
                    let _ = fs::write(dir.join("link-current"), snapshot.to_string());
                }
                if upload.is_err() {
                    break;
                }
                let summary = format!(
                    "帧率　{fps_label}　　更新　{update_label}\r\nCPU 温度　{cpu_label}　　GPU 温度　{gpu}"
                );
                let snapshot = dir.join("last-status");
                if fs::read_to_string(&snapshot).ok().as_ref() != Some(&summary)
                    || !fresh(&snapshot)
                {
                    let _ = fs::write(snapshot, summary);
                }
                retry = 5;
                due = Instant::now() + Duration::from_secs(5);
            }
        }
        drop(game);
        drop(helper);
        if !wait(dir, retry) {
            return Ok(());
        }
        retry = (retry * 2).min(120);
    }
}

fn set_history(dir: &Path, enabled: bool) -> Result<()> {
    let flag = dir.join("history-v1");
    if enabled {
        fs::write(flag, b"90d")?;
    } else if flag.try_exists()? {
        fs::remove_file(flag)?;
    }
    Ok(())
}

const NOTICE: &str = "历史记录开启后，采集指标（含游戏编号与帧率）按随机设备代号保存约 90 天，管理员可在 Grafana 查看。共享链接可展示游戏和性能。关闭后只保留最近一份读数，最长 10 分钟。已保存的历史到期清理。";

pub(crate) fn fresh(path: &Path) -> bool {
    path.metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age.as_secs() <= 15)
}

fn configure_access() -> Result<()> {
    let helper = std::env::current_exe()?.with_file_name("CollectorAccess.exe");
    let status = Command::new(helper)
        .arg("configure")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if status.is_err() {
        message("无法启动权限配置，请重新下载安装包修复。", MB_OK);
    }
    Ok(())
}
fn run(mode: &str) -> Result<()> {
    let dir = identity::directory()?;
    let path = dir.join("device.dpapi");
    if mode == "--background" {
        return background(&dir, &path);
    }
    let _manager = lock(&dir.join("manage.lock"))?;
    if mode == "--stop" {
        return stop(&dir);
    }
    if mode == "--reset" {
        stop(&dir)?;
        if path.try_exists()? {
            Client::new(&identity::load(&path)?)?.reset()?;
            fs::remove_file(path)?;
        }
        set_history(&dir, false)?;
        return Ok(());
    }
    let key = if path.try_exists()? {
        identity::load(&path)?
    } else {
        identity::create(&path)?
    };
    let api = Client::new(&key)?;
    let status = api.status();
    if mode == "--installed" && (status.is_err() || matches!(status, Ok(State::Bound))) {
        start(&dir)?;
        if matches!(status, Ok(State::Bound)) {
            return Ok(());
        }
    }
    use crate::panel::{self, Exit, Mode};
    let bound = matches!(status, Ok(State::Bound));
    let mut choice = None;
    if mode == "--manage" && (bound || status.is_err()) {
        start(&dir)?;
        match panel::open(&dir, if bound { Mode::Bound } else { Mode::Offline })
            .unwrap_or(Exit::Fallback)
        {
            Exit::Closed => return Ok(()),
            Exit::Update => {
                drop(_manager);
                check_update(&dir);
                return Ok(());
            }
            Exit::Unbind => choice = Some(IDNO),
            Exit::Access => choice = Some(ACCESS),
            _ => {}
        }
    }
    if status.is_err() && mode == "--manage" && choice == Some(ACCESS) {
        configure_access()?;
        return Ok(());
    }
    if status.is_err() && mode == "--manage" && path.is_file() {
        if message(
            "连接采集服务失败，暂时无法确认绑定状态。要检查安装包更新吗？",
            MB_YESNO | MB_DEFBUTTON2,
        ) == IDYES
        {
            drop(_manager);
            check_update(&dir);
        }
        return Ok(());
    }
    if status? == State::Bound {
        if mode != "--manage" {
            start(&dir)?;
        }
        let enabled = dir.join("history-v1").is_file();
        let state = if enabled { "已开启" } else { "已关闭" };
        let snapshot = dir.join("last-status");
        let health = if fresh(&snapshot) {
            fs::read_to_string(snapshot).ok()
        } else {
            None
        }
        .unwrap_or_else(|| "等待后台上报".into());
        let disabled = dir.join("disable-shutdown");
        let power = if disabled.try_exists()? {
            "关闭"
        } else {
            "开启"
        };
        match if let Some(id) = choice {
            id
        } else {
            manage(&format!(
                "已连接 · 已绑定 · 历史记录{state} · 本人关机及游戏控制{power}。\r\n{health}\r\n\r\n{NOTICE}"
            ))?
        } {
            POWER => {
                let enable = disabled.try_exists()?;
                if enable {
                    fs::remove_file(disabled)?;
                } else {
                    fs::write(disabled, b"off")?;
                }
                message(
                    if enable {
                        "已开启本人关机及游戏控制。"
                    } else {
                        "已关闭本人关机及游戏控制。"
                    },
                    MB_OK,
                );
            }
            ACCESS => configure_access()?,
            UPDATE => {
                // The installer invokes --stop, which takes manage.lock itself.
                drop(_manager);
                check_update(&dir);
            }
            IDYES => {
                let choice = message(
                    &format!(
                        "{NOTICE}\n\n是　开启历史记录\n否　仅保留最新读数\n取消　保持当前设置"
                    ),
                    MB_YESNOCANCEL
                        | if enabled {
                            MB_DEFBUTTON1
                        } else {
                            MB_DEFBUTTON2
                        },
                );
                if choice == IDYES || choice == IDNO {
                    stop(&dir)?;
                    set_history(&dir, choice == IDYES)?;
                    start(&dir)?;
                    message("历史记录设置已更新。", MB_OK);
                }
            }
            IDNO if message(
                "停止上报并解除绑定吗？已保存的历史到期清理。",
                MB_YESNO | MB_DEFBUTTON2,
            ) == IDYES =>
            {
                stop(&dir)?;
                api.reset()?;
                fs::remove_file(path)?;
                set_history(&dir, false)?;
                message("已解绑并清除设备身份。", MB_OK);
            }
            _ => {}
        }
        return Ok(());
    }
    let choice = message(
        &format!(
            "绑定后，登录 Windows 时会在后台运行。通过 HTTPS 上报 CPU、显卡、内存、网速、前台游戏编号（含 Steam 游戏）和帧率。主群成员可互查。后台自动检查并安装签名更新。\n\n{NOTICE}\n\n不上传窗口标题、进程名或文件路径，默认开启本人远程关机及游戏控制。本人可通过 Kurisu 直接关机、查询 Steam 库、启动、关闭或更新游戏、控制雷神加速（可能消耗时长），不再二次确认。可在开始菜单更改设置或解绑。\n\n是　开启历史记录并获取设备码（默认）\n否　仅保留最新读数并获取设备码\n取消　退出"
        ),
        MB_YESNOCANCEL | MB_DEFBUTTON1,
    );
    if choice == IDYES || choice == IDNO {
        set_history(&dir, choice == IDYES)?;
        if protocol::pair(&api, &Pairing)? {
            start(&dir)?;
            message("已绑定。现在可以在主群 @Kurisu 查询自己的电脑。", MB_OK);
        } else {
            message("未绑定。请重新打开采集器获取设备码。", MB_OK);
        }
    }
    Ok(())
}

pub fn execute(mode: &str) -> Result<()> {
    let result = run(mode);
    if result.is_err() && matches!(mode, "--manage" | "--installed") {
        message(
            "操作未完成。请检查网络连接，关闭其他采集器管理窗口后重试。",
            MB_OK | MB_ICONERROR,
        );
    }
    result
}

pub fn preview() -> Result<()> {
    let dir = identity::directory()?;
    let _manager = lock(&dir.join("manage.lock"))?;
    if matches!(
        crate::panel::open(&dir, crate::panel::Mode::Preview),
        Ok(crate::panel::Exit::Closed)
    ) {
        return Ok(());
    }
    if message(
        "本地检测持续约 12 秒，不上传数据，不会启动游戏。若要检测帧率，请在点击确定后切回已运行的游戏。",
        MB_OKCANCEL,
    ) != IDOK
    {
        return Ok(());
    }
    let mut sampler = Sampler::new();
    let mut capture = Capture::new();
    let helper = Helper::start().ok();
    sampler.read();
    let mut data = crate::Metrics::new();
    for _ in 0..6 {
        thread::sleep(Duration::from_secs(2));
        data = sampler.read();
        capture.sample(&mut data);
        if let Some(sensor) = &helper {
            sensor.sample(&mut data)
        }
    }
    drop(capture);
    drop(helper);
    let mut report = String::from("本机读数（未上传）\n");
    for (key, label, unit) in [
        ("cpu_busy_percent", "CPU 负载", "%"),
        ("cpu_temperature_celsius", "CPU 温度", "°C"),
        ("cpu_power_watts", "CPU 功耗", "W"),
        ("gpu_busy_percent", "GPU 负载", "%"),
        ("gpu_temperature_celsius", "GPU 温度", "°C"),
        ("gpu_power_watts", "GPU 功耗", "W"),
        ("present_fps", "FPS", ""),
        ("present_low_fps", "1% Low", ""),
    ] {
        let value = data
            .get(key)
            .map(|v| format!("{v:.1} {unit}"))
            .unwrap_or_else(|| "暂无读数".to_string());
        report.push_str(&format!("\n{label}　{value}"));
    }
    message(&report, MB_OK);
    Ok(())
}
