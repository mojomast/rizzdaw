//! Independent user-local selections. Never rewrite layout or document data.
use super::{Profile, Studio, Theme};
use crate::art::theme;
use std::{
    fs,
    io::{self, Read, Write},
    path::Path,
};

const NAV: &str = "navigation-profile.txt";
const THEME: &str = "semantic-theme.txt";

fn read(path: &Path) -> Option<String> {
    if !path.is_absolute() || !fs::symlink_metadata(path).ok()?.is_file() {
        return None;
    }
    let mut value = String::new();
    fs::File::open(path)
        .ok()?
        .take(65)
        .read_to_string(&mut value)
        .ok()?;
    (value.len() <= 64).then_some(value)
}

pub(super) fn load(dir: &Path) -> (Profile, Option<Theme>) {
    // Only named, conflict-checked profiles enter dispatch, never raw chords.
    let profile = match read(&dir.join(NAV)).as_deref().map(str::trim) {
        Some("producer") => Profile::producer(),
        _ => Profile::default(),
    };
    (
        profile,
        read(&dir.join(THEME)).as_deref().and_then(Theme::parse),
    )
}

fn save(dir: &Path, name: &str, value: Option<&str>) -> io::Result<()> {
    if !dir.is_absolute() {
        return Err(io::Error::other("User data directory unavailable"));
    }
    let path = dir.join(name);
    let Some(value) = value else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    };
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!("{name}.{}.tmp", rizz_core::ProjectId::new()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = writeln!(file, "{value}").and_then(|()| file.sync_all());
    drop(file);
    result
        .and_then(|()| fs::rename(&tmp, path))
        .inspect_err(|_| {
            let _ = fs::remove_file(tmp);
        })
}

pub(super) fn keyboard(s: &mut Studio, producer: bool) {
    if let Err(e) = save(&s.paths.local, NAV, producer.then_some("producer")) {
        s.notice = format!("Keyboard profile unchanged: {e}");
        return;
    }
    s.commands.profile = if producer {
        Profile::producer()
    } else {
        Profile::default()
    };
    s.notice = if producer {
        "Saved Producer: Alt+1 Drums · Alt+2 Notes"
    } else {
        "Factory restored: Alt+1 Notes · Alt+2 Drums"
    }
    .into();
}

pub(super) fn semantic(s: &mut Studio, choice: Option<Theme>) {
    if let Err(e) = save(&s.paths.local, THEME, choice.map(Theme::id)) {
        s.notice = format!("Semantic theme unchanged: {e}");
        return;
    }
    theme::set_saved(choice);
    s.notice = format!(
        "Saved semantic theme: {}",
        choice.map_or("Direction", Theme::id)
    );
    if theme::environment().is_some() {
        s.notice
            .push_str(" · RIZZ_STUDIO_THEME overrides this session");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{COMMANDS, OPEN_NOTES};

    #[test]
    fn independent_roundtrip_validation_and_reset() -> io::Result<()> {
        let dir = std::env::temp_dir().join(format!("prefs-{}", rizz_core::ProjectId::new()));
        let check = |keys: &str, expected| {
            let (profile, theme) = load(&dir);
            let &(_, fixed, action) = COMMANDS.iter().find(|row| row.0 == OPEN_NOTES).unwrap();
            assert_eq!(profile.hint(action, fixed), keys);
            assert_eq!(theme, expected);
        };
        check("Ctrl+5 / Alt+1", None);
        assert!(!dir.exists());
        fs::create_dir(&dir)?;
        let layout = dir.join("layout.json");
        fs::write(&layout, "untouched")?;
        save(&dir, NAV, Some("producer"))?;
        save(&dir, THEME, Some("midnight"))?;
        check("Ctrl+5 / Alt+2", Some(Theme::Midnight));
        save(&dir, NAV, None)?;
        check("Ctrl+5 / Alt+1", Some(Theme::Midnight));
        fs::write(dir.join(NAV), "producer\nAlt+5")?;
        fs::write(dir.join(THEME), format!("midnight{}", " ".repeat(80)))?;
        check("Ctrl+5 / Alt+1", None);
        save(&dir, NAV, Some("producer"))?;
        save(&dir, THEME, None)?;
        check("Ctrl+5 / Alt+2", None);
        assert!(save(&layout, NAV, Some("producer")).is_err());
        assert_eq!(fs::read_to_string(layout)?, "untouched");
        fs::remove_dir_all(dir)
    }
}
