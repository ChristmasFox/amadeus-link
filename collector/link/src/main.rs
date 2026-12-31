#![windows_subsystem = "windows"]
use serde_json::Value;
use std::io::{self, Write};
use std::sync::Mutex;

// No network listener or generic shell bridge. Only the launching Rust
// collector holds the device identity and knows the current authorization.
#[tauri::command]
fn request(window: tauri::WebviewWindow, action: &str) -> Result<Value, ()> {
    static PIPE: Mutex<()> = Mutex::new(());
    let _guard = PIPE.lock().map_err(|_| ())?;
    if !matches!(
        action,
        "read"
            | "control"
            | "history"
            | "access"
            | "update"
            | "unbind"
            | "updates"
            | "summary"
            | "services"
            | "diagnose"
    ) {
        return Err(());
    }
    writeln!(io::stdout(), "{action}").map_err(|_| ())?;
    io::stdout().flush().map_err(|_| ())?;
    let mut reply = String::new();
    if io::stdin().read_line(&mut reply).map_err(|_| ())? == 0 {
        let _ = window.close();
        return Err(());
    }
    serde_json::from_str(&reply).map_err(|_| ())
}
fn main() {
    if std::env::args().nth(1).as_deref() != Some("--panel") {
        return;
    }
    if tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![request])
        .run(tauri::generate_context!())
        .is_err()
    {
        std::process::exit(10);
    }
}
