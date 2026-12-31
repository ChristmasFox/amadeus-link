// The management window is an on-demand GUI child with two private pipes.
// Never send credentials, paths, network identifiers or command lines to it.
use crate::windows::Sampler;
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Result, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub enum Exit {
    Closed,
    Update,
    Unbind,
    Access,
    Diagnose,
    Fallback,
}
pub enum Mode {
    Bound,
    Offline,
    Preview,
}

struct View<'a>(&'a Path);
impl Drop for View<'_> {
    fn drop(&mut self) {
        for file in ["link-open", "link-current"] {
            let _ = fs::remove_file(self.0.join(file));
        }
    }
}
fn toggle(dir: &Path, name: &str) -> Result<()> {
    let p = dir.join(name);
    if p.try_exists()? {
        fs::remove_file(p)
    } else {
        fs::write(p, [])
    }
}

fn state(dir: &Path, mode: &Mode, local: &mut Option<Sampler>) -> Value {
    let mut data = json!({
        "mode":match mode { Mode::Bound=>"bound",Mode::Offline=>"offline",Mode::Preview=>"preview" },
        "device":std::env::var("COMPUTERNAME").unwrap_or_else(|_|"Windows PC".into()),
        "version":env!("AMADEUS_VERSION"),
        "history":dir.join("history-v1").is_file(),
        "control":matches!(dir.join("disable-shutdown").try_exists(),Ok(false)),
        "updates":!dir.join("updates-off").exists()
    });
    if let Some(sampler) = local {
        data["report"] = json!({"perf":crate::link::performance(&sampler.read()),"samples":[]});
    } else {
        if !super::app::fresh(&dir.join("link-open")) {
            let _ = fs::write(dir.join("link-open"), []);
        }
        if let Ok(bytes) = fs::read(dir.join("link-current"))
            && let Ok(sample) = serde_json::from_slice(&bytes)
        {
            data["report"] = sample;
        }
        if super::app::fresh(&dir.join("last-status")) {
            data["health"] = json!(fs::read_to_string(dir.join("last-status")).unwrap_or_default());
        }
    }
    data
}

pub fn open(dir: &Path, mode: Mode) -> Result<Exit> {
    let bin = std::env::current_exe()?.with_file_name("amadeus-link.exe");
    if !bin.is_file() {
        return Ok(Exit::Fallback);
    }
    let mut child = Command::new(bin)
        .arg("--panel")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let preview = matches!(mode, Mode::Preview);
    let mut sampler = preview.then(Sampler::new);
    let _view = View(dir);
    if !preview {
        let _ = fs::remove_file(dir.join("link-current"));
        let _ = fs::write(dir.join("link-open"), []);
    }
    let mut out = child.stdin.take().unwrap();
    let reader = BufReader::new(child.stdout.take().unwrap());
    let mut exit = Exit::Fallback;
    for line in reader.lines() {
        let Ok(line) = line else { break };
        let cmd = line.as_str();
        let response = match cmd {
            "read" => {
                exit = Exit::Closed;
                state(dir, &mode, &mut sampler)
            }
            "services" | "summary" => {
                let mut view = crate::games::overview(cmd == "services");
                view["boost"] = json!(crate::games::booster_state());
                view
            }
            "diagnose" if preview => {
                exit = Exit::Diagnose;
                break;
            }
            "control" | "history" | "updates" if !preview => {
                let flag = match cmd {
                    "history" => "history-v1",
                    "updates" => "updates-off",
                    _ => "disable-shutdown",
                };
                if toggle(dir, flag).is_err() {
                    json!({"error":true})
                } else {
                    state(dir, &mode, &mut sampler)
                }
            }
            "access" if !preview => {
                exit = Exit::Access;
                break;
            }
            "update" if !preview => {
                exit = Exit::Update;
                break;
            }
            "unbind" if matches!(mode, Mode::Bound) => {
                exit = Exit::Unbind;
                break;
            }
            _ => json!({"error":true}),
        };
        if writeln!(out, "{response}").is_err() {
            break;
        }
    }
    drop(out);
    if !matches!(exit, Exit::Closed | Exit::Fallback) {
        // EOF tells the window to close and lets WebView2 dispose its resources.
        for _ in 0..40 {
            if child.try_wait()?.is_some() {
                return Ok(exit);
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = child.kill();
    }
    let status = child.wait()?;
    if matches!(exit, Exit::Closed) && !status.success() {
        return Ok(Exit::Fallback);
    }
    Ok(exit)
}
