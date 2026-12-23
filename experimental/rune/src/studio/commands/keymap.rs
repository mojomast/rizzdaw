//! Main-window navigation only. Page is the command ID, never the translated
//! label or the feature-dependent row index. Studio still owns all dispatch;
//! the active profile supplies both the palette and fallback navigation.
use super::{Action, COMMANDS, Cow, Navigate, Page};
use std::fmt::Write;

/// Exact logical chords. No Shift (physical float toggles), AltGr, additional
/// modifiers, unmodified performance keys or key-up events in this vocabulary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Chord {
    Primary(u8),
    Alt(u8),
}

#[derive(Debug, PartialEq, Eq)]
enum Conflict {
    UnsupportedPage,
    DuplicatePage,
    TooManyBindings,
    Reserved(Chord),
    Collision(Chord, &'static str, &'static str),
}

/// Any local owner vetoes main-window lookup. In particular, a floating
/// panel declining a key is not permission to run it on the underlying page.
/// This restriction is for profile lookup, not existing shared transport.
#[derive(Default)]
struct Owners {
    text_or_ime: bool,
    modal_or_menu: bool,
    performance: bool,
    floating: bool,
}

pub(super) struct Profile {
    bindings: Vec<(Chord, Page, &'static str)>,
}

impl Default for Profile {
    fn default() -> Self {
        Self::build(&[]).expect("Studio navigation defaults must be conflict-free")
    }
}

impl Profile {
    pub(super) fn producer() -> Self {
        Self::build(&[
            (Page::Notes, &[Chord::Primary(5), Chord::Alt(2)]),
            (Page::Drums, &[Chord::Primary(6), Chord::Alt(1)]),
        ])
        .expect("Producer navigation must be conflict-free")
    }

    /// Called only at Studio fallback, after capture and local owners declined.
    pub(super) fn destination(&self, event: &rune::KeyEvent, floating: bool) -> Option<Page> {
        use rune::Key;
        let m = event.mods;
        if m.shift {
            return None;
        }
        let chord = match &event.key {
            Key::Command(c)
                if !m.alt
                    && !(if cfg!(target_os = "macos") {
                        m.ctrl
                    } else {
                        m.logo
                    }) =>
            {
                Chord::Primary(c.to_digit(10)? as u8)
            }
            Key::Text(k) if m.alt && !m.cmd && !m.ctrl && !m.logo => {
                let &[digit @ b'0'..=b'9'] = k.as_bytes() else {
                    return None;
                };
                Chord::Alt(digit - b'0')
            }
            _ => return None,
        };
        self.resolve(
            chord,
            Owners {
                floating,
                ..Default::default()
            },
        )
        .map(|(page, _)| page)
    }

    /// Replace complete rows (including aliases), checking only the final
    /// mapping so swaps are atomic. An empty row explicitly unbinds a page.
    fn build(overrides: &[(Page, &[Chord])]) -> Result<Self, Conflict> {
        for (i, &(page, keys)) in overrides.iter().enumerate() {
            if !COMMANDS
                .iter()
                .any(|&(_, _, action)| matches!(action, Navigate(p, _) if p == page))
            {
                return Err(Conflict::UnsupportedPage);
            }
            if overrides[..i].iter().any(|&(p, _)| p == page) {
                return Err(Conflict::DuplicatePage);
            }
            if keys.len() > 2 {
                return Err(Conflict::TooManyBindings);
            }
        }
        let mut profile = Self {
            bindings: Vec::new(),
        };
        for &(name, _, action) in COMMANDS {
            let Navigate(page, defaults) = action else {
                continue;
            };
            let keys = overrides
                .iter()
                .find(|&&(p, _)| p == page)
                .map_or(defaults, |&(_, keys)| keys);
            for &key in keys {
                // Leave zoom, bottom panels, browser and Routing alone; don't
                // infer that an undocumented Alt+digit is free on every host.
                if !matches!(key, Chord::Primary(1 | 4..=6 | 8) | Chord::Alt(1..=4 | 6)) {
                    return Err(Conflict::Reserved(key));
                }
                if let Some((_, other)) = profile.resolve(key, Owners::default()) {
                    return Err(Conflict::Collision(key, other, name));
                }
                profile.bindings.push((key, page, name));
            }
        }
        Ok(profile)
    }

    fn resolve(&self, key: Chord, owners: Owners) -> Option<(Page, &'static str)> {
        if owners.text_or_ime || owners.modal_or_menu || owners.performance || owners.floating {
            return None;
        }
        self.bindings
            .iter()
            .find(|&&(k, _, _)| k == key)
            .map(|&(_, page, name)| (page, name))
    }

    /// Search canonical spellings; the palette translates Ctrl to Cmd only
    /// when painting the same hint and exposing the accessible option label.
    pub(super) fn hint(&self, action: Action, fixed: &'static str) -> Cow<'static, str> {
        let Navigate(page, _) = action else {
            return fixed.into();
        };
        let mut text = String::new();
        for &(key, target, _) in &self.bindings {
            if page != target {
                continue;
            }
            if !text.is_empty() {
                text.push_str(" / ");
            }
            let _ = match key {
                Chord::Primary(n) => write!(text, "Ctrl+{n}"),
                Chord::Alt(n) => write!(text, "Alt+{n}"),
            };
        }
        text.into()
    }
}

#[cfg(test)]
mod tests {
    use super::{Chord::*, *};
    use crate::commands::{OPEN_NOTES, State, localize, shortcut};

    fn search(state: &mut State, query: &str) -> Vec<&'static str> {
        state.query.text = query.into();
        state.results().iter().map(|&i| COMMANDS[i].0).collect()
    }

    #[test]
    fn defaults_keep_canonical_and_displayed_aliases_searchable() {
        let mut state = State::default();
        for key in ["Ctrl+5", "Alt+1", &shortcut("Ctrl+5")] {
            assert_eq!(search(&mut state, key), [OPEN_NOTES]);
        }
        assert_eq!(search(&mut state, "Ctrl+Shift+Z"), ["Redo"]);
        assert_eq!(search(&mut state, "Ctrl+2"), ["Mixer"]);
        assert_eq!(search(&mut state, "Alt+2"), ["Drums / step sequencer"]);
    }

    #[test]
    fn swap_and_unbind_change_lookup_search_and_display_together() {
        let mut state = State {
            profile: Profile::build(&[
                (Page::Notes, &[Primary(4), Alt(1)]),
                (Page::Edit, &[Primary(5)]),
                (Page::Output, &[]),
            ])
            .unwrap(),
            ..Default::default()
        };
        assert_eq!(search(&mut state, "Ctrl+5"), ["Edit clips"]);
        assert_eq!(search(&mut state, "Ctrl+4"), [OPEN_NOTES]);
        let (_, fixed, action) = COMMANDS[state.results()[0]];
        assert_eq!(
            localize(state.profile.hint(action, fixed)),
            shortcut("Ctrl+4 / Alt+1")
        );
        assert!(matches!(
            state.profile.resolve(Primary(4), Owners::default()),
            Some((Page::Notes, _))
        ));
        assert!(
            state
                .profile
                .resolve(Primary(8), Owners::default())
                .is_none()
        );
        assert!(search(&mut state, "Ctrl+8").is_empty());
        assert_eq!(search(&mut state, "Export WAV"), ["Export WAV / output"]);
    }

    #[test]
    fn collisions_include_secondary_bindings_and_reject_invalid_rows() {
        assert_eq!(
            Profile::build(&[(Page::Drums, &[Primary(6), Alt(1)])]).err(),
            Some(Conflict::Collision(
                Alt(1),
                OPEN_NOTES,
                "Drums / step sequencer"
            ))
        );
        assert!(matches!(
            Profile::build(&[(Page::Notes, &[Primary(5), Primary(5)])]),
            Err(Conflict::Collision(Primary(5), _, _))
        ));
        assert_eq!(
            Profile::build(&[(Page::Edit, &[]), (Page::Edit, &[])]).err(),
            Some(Conflict::DuplicatePage)
        );
        assert_eq!(
            Profile::build(&[(Page::Mixer, &[])]).err(),
            Some(Conflict::UnsupportedPage)
        );
        for key in [
            Primary(0),
            Primary(2),
            Primary(3),
            Primary(7),
            Primary(9),
            Alt(5),
            Alt(10),
        ] {
            assert_eq!(
                Profile::build(&[(Page::Notes, &[key])]).err(),
                Some(Conflict::Reserved(key))
            );
        }
    }

    #[test]
    fn local_owners_veto_even_remapped_navigation() {
        let profile = Profile::build(&[(Page::Arrange, &[]), (Page::Edit, &[Primary(1)])]).unwrap();
        assert!(matches!(
            profile.resolve(Primary(1), Owners::default()),
            Some((Page::Edit, _))
        ));
        for owners in [
            Owners {
                text_or_ime: true,
                ..Default::default()
            },
            Owners {
                modal_or_menu: true,
                ..Default::default()
            },
            Owners {
                performance: true,
                ..Default::default()
            },
            Owners {
                floating: true,
                ..Default::default()
            },
        ] {
            assert!(profile.resolve(Primary(1), owners).is_none());
        }
    }
}
