use super::{Monitor, foreground};
use crate::{Metrics, live::personal_game};
use std::{io::Read, os::windows::io::AsRawHandle, sync::Mutex};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::*,
    UI::WindowsAndMessaging::GetClientRect,
};

fn covers_monitor(hwnd: HWND) -> bool {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut client = RECT::default();
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        if mon.is_null()
            || GetMonitorInfoW(mon, &mut info) == 0
            || GetClientRect(hwnd, &mut client) == 0
        {
            return false;
        }
    }
    let screen = info.rcMonitor;
    let (w, h) = (screen.right - screen.left, screen.bottom - screen.top);
    w > 0 && h > 0 && client.right >= w - 3 && client.bottom >= h - 3
}

fn rule(name: &str) -> Option<bool> {
    let path = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA")?)
        .join("AmadeusGameMetrics/games.txt");
    let meta = path.symlink_metadata().ok()?;
    if !meta.is_file() || meta.len() > 16384 {
        return None;
    }
    let mut data = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(16384)
        .read_to_string(&mut data)
        .ok()?;
    let name = name.to_lowercase();
    if !name.ends_with(".exe") {
        return None;
    }
    data.lines().rev().find_map(|line| {
        let line = line.trim_start_matches('\u{feff}').trim();
        let file = line.strip_prefix('-').unwrap_or(line).trim();
        (!file.starts_with('#') && file.to_lowercase() == name).then_some(!line.starts_with('-'))
    })
}

// Only fixed-width numbers cross into the Go service. No foreign pointers are retained.
#[unsafe(no_mangle)]
pub extern "system" fn collector_focus() -> u64 {
    foreground(|pid, name, hwnd| personal_game(pid, name, covers_monitor(hwnd), rule(name)))
        .map_or(0, |game| (u64::from(game.pid) << 16) | u64::from(game.id))
}

static CAPTURE: Mutex<Option<(Monitor, Metrics)>> = Mutex::new(None);

#[unsafe(no_mangle)]
pub extern "system" fn collector_begin(pid: u32) -> usize {
    let Ok(mut slot) = CAPTURE.lock() else {
        return 0;
    };
    if pid < 8 || slot.is_some() {
        return 0;
    }
    let Ok(exe) = std::env::current_exe() else {
        return 0;
    };
    let path = exe
        .with_file_name("Components-v3")
        .join("PresentMon-2.6.1-x64.exe");
    let Ok(monitor) = Monitor::spawn(pid, "AmadeusGameMetrics_GameFrames_v3".into(), path) else {
        return 0;
    };
    let handle = monitor.child.as_raw_handle() as usize;
    *slot = Some((monitor, Metrics::new()));
    handle
}

#[unsafe(no_mangle)]
pub extern "system" fn collector_poll() -> u32 {
    let Ok(mut slot) = CAPTURE.lock() else {
        return 0;
    };
    let Some((monitor, metrics)) = slot.as_mut() else {
        return 0;
    };
    metrics.clear();
    u32::from(monitor.sample(metrics).is_ok())
}

#[unsafe(no_mangle)]
pub extern "system" fn collector_value(index: usize) -> u64 {
    let fields = [
        "present_fps",
        "present_frame_time_ms",
        "present_low_fps",
        "present_frame_p99_ms",
    ];
    CAPTURE
        .lock()
        .ok()
        .and_then(|slot| slot.as_ref()?.1.get(fields.get(index)?).copied())
        .unwrap_or_default()
        .to_bits()
}

#[unsafe(no_mangle)]
pub extern "system" fn collector_end() {
    if let Ok(mut slot) = CAPTURE.lock() {
        *slot = None;
    }
}
