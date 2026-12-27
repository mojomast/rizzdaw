use super::{Page, Palette, Studio};
use rizz_core::{ConstantTempoMap, TimeMap};
use rizzdaw_rune::controller::export::{ExportProgress, WavDepth, WavRange, stem_folder_label};
use rune::{El, FileDialogOptions, TextEdit, TextStyle, Tx, el, text_input};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread::JoinHandle,
    time::Duration,
};

#[cfg(feature = "workspace-experimental")]
#[path = "output/report.rs"]
mod report;
#[cfg(feature = "workspace-experimental")]
#[path = "output/tasks.rs"]
mod tasks;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Product {
    #[default]
    Mix,
    Stems,
    Delivery,
}

struct Destination {
    path: TextEdit,
    // A chosen folder remains native, including non-UTF-8 paths. Never
    // reconstruct it from the preview string.
    native_parent: Option<PathBuf>,
    source: PathBuf,
    doc: std::sync::Weak<rizz_core::Document>,
    revision: u64,
    rate: u32,
    depth: WavDepth,
    range: WavRange,
    selection: (usize, usize),
}

impl Destination {
    fn path(&self) -> &Path {
        self.native_parent
            .as_deref()
            .unwrap_or_else(|| Path::new(&self.path.text))
    }

    fn current(&self, s: &Studio) -> bool {
        // Save As can adopt another project path without replacing the document.
        self.source == s.song.ctl.source()
            && self.doc.ptr_eq(&Arc::downgrade(s.song.doc()))
            && self.revision == s.song.ctl.document_revision()
            && self.rate == s.song.ctl.render_rate()
            && self.depth == s.output.depth
            && Some(self.range) == range(s)
            && (!matches!(self.range, WavRange::Ticks(..)) || self.selection == (s.track, s.clip))
    }
}

// A completed measurement belongs to the render snapshot. The user can
// adjust gain, change range, or undo while the worker drains its last block.
struct RenderStamp {
    // A replaced project may start again at revision zero; bind the report to
    // the exact immutable document snapshot as well as its numeric revision.
    // A strong handle prevents Arc address reuse until the next export.
    doc: Arc<rizz_core::Document>,
    revision: u64,
    gain: f32,
    rate: u32,
    range: WavRange,
    selection: (usize, usize),
    depth: WavDepth,
}

impl RenderStamp {
    fn matches(&self, s: &Studio) -> bool {
        Arc::ptr_eq(&self.doc, s.song.doc())
            && self.revision == s.song.ctl.document_revision()
            && self.rate == s.song.ctl.render_rate()
            && Some(self.range) == range(s)
            && (!matches!(self.range, WavRange::Ticks(..)) || self.selection == (s.track, s.clip))
            && self.depth == s.output.depth
    }
}

#[derive(Default)]
pub struct State {
    job: Option<JoinHandle<anyhow::Result<PathBuf>>>,
    #[cfg(feature = "workspace-experimental")]
    tasks: tasks::Tasks,
    progress: ExportProgress,
    stamp: Option<RenderStamp>,
    choosing: bool,
    product: Product,
    manual: Option<Destination>,
    focus_path_opener: Option<Product>,
    message: String,
    depth: WavDepth,
    region: usize,
    last: Option<PathBuf>,
}

impl State {
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    // ExportProgress::cancel arbitrates the final race with publication.
    // Only offer it for the three phases before that boundary.
    fn cancellable(&self) -> bool {
        self.job.as_ref().is_some_and(|job| !job.is_finished())
            && matches!(
                self.progress.stage(),
                "Preparing" | "Rendering" | "Saving audio"
            )
    }
}

fn range(s: &Studio) -> Option<WavRange> {
    Some(match s.output.region {
        1 => WavRange::Loop,
        2 => {
            let clip = s.selected()?;
            WavRange::Ticks(clip.start().get(), clip.end().get())
        }
        _ => WavRange::Song,
    })
}

fn ready(s: &mut Studio) -> bool {
    if s.output.busy() || s.output.choosing || s.prompt.is_some() {
        return false;
    }
    if s.record.active() {
        s.notice = "Commit or cancel the current take first".into();
        return false;
    }
    if s.automation.active() || s.song.ctl.undo_stack().in_gesture() || super::forge::pending(s) {
        s.notice = "Finish the current edit before rendering".into();
        return false;
    }
    true
}

fn report(s: &mut Studio, message: impl Into<String>) {
    s.output.message = message.into();
    s.notice.clone_from(&s.output.message);
}

// Studio::request uses this notice when a transition is blocked by the job.
// It expires at join, unlike a save error or other intervening notice.
pub(crate) const WAIT_NOTICE: &str = "Wait for WAV export to finish";

fn begin_job(s: &mut Studio, progress: ExportProgress, job: JoinHandle<anyhow::Result<PathBuf>>) {
    // The busy footer already shows render activity. Leave the notice slot
    // free for work done while the snapshot renders on another thread.
    s.notice.clear();
    s.output.message = progress_text(&progress);
    s.output.progress = progress;
    s.output.job = Some(job);
    s.output.manual = None;
    #[cfg(feature = "workspace-experimental")]
    tasks::begin(&mut s.output);
}

fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    let minutes = seconds / 60;
    if minutes < 60 {
        format!("{minutes:02}:{:02}", seconds % 60)
    } else {
        format!("{}:{:02}:{:02}", minutes / 60, minutes % 60, seconds % 60)
    }
}

fn progress_text(progress: &ExportProgress) -> String {
    let percent = progress.percent();
    let elapsed = clock(progress.elapsed());
    if progress.cancelled() {
        return format!("Cancelling…   ·   {percent}%   ·   Elapsed {elapsed}");
    }
    let stage = progress.stage();
    let eta = progress.eta().map_or_else(|| "—".into(), clock);
    format!("{percent}%   ·   {stage}   ·   Elapsed {elapsed}   ·   ETA {eta}")
}

pub fn cancel_path(s: &mut Studio) -> bool {
    if s.output.manual.take().is_none() {
        return false;
    }
    if s.page == Page::Output {
        s.output.focus_path_opener = Some(s.output.product);
    }
    report(s, "Export cancelled · no files written");
    true
}

/// Keyboard ownership for the inline export destination. Activation and
/// traversal still reach the visible controls; other keys cannot edit the
/// hidden arrangement while the destination is armed.
pub(crate) fn capture_path_key(s: &mut Studio, event: &rune::KeyEvent, tx: &mut Tx) -> bool {
    if s.page != Page::Output {
        return false;
    }
    let Some(entry) = s.output.manual.as_mut() else {
        return false;
    };
    if event.key == rune::Key::Escape {
        cancel_path(s);
        tx.instant();
        return true;
    }
    if !crate::extended_modifier(tx) && event.edit_command_on(tx.key_platform()) == Some('a') {
        if entry.native_parent.is_some() {
            // A native parent folder is shown read-only. Swallow the chord so
            // it cannot reach hidden arrangement selection; there is no inline
            // text to select in this state.
            return true;
        }
        let end = entry.path.text.len();
        entry.path.set_selection(0, end);
        tx.focus("export-path", false);
        tx.instant();
        return true;
    }
    let visible_output_control = tx.focus_within("output-page");
    if tx.focus_within("export-path")
        || (visible_output_control
            && (matches!(
                event.key,
                rune::Key::Enter
                    | rune::Key::Tab
                    | rune::Key::Left
                    | rune::Key::Right
                    | rune::Key::Up
                    | rune::Key::Down
                    | rune::Key::Home
                    | rune::Key::End
                    | rune::Key::PageUp
                    | rune::Key::PageDown
                    | rune::Key::Modifier { .. }
                    | rune::Key::Media(_)
            ) || matches!(&event.key, rune::Key::Text(key) if key == " ")))
        || matches!(event.key, rune::Key::Modifier { .. } | rune::Key::Media(_))
    {
        return false;
    }
    true
}

fn edit_wav_name(s: &mut Studio, tx: &mut Tx) {
    if s.output.product != Product::Mix {
        return;
    }
    let Some(entry) = s.output.manual.as_mut() else {
        return;
    };
    let text = &entry.path.text;
    let start = text.rfind(std::path::is_separator).map_or(0, |i| i + 1);
    let name = &text[start..];
    let end = if name
        .as_bytes()
        .last_chunk::<4>()
        .is_some_and(|s| s.eq_ignore_ascii_case(b".wav"))
    {
        text.len() - 4
    } else {
        text.len()
    };
    entry.path.set_selection(start, end);
    tx.focus("export-path", false);
    tx.instant();
}

fn confirm_path(s: &mut Studio) {
    if !ready(s) {
        return;
    }
    let Some(entry) = &s.output.manual else {
        return;
    };
    if !entry.current(s) {
        s.output.manual = None;
        report(
            s,
            "Project, mix or range changed · choose the destination again",
        );
        return;
    }
    let path = entry.path().to_owned();
    if !path.is_absolute() || path.to_string_lossy().contains(['\0', '\n', '\r']) {
        report(
            s,
            "Enter a full local path, including the drive or leading /",
        );
        return;
    }
    let folder = if s.output.product == Product::Mix {
        path.parent()
    } else {
        Some(path.as_path())
    };
    if !folder.is_some_and(Path::is_dir) {
        report(
            s,
            "Folder not found or inaccessible · choose an existing writable folder",
        );
        return;
    }
    start(s, &path, entry.range, entry.depth);
}

fn choose(s: &mut Studio, tx: &mut Tx, product: Product, manual: bool) {
    if !ready(s) {
        if !s.notice.is_empty() {
            s.output.message.clone_from(&s.notice);
        }
        return;
    }
    // Once a new request is admitted, its preflight failure must not be
    // paired with a previous job's measurements. Keep Show last export.
    #[cfg(feature = "workspace-experimental")]
    {
        s.output.tasks.model = None;
    }
    let Some(requested) = range(s) else {
        report(s, "Select a clip to define the render range");
        return;
    };
    if let Err(e) = requested.bounds(s.song.doc()) {
        report(s, format!("Export: {e}"));
        return;
    }
    let stems = product != Product::Mix;
    if stems && (s.song.ctl.offline_inserts() > 0 || s.song.ctl.plugins_active()) {
        report(
            s,
            "Bounce stems requires native devices only · remove external slots first",
        );
        return;
    }
    let depth = s.output.depth;
    super::link::before_chooser(s);
    let session = s.session_id;
    let doc = Arc::downgrade(s.song.doc());
    let rate = s.song.ctl.render_rate();
    let selection = (s.track, s.clip);
    let options = FileDialogOptions {
        directory: s.song.ctl.source().parent().map(PathBuf::from),
        ..Default::default()
    };
    let suggestion = options
        .directory
        .as_ref()
        .and_then(|dir| {
            let dir = std::path::absolute(dir).ok()?;
            let path = if stems { dir } else { dir.join("Rune Mix.wav") };
            path.into_os_string()
                .into_string()
                .ok()
                .filter(|p| !p.contains(['\n', '\r']))
        })
        .unwrap_or_default();
    let mut path = TextEdit::new(&suggestion);
    path.set_selection(0, suggestion.len());
    let mut entry = Destination {
        path,
        native_parent: None,
        source: s.song.ctl.source().to_owned(),
        doc,
        revision: s.song.ctl.document_revision(),
        rate,
        depth,
        range: requested,
        selection,
    };
    s.output.product = product;
    s.output.message.clear();
    if manual {
        s.output.manual = Some(entry);
        tx.instant();
        return;
    }
    s.output.choosing = true;
    let reply = move |s: &mut Studio, answer: rune::FileDialogResult, tx: &mut Tx| {
        if session != s.session_id || !s.output.choosing || product != s.output.product {
            return;
        }
        s.output.choosing = false;
        if s.prompt.is_some() {
            return;
        }
        if matches!(answer, Ok(None)) {
            report(
                s,
                "Export cancelled · if no dialog appeared, use Enter path below",
            );
            return;
        }
        if !ready(s) {
            return;
        }
        // A native dialog can outlive edits and selection changes. Never
        // silently render a different mix than the preview at the click.
        if !entry.current(s) {
            report(s, "Project, mix or range changed · retry WAV export");
            return;
        }
        match answer {
            Ok(Some(path)) if stems => {
                entry.native_parent = Some(path);
                s.output.manual = Some(entry);
                tx.instant();
            }
            Ok(Some(path)) => start(s, &path, requested, depth),
            Ok(None) => (),
            Err(e) => {
                s.output.manual = Some(entry);
                report(
                    s,
                    format!("Chooser unavailable · enter a path below and confirm · {e}"),
                );
            }
        }
    };
    if stems {
        tx.open_folder(
            FileDialogOptions {
                title: if product == Product::Delivery {
                    "Choose parent folder for mix and stems"
                } else {
                    "Choose parent folder for stems"
                }
                .into(),
                ..options
            },
            reply,
        );
    } else {
        tx.save_file(
            FileDialogOptions {
                title: "Render WAV to a new file".into(),
                file_name: Some("Rune Mix.wav".into()),
                ..options
            }
            .filter("WAV audio", &["wav"]),
            reply,
        );
    }
}

fn start(s: &mut Studio, path: &Path, range: WavRange, depth: WavDepth) {
    if s.output.product == Product::Mix
        && (s.song.ctl.offline_inserts() > 0 || s.song.ctl.plugins_active())
    {
        let message = match s.song.ctl.export_wav_to(path, range, depth) {
            Ok(path) => {
                s.output.last = Some(path);
                s.output.manual = None;
                "Rendered WAV with external inserts".into()
            }
            Err(e) => format!("Export failed: {e:#}"),
        };
        report(s, message);
        return;
    }
    let progress = ExportProgress::default();
    let ctl = &s.song.ctl;
    let job = match s.output.product {
        Product::Delivery | Product::Stems => ctl.export_project_stems_tracked_to(
            path,
            s.output.product == Product::Delivery,
            range,
            depth,
            progress.clone(),
        ),
        Product::Mix => ctl.export_wav_tracked_to(path, range, depth, progress.clone()),
    };
    match job {
        Ok(job) => {
            s.output.stamp = Some(RenderStamp {
                doc: Arc::clone(s.song.doc()),
                revision: ctl.document_revision(),
                gain: ctl.project().master().volume_db().get(),
                rate: ctl.render_rate(),
                range,
                selection: (s.track, s.clip),
                depth,
            });
            begin_job(s, progress, job);
        }
        Err(e) => report(s, format!("Export failed: {e:#}")),
    }
}

pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let Some(job) = s.output.job.as_ref() else {
        return false;
    };
    if !job.is_finished() {
        // Keep polling through cancellation and page changes. Only redraw a
        // visible progress update; don't overwrite notices from other edits.
        tx.wake_after(Duration::from_millis(100));
        if s.page == Page::Output {
            let message = progress_text(&s.output.progress);
            if s.output.message != message {
                s.output.message = message;
                #[cfg(feature = "workspace-experimental")]
                tasks::refresh(&mut s.output);
                return true;
            }
        }
        return false;
    }
    let Some(job) = s.output.job.take() else {
        return false;
    };
    let result = job.join();
    #[cfg(feature = "workspace-experimental")]
    tasks::finish(&mut s.output, &result);
    let message = match result {
        Ok(_) if s.output.progress.cancelled() => "Export cancelled".into(),
        Ok(Ok(path)) => {
            // Only the publisher knows the generated delivery directory.
            // `last` can still refer to an earlier successful export.
            let name = if s.output.product == Product::Delivery {
                format!("Delivery folder: {}", path.display())
            } else {
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            };
            s.output.last = Some(path);
            let level = s
                .output
                .progress
                .completed_master()
                .map_or_else(String::new, |m| {
                    if m.clipped > 0 {
                        format!(
                            "MASTER CLIP · {} samples · lower master gain  ·  ",
                            m.clipped
                        )
                    } else if m.peak > 0. {
                        format!("Master peak {:.2} dBFS  ·  ", 20. * m.peak.log10())
                    } else {
                        "Silent master  ·  ".into()
                    }
                });
            let stems = match s.output.progress.completed_silent_stems() {
                Some([first, rest @ ..]) => {
                    let others = if rest.is_empty() {
                        String::new()
                    } else {
                        format!(" +{}", rest.len())
                    };
                    format!("Silent stem: {first}{others} · check mute, solo, notes and range · ")
                }
                _ => String::new(),
            };
            format!(
                "Rendered in {:.2} s  ·  {stems}{level}{name}",
                s.output.progress.elapsed().as_secs_f64()
            )
        }
        Ok(Err(e)) => format!("Export failed · check folder access and free space: {e:#}"),
        Err(_) => "Export worker failed".into(),
    };
    // A newer notice may not have been visible even once: the busy footer
    // takes priority until this poll. Always retain the result on Output.
    s.output.message = message;
    if s.notice.is_empty() || s.notice == WAIT_NOTICE {
        s.notice.clone_from(&s.output.message);
    }
    true
}

fn master_preview(s: &Studio) -> (String, String, bool) {
    if let Some(entry) = &s.output.manual {
        if !entry.current(s) {
            let text = "Project, mix or range changed · choose the destination again".to_owned();
            return (text.clone(), text, true);
        }
        if s.output.product == Product::Stems {
            let text = "Stems follow mute, solo and faders; they bypass master inserts and gain."
                .to_owned();
            return (text.clone(), text, false);
        }
    }
    let gain = s.song.doc().master().volume_db().get();
    let (caption, detail, warning) = super::mix::ceiling_caption(s.song.ctl.master_ceiling(), gain);
    let advice = if warning {
        " · lower master gain to avoid clipping"
    } else {
        ""
    };
    (
        format!("Current stereo mix · {caption} · master {gain:+.2} dB{advice}"),
        detail,
        warning,
    )
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    panel(s, p, w, h, None, None)
}

/// Called by the Studio page router when a real Rune context is available.
#[cfg(feature = "workspace-experimental")]
pub fn view_with_cx(s: &Studio, cx: &mut rune::Cx<Studio>, p: &Palette, w: f32, h: f32) -> El {
    let width = (w - 64. * p.scale).max(300. * p.scale);
    let list = tasks::view(s, cx, width);
    panel(s, p, w, h, list, report::view(s, cx, p, width))
}

fn panel(
    s: &Studio,
    p: &Palette,
    w: f32,
    h: f32,
    list: Option<El>,
    report: Option<(El, f32)>,
) -> El {
    let u = p.scale;
    let width = w.max(364. * u);
    let narrow = width < 660. * u;
    let extra = if narrow { 40. } else { 0. } + if list.is_some() { 28. } else { 0. };
    let bottom = (448. + extra) * u;
    let height = h.max(bottom + report.as_ref().map_or(0., |(_, h)| *h));
    let mut body = contents(s, p, width, height, list, extra)
        .min_w(width)
        .min_h(height);
    if let Some((report, _)) = report {
        body = body.child(report.absolute(32. * u, bottom));
    }
    if width > w {
        body = rune::row()
            .size(w, height)
            .min_h(height)
            .scroll_x()
            .child(body);
    }
    if height > h {
        body = rune::col()
            .size(w, h)
            .scroll(rune::ScrollSpec::default())
            .child(body);
    }
    body
}

fn contents(s: &Studio, p: &Palette, w: f32, h: f32, list: Option<El>, extra: f32) -> El {
    let u = p.scale;
    let available = (w - 64. * u).max(0.);
    let narrow = w < 660. * u;
    let button_w = ((available / u - 16.) / 3.).min(142.);
    let column = |i: usize| (32. + (button_w + 8.) * i as f32) * u;
    let (preview, detail, warning) = master_preview(s);
    let mut panel = el()
        .key("output-page")
        .size(w, h)
        .fill(p.panel)
        .child(
            p.label("Stereo mix & stems", 23., 700., p.accent)
                .absolute(32. * u, 26. * u),
        )
        .child(
            p.label(preview, 14., 600., if warning { p.accent } else { p.ink })
                .key("export-master-preview")
                .label(detail.clone())
                .help(detail)
                .w(available)
                .truncate()
                .absolute(32. * u, 70. * u),
        );
    for (i, (key, title)) in [
        ("song", "Full song"),
        ("loop", "Loop range"),
        ("clip", "Clip range"),
    ]
    .into_iter()
    .enumerate()
    {
        panel = panel.child(
            p.control(
                &format!("range-{key}"),
                title,
                button_w,
                s.output.region == i,
                move |s| s.output.region = i,
            )
            .press_on_return()
            .absolute(column(i), 116. * u),
        );
    }
    for (i, (depth, title)) in [
        (WavDepth::Float32, "32-bit float"),
        (WavDepth::Pcm24, "24-bit PCM"),
        (WavDepth::Pcm16, "16-bit PCM"),
    ]
    .into_iter()
    .enumerate()
    {
        panel = panel.child(
            p.control(
                &format!("depth-{i}"),
                title,
                button_w,
                s.output.depth == depth,
                move |s| s.output.depth = depth,
            )
            .press_on_return()
            .absolute(column(i), 164. * u),
        );
    }
    let doc = s.song.doc();
    let region = range(s).and_then(|r| r.bounds(doc).ok());
    let rate = s.song.ctl.render_rate();
    let info = region
        .and_then(|(a, b)| {
            let map = ConstantTempoMap::new(doc.tempo(), rate).ok()?;
            let frames = map
                .ticks_to_samples(b)
                .get()
                .checked_sub(map.ticks_to_samples(a).get())?;
            let bytes = match s.output.depth {
                WavDepth::Float32 => 8.,
                WavDepth::Pcm24 => 6.,
                WavDepth::Pcm16 => 4.,
            };
            Some(format!(
                "{:.3} s      /      {:.2} MiB per WAV",
                frames as f64 / f64::from(rate),
                frames as f64 * bytes / 1048576.
            ))
        })
        .unwrap_or_else(|| "No range — choose a valid selection".to_string());
    if w < 870. * u {
        let summary = format!("{rate} Hz · Stereo · {info}");
        panel = panel.child(
            p.label(&summary, 12., 600., p.dim)
                .w(available)
                .truncate()
                .help(summary)
                .absolute(32. * u, 197. * u),
        );
    } else {
        panel = panel
            .child(
                p.label("OUTPUT", 11., 700., p.dim)
                    .absolute(552. * u, 92. * u),
            )
            .child(
                p.label(format!("{rate} Hz     /     Stereo"), 16., 650., p.accent)
                    .absolute(552. * u, 119. * u),
            )
            .child(p.label(info, 14., 600., p.dim).absolute(552. * u, 166. * u));
    }
    let (key, location, detail) = if let Some(entry) = &s.output.manual
        && s.output.product != Product::Mix
    {
        let label = stem_folder_label(&entry.source, s.output.product == Product::Delivery);
        let pattern = format!("New folder · {label} [unique ID]");
        let detail = format!(
            "{pattern} · Parent folder: {} · ID added when the audio is saved",
            entry.path().display()
        );
        ("export-stem-preview", pattern, detail)
    } else {
        let last = s.output.last.as_ref().map_or_else(
            || "Existing files are never overwritten.".into(),
            |path| format!("Last export    /    {}", path.display()),
        );
        ("export-location", last.clone(), last)
    };
    panel = panel
        .child(
            p.label(&location, 13., 500., p.ink)
                .key(key)
                .label(detail.clone())
                .w(available)
                .truncate()
                .help(detail)
                .absolute(32. * u, 218. * u),
        )
        .child(
            p.label(
                "Stems · Native devices only. Post-fader with pan, ducking and mute/solo routing.",
                13.,
                500.,
                p.dim,
            )
            .w(available)
            .truncate()
            .help_when_truncated(
                "Stems · Native devices only. Post-fader with pan, ducking and mute/solo routing.",
            )
            .absolute(32. * u, (396. + extra) * u),
        )
        .child(
            p.label(
                "Aligned to the master clock, before groups, returns and master effects.",
                13.,
                500.,
                p.dim,
            )
            .w(available)
            .truncate()
            .help_when_truncated(
                "Aligned to the master clock, before groups, returns and master effects.",
            )
            .absolute(32. * u, (418. + extra) * u),
        );
    if let Some(list) = list {
        panel = panel.child(list.absolute(32. * u, (346. + extra - 28.) * u));
    }
    if !s.output.message.is_empty() {
        let rendered = s.output.message.starts_with("Rendered in ");
        let message = if rendered
            && s.output.product != Product::Stems
            && let Some(stamp) = &s.output.stamp
        {
            let label = if stamp.matches(s) {
                "Rendered master"
            } else {
                "Earlier mix"
            };
            format!("{label} {:+.2} dB gain · {}", stamp.gain, s.output.message)
        } else {
            s.output.message.clone()
        };
        let mut status = p
            .label(&message, 14., 650., p.accent)
            .key("export-status")
            .focusable(true)
            .focus_ring(2., 1., p.accent)
            .label(message.clone())
            .help(message.clone())
            .w(available)
            .max_lines(2)
            .absolute(32. * u, (346. + extra) * u);
        if rendered && let Some(phases) = s.output.progress.completed_phases() {
            let [setup, render, save, publish] = phases.map(|d| d.as_secs_f64());
            let detail = s.output.progress.completed_master().filter(|m| m.peak > 0.).map_or_else(String::new, |m| {
                format!("Master sample peak {:+.3} dBFS before output clamp · {} clipped channel samples. Master gain follows inserts including the limiter.\n", 20. * m.peak.log10(), m.clipped)
            });
            status = status.help(format!("{message}\n{detail}Setup {setup:.3} s · Render and encode {render:.3} s · Save {save:.3} s · Publish {publish:.3} s"));
        }
        panel = panel.child(status);
    }
    if let Some(entry) = &s.output.manual {
        let (hint, action) = match s.output.product {
            Product::Mix => ("New WAV file · full path", "Render WAV"),
            Product::Stems => ("Parent folder · aligned stems", "Bounce stems"),
            Product::Delivery => (
                "Parent folder · Master.wav and aligned stems",
                "Mix + stems",
            ),
        };
        let width = if narrow {
            available
        } else {
            (available - 260. * u).min(680. * u)
        };
        let (action_x, action_y) = if narrow {
            (32. * u, 330. * u)
        } else {
            (42. * u + width, 290. * u)
        };
        let label_width = if s.output.product == Product::Mix {
            panel = panel.child(
                p.control("export-edit-name", "Edit name", 100., false, |_| {})
                    .label("Edit WAV filename, keeping the folder and WAV extension")
                    .help("Replace the mix name only. Select all in the path field to change folders.")
                    .press_on_return()
                    .on_press(edit_wav_name)
                    .absolute(32. * u + width - 100. * u, 256. * u),
            );
            (width - 108. * u).max(0.)
        } else {
            available
        };
        panel = panel.child(
            p.label(hint, 14., 600., p.accent)
                .w(label_width)
                .truncate()
                .help(hint)
                .absolute(32. * u, 258. * u),
        );
        if let Some(parent) = &entry.native_parent {
            let text = parent.display().to_string();
            panel = panel.child(
                p.label(&text, 14., 500., p.ink)
                    .key("export-parent")
                    .label(text.clone())
                    .w(width)
                    .truncate()
                    .help(text)
                    .absolute(32. * u, 296. * u),
            );
        } else {
            panel = panel.child(
                text_input(&entry.path, TextStyle::new(14. * u, 500.))
                    .key("export-path")
                    .label(hint)
                    .single_line()
                    .size(width, 34. * u)
                    .padding(6. * u)
                    .fill(p.bg)
                    .color(p.accent)
                    .border(1., p.accent)
                    .on_mount(|_: &mut Studio, tx| tx.focus("export-path", false))
                    .on_edit_opt(|s: &mut Studio| s.output.manual.as_mut().map(|e| &mut e.path))
                    .on_submit(|s: &mut Studio, _| confirm_path(s))
                    .absolute(32. * u, 289. * u),
            );
        }
        let native = entry.native_parent.is_some();
        return panel
            .child(
                p.control("confirm-export", action, 142., true, confirm_path)
                    .press_on_return()
                    .on_mount(move |_: &mut Studio, tx| {
                        if native {
                            tx.focus("confirm-export", true);
                        }
                    })
                    .absolute(action_x, action_y),
            )
            .child(
                p.control("cancel-export", "Cancel", 92., false, |s| {
                    cancel_path(s);
                })
                .press_on_return()
                .absolute(action_x + 152. * u, action_y),
            );
    }
    for (i, (product, key, title)) in [
        (Product::Mix, "render", "Render WAV"),
        (Product::Stems, "bounce-stems", "Bounce stems"),
        (Product::Delivery, "deliver", "Mix + stems"),
    ]
    .into_iter()
    .enumerate()
    {
        let x = column(i);
        let blocked = s.output.busy() || s.output.choosing;
        let label = if blocked && product == s.output.product {
            if s.output.busy() {
                "Rendering…"
            } else {
                "Choosing…"
            }
        } else {
            title
        };
        panel = panel
            .child(
                p.control(key, label, button_w, true, |_| {})
                    .press_on_return()
                    .on_press(move |s: &mut Studio, tx: &mut Tx| choose(s, tx, product, false))
                    .disabled(blocked)
                    .absolute(x, 264. * u),
            )
            .child(
                p.control(
                    &format!("{key}-path"),
                    "Enter path…",
                    button_w,
                    false,
                    |_| {},
                )
                .press_on_return()
                .label(format!("{title} · enter path without a file chooser"))
                .on_mount(move |s: &mut Studio, tx: &mut Tx| {
                    if s.output.focus_path_opener == Some(product) {
                        s.output.focus_path_opener = None;
                        tx.focus(format!("{key}-path"), true);
                    }
                })
                .on_press(move |s: &mut Studio, tx: &mut Tx| choose(s, tx, product, true))
                .disabled(blocked)
                .absolute(x, 304. * u),
            );
    }
    if let Some(job) = &s.output.job {
        let width = available.min(592. * u);
        panel = panel.child(
            el().size(width, 4. * u)
                .fill(p.grid)
                .child(
                    el().size(
                        width * f32::from(s.output.progress.percent()) / 100.,
                        4. * u,
                    )
                    .fill(p.accent),
                )
                .absolute(32. * u, 246. * u),
        );
        if s.output.cancellable() {
            let id = job.thread().id();
            #[cfg(feature = "workspace-experimental")]
            let action = tasks::cancel_action(s);
            let button = p
                .control("cancel-render", "Cancel render", 142., false, |_| {})
                .press_on_return()
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if s.page != Page::Output
                        || s.prompt.is_some()
                        || !s.output.cancellable()
                        || s.output.job.as_ref().is_none_or(|j| j.thread().id() != id)
                    {
                        return;
                    }
                    #[cfg(feature = "workspace-experimental")]
                    if let Some(action) = &action {
                        tasks::dispatch(s, action.clone());
                    }
                    #[cfg(not(feature = "workspace-experimental"))]
                    if s.output.progress.cancel() {
                        s.output.message = progress_text(&s.output.progress);
                    }
                    tx.focus("export-status", true);
                    tx.instant();
                    tx.request_poll();
                });
            // Keep the public test key, but scope pointer capture to the
            // actual worker even across two consecutive identical exports.
            let (x, y) = if narrow { (32., 344.) } else { (482., 304.) };
            panel = panel.child(
                el().key(format!("export-worker-{id:?}"))
                    .size(142. * u, 28. * u)
                    .child(button)
                    .absolute(x * u, y * u),
            );
        }
    }
    if let Some(last) = &s.output.last {
        let path = last.clone();
        let (x, y) = if narrow { (184., 344.) } else { (482., 264.) };
        panel = panel.child(
            p.control("reveal-export", "Show last export", 142., false, |_| {})
                .press_on_return()
                .on_press(move |s: &mut Studio, tx: &mut Tx| {
                    if let Err(e) = tx.reveal_path(path.clone()) {
                        s.notice = format!("Show export: {e}");
                    }
                })
                .absolute(x * u, y * u),
        );
    }
    panel
}

#[cfg(test)]
#[path = "output/progress_tests.rs"]
mod progress_tests;

#[cfg(all(test, feature = "workspace-experimental", any(unix, windows)))]
#[path = "output/mix_flow.rs"]
mod mix_flow;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Page, Score};
    use rune::{Env, Runtime};

    fn studio() -> anyhow::Result<Studio> {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut studio = Studio::new(Score::load(&source, true)?);
        studio.switch(Page::Output);
        Ok(studio)
    }

    pub(super) fn runtime() -> anyhow::Result<Runtime<Studio>> {
        let mut rt = Runtime::new(studio()?, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.);
        Ok(rt)
    }

    #[test]
    fn mounted_export_ctrl_a_replaces_edited_path() -> anyhow::Result<()> {
        use rune::{AppSpec, Key, KeyEvent, Mods};

        let size = (1280., 720.);
        let mut rt = AppSpec {
            on_key: Some(crate::studio_key),
            ..AppSpec::without_init("Studio", size, crate::view)
        }
        .with_state(studio()?)
        .on_key_capture(crate::studio_key_capture)
        .modifier_keys()
        .headless_runtime(size, Env::new(true, 1.));
        rt.frame(0.);
        rt.click("render-path");
        rt.frame(0.016);
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("export-path"));

        // Consume the initial select-all first. The replacement must depend
        // on the primary chord reaching the editor through both Studio hooks.
        let press = |rt: &mut Runtime<Studio>, event: KeyEvent| {
            rt.key(event.clone());
            rt.key_up(event);
            rt.frame(0.016);
        };
        press(&mut rt, KeyEvent::from(Key::Text("Old mix.wav".into())));
        assert_eq!(
            rt.state.output.manual.as_ref().unwrap().path.text,
            "Old mix.wav"
        );
        rt.click("export-path");
        press(
            &mut rt,
            KeyEvent {
                key: Key::Command('a'),
                mods: Mods {
                    cmd: true,
                    ctrl: !cfg!(target_os = "macos"),
                    logo: cfg!(target_os = "macos"),
                    ..Default::default()
                },
            },
        );
        let replacement = std::env::temp_dir().join("New mix 曲.wav");
        let text = replacement.to_str().unwrap();
        press(&mut rt, KeyEvent::from(Key::Text(text.into())));
        assert_eq!(rt.state.output.manual.as_ref().unwrap().path.text, text);
        assert_eq!(rt.presented_focus_key(), Some("export-path"));
        assert!(!rt.state.output.busy());
        Ok(())
    }

    #[test]
    fn master_ceiling_confirmation_tracks_gain_and_rejects_undo_reuse() -> anyhow::Result<()> {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        let mut rt = runtime()?;
        rt.update(|s, _| {
            let ctl = &mut s.song.ctl;
            let end = ctl.project().master().devices().len();
            ctl.insert_builtin(DeviceTarget::Master, end, BuiltinKind::Limiter)
                .unwrap();
            ctl.set_master_volume(6.).unwrap();
        });
        rt.frame(0.016);
        let preview = |rt: &Runtime<Studio>| {
            rt.elements()
                .into_iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("export-master-preview"))
                .unwrap()
                .text
                .clone()
                .unwrap()
        };
        assert!(preview(&rt).contains("Est +5.00 dB"));
        rt.click("bounce-stems-path");
        rt.frame(0.016);
        assert!(preview(&rt).contains("bypass master"));
        rt.click("cancel-export");
        rt.frame(0.016);
        rt.click("deliver-path");
        rt.frame(0.016);
        assert!(preview(&rt).contains("lower master gain"));
        let doc = rt.state.song.doc().clone();
        rt.update(|s, _| {
            s.song.ctl.set_master_volume(-6.).unwrap();
            assert!(s.song.ctl.undo().unwrap());
        });
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert!(preview(&rt).contains("changed"));
        rt.click("confirm-export");
        rt.frame(0.016);
        assert!(!rt.state.output.busy() && rt.state.output.manual.is_none());
        assert!(rt.state.output.message.contains("changed"));
        Ok(())
    }

    #[test]
    fn export_name_edit_preserves_directory_and_suffix_and_is_mix_only() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.click("render-path");
        rt.frame(0.016);
        rt.frame(0.016);
        let folder = std::env::temp_dir().join("Álbum 演奏");
        let original = folder.join("Old mix.WAV");
        rt.paste(original.to_str().unwrap());
        rt.frame(0.016);
        rt.click("export-edit-name");
        rt.frame(0.016);
        assert_eq!(rt.presented_focus_key(), Some("export-path"));
        rt.paste("Verse 2");
        rt.frame(0.016);
        assert_eq!(
            Path::new(&rt.state.output.manual.as_ref().unwrap().path.text),
            folder.join("Verse 2.WAV")
        );
        rt.click("cancel-export");
        rt.frame(0.016);
        rt.click("deliver-path");
        rt.frame(0.016);
        assert!(rt.state.output.manual.is_some());
        assert!(rt.find("export-edit-name").is_none());
        assert!(!rt.state.output.busy());
        Ok(())
    }

    #[test]
    fn save_as_retires_open_export_destination_even_without_content_edits() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let source = crate::Controller::create(&folder.path().join("Before.rizz"))?;
        let mut s = Studio::new(Score::load(&source, true)?);
        let track = s.song.doc().tracks()[0].id();
        s.song.ctl.append_midi(track)?;
        s.switch(Page::Output);
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.);
        rt.click("render-path");
        rt.frame(0.016);
        let before = rt.state.song.doc().clone();
        let target = source.with_file_name("After.rizz");
        rt.state.song.ctl.save_as(&target)?;
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("confirm-export");
        rt.frame(0.016);
        assert!(rt.state.output.message.contains("changed"));
        assert!(!rt.state.output.busy() && rt.state.output.manual.is_none());
        assert!(!source.with_file_name("Rune Mix.wav").exists());
        Ok(())
    }

    #[test]
    fn portal_free_paths_publish_audio_and_identical_delivery_passes() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        let folder =
            std::env::temp_dir().join(format!("Rune Audio {}", rizz_core::ProjectId::new()));
        std::fs::create_dir(&folder)?;
        rt.state.song.ctl.set_loop(Some((0, 3840)), true)?;
        rt.click("range-loop");
        let source = rt.state.song.doc().clone();
        let mut render = |key: &str, path: &Path| -> anyhow::Result<PathBuf> {
            rt.click(key);
            rt.frame(0.016);
            rt.frame(0.016);
            assert!(rt.file_dialog().is_none());
            assert_eq!(rt.presented_focus_key(), Some("export-path"));
            rt.key(rune::KeyEvent::from(rune::Key::Text(
                path.to_str().unwrap().into(),
            )));
            rt.frame(0.016);
            if key != "render-path" {
                let preview = rt
                    .elements()
                    .into_iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some("export-stem-preview"))
                    .unwrap();
                let label = preview.label.as_deref().unwrap();
                assert!(label.contains(path.to_str().unwrap()));
                assert!(label.contains("Afterglow") && label.contains("[unique ID]"));
                assert!(!rt.state.output.busy());
            }
            rt.click("confirm-export");
            rt.frame(0.016);
            assert!(rt.state.output.manual.is_none(), "{}", rt.state.notice);
            rt.state
                .output
                .job
                .take()
                .expect("render worker")
                .join()
                .expect("worker panic")
        };
        let mix = render("render-path", &folder.join("My mix.wav"))?;
        let stems = render("bounce-stems-path", &folder)?;
        let set = render("deliver-path", &folder)?;
        assert!(
            stems
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("Afterglow Stems ")
        );
        assert!(
            set.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("Afterglow Mix + Stems ")
        );
        assert_eq!(std::fs::read(&mix)?, std::fs::read(set.join("Master.wav"))?);
        assert_eq!(std::fs::read_dir(&set)?.count(), 5);
        let audible = |path: &Path| -> anyhow::Result<bool> {
            let mut wav = hound::WavReader::open(path)?;
            assert_eq!(wav.duration(), 96_000);
            assert_eq!(wav.spec().channels, 2);
            let mut peak = 0.0_f32;
            for sample in wav.samples::<f32>() {
                let x = sample?;
                assert!(x.is_finite());
                peak = peak.max(x.abs());
            }
            Ok(peak > 0.001)
        };
        assert!(audible(&mix)?);
        let mut active = 0;
        for entry in std::fs::read_dir(&stems)? {
            let stem = entry?;
            assert_eq!(
                std::fs::read(stem.path())?,
                std::fs::read(set.join(stem.file_name()))?
            );
            active += usize::from(audible(&stem.path())?);
        }
        assert!(active > 0);
        assert!(Arc::ptr_eq(&source, rt.state.song.doc()));
        std::fs::remove_dir_all(&folder)?;
        Ok(())
    }

    #[test]
    fn portal_failure_and_typed_retries_never_publish_without_consent() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        // A competing request makes Rune reject the second chooser through
        // the same error callback as an unavailable desktop portal.
        rt.update(|_, tx| tx.open_folder(Default::default(), |_: &mut Studio, _, _| {}));
        rt.click("render");
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.state.output.message.contains("Chooser unavailable"),
            "{}",
            rt.state.notice
        );
        assert!(rt.find("export-path").is_some());
        assert!(!rt.state.output.busy());
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        let target = std::env::temp_dir().join(format!("keep-{}.wav", rizz_core::ProjectId::new()));
        std::fs::write(&target, b"original")?;
        rt.state
            .output
            .manual
            .as_mut()
            .unwrap()
            .path
            .replace_text(target.to_str().unwrap());
        rt.click("confirm-export");
        rt.frame(0.016);
        assert!(rt.state.output.message.contains("already exists"));
        assert_eq!(std::fs::read(&target)?, b"original");
        rt.click("depth-1");
        rt.click("confirm-export");
        rt.frame(0.016);
        assert!(rt.state.output.message.contains("changed"));
        assert!(!rt.state.output.busy());
        rt.click("deliver-path");
        rt.frame(0.016);
        rt.key(rune::KeyEvent::from(rune::Key::Escape));
        rt.frame(0.016);
        assert!(rt.state.page == Page::Output && rt.state.output.manual.is_none());
        assert!(!rt.state.output.busy());
        std::fs::remove_file(target)?;
        Ok(())
    }

    #[test]
    fn cancel_and_stale_replies_do_not_start_or_retarget_a_mix() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        let doc = rt.state.song.doc().clone();
        let source = rt.state.song.ctl.source().to_owned();
        let last = source.with_file_name("break.wav");
        rt.state.output.last = Some(last.clone());
        rt.click("range-clip");
        rt.click("depth-2");
        rt.click("render");
        assert!(rt.state.output.choosing);
        let (_, options) = rt.file_dialog().expect("WAV save dialog");
        assert_eq!(options.directory.as_deref(), source.parent());
        assert_eq!(options.file_name.as_deref(), Some("Rune Mix.wav"));
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        assert!(!rt.state.output.choosing && !rt.state.output.busy());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &doc));
        assert_eq!(rt.state.song.ctl.source(), source);
        assert_eq!(rt.state.output.depth, WavDepth::Pcm16);
        assert_eq!(range(&rt.state), Some(WavRange::Ticks(7680, 15360)));

        let target =
            std::env::temp_dir().join(format!("stale-{}.wav", rizz_core::ProjectId::new()));
        rt.click("render");
        rt.state.clip = 0;
        rt.resolve_file_dialog(Some(target.clone())).unwrap();
        rt.frame(0.016);
        assert!(!rt.state.output.busy());
        rt.click("render");
        rt.state.song.ctl.set_pan(doc.tracks()[0].id(), -1.)?;
        rt.resolve_file_dialog(Some(target.clone())).unwrap();
        rt.frame(0.016);
        assert!(!rt.state.output.busy());
        assert_eq!(rt.state.output.last, Some(last));

        rt.click("render");
        rt.state = Studio::new(Score::load(&source, true)?);
        rt.state.notice = "New session".into();
        rt.resolve_file_dialog(Some(target.clone())).unwrap();
        rt.frame(0.016);
        assert!(!rt.state.output.busy());
        assert_eq!(rt.state.notice, "New session");
        assert!(!target.exists());
        Ok(())
    }

    #[test]
    fn chosen_loop_mix_uses_the_preview_and_preserves_project_identity() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.state.song.ctl.set_loop(Some((240, 480)), true)?;
        let doc = rt.state.song.doc().clone();
        let source = rt.state.song.ctl.source().to_owned();
        let name = std::env::temp_dir().join(format!("Chosen mix {}", rizz_core::ProjectId::new()));
        rt.click("range-loop");
        rt.click("depth-1");
        rt.click("render");
        rt.resolve_file_dialog(Some(name.clone())).unwrap();
        rt.frame(0.016);
        let job = rt.state.output.job.take().expect("WAV worker");
        let path = job.join().expect("worker panicked")?;
        assert_eq!(path, name.with_extension("wav"));
        let wav = hound::WavReader::open(&path)?;
        assert_eq!(wav.duration(), 6_000);
        assert_eq!(wav.spec().bits_per_sample, 24);
        drop(wav);
        std::fs::remove_file(path)?;
        assert!(Arc::ptr_eq(rt.state.song.doc(), &doc));
        assert_eq!(rt.state.song.ctl.source(), source);
        assert!(rt.state.song.ctl.undo_stack().is_dirty());
        Ok(())
    }

    #[test]
    fn stem_folder_chooser_guards_stale_replies_and_uses_the_preview() -> anyhow::Result<()> {
        let mut rt = runtime()?;
        rt.state.song.ctl.set_loop(Some((240, 480)), true)?;
        let doc = rt.state.song.doc().clone();
        let parent =
            std::env::temp_dir().join(format!("stem-test-{}", rizz_core::ProjectId::new()));
        std::fs::create_dir(&parent)?;
        rt.click("range-loop");
        rt.click("bounce-stems");
        let (kind, options) = rt.file_dialog().expect("stem folder chooser");
        assert_eq!(kind, rune::FileDialogKind::Folder);
        assert_eq!(
            options.directory.as_deref(),
            rt.state.song.ctl.source().parent()
        );
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        assert!(!rt.state.output.busy() && !rt.state.output.choosing);

        rt.click("bounce-stems");
        rt.state.output.depth = WavDepth::Pcm16;
        rt.resolve_file_dialog(Some(parent.clone())).unwrap();
        rt.frame(0.016);
        assert!(!rt.state.output.busy());
        assert_eq!(std::fs::read_dir(&parent)?.count(), 0);

        rt.click("bounce-stems");
        rt.resolve_file_dialog(Some(parent.clone())).unwrap();
        rt.frame(0.016);
        assert!(!rt.state.output.busy());
        assert_eq!(rt.state.output.manual.as_ref().unwrap().path(), parent);
        rt.click("cancel-export");
        rt.frame(0.016);
        assert!(rt.state.output.manual.is_none());
        assert_eq!(std::fs::read_dir(&parent)?.count(), 0);

        rt.click("bounce-stems");
        rt.resolve_file_dialog(Some(parent.clone())).unwrap();
        rt.frame(0.016);
        rt.click("depth-1");
        rt.click("confirm-export");
        rt.frame(0.016);
        assert!(rt.state.output.message.contains("changed"));
        assert!(!rt.state.output.busy());
        assert_eq!(std::fs::read_dir(&parent)?.count(), 0);

        rt.click("depth-2");
        rt.click("bounce-stems");
        rt.resolve_file_dialog(Some(parent.clone())).unwrap();
        rt.frame(0.016);
        rt.click("confirm-export");
        rt.frame(0.016);
        let job = rt.state.output.job.take().expect("stem worker");
        let set = job.join().expect("worker panicked")?;
        assert_eq!(set.parent(), Some(parent.as_path()));
        assert_eq!(std::fs::read_dir(&parent)?.count(), 1);
        assert_eq!(std::fs::read_dir(&set)?.count(), 4);
        for entry in std::fs::read_dir(&set)? {
            let wav = hound::WavReader::open(entry?.path())?;
            assert_eq!(wav.duration(), 6_000);
            assert_eq!(wav.spec().bits_per_sample, 16);
            assert_eq!(wav.spec().channels, 2);
        }
        std::fs::remove_dir_all(&parent)?;
        assert!(Arc::ptr_eq(rt.state.song.doc(), &doc));
        Ok(())
    }
}
