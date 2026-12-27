//! Reuse the desktop's bounded loopback worker and create-new pairing file.
//! Playback v1 has no proposal, edit, recording or filesystem commands.
use super::{Page, Palette, Studio};
use rizzdaw_rune::design::{tooltip, tooltip_keys};
use rune::{El, FileDialogOptions, Tx, el};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[path = "../../../../apps/rizzdaw/src/link/pairing.rs"]
mod pairing;
#[path = "../../../../apps/rizzdaw/src/link/server.rs"]
mod server;

pub struct AppPaths {
    pub local: PathBuf,
}
impl AppPaths {
    pub fn local() -> Self {
        let local = if cfg!(windows) {
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        } else {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
        };
        // pairing::directory rejects a relative root rather than falling back
        // to the working directory if a profile cannot be resolved.
        Self {
            local: local.unwrap_or_default().join("RizzDAW-Rune"),
        }
    }
}
impl Studio {
    fn studio_epoch(&self) -> u64 {
        self.session_id.as_uuid().as_u64_pair().0
    }
    fn project_path(&self) -> Option<&Path> {
        Some(self.song.ctl.source())
    }
}

// The shipping server also has an optional test review handler. Even that
// constructor is denial-only in Studio. No v1 connection can create a review.
mod proposals {
    use super::*;
    pub(super) struct Review;
    impl Review {
        #[cfg(test)]
        pub fn paired(_: Instant) -> Self {
            Self
        }
        pub fn refresh(&mut self, _: &Studio) {}
        pub fn execute(&mut self, _: &mut Studio, _: ()) -> Value {
            protocol::error(
                "proposals_denied",
                "Proposals require authenticated Link v2.",
            )
        }
    }
}

mod protocol {
    use super::*;
    use serde::{Deserialize, Serialize};
    #[derive(Deserialize, Serialize, Clone, Copy, PartialEq)]
    #[serde(rename_all = "lowercase")]
    enum Action {
        Status,
        Play,
        Pause,
        Stop,
        Seek,
        Proposal,
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Request {
        version: u8,
        token: String,
        action: Action,
        #[serde(default, deserialize_with = "ticks")]
        ticks: Option<u32>,
    }
    fn ticks<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
        u32::deserialize(d).map(Some)
    }
    pub(super) fn error(code: &str, message: &str) -> Value {
        json!({"version":1,"ok":false,"error":{"code":code,"message":message}})
    }
    pub(super) fn invalid() -> Value {
        error("invalid_request", "Expected one valid Link v1 request.")
    }
    pub(super) fn busy() -> Value {
        error("busy", "Link paused. Return to Arrange and close dialogs.")
    }
    pub(super) enum Command {
        Playback(Playback),
        Proposal(()),
    }
    pub(super) struct Playback {
        action: Action,
        ticks: Option<u32>,
    }
    impl Command {
        pub fn parse(bytes: &[u8], secret: &str, allow: bool) -> Result<Self, Value> {
            let req: Request = serde_json::from_slice(bytes).map_err(|_| invalid())?;
            if req.version != 1 {
                return Err(invalid());
            }
            if req.token != secret {
                return Err(error("unauthorized", "Invalid pairing."));
            }
            match (req.action, req.ticks) {
                (Action::Proposal, None) => return Ok(Self::Proposal(())),
                (Action::Status | Action::Play | Action::Pause | Action::Stop, None)
                | (Action::Seek, Some(0..=1_000_000_000)) => {}
                _ => return Err(invalid()),
            }
            if !allow && req.action != Action::Status {
                return Err(error("transport_denied", "This link is status only."));
            }
            Ok(Self::Playback(Playback {
                action: req.action,
                ticks: req.ticks,
            }))
        }
    }
    impl Playback {
        pub fn execute(&self, s: &mut Studio, allow: bool) -> Value {
            let info = s.song.ctl.telemetry();
            if info.device_lost || info.status.fault_reset {
                return busy();
            }
            let engine = info.status;
            let accepted = self.action != Action::Status;
            if accepted && !allow {
                return error("transport_denied", "This link is status only.");
            }
            let result = match self.action {
                Action::Status => Ok(()),
                Action::Play => s.song.ctl.play(),
                Action::Stop => s.song.ctl.stop(),
                Action::Pause => s.song.ctl.stop().and_then(|_| {
                    s.stopped_seek = None;
                    if engine.playing {
                        s.song.ctl.seek(info.position_ticks)
                    } else {
                        Ok(())
                    }
                }),
                Action::Seek => s.song.ctl.seek(i64::from(self.ticks.unwrap_or_default())),
                Action::Proposal => return invalid(),
            };
            #[cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]
            if matches!(self.action, Action::Stop | Action::Pause) {
                s.clear_grain_gate();
            }
            if result.is_err() {
                return error("rejected", "The session did not accept this command.");
            }
            if accepted {
                match self.action {
                    Action::Stop => s.stopped_seek = None,
                    Action::Pause if engine.playing => s.project_stopped_seek(info.position_ticks),
                    Action::Seek if !engine.playing || s.stopped_seek.is_some() => {
                        s.project_stopped_seek(i64::from(self.ticks.unwrap_or_default()));
                    }
                    _ => {}
                }
                s.pending = 6;
            }
            json!({"version":1,"ok":true,"action":self.action,"accepted":accepted,"status":{
                "playing":engine.playing,"position_ticks":info.position_ticks,"position_samples":engine.position_samples,
                "sample_rate":engine.sample_rate,"tempo_bpm":s.song.doc().tempo().get(),"transport_allowed":allow,
                "track_count":s.song.doc().tracks().len(),"null_audio":info.null_audio}})
        }
    }
}

#[derive(Default)]
pub struct State {
    server: Option<server::Server>,
    pub open: bool,
    pub paused: bool,
    pairing: Option<uuid::Uuid>,
    local: Option<Instant>,
    minutes: u64,
}
impl State {
    pub fn active(&self) -> bool {
        self.server.is_some()
    }
    pub fn local(&mut self) {
        if self.active() {
            self.local = Some(Instant::now());
        }
    }
    pub fn label(&self) -> &'static str {
        if !self.active() {
            "Agent Link off"
        } else if self.paused {
            "Agent Link paused"
        } else if self.server.as_ref().is_some_and(|v| v.allow) {
            "Agent Link: transport allowed"
        } else {
            "Agent Link: status only"
        }
    }
}
pub fn disconnect(s: &mut Studio) {
    s.link = State::default();
    s.notice = "Agent Link disconnected".into();
}
// A native chooser can be alive after the initiating page changes. End the
// old authority before crossing this boundary; a stale reply cannot resume it.
pub fn before_chooser(s: &mut Studio) {
    crate::notes::interrupt_pointer(s);
    if s.link.active() {
        disconnect(s);
    }
}
pub fn show(s: &mut Studio) {
    s.link.open = true;
    s.link.paused = true;
}
pub fn close(s: &mut Studio) {
    s.link.open = false;
    s.link.pairing = None;
}
fn pair(s: &mut Studio, tx: &mut Tx, allow: bool) {
    if s.link.active() || s.link.pairing.is_some() {
        return;
    }
    let dir = match pairing::directory(&s.paths) {
        Ok(p) => p,
        Err(e) => {
            s.notice = e.into();
            return;
        }
    };
    let generation = uuid::Uuid::new_v4();
    s.link.pairing = Some(generation);
    tx.save_file(
        FileDialogOptions {
            title: "Save a new private pairing file".into(),
            directory: Some(dir),
            file_name: Some(format!("link-{generation}.json")),
            ..Default::default()
        }
        .filter("Pairing file", &["json"]),
        move |s: &mut Studio, result, _| {
            if s.link.pairing != Some(generation) {
                return;
            }
            s.link.pairing = None;
            if s.prompt.is_some() || !s.link.open || s.link.active() {
                return;
            }
            match result {
                Ok(Some(path)) => match server::Server::start(s, &path, allow) {
                    Ok(server) => {
                        s.link.server = Some(server);
                        s.link.open = false;
                        s.switch(Page::Arrange);
                        s.notice =
                            "Agent Link paired for 30 minutes · Ctrl+Alt+D disconnects".into();
                    }
                    Err(e) => s.notice = e.into(),
                },
                Err(_) => s.notice = "Could not save private pairing file".into(),
                Ok(None) => {}
            }
        },
    );
}
pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let Some(mut server) = s.link.server.take() else {
        return false;
    };
    if !server.active(s) {
        disconnect(s);
        return true;
    }
    let ready = s.page == Page::Arrange
        && !s.link.open
        && s.prompt.is_none()
        && !s.commands.is_open()
        && !s.dock.modal()
        && !s.lost
        && !s.output.busy()
        && !s.record.active()
        && !s.song.ctl.undo_stack().in_gesture()
        && !s.song.ctl.plugins_active()
        && s.link
            .local
            .is_none_or(|time| time.elapsed() >= Duration::from_millis(350));
    let minutes = server.minutes_left();
    let changed = s.link.paused == ready || s.link.minutes != minutes;
    s.link.paused = !ready;
    s.link.minutes = minutes;
    server.poll(s, ready);
    s.link.server = Some(server);
    tx.wake_after(Duration::from_millis(80));
    changed
}
pub fn view(s: &Studio, p: &Palette, w: f32, h: f32) -> El {
    let u = p.scale;
    let width = (w / u - 16.).clamp(300., 560.);
    let stack = width < 536.;
    // At 200% zoom the minimum window has only 320 × 200 logical points.
    // Move Close beside the title before sacrificing any pairing action.
    let normal_h = if stack { 314. } else { 238. };
    let short = h / u < normal_h + 16.;
    let (height, close_y, action_y, line_y, spacing) = if short {
        (184., 8., 114., 37., 15.)
    } else {
        (normal_h, normal_h - 44., 194., 46., 27.)
    };
    let scope = match &s.link.server {
        None => "Optional · local access only",
        Some(server) if server.allow => "Paused here · transport allowed",
        Some(_) => "Paused here · status only",
    };
    let mut modal = el()
        .key("agent-link")
        .role("dialog")
        .label("Agent Link")
        .modal(true, close)
        .size(width * u, height * u)
        .fill(p.panel)
        .radius(10. * u)
        .border(1., p.dim)
        .child(
            p.label("Agent Link", 20., 700., p.accent)
                .absolute(16. * u, 12. * u),
        )
        .child(
            tooltip(
                p.control("link-close", "Close", 90., false, close),
                "Close Agent Link",
            )
            .autofocus()
            .absolute((width - 106.) * u, close_y * u),
        );
    for (i, line) in [
        scope,
        "No audio sent. Playback works without Link.",
        "Arrange only · no edits, proposals or recording",
        "Keep the pairing file private · 30 min limit",
        "Ctrl+Alt+D   Disconnect",
    ]
    .into_iter()
    .enumerate()
    {
        modal = modal.child(
            p.label(line, if short { 12. } else { 13. }, 550., p.ink)
                .max_w((width - 32.) * u)
                .truncate()
                .help_when_truncated(line)
                .absolute(16. * u, (line_y + spacing * i as f32) * u),
        );
    }
    if s.link.active() {
        modal = modal.child(
            tooltip_keys(
                p.control(
                    "link-disconnect",
                    &format!("Disconnect · {} min left", s.link.minutes),
                    214.,
                    true,
                    disconnect,
                ),
                "Disconnect the paired agent",
                ["Ctrl", "Alt", "D"],
            )
            .absolute(16. * u, action_y * u),
        );
    } else {
        for (i, name) in ["Pair status only", "Pair with transport"]
            .into_iter()
            .enumerate()
        {
            modal = modal.child(
                tooltip(
                    p.control(&format!("link-pair-{i}"), name, 188., i == 0, |_| {})
                        .on_press(move |s: &mut Studio, tx: &mut Tx| pair(s, tx, i == 1)),
                    if i == 0 {
                        "Create a private pairing file for status monitoring"
                    } else {
                        "Create a private pairing file with transport control"
                    },
                )
                .absolute(
                    if stack { 16. } else { 16. + 200. * i as f32 } * u,
                    (action_y + if stack { 38. * i as f32 } else { 0. }) * u,
                ),
            );
        }
    }
    el().size(w, h).center().fill(p.bg.alpha(0.72)).child(modal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{Read, Write},
        net::{Ipv4Addr, TcpStream},
        thread,
    };
    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn exchange(
        s: &mut Studio,
        server: &mut server::Server,
        path: &Path,
        action: &str,
        ready: bool,
    ) -> anyhow::Result<Value> {
        let pair: Value = serde_json::from_slice(&fs::read(path)?)?;
        let mut req = json!({"version":1,"token":pair["token"],"action":action});
        if action == "seek" {
            req["ticks"] = json!(240);
        }
        server.poll(s, ready);
        let mut stream =
            TcpStream::connect((Ipv4Addr::LOCALHOST, pair["port"].as_u64().unwrap() as u16))?;
        stream.set_read_timeout(Some(Duration::from_secs(2)))?;
        writeln!(stream, "{req}")?;
        if action == "proposal" {
            stream.shutdown(std::net::Shutdown::Write)?;
        }
        let response = thread::spawn(move || {
            let mut reply = Vec::new();
            stream.read_to_end(&mut reply).map(|_| reply)
        });
        while !response.is_finished() {
            server.poll(s, ready);
            thread::sleep(Duration::from_millis(3));
        }
        Ok(serde_json::from_slice(&response.join().unwrap()?)?)
    }
    #[test]
    fn playback_status_link_is_optional_and_fits_compact_dialog() -> anyhow::Result<()> {
        use rune::{Cx, Env, Runtime};
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        show(&mut s);
        let mut rt = Runtime::new(
            s,
            // 640 × 400 at 200% interface zoom.
            |s, _: &mut Cx<Studio>| view(s, &Palette::new(s.style, 320., 200., 1.), 320., 200.),
            (320., 200.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let elements = rt.elements();
        let text = elements
            .iter()
            .filter_map(|e| e.text.as_deref())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            text.contains("No audio") && text.contains("private"),
            "{text}"
        );
        assert!(!text.contains("Afterglow"));
        for key in ["agent-link", "link-pair-0", "link-pair-1", "link-close"] {
            let [x, y, w, h] = elements
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap()
                .rect;
            assert!(
                x >= 0. && y >= 0. && x + w <= 320. && y + h <= 200.,
                "{key}"
            );
        }
        Ok(())
    }

    #[test]
    fn loopback_scope_busy_and_generation_guards() -> anyhow::Result<()> {
        let tmp = Temp(std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()));
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
        let mut s = Studio::new(crate::Score::load(&path, true)?);
        s.paths.local = tmp.0.clone();
        let dir = pairing::directory(&s.paths).unwrap();
        let status = dir.join("status.json");
        let mut server = server::Server::start(&s, &status, false).unwrap();
        assert!(server::Server::start(&s, &status, true).is_err());
        let reply = exchange(&mut s, &mut server, &status, "status", true)?;
        assert_eq!(reply["status"]["transport_allowed"], false);
        assert!(!reply.to_string().contains("Afterglow"));
        for (action, code) in [
            ("play", "transport_denied"),
            ("proposal", "proposals_denied"),
            ("record", "invalid_request"),
            ("edit", "invalid_request"),
        ] {
            assert_eq!(
                exchange(&mut s, &mut server, &status, action, true)?["error"]["code"],
                code
            );
        }
        drop(server);
        let transport = dir.join("transport.json");
        let mut server = server::Server::start(&s, &transport, true).unwrap();
        s.project_stopped_seek(960);
        assert_eq!(
            exchange(&mut s, &mut server, &transport, "seek", false)?["error"]["code"],
            "busy"
        );
        assert_eq!(s.position, 960);
        assert_eq!(
            exchange(&mut s, &mut server, &transport, "seek", true)?["accepted"],
            true
        );
        assert_eq!((s.position, s.stopped_seek), (240, Some(240)));
        s.session_id = rizz_core::ProjectId::new();
        assert!(!server.active(&s));
        drop(server);
        let fixture = dir.join("disabled.json");
        let mut server = server::Server::review_fixture(&s, &fixture).unwrap();
        assert_eq!(
            exchange(&mut s, &mut server, &fixture, "proposal", true)?["error"]["code"],
            "proposals_denied"
        );
        assert!(!s.song.ctl.undo_stack().is_dirty());
        Ok(())
    }
}
