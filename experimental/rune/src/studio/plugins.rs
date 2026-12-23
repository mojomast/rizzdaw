//! No startup discovery. Only user-selected folders enter the child scanner.
use super::{Palette, Studio};
use rizz_core::{DeviceKind, edit::DeviceTarget};
use rizz_plugin::{ChildScanner, FileKey, ScanCache, ScanService, ScanServiceEvent};
use rune::{El, FileDialogOptions, TextEdit, TextStyle, Tx, el, text_input};
use std::{path::PathBuf, time::Duration};

#[path = "plugins/device_key.rs"]
mod device_key;
#[path = "plugins/inspector.rs"]
mod inspector;
#[path = "plugins/manager.rs"]
pub(super) mod manager;

#[derive(Default)]
pub struct State {
    scanner: Option<ScanService>,
    roots: Vec<PathBuf>,
    pending_roots: Option<Vec<PathBuf>>,
    cancel_requested: bool,
    location: usize,
    retry: Option<FileKey>,
    status: String,
    offset: usize,
    search: TextEdit,
    master: bool,
    index: usize,
    param: usize,
    inspector: inspector::Inspector,
    device_key: device_key::State,
}

impl State {
    pub(super) fn interrupt(&mut self) {
        self.inspector.retire();
        self.device_key = Default::default();
        self.param = 0;
    }
}

fn finish_roots(
    roots: &mut Vec<PathBuf>,
    location: &mut usize,
    pending: &mut Option<Vec<PathBuf>>,
    canceled: bool,
) {
    if let Some(paths) = pending.take()
        && !canceled
        && !paths.is_empty()
    {
        *location = paths.len() - 1;
        *roots = paths;
    }
}

enum Request {
    Add(PathBuf),
    Rescan,
    Retry(FileKey),
}

fn prepare(
    roots: &[PathBuf],
    cache: &ScanCache,
    request: &Request,
) -> anyhow::Result<(Vec<PathBuf>, ScanCache)> {
    let mut snapshot = cache.clone();
    let mut paths = roots.to_vec();
    match request {
        Request::Add(path) if !paths.contains(path) => paths.push(path.clone()),
        Request::Retry(key) => {
            anyhow::ensure!(
                roots.iter().any(|root| key.path.starts_with(root))
                    && cache.lookup(key).is_some()
                    && snapshot.mark_retry(&key.path),
                "Failure changed or outside trusted locations; review again"
            );
            paths = vec![key.path.clone()];
        }
        _ => {}
    }
    anyhow::ensure!(!paths.is_empty(), "Choose a trusted folder first");
    Ok((paths, snapshot))
}

// ScanService prunes everything outside the requested roots. A retry owns
// just one entry, and its temporary retry flag must never survive cancellation.
fn merge_retry(current: &ScanCache, key: &FileKey, result: ScanCache) -> Option<ScanCache> {
    if !current.failed().any(|e| &e.key == key) {
        return None;
    }
    let entry = result.entries.into_iter().find(|e| &e.key == key)?;
    if matches!(
        entry.status,
        rizz_plugin::EntryStatus::Failed { retry: true, .. }
    ) {
        return None;
    }
    let mut merged = current.clone();
    merged.upsert(entry);
    Some(merged)
}

fn start(s: &mut Studio, request: Request) -> anyhow::Result<()> {
    anyhow::ensure!(
        s.prompt.is_none() && s.plugins.scanner.is_none(),
        "Scanner unavailable"
    );
    let (paths, snapshot) = prepare(&s.plugins.roots, s.song.ctl.plugin_cache(), &request)?;
    if let Request::Retry(key) = &request {
        // A stale module path must never turn a single retry into a directory scan.
        let resolved = key.path.canonicalize()?;
        anyhow::ensure!(
            std::fs::symlink_metadata(&key.path)?.is_file()
                && FileKey::from_file(&key.path)? == *key
                && s.plugins.roots.iter().any(|root| root
                    .canonicalize()
                    .is_ok_and(|dir| resolved.starts_with(dir))),
            "Module changed; review the trusted location before rescanning"
        );
    }
    let mut scanner = ScanService::for_hosted_plugins(ChildScanner::new(std::env::current_exe()?));
    scanner.start(&paths, snapshot)?;
    s.plugins.cancel_requested = false;
    if let Request::Retry(key) = request {
        s.plugins.retry = Some(key);
    } else {
        // A folder selection authorizes this attempt. Only a completed
        // scan admits it into the subsequent Rescan all scope.
        s.plugins.pending_roots = Some(paths);
    }
    s.plugins.scanner = Some(scanner);
    s.plugins.status = "Scanning…".into();
    Ok(())
}

fn submit(s: &mut Studio, tx: &mut Tx, request: Request) {
    match start(s, request) {
        Ok(()) => tx.wake_after(Duration::from_millis(60)),
        Err(e) => s.notice = e.to_string(),
    }
}

fn scan(s: &mut Studio, tx: &mut Tx) {
    if let Some(scan) = &s.plugins.scanner {
        s.plugins.cancel_requested = true;
        scan.cancel();
        return;
    }
    let session = s.session_id;
    tx.open_folder(
        FileDialogOptions {
            title: "Scan trusted CLAP and VST3 folder".into(),
            ..Default::default()
        },
        move |s: &mut Studio, result, tx| {
            if session != s.session_id || s.prompt.is_some() || s.plugins.scanner.is_some() {
                return;
            }
            match result {
                Ok(Some(path)) => submit(s, tx, Request::Add(path)),
                Ok(None) => {}
                Err(e) => s.notice = e.to_string(),
            }
        },
    );
}

pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(msg) = s.song.ctl.poll_plugins() {
        s.notice = msg;
        changed = true;
    }
    if s.song.ctl.needs_plugin_poll() {
        tx.wake_after(Duration::from_millis(60));
    }
    if let Some(scan) = &mut s.plugins.scanner {
        for event in scan.poll() {
            s.plugins.status = match event {
                ScanServiceEvent::Progress(p) => format!("Scanned {} of {}", p.completed, p.total),
                ScanServiceEvent::WorkerLost => "Scanner exited unexpectedly".into(),
                ScanServiceEvent::Finished {
                    cache, canceled, ..
                } => {
                    s.plugins.offset = 0;
                    let canceled = canceled || s.plugins.cancel_requested;
                    finish_roots(
                        &mut s.plugins.roots,
                        &mut s.plugins.location,
                        &mut s.plugins.pending_roots,
                        canceled,
                    );
                    let result = match &s.plugins.retry {
                        // Even a folder scan can prune entries before it is
                        // cancelled. Keep the complete pre-scan catalog.
                        _ if canceled => None,
                        Some(key) => merge_retry(s.song.ctl.plugin_cache(), key, cache),
                        None => Some(cache),
                    };
                    if let Some(cache) = result {
                        let status = format!(
                            "{}  ·  {} modules failed",
                            if canceled { "Cancelled" } else { "Finished" },
                            cache.failed().count()
                        );
                        s.song.ctl.adopt_scan(cache);
                        status
                    } else if canceled {
                        "Cancelled".into()
                    } else {
                        "Retry unavailable · review location".into()
                    }
                }
            };
            changed = true;
        }
        if scan.is_running() {
            tx.wake_after(Duration::from_millis(80));
        } else {
            s.plugins.scanner = None;
            s.plugins.pending_roots = None;
            s.plugins.cancel_requested = false;
            s.plugins.retry = None;
            changed = true;
        }
    }
    changed | inspector::poll(s)
}

fn short(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        text.to_owned()
    } else {
        format!("{}…", text.chars().take(n - 1).collect::<String>())
    }
}

// A scanner completion can replace the catalog between paint and click. Bind
// the action to the displayed class and module, never just a reusable ID.
pub(super) fn same_scan(
    cache: &rizz_plugin::ScanCache,
    key: Option<&rizz_plugin::FileKey>,
    id: &str,
) -> anyhow::Result<()> {
    let key = key.ok_or_else(|| anyhow::anyhow!("Scan the plugin folder and select again"))?;
    anyhow::ensure!(
        cache.lookup(key).is_some() && cache.plugins().any(|d| d.id == id && d.path == key.path),
        "Scan changed; select again"
    );
    Ok(())
}

pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let ctl = &s.song.ctl;
    let catalog = ctl.catalog();
    let rack = &s.plugins;
    let mut panel=el().key("plugin-library").size(w,h).fill(p.panel)
        .child(p.label("Plugin Manager",22.,700.,p.accent).absolute(24.*u,18.*u))
        .child(p.control("plugin-scan",if rack.scanner.is_some(){"Cancel scan"}else{"Scan folder…"},120.,true,|_|{}).on_press(scan).absolute(213.*u,18.*u))
        .child(p.label(&rack.status,13.,550.,p.dim).absolute(456.*u,24.*u))
        .child(p.label("Trust project and folders first. Scan, Retry, Load, Insert and Activate run native code.",13.,500.,p.dim).absolute(24.*u,51.*u));
    let session = s.session_id;
    if let Some(root) = rack.roots.get(rack.location) {
        let path = root.display().to_string();
        panel = panel
            .child(
                p.control(
                    "plugin-location",
                    &format!("Location {}/{} ›", rack.location + 1, rack.roots.len()),
                    140.,
                    false,
                    |s| {
                        let rack = &mut s.plugins;
                        if !rack.roots.is_empty() {
                            rack.location = (rack.location + 1) % rack.roots.len();
                        }
                    },
                )
                .absolute(24. * u, 69. * u),
            )
            .child(
                p.label(&path, 12., 500., p.dim)
                    .w((w - 200. * u).max(u))
                    .truncate()
                    .help(path.clone())
                    .absolute(176. * u, 76. * u),
            );
        if rack.scanner.is_none() {
            let roots = rack.roots.clone();
            panel = panel.child(
                p.control("plugin-rescan", "Rescan all", 100., false, |_| {})
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if s.session_id == session && s.plugins.roots == roots {
                            submit(s, tx, Request::Rescan);
                        }
                    })
                    .absolute(342. * u, 18. * u),
            );
        }
    }
    let (target, devices, name) = if !rack.master
        && let Some(t) = s.song.doc().tracks().get(s.track)
    {
        (DeviceTarget::Track(t.id()), t.devices(), t.name())
    } else {
        (
            DeviceTarget::Master,
            s.song.doc().master().devices(),
            "Master",
        )
    };
    let left = (w / u * 0.48).min(680.);
    let rows = ((h / u - 158.) / 60.).floor().max(1.) as usize;
    let results = manager::results(ctl.plugin_cache(), &rack.search.text);
    let count = results.len();
    let offset = rack.offset.min(count.saturating_sub(1));
    panel = panel
        .child(
            text_input(&rack.search, TextStyle::new(13. * u, 500.))
                .key("plugin-find")
                .single_line()
                .placeholder("Find plugins", p.dim)
                .label("Search plugins by name, vendor, format, path, role or status")
                .size((left - 280.).max(40.) * u, 28. * u)
                .padding(5. * u)
                .fill(p.bg)
                .color(p.ink)
                .focus_ring(2., 1., p.accent)
                .on_edit_opt(|s: &mut Studio| Some(&mut s.plugins.search))
                .on_input_change(|s: &mut Studio, _| s.plugins.offset = 0)
                .absolute(24. * u, 104. * u),
        )
        .child(
            p.label(format!("{count} found"), 13., 650., p.accent)
                .w(70. * u)
                .truncate()
                .absolute((left - 250.) * u, 112. * u),
        )
        .child(
            p.control("plugin-prev", "Previous", 82., false, move |s| {
                s.plugins.offset = offset.saturating_sub(rows)
            })
            .absolute((left - 180.) * u, 104. * u),
        )
        .child(
            p.control("plugin-next", "Next", 72., false, move |s| {
                if offset + rows < count {
                    s.plugins.offset = offset + rows
                }
            })
            .absolute((left - 92.) * u, 104. * u),
        );
    if results.is_empty() {
        panel = panel.child(
            p.label(
                if rack.search.text.trim().is_empty() {
                    "Scan a trusted CLAP or VST3 folder."
                } else {
                    "No matching plugins or failures."
                },
                15.,
                550.,
                p.dim,
            )
            .absolute(24. * u, 161. * u),
        );
    }
    let eligible = ctl.instrument_target(target).is_ok();
    for (i, row) in results.into_iter().skip(offset).take(rows).enumerate() {
        let y = 141. + 60. * i as f32;
        for (line, value) in [row.title, row.detail, row.path].into_iter().enumerate() {
            let label = if line == 0 {
                p.label(&value, 14., 650., p.accent)
            } else {
                p.label(&value, 11., 500., p.dim)
            };
            panel = panel.child(
                label
                    .w((left - 134.).max(1.) * u)
                    .truncate()
                    .help(value)
                    .absolute(24. * u, (y + 17. * line as f32) * u),
            );
        }
        if let Some(key) = row.failure
            && rack.scanner.is_none()
        {
            let key = key.clone();
            panel = panel.child(
                p.control(&format!("plugin-retry-{i}"), "Retry", 84., false, |_| {})
                    .on_press(move |s: &mut Studio, tx: &mut Tx| {
                        if s.session_id == session {
                            submit(s, tx, Request::Retry(key.clone()));
                        }
                    })
                    .absolute((left - 104.) * u, y * u),
            );
        }
        let Some(d) = row.plugin else { continue };
        let id = d.id.clone();
        let instrument = d.is_instrument;
        if d.is_supported() && (!instrument || eligible) {
            let key = ctl
                .plugin_cache()
                .entry_for_path(&d.path)
                .map(|e| e.key.clone());
            panel = panel.child(
                p.control(
                    &format!("insert-plugin-{i}"),
                    if instrument { "Load" } else { "Insert" },
                    84.,
                    false,
                    move |s| {
                        s.run(|c| {
                            same_scan(c.plugin_cache(), key.as_ref(), &id)?;
                            if instrument {
                                c.add_instrument(target, &id).map(drop)
                            } else {
                                c.add_effect(target, &id).map(drop)
                            }
                        });
                        if s.notice.is_empty() {
                            s.plugins.index = if instrument { 0 } else { usize::MAX };
                            s.plugins.interrupt();
                        }
                    },
                )
                .absolute((left - 104.) * u, y * u),
            );
        } else {
            panel = panel.child(
                p.label(
                    if instrument && d.is_supported() {
                        "Needs track"
                    } else {
                        "Offline"
                    },
                    12.,
                    550.,
                    p.dim,
                )
                .absolute((left - 94.) * u, (y + 5.) * u),
            );
        }
    }
    let x = left + 24.;
    let inserts = devices
        .iter()
        .filter(|d| matches!(d.kind(), DeviceKind::Clap { .. }))
        .collect::<Vec<_>>();
    let index = rack.index.min(inserts.len().saturating_sub(1));
    panel = panel
        .child(
            el().size(1., h - 120. * u)
                .fill(p.dim.alpha(0.25))
                .absolute(left * u, 94. * u),
        )
        .child(
            p.label(
                format!("INSERTS   /   {}", short(name, 22)),
                13.,
                650.,
                p.accent,
            )
            .absolute(x * u, 105. * u),
        )
        .child(
            p.control(
                "plugin-owner",
                if rack.master { "Track" } else { "Master" },
                72.,
                false,
                |s| {
                    s.plugins.master = !s.plugins.master;
                    s.plugins.index = 0;
                    s.plugins.interrupt();
                },
            )
            .absolute((x + 270.) * u, 97. * u),
        )
        .child(
            p.control("plugin-earlier", "‹", 36., false, move |s| {
                s.plugins.index = index.saturating_sub(1);
                s.plugins.interrupt();
            })
            .absolute((x + 356.) * u, 97. * u),
        )
        .child(
            p.control("plugin-later", "›", 36., false, move |s| {
                s.plugins.index = index + 1;
                s.plugins.interrupt();
            })
            .absolute((x + 398.) * u, 97. * u),
        );
    let Some(slot) = inserts.get(index) else {
        return panel.child(
            p.label("No external inserts on this chain.", 15., 500., p.dim)
                .absolute(x * u, 161. * u),
        );
    };
    let DeviceKind::Clap {
        plugin_name,
        plugin_id,
        instance,
        ..
    } = slot.kind()
    else {
        return panel;
    };
    let live = ctl.plugin_live(*instance);
    let id = slot.id();
    let enabled = slot.enabled();
    let local = catalog.iter().find(|d| d.id == *plugin_id);
    let path = local
        .map(|d| d.path.display().to_string())
        .unwrap_or_else(|| "No local match · scan the original module folder".to_string());
    panel = panel
        .child(
            p.label(
                format!(
                    "{} / {}     {}",
                    index + 1,
                    inserts.len(),
                    short(plugin_name, 30)
                ),
                18.,
                650.,
                p.accent,
            )
            .absolute(x * u, 146. * u),
        )
        .child(
            p.label(short(&path, 65), 12., 500., p.dim)
                .absolute(x * u, 175. * u),
        )
        .child(
            p.control(
                "plugin-bypass",
                if enabled { "Bypass" } else { "Enable" },
                92.,
                !enabled,
                move |s| s.run(|c| c.change_effect(target, id, Some(!enabled))),
            )
            .absolute((x + 117.) * u, 202. * u),
        )
        .child(
            p.control("plugin-remove", "Remove", 92., false, move |s| {
                s.run(|c| c.change_effect(target, id, None))
            })
            .absolute((x + 216.) * u, 202. * u),
        );
    if !live {
        let plugin_id = plugin_id.clone();
        let key = local
            .and_then(|d| ctl.plugin_cache().entry_for_path(&d.path))
            .map(|e| e.key.clone());
        return panel
            .child(
                p.control("plugin-activate", "Activate", 110., true, move |s| {
                    s.run(|c| {
                        same_scan(c.plugin_cache(), key.as_ref(), &plugin_id)?;
                        c.activate_effect(id)
                    })
                })
                .absolute(x * u, 202. * u),
            )
            .child(
                p.label(
                    "Offline · saved state retained. WAV export needs every insert.",
                    13.,
                    500.,
                    p.dim,
                )
                .absolute(x * u, 258. * u),
            );
    }
    panel = panel.child(
        p.label(
            if local.is_some_and(|d| d.is_instrument) {
                "●  MIDI"
            } else {
                "●  Live"
            },
            14.,
            700.,
            p.accent,
        )
        .absolute(x * u, 207. * u),
    );
    if let Some(open) = ctl.plugin_editor(*instance) {
        panel = panel.child(
            p.control(
                "plugin-editor",
                if open { "Close editor" } else { "Open editor" },
                112.,
                open,
                move |s| s.run(|ctl| ctl.set_plugin_editor(target, id, !open)),
            )
            .absolute((x + 316.) * u, 202. * u),
        );
    }
    let width = (w - (x + 12.) * u).max(1.);
    let height = (h - 250. * u).max(1.);
    panel.child(
        parameter_rows(
            s,
            p,
            width,
            height,
            plugin_name,
            enabled,
            inspector::snapshot(s),
        )
        .absolute(x * u, 250. * u),
    )
}

/// Mount the same host-backed controls below the Devices strip, including
/// floating groups. A library open in parallel owns the single edit target.
pub(super) fn device_panel(
    s: &Studio,
    slot: &rizz_core::DeviceSlot,
    locked: bool,
    w: f32,
    h: f32,
) -> El {
    let DeviceKind::Clap {
        plugin_name,
        instance,
        plugin_id,
        ..
    } = slot.kind()
    else {
        return el();
    };
    let p = Palette::new(s.style, w, h, 1.);
    let kind = if plugin_id.starts_with("vst3:") {
        "VST3"
    } else {
        "CLAP"
    };
    let live = s.song.ctl.plugin_live(*instance);
    let state = if !live {
        "Offline"
    } else if locked {
        "Frozen"
    } else if !slot.enabled() {
        "Bypassed"
    } else {
        "Active"
    };
    let name = format!("{plugin_name}   /   {kind}   ·   {state}");
    // Give back the side gutters before dropping the 310px Devices controls.
    let inset = ((w - 310.) * 0.5).clamp(0., 12.);
    let width = (w - 2. * inset).max(1.);
    let mut panel = el()
        .key(format!("fx-external-{instance}"))
        .size(w, h)
        .clip_rounded(4.)
        .fill(p.panel)
        .child(
            p.label(&name, 15., 650., p.accent)
                .w(width)
                .truncate()
                .help_when_truncated(name)
                .absolute(inset, 8.),
        );
    let hint = if !live {
        Some("Offline · saved state retained. Activate in Plugins after scanning a trusted folder.")
    } else if s.page == crate::Page::Plugins {
        Some("Parameter editing is open in the plugin library.")
    } else if width < 310. || h < 112. {
        Some("Enlarge Devices to edit plugin parameters.")
    } else {
        None
    };
    let mut top = 34.;
    if h >= 100.
        && let Some(key) = device_key::view(s, slot, locked, width)
    {
        panel = panel.child(key.absolute(inset, top));
        top += 34.;
    }
    if let Some(message) = hint {
        panel = panel.child(
            p.label(message, 13., 500., p.dim)
                .w(width)
                .truncate()
                .help(message)
                .absolute(inset, top),
        );
    } else {
        panel = panel.child(
            parameter_rows(
                s,
                &p,
                width,
                h - top - 2.,
                plugin_name,
                !locked && slot.enabled(),
                inspector::snapshot(s),
            )
            .absolute(inset, top),
        );
    }
    panel
}

fn parameter_rows(
    s: &Studio,
    p: &Palette,
    w: f32,
    h: f32,
    plugin_name: &str,
    enabled: bool,
    snapshot: Result<inspector::Snapshot<'_>, &str>,
) -> El {
    let u = p.scale;
    let width = w / u;
    let mut panel = el().size(w, h).clip_rounded(1.);
    if width < 300. || h < 73. * u {
        return panel.child(
            p.label("Enlarge to edit parameters", 12., 500., p.dim)
                .w(w)
                .truncate(),
        );
    }
    match snapshot {
        Err(message) => {
            return panel.child(
                p.label(short(message, 54), 13., 500., p.dim)
                    .key("plugin-param-status")
                    .help(message.to_owned())
                    .absolute(0., 8. * u),
            );
        }
        Ok(snapshot) => {
            let len = snapshot.visible.len();
            let first = s.plugins.param.min(len.saturating_sub(1));
            if snapshot.rows.is_empty() {
                return panel.child(p.label("No visible plugin parameters", 13., 550., p.dim));
            }
            let mode = snapshot.point_mode(s);
            let show_points = enabled && matches!(mode, inspector::PointMode::Ready);
            // Use one page stride even for mixed writable/read-only banks.
            // A short rack (including the space left by a key strip) can
            // still fit one inline editor by truncating the name and value.
            let stacked = show_points && width < 445. && h >= 104. * u;
            let stride = if stacked { 68. } else { 35. };
            let count = ((h / u - 40.) / stride).floor().max(1.) as usize;
            let name_w = (width - if show_points && !stacked { 206. } else { 96. }) * 0.58;
            let value_x = name_w + 10.;
            let header = (width * 0.32).clamp(92., 168.);
            let header_w = header * u;
            let summary = if len == 0 {
                "No matches".to_owned()
            } else {
                format!("{}–{} of {len}", first + 1, (first + count).min(len))
            };
            let mut count_y = 8.;
            if let inspector::PointMode::Blocked(status, help) = mode {
                count_y = 0.;
                panel = panel.child(
                    p.label(status, 12., 550., p.dim)
                        .key("param-point-status")
                        .w(header_w)
                        .truncate()
                        .label(help)
                        .help(help)
                        .absolute(0., 17. * u),
                );
            }
            panel = panel
                .child(
                    p.label(&summary, 12., 650., p.dim)
                        .w(header_w)
                        .truncate()
                        .help(format!(
                            "{summary} · {} visible parameters before search",
                            snapshot.rows.len()
                        ))
                        .absolute(0., count_y * u),
                )
                .child(
                    snapshot
                        .search(s, p, width - header - 82.)
                        .absolute((header + 6.) * u, 0.),
                )
                .child(
                    p.control(
                        &format!("{}-param-prev", snapshot.generation),
                        "‹",
                        32.,
                        false,
                        snapshot.page(first, -(count as i32)),
                    )
                    .press_on_return()
                    .label("Previous plugin parameters")
                    .disabled(first == 0)
                    .absolute((width - 70.) * u, 0.),
                )
                .child(
                    p.control(
                        &format!("{}-param-next", snapshot.generation),
                        "›",
                        32.,
                        false,
                        snapshot.page(first, count as i32),
                    )
                    .press_on_return()
                    .label("Next plugin parameters")
                    .disabled(first + count >= len)
                    .absolute((width - 32.) * u, 0.),
                );
            for (i, &index) in snapshot.visible.iter().skip(first).take(count).enumerate() {
                let param = &snapshot.rows[index];
                let module = param.info.module.trim();
                let name = if module.is_empty() {
                    format!("{} · #{}", param.info.name, param.info.id)
                } else {
                    format!("{} · {module} · #{}", param.info.name, param.info.id)
                };
                let y = (46. + stride * i as f32) * u;
                let value = param
                    .value_text
                    .clone()
                    .or_else(|| param.value.map(|v| format!("{v:.3}")))
                    .unwrap_or_else(|| "—".into());
                let mut end = width;
                if show_points && let Some(buttons) = snapshot.point_controls(s, param, &name, p, u)
                {
                    let x = (width - 110.) * u;
                    if stacked {
                        panel = panel.child(
                            p.label(
                                format!("Automation · tick {}", s.position.max(0)),
                                12.,
                                500.,
                                p.dim,
                            )
                            .w(x - 6. * u)
                            .truncate()
                            .absolute(0., y + 33. * u),
                        );
                    } else {
                        end -= 110.;
                    }
                    let button_y = y + if stacked { 27. } else { -6. } * u;
                    panel = panel.child(buttons.absolute(x, button_y));
                }
                panel = panel
                    .child(
                        snapshot
                            .pin(s, p, param, &name, count)
                            .absolute(0., y - 6. * u),
                    )
                    .child(
                        p.label(&name, 13., 550., p.dim)
                            .w((name_w - 32.) * u)
                            .truncate()
                            .help_when_truncated(name.clone())
                            .absolute(32. * u, y),
                    );
                let mut readout = p
                    .label(&value, 13., 600., p.accent)
                    .w(((end - 88. - value_x) * u).max(1.))
                    .truncate()
                    .help_when_truncated(value.clone());
                let span = param.info.max - param.info.min;
                if enabled
                    && param.is_editable()
                    && span.is_finite()
                    && span > 0.
                    && let Some(plain) = param
                        .value
                        .filter(|v| (param.info.min..=param.info.max).contains(v))
                    && let Some(v) = param.normalized.filter(|v| (0.0..=1.0).contains(v))
                {
                    let step = if param.info.is_stepped {
                        1. / span
                    } else {
                        0.01
                    };
                    // Focus follows the parameter across readbacks. Range semantics
                    // use plain units; host gestures take normalized positions.
                    let adjust = snapshot.begin(param);
                    let limit = adjust.clone();
                    readout = readout
                        .key(adjust.focus_key())
                        .role("slider")
                        .label(format!("{plugin_name} · {name}"))
                        .a11y_value(value.clone())
                        .range_value(plain, param.info.min, param.info.max)
                        .range_step(step * span)
                        .focusable(true)
                        .focus_ring(2., 1., p.accent)
                        .on_step(move |s: &mut Studio, delta, _| {
                            let _ = adjust.commit(s, (v + f64::from(delta) * step).clamp(0., 1.));
                        })
                        .on_step_limit(move |s: &mut Studio, end, _| {
                            let _ = limit.commit(s, if end { 1. } else { 0. });
                        });
                    for (k, label, val) in [(0, "−", v - step), (1, "+", v + step)] {
                        let gesture = snapshot.begin(param);
                        panel = panel.child(
                            p.control(
                                &format!("param-{}-{k}", gesture.key()),
                                label,
                                38.,
                                false,
                                move |s| {
                                    let _ = gesture.commit(s, val.clamp(0., 1.));
                                },
                            )
                            .label(format!("{plugin_name} · {name} {label} · {value}"))
                            .press_on_return()
                            .disabled(v == val.clamp(0., 1.))
                            .absolute((end - 82. + 44. * k as f32) * u, y - 6. * u),
                        );
                    }
                }
                panel = panel.child(readout.absolute(value_x * u, y));
            }
        }
    }
    panel
}
