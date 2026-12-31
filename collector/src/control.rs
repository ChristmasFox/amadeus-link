// A bound push can carry one short-lived operation, never a path or command line.
use serde_json::{Value, json};
use std::collections::VecDeque;

#[derive(Debug, PartialEq)]
pub struct Job<'a> {
    pub id: &'a str,
    action: &'a str,
    app_id: u32,
    adapter: Option<&'a str>,
}

fn parse<'a>(reply: &'a Value, nonce: &str, now: u64) -> Option<Job<'a>> {
    if reply["state"] != "bound" {
        return None;
    }
    if let Some(legacy) = reply.get("shutdown") {
        if reply.get("control").is_some() {
            return None;
        }
        let (id, adapter) = crate::shutdown::validate(legacy, nonce, now)?;
        return Some(Job {
            id,
            action: "shutdown",
            app_id: 0,
            adapter: Some(adapter),
        });
    }
    let job = reply.get("control")?.as_object()?;
    let id = job.get("id")?.as_str()?;
    let expires = job.get("expires")?.as_u64()?;
    if job.len() != 5
        || !crate::shutdown::hex64(id)
        || !crate::shutdown::hex64(nonce)
        || job.get("nonce")?.as_str()? != nonce
        || expires <= now
        || expires - now > 15
    {
        return None;
    }
    let action = job.get("action")?.as_str()?;
    let app_id = u32::try_from(job.get("appId")?.as_u64()?).ok()?;
    if app_id >= 10_000_000 {
        return None;
    }
    match action {
        "library" | "steam_status" | "shutdown" if app_id == 0 => (),
        "launch" | "close" | "update" | "boost_start" if app_id != 0 => (),
        "boost_open" | "boost_pause" | "boost_exit" | "boost_status" => (),
        _ => return None,
    }
    Some(Job {
        id,
        action,
        app_id,
        adapter: None,
    })
}

#[derive(Default)]
pub struct Delivered(VecDeque<String>);

impl Delivered {
    pub fn accept<'a>(&mut self, reply: &'a Value, nonce: &str, now: u64) -> Option<Job<'a>> {
        let job = parse(reply, nonce, now)?;
        if self.0.iter().any(|id| id == job.id) {
            return None;
        }
        if self.0.len() >= 256 {
            self.0.pop_front();
        }
        self.0.push_back(job.id.to_owned());
        Some(job)
    }
}

impl Job<'_> {
    #[cfg(windows)]
    pub fn execute(&self) -> (String, String) {
        match self.action {
            "shutdown" => {
                let result = if crate::shutdown::request(self.adapter) {
                    "shutdown_requested"
                } else {
                    "declined"
                };
                (result.into(), String::new())
            }
            "library" | "steam_status" | "launch" | "close" | "update" => {
                crate::games::execute(self.action, self.app_id)
            }
            "boost_start" | "boost_open" | "boost_pause" | "boost_exit" | "boost_status" => {
                crate::booster::execute(self.action, self.app_id)
            }
            _ => ("declined".into(), String::new()),
        }
    }

    pub fn receipt(&self, result: &str, detail: &str) -> Value {
        if self.adapter.is_some() {
            return json!({"shutdownId":self.id, "result":result});
        }
        // The receiver owns queue states. A local result cannot impersonate one.
        let result = if (1..=40).contains(&result.len())
            && result.as_bytes()[0].is_ascii_lowercase()
            && result
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            && !matches!(
                result,
                "queued"
                    | "delivered"
                    | "busy"
                    | "unbound"
                    | "unavailable"
                    | "unknown"
                    | "expired"
                    | "rejected"
                    | "upgrade_required"
            ) {
            result
        } else {
            "unconfirmed"
        };
        // Budget for both Unicode and JSON escaping under the 4 KiB gateway limit.
        let mut text = String::new();
        let mut room = 3800usize;
        for ch in detail.chars().take(2000) {
            let ch = if ch != '\n'
                && (ch.is_control() || (!ch.is_ascii() && ch.escape_debug().count() > 1))
            {
                ' '
            } else {
                ch
            };
            let width = ch.len_utf8();
            let cost = match ch {
                '"' | '\\' => 2,
                _ if ch.is_control() => 6,
                _ => width,
            };
            if cost > room || text.len() + width > 3000 {
                break;
            }
            room -= cost;
            text.push(ch);
        }
        json!({"controlId":self.id, "result":result, "detail":text})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(action: &str, app_id: u64) -> Value {
        json!({"state":"bound","control":{"id":"b".repeat(64),"nonce":"a".repeat(64),
            "expires":115,"action":action,"appId":app_id}})
    }

    #[test]
    fn accepts_only_fixed_actions_and_matching_ids() {
        let nonce = "a".repeat(64);
        for (action, app_id) in [
            ("launch", 578080),
            ("close", 1),
            ("update", 2),
            ("boost_start", 3),
            ("boost_open", 0),
            ("boost_pause", 1),
            ("boost_exit", 0),
            ("boost_exit", 578080),
            ("steam_status", 0),
            ("boost_status", 0),
            ("shutdown", 0),
            ("library", 0),
        ] {
            let data = reply(action, app_id);
            assert_eq!(parse(&data, &nonce, 100).unwrap().action, action);
        }
        for (action, app_id) in [
            ("launch", 0),
            ("close", 0),
            ("update", 0),
            ("boost_start", 0),
            ("boost_exit", 10_000_000),
            ("steam_status", 1),
            ("shutdown", 1),
            ("library", 1),
            ("exec", 0),
            ("launch", 10_000_000),
            ("launch", u32::MAX as u64 + 1),
        ] {
            assert!(parse(&reply(action, app_id), &nonce, 100).is_none());
        }
    }

    #[test]
    fn fails_closed_on_conflict_replay_stale_or_unbound() {
        let nonce = "a".repeat(64);
        let mut seen = Delivered::default();
        let mut data = reply("shutdown", 0);
        assert!(seen.accept(&data, &nonce, 99).is_none());
        assert!(seen.accept(&data, &nonce, 115).is_none());
        assert!(seen.accept(&data, &"c".repeat(64), 100).is_none());
        data["state"] = json!("unbound");
        assert!(seen.accept(&data, &nonce, 100).is_none());
        data["state"] = json!("bound");
        assert!(seen.accept(&data, &nonce, 100).is_some());
        data["control"]["nonce"] = json!("d".repeat(64));
        assert!(seen.accept(&data, &"d".repeat(64), 100).is_none());
        data["control"]["args"] = json!("/f");
        assert!(parse(&data, &"d".repeat(64), 100).is_none());
        let mut both = reply("library", 0);
        both["shutdown"] =
            json!({"id":"e".repeat(64),"adapter":"f".repeat(64),"nonce":nonce,"expires":115});
        assert!(parse(&both, &nonce, 100).is_none());
        both.as_object_mut().unwrap().remove("control");
        let job = parse(&both, &nonce, 100).unwrap();
        assert_eq!(
            job.receipt("declined", ""),
            json!({"shutdownId":"e".repeat(64),"result":"declined"})
        );
    }

    #[test]
    fn detail_is_bounded_after_encoding() {
        let data = reply("library", 0);
        let job = parse(&data, &"a".repeat(64), 100).unwrap();
        for invalid in [
            "",
            "unknown",
            "queued",
            "delivered",
            "busy",
            "bad result",
            "upgrade_required",
        ] {
            assert_eq!(job.receipt(invalid, "")["result"], "unconfirmed");
        }
        for s in ["🧑", "中", "a", "\"", "\n"] {
            let receipt = job.receipt("ok", &s.repeat(4000));
            let text = receipt["detail"].as_str().unwrap();
            assert!(text.len() <= 3000 && text.chars().count() <= 2000);
            assert!(serde_json::to_vec(&receipt).unwrap().len() <= 4096);
        }
    }
}
