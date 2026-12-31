//! Only local, indexed Steam games; never accept paths or launch options from the network.
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
pub use desktop::{booster_state, execute, installed, overview};

struct Game {
    id: u32,
    title: String,
    folder: String,
    state: &'static str,
    downloaded: u64,
    total: u64,
}

fn parse_manifest(id: u32, text: &str, running: bool) -> Option<Game> {
    let data = keyvalues_parser::parse(text.trim_start_matches('\u{feff}'))
        .map(keyvalues_parser::Vdf::from)
        .ok()?;
    let obj = data.value.get_obj()?;
    let field = |key: &str| {
        let [value] = obj.get(key)?.as_slice() else {
            return None;
        };
        value.get_str()
    };
    if id == 0 || field("appid")? != id.to_string() {
        return None;
    }
    let title = field("name")?;
    let folder = field("installdir")?;
    if title.trim().is_empty()
        || title.len() > 320
        || title.contains(['/', '\\', '|'])
        || title
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || folder.trim_matches(['.', ' ']).is_empty()
        || folder.contains([':', '/', '\\'])
        || folder.ends_with(['.', ' '])
    {
        return None;
    }
    let number = |key: &str| field(key)?.parse::<u64>().ok();
    let flags = number("StateFlags")?;
    let state = if running || flags & 64 != 0 {
        "running"
    } else if flags & 512 != 0 {
        "update_required"
    } else if flags & (256 | (7 << 20)) != 0 {
        "updating"
    } else if flags & 2 != 0
        || number("TargetBuildID").unwrap_or_default() > number("buildid").unwrap_or_default()
    {
        "update_required"
    } else if flags == 4 {
        "installed"
    } else {
        "state_unknown"
    };
    Some(Game {
        id,
        title: title.into(),
        folder: folder.into(),
        state,
        downloaded: number("BytesDownloaded").unwrap_or_default(),
        total: number("BytesToDownload").unwrap_or_default(),
    })
}

fn listing<'a>(games: impl Iterator<Item = &'a Game>) -> (String, String) {
    let mut text = String::new();
    for game in games {
        let line = format!(
            "{} {} | {} | {}/{}\n",
            game.id, game.title, game.state, game.downloaded, game.total
        );
        if text.len() + line.len() > 2000 {
            return ("library_partial".into(), text);
        }
        text.push_str(&line);
    }
    ("library".into(), text)
}

#[cfg(test)]
mod tests {
    use super::*;
    const MANIFEST: &str = r#""AppState" {
        "appid" "578080"
        "name" "PUBG: BATTLEGROUNDS"
        "installdir" "PUBG"
        "StateFlags" "4"
        "BytesDownloaded" "1024"
        "BytesToDownload" "2048"
    }"#;

    #[test]
    fn catalog_excludes_paths_and_checks_identity() {
        let parse = |s: &str| parse_manifest(578080, s, false);
        let game = parse(MANIFEST).unwrap();
        assert_eq!(game.folder, "PUBG");
        assert_eq!(
            listing([&game].into_iter()).1,
            "578080 PUBG: BATTLEGROUNDS | installed | 1024/2048\n"
        );
        assert_eq!(listing(std::iter::repeat(&game)).0, "library_partial");
        assert!(parse_manifest(730, MANIFEST, false).is_none());
        for invalid in [
            "..",
            "C:WINDOWS",
            "../target",
            "server/path",
            ". ",
            "target.",
        ] {
            assert!(parse(&MANIFEST.replace("\"PUBG\"", &format!("\"{invalid}\""))).is_none());
        }
    }
    #[test]
    fn state_blocks_stale_or_busy_launches() {
        for (flag, state) in [
            (4, "installed"),
            (6, "update_required"),
            (512, "update_required"),
            (256, "updating"),
            (1, "state_unknown"),
        ] {
            let input = MANIFEST.replace("\"4\"", &format!("\"{flag}\""));
            assert_eq!(parse_manifest(578080, &input, false).unwrap().state, state);
            assert_eq!(
                parse_manifest(578080, &input, true).unwrap().state,
                "running"
            );
        }
    }
}
