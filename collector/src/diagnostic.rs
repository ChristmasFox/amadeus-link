use std::io::{self, Read};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Diagnostic {
    pub status: &'static str,
    pub code: Option<u32>,
}
impl Diagnostic {
    pub const fn new(status: &'static str) -> Self {
        Self { status, code: None }
    }

    pub fn launch(error: io::Error) -> Self {
        let status = match error.kind() {
            io::ErrorKind::NotFound => "executable_missing",
            io::ErrorKind::PermissionDenied => "launch_denied",
            _ => "launch_failed",
        };
        Self {
            status,
            code: error.raw_os_error().map(|v| v as u32),
        }
    }

    pub fn exited(code: Option<i32>, denied: bool) -> Self {
        // PresentMon 2.6.1 MainThread.cpp uses exit 6 for several ETW errors.
        let status = match code {
            Some(6) if denied => "etw_denied",
            Some(6) => "etw_failed",
            Some(1) => "initialization_failed",
            Some(3..=5) => "window_setup_failed",
            _ => "process_exited",
        };
        Self {
            status,
            code: code.map(|v| v as u32),
        }
    }

    pub fn sampling(fps: bool, age: f64, received: bool) -> Self {
        Self::new(if fps {
            "ok"
        } else if age < 10. {
            "waiting_frames"
        } else if received {
            "frames_stalled"
        } else {
            "no_valid_frames"
        })
    }

    pub fn json(self) -> serde_json::Value {
        let mut value = serde_json::json!({"status": self.status});
        if let Some(code) = self.code {
            value["code"] = code.into();
        }
        value
    }
}

// Drain stderr even on verbose runs. Retain only the pinned tool's exact ETW error flag.
pub fn trace_denied(input: impl Read) -> bool {
    const DENIED: &[u8] = b"error: failed to start trace session: access denied.";
    let mut pos = 0;
    let mut matched = false;
    for b in io::BufReader::new(input).bytes().map_while(Result::ok) {
        match b {
            0 | b'\r' => (),
            b'\n' => {
                matched |= pos == DENIED.len();
                pos = 0;
            }
            _ if DENIED.get(pos) == Some(&b) => pos += 1,
            _ => pos = DENIED.len() + 1,
        }
    }
    matched || pos == DENIED.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn etw_requires_specific_evidence() {
        let line = "warning: other\nerror: failed to start trace session: access denied.\r\n";
        assert!(trace_denied(line.as_bytes()));
        let wide: Vec<_> = line.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(trace_denied(wide.as_slice()));
        assert!(!trace_denied(&b"warning: access denied.\n"[..]));
        assert_eq!(Diagnostic::exited(Some(6), false).status, "etw_failed");
        assert_eq!(Diagnostic::exited(Some(6), true).status, "etw_denied");
        assert_eq!(
            Diagnostic::exited(Some(1), true).status,
            "initialization_failed"
        );
        let e = io::Error::new(io::ErrorKind::NotFound, "private path");
        assert_eq!(
            Diagnostic::launch(e).json(),
            serde_json::json!({"status":"executable_missing"})
        );
    }
    #[test]
    fn distinguish_warmup_and_stalls() {
        assert_eq!(
            Diagnostic::sampling(false, 9., false).status,
            "waiting_frames"
        );
        assert_eq!(
            Diagnostic::sampling(false, 10., false).status,
            "no_valid_frames"
        );
        assert_eq!(
            Diagnostic::sampling(false, 10., true).status,
            "frames_stalled"
        );
        assert_eq!(Diagnostic::sampling(true, 0., true).status, "ok");
    }
}
