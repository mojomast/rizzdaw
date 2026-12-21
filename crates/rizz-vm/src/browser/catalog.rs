//! Shared sound metadata and catalogue search. Exact shelf identities are distinct from normalized text.
use super::SoundKind;
pub const ROOTS: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];
#[derive(Debug)]
pub struct Sample {
    pub path: String,
    pub name: String,
    pub kind: SoundKind,
    pub category: String,
    pub factory: bool,
    pub bpm: Option<f64>,
    pub key: String,
    pub tags: String,
    pub genre: String,
    pub character: String,
    pub directory: String,
    forge: Option<&'static rizz_dsp::forge::presets::Preset>,
    search: String,
}

impl Sample {
    /// Constructed on the index worker. Keep the exact path for import.
    pub fn new(path: String, relative: &str) -> Self {
        let (directory, name) = relative.rsplit_once(['/', '\\']).unwrap_or(("", relative));
        Self {
            path,
            name: name.into(),
            directory: directory.into(),
            search: normalize(relative),
            kind: SoundKind::Audio,
            forge: None,
            category: "Samples".into(),
            factory: false,
            bpm: None,
            key: String::new(),
            tags: String::new(),
            genre: String::new(),
            character: String::new(),
        }
    }

    pub fn index_metadata(&mut self) {
        if self.forge.is_none() {
            self.index_facets();
        }
        self.search.push_str(&normalize(&format!(
            " {} {} {} {} {} {}",
            self.name,
            self.category,
            self.genre,
            self.character,
            self.summary(),
            if self.factory { "factory" } else { "user" }
        )));
    }

    pub fn summary(&self) -> String {
        let mut parts = vec![];
        if let Some(bpm) = self.bpm {
            parts.push(format!("{bpm} BPM"));
        }
        for field in [&self.key, &self.tags, &self.directory] {
            if !field.is_empty() {
                parts.push(field.clone());
            }
        }
        parts.join(" · ")
    }
}

fn normalize(text: &str) -> String {
    text.replace('\\', "/")
        .replace('♯', "#")
        .replace('♭', "b")
        .to_lowercase()
}

/// Match a Forge playable-note range against one scoped key term. A Forge
/// range describes playable notes, not a scale: match a musical key
/// (including the browser's minor keys) by tonic, while an explicit octave
/// still pins one MIDI note.
pub(crate) fn forge_key_matches(key_range: [u8; 2], query: &str) -> bool {
    let query = normalize(query);
    let [lo, hi] = key_range;
    if let Some(root) = super::audition::tonic(&query) {
        return (lo..=hi).any(|k| k % 12 == root as u8);
    }
    let mut chars = query.chars();
    let base: i16 = match chars.next().map(|c| c.to_ascii_uppercase()) {
        Some('C') => 0,
        Some('D') => 2,
        Some('E') => 4,
        Some('F') => 5,
        Some('G') => 7,
        Some('A') => 9,
        Some('B') => 11,
        _ => return false,
    };
    let root = match chars.clone().next() {
        Some('#') => {
            chars.next();
            base + 1
        }
        Some('b') => {
            chars.next();
            base - 1
        }
        _ => base,
    };
    chars.as_str().parse::<i8>().is_ok_and(|n| {
        let key = (i16::from(n) + 1) * 12 + root;
        (i16::from(lo)..=i16::from(hi)).contains(&key)
    })
}

impl Sample {
    pub fn preset(&self) -> Option<&'static rizz_dsp::forge::presets::Preset> {
        self.forge
    }
    /// Category also describes where a file was found. In particular a Kits
    /// folder may contain audio, MIDI, projects and actual drum recipes.
    pub fn sound_type(&self) -> &'static str {
        match self.kind {
            SoundKind::Audio if self.category == "Loops" => "loop",
            SoundKind::Audio => "sample",
            SoundKind::Midi => "midi",
            SoundKind::Project if self.category == "Templates" => "template",
            SoundKind::Project => "song",
            SoundKind::Rack | SoundKind::DrumKit(_) => "kit",
            SoundKind::Device(_) => "device",
            SoundKind::Chain(_) => "chain",
            SoundKind::Inspire(_) => "inspire",
            SoundKind::Forge(_) => "forge",
            SoundKind::MusicRack(_) => "rack",
            SoundKind::Style(_) => "style",
        }
    }

    /// Prefer explicit fields or scoped tokens. Only recognized words in
    /// legacy flat tags become facets; keep all other words in free search.
    fn index_facets(&mut self) {
        let tags = normalize(&self.tags);
        let scoped = |prefix: &str| {
            tags.split([' ', ',', ';'])
                .filter_map(|s| s.strip_prefix(prefix))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        };
        if self.genre.is_empty() {
            self.genre = scoped("genre:");
        }
        if self.character.is_empty() {
            self.character = scoped("character:");
        }
        let infer_genre = self.genre.is_empty();
        let infer_character = self.character.is_empty();
        let mut words = tags;
        if !self.factory || matches!(self.kind, SoundKind::DrumKit(_)) {
            words.push_str(&normalize(&format!(" {} {}", self.directory, self.name)));
        }
        let words = words
            .replace("hip hop", "hip-hop")
            .replace("half time", "half-time");
        for word in words.split(|c: char| !c.is_alphanumeric() && !matches!(c, '-' | ':')) {
            let values = match word {
                "house" | "techno" | "garage" | "dubstep" | "trap" | "ambient" | "downtempo"
                | "disco" | "funk" | "soul" | "hip-hop" | "hiphop" | "pop" | "breaks" | "dnb"
                | "rock" | "jazz" | "drum-and-bass" | "trance" | "electronic"
                    if infer_genre =>
                {
                    &mut self.genre
                }
                "bright" | "dark" | "warm" | "dusty" | "deep" | "light" | "liquid" | "swing"
                | "half-time" | "straight" | "wobble" | "growl" | "layered" | "parallel"
                | "soft" | "hard" | "wide" | "clean" | "punchy" | "gritty" | "smooth"
                | "island"
                    if infer_character =>
                {
                    &mut self.character
                }
                _ => continue,
            };
            if !values.split_whitespace().any(|v| v == word) {
                if !values.is_empty() {
                    values.push(' ');
                }
                values.push_str(word);
            }
        }
    }

    /// Factory identity is the full catalog name, including any slash in a
    /// division. The path is a shelf key, never a filesystem lookup.
    pub fn forge(p: &'static rizz_dsp::forge::presets::Preset) -> Self {
        let note = |key: u8| {
            let pitch = ROOTS[usize::from(key % 12)];
            format!("{pitch}{}", i16::from(key / 12) - 1)
        };
        let [lo, hi] = p.key_range;
        let mut item = Self::new(format!("rizz://Forge/{}", p.name), "");
        item.kind = SoundKind::Forge(p.name);
        item.name = p.name.into();
        item.category = "Forge".into();
        item.factory = true;
        item.forge = Some(p);
        item.key = format!("{}–{}", note(lo), note(hi));
        item.tags = format!("{} · {} · {} · {}", p.bank, p.genre, p.character, item.key);
        item.index_metadata();
        item.search.push(' ');
        item.search.push_str(&normalize(&p.tags.join(" ")));
        item
    }

    pub fn matches_term(&self, term: &str) -> bool {
        let Some((field, query)) = term.split_once(':') else {
            return self.search.contains(term);
        };
        if let Some(p) = self.forge {
            let tag = |value: &str| {
                value
                    .split_whitespace()
                    .any(|word| word.eq_ignore_ascii_case(query))
            };
            match field {
                "genre" => return tag(p.genre),
                "character" => return tag(p.character),
                "bank" => {
                    return tag(p.bank)
                        || p.tags
                            .first()
                            .is_some_and(|s| s.eq_ignore_ascii_case(query));
                }
                "key" => return forge_key_matches(p.key_range, query),
                _ => {}
            }
        }
        match field {
            "key" => self
                .key
                .split_whitespace()
                .any(|k| k.eq_ignore_ascii_case(query)),
            "type" => {
                let kind = query.strip_suffix('s').unwrap_or(query);
                self.sound_type() == kind
                    || matches!(
                        (kind, self.kind),
                        ("audio", SoundKind::Audio)
                            | ("project", SoundKind::Project)
                            | ("effect", SoundKind::Device(_))
                    )
            }
            "character" | "genre" => {
                let values = if field == "genre" {
                    &self.genre
                } else {
                    &self.character
                };
                !query.is_empty()
                    && values
                        .split([' ', ',', ';'])
                        .any(|v| v.eq_ignore_ascii_case(query))
            }
            _ => self.search.contains(term),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub enum Shelf<'a> {
    #[default]
    All,
    Factory,
    User,
    Favorites(&'a [String]),
    Recent(&'a [String]),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    #[default]
    Original,
    Name,
    Type,
    Key,
    Genre,
    Character,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Filter<'a> {
    pub category: Option<&'a str>,
    pub shelf: Shelf<'a>,
    pub sort: Sort,
}

impl Filter<'_> {
    /// Results are indices into this immutable snapshot only. Recent takes precedence over sorting.
    pub fn search(self, samples: &[Sample], query: &str, rows: &mut Vec<usize>) {
        let normalized = normalize(query);
        let terms: Vec<_> = normalized.split_whitespace().collect();
        rows.clear();
        rows.extend(samples.iter().enumerate().filter_map(|(i, sample)| {
            let shelf = match self.shelf {
                Shelf::Factory => sample.factory,
                Shelf::User => !sample.factory,
                Shelf::Favorites(items) | Shelf::Recent(items) => items.contains(&sample.path),
                Shelf::All => true,
            };
            (shelf
                && self.category.is_none_or(|category| {
                    sample.category == category
                        || sample
                            .sound_type()
                            .eq_ignore_ascii_case(category.trim_end_matches('s'))
                })
                && terms.iter().all(|&t| sample.matches_term(t)))
            .then_some(i)
        }));
        if let Shelf::Recent(recent) = self.shelf {
            rows.sort_by_key(|&i| recent.iter().position(|p| p == &samples[i].path));
        } else if self.sort != Sort::Original {
            rows.sort_by_cached_key(|&i| {
                let item = &samples[i];
                let group = match self.sort {
                    Sort::Type => normalize(item.sound_type()),
                    Sort::Key => normalize(&item.key),
                    Sort::Genre => normalize(item.forge.map_or(item.genre.as_str(), |p| p.genre)),
                    Sort::Character => {
                        normalize(item.forge.map_or(item.character.as_str(), |p| p.character))
                    }
                    _ => String::new(),
                };
                (group, normalize(&item.name), i)
            });
        }
    }
}

pub fn kind(relative: &str) -> Option<SoundKind> {
    let lower = relative.to_lowercase();
    match lower.rsplit_once('.')?.1 {
        "wav" | "flac" | "mp3" | "ogg" => Some(SoundKind::Audio),
        "mid" | "midi" => Some(SoundKind::Midi),
        "rizz" | "json" => Some(SoundKind::Project),
        _ => None,
    }
}

/// Index a user file from a relative display path and a host-verified kit flag.
/// The original import path must survive normalization unchanged.
pub fn file(path: &str, relative: &str, verified_kit: bool) -> Option<Sample> {
    let mut sample = Sample::new(path.to_owned(), relative);
    sample.kind = kind(relative)?;
    if relative.to_lowercase().ends_with(".json")
        && !relative.to_lowercase().ends_with(".rizz.json")
        && verified_kit
    {
        sample.kind = SoundKind::Rack;
    }
    // Normalize before splitting: a Unicode accidental is part of the key,
    // never a delimiter after a natural. Keep the original import path.
    let normalized = relative.replace('♯', "#").replace('♭', "b");
    let parts: Vec<_> = normalized
        .split(|c: char| !c.is_alphanumeric() && c != '#')
        .collect();
    let has = |tag| parts.iter().any(|p| p.eq_ignore_ascii_case(tag));
    sample.category = match sample.kind {
        SoundKind::Rack => "Kits",
        _ if has("kit") || has("kits") => "Kits",
        SoundKind::Midi => "MIDI",
        SoundKind::Audio if has("loop") || has("loops") => "Loops",
        SoundKind::Audio => "Samples",
        SoundKind::Project if has("template") || has("templates") => "Templates",
        SoundKind::Project
            if relative.to_lowercase().ends_with(".json") && !has("rizz") && !has("songs") =>
        {
            return None;
        }
        SoundKind::Project => "Songs",
        _ => return None,
    }
    .into();
    let mut ambiguous = false;
    for token in parts {
        let lower = token.to_lowercase();
        if let Ok(bpm) = lower.trim_end_matches("bpm").parse::<u16>()
            && (20..=999).contains(&bpm)
        {
            sample.bpm = Some(f64::from(bpm));
        }
        if super::audition::tonic(token).is_some() {
            ambiguous |= !sample.key.is_empty() && !sample.key.eq_ignore_ascii_case(token);
            sample.key = token.into();
        }
    }
    if ambiguous && sample.kind == SoundKind::Audio {
        sample.key.clear();
    }
    sample.index_metadata();
    Some(sample)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forge_key_menu_preserves_minor_roots_and_explicit_octaves() {
        let presets = &rizz_dsp::forge::presets::ALL;
        let items: Vec<_> = presets.iter().map(Sample::forge).collect();
        let mut rows = Vec::new();
        let filter = Filter::default();
        filter.search(&items, "", &mut rows);
        assert_eq!(rows, (0..presets.len()).collect::<Vec<_>>());
        for (root, name) in ROOTS.iter().enumerate() {
            let expected: Vec<_> = presets
                .iter()
                .enumerate()
                .filter_map(|(i, preset)| {
                    let [lo, hi] = preset.key_range;
                    (0..=127_usize)
                        .any(|midi| midi % 12 == root && (lo..=hi).contains(&(midi as u8)))
                        .then_some(i)
                })
                .collect();
            assert!(!expected.is_empty());
            for suffix in ["", "m"] {
                let query = format!("key:{name}{suffix}");
                filter.search(&items, &query, &mut rows);
                assert_eq!(rows, expected, "{query}");
            }
        }
        for (query, midi) in [("key:F♯3", 54), ("key:G♭3", 54), ("key:G♭2", 42)] {
            filter.search(&items, query, &mut rows);
            for (i, preset) in presets.iter().enumerate() {
                let [lo, hi] = preset.key_range;
                assert_eq!(rows.contains(&i), (lo..=hi).contains(&midi), "{query}");
            }
        }
        for query in ["key:F#m3", "key:coffee", "key:F#99"] {
            filter.search(&items, query, &mut rows);
            assert!(rows.is_empty(), "{query}");
        }
    }

    #[test]
    fn file_keys_are_exact_and_scoped_terms_keep_hyphens_and_types() {
        let items = [
            "Loops/hip-hop half-time F♯m.wav",
            "Samples/hip-hop half-time F#.wav",
            "Songs/Session.rizz",
            "Templates/Session.rizz",
        ]
        .map(|path| file(path, path, false).unwrap());
        let mut rows = Vec::new();
        for (query, expected) in [
            ("genre:hip-hop character:half-time key:F#m", 0),
            ("key:F#", 1),
            ("type:loop", 0),
            ("type:sample", 1),
            ("type:song", 2),
            ("type:template", 3),
        ] {
            Filter::default().search(&items, query, &mut rows);
            assert_eq!(rows, [expected], "{query}");
        }
    }

    #[test]
    fn combined_query_keeps_recent_order_and_distinct_same_name_files() {
        let items = ["Rain", "Wind", "Room"].map(|dir| {
            let path = format!("{dir}/Pad.wav");
            let mut item = Sample::new(path.clone(), &path);
            item.tags = "genre:ambient character:warm".into();
            item.key = if dir == "Wind" { "A" } else { "F#" }.into();
            item.index_metadata();
            item
        });
        let recent = [
            items[2].path.clone(),
            items[1].path.clone(),
            items[0].path.clone(),
        ];
        let mut rows = vec![99];
        let filter = Filter {
            category: Some("Samples"),
            shelf: Shelf::Recent(&recent),
            sort: Sort::Name,
        };
        filter.search(&items, "PAD genre:ambient key:F♯ character:warm", &mut rows);
        assert_eq!(rows, [2, 0]);
        filter.search(&items, "type:midi", &mut rows);
        assert!(rows.is_empty());
    }
}
