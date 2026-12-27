//! Draft audition: speculative offline renders through an independent stream.
//!
//! Sound-design edits never touch the arrangement document or its verified
//! print. The clip score is extracted once per editor session; each settled
//! draft revision re-renders a short loop off-thread and the result plays on
//! an independent output stream, so musicians hear edits in context without
//! applying them. This is the host-side speculative-render lifecycle: the
//! shared scalar layer stays UI binding only, exactly as Interface requires.

use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rizz_core::{ConstantTempoMap, DeviceId, Document, TrackId};
use rizz_engine::forge_node::ForgeNode;
use rizz_engine::forge_node::lanes::{Lanes, RackInputs};
use rizz_engine::forge_patch::RecipeBanks;
use rizz_engine::forge_score::{self, CompiledNote};
use rizz_media::DecodedBuffer;

use rizzdaw_rune::controller::browser_preview::Audition as Output;
use rizzdaw_rune::controller::forge::preview_rack;

/// Fixed audition rate. The output path resamples toward the device as it
/// does for browser previews, and the score compiler positions notes against
/// this clock rather than the print's native rate.
pub const RATE: u32 = 48000;
/// Audition loops cover at most eight seconds; longer clips loop their head.
const MAX_FRAMES: usize = RATE as usize * 8;
/// Ring-out tail after the final note off, so loops do not truncate releases.
const TAIL_FRAMES: usize = RATE as usize / 2;
/// Edits settle for this long before a speculative render starts. Continuous
/// gestures coalesce into one render rather than queuing a backlog.
const SETTLE: Duration = Duration::from_millis(350);
const CHUNK: usize = 2048;

struct Job {
    generation: u64,
    patch_json: String,
    /// Warm-up renders (queued at editor open) build banks and the score cache
    /// so the first edit answers quickly, but never make sound by themselves.
    play: bool,
}

pub struct Audition {
    enabled: bool,
    original_patch: String,
    tx: mpsc::Sender<Job>,
    rx: mpsc::Receiver<Completion>,
    #[cfg(test)]
    manual: Option<ManualWorker>,
    pub(super) generation: u64,
    pub(super) in_flight: u32,
    revision: u64,
    changed: Option<Instant>,
    queued: u64,
    // Once an edit has seen a silent driver it may finish rendering,
    // but reconnecting output must not make that old edit start a loop.
    audible_edit: bool,
    // Only an audible Compare session may resume its draft after a failed print.
    resume_draft: Option<u64>,
    output: Option<Output>,
    /// Score extraction or patch binding can never succeed for this session
    /// (pattern clips, removed media). Surfaced once, then silent.
    terminal: Option<String>,
    /// Last patch or render failure, for the status line. Extraction
    /// failures land in `terminal` instead.
    status: Option<String>,
    // A final completion can change the view with no more work to wake it.
    redraw: bool,
    /// Output problems are environmental (no device, stream rejection) and
    /// never contaminate the musical render status the tests assert on.
    output_status: Option<String>,
}

type Completion = (u64, bool, Result<Arc<DecodedBuffer>, String>);

struct ScoreContext {
    notes: Vec<CompiledNote>,
    automation: Lanes,
    owner: Arc<rizz_core::Track>,
}

fn extract_score(doc: &Document, track: TrackId, device: DeviceId) -> Result<ScoreContext, String> {
    // Extraction depends only on the session's immutable document snapshot,
    // so every failure here is terminal for the session; render failures
    // instead depend on each patch and stay transient.
    let terminal = |e: &str| format!("Forge audition cannot use this score: {e}");
    let Some(track) = doc.track(track) else {
        return Err(terminal("track removed"));
    };
    let map =
        ConstantTempoMap::new(doc.tempo(), RATE).map_err(|_| terminal("project clock invalid"))?;
    let notes = if forge_score::live_midi(track) {
        let slot = track
            .native_instrument()
            .filter(|s| s.id == device)
            .ok_or_else(|| terminal("instrument changed"))?;
        rizz_engine::forge_print::BoundSource::live_midi(
            doc,
            track,
            slot,
            &map,
            &mut RecipeBanks::default(),
        )
        .map_err(|e| terminal(&e.to_string()))?
        .1
    } else {
        forge_score::read(doc, track, device, &map, &mut Default::default())
            .map_err(&terminal)?
            .notes
    };
    // Arrangement lanes and macro state are part of how the print sounds, so
    // they are part of what audition must answer for. Local M2 modulation is
    // documented as out of scope for speculative renders.
    let automation = Lanes::read(track).map_err(|e| terminal(&e))?;
    Ok(ScoreContext {
        notes,
        automation,
        owner: track.clone(),
    })
}

fn render(
    notes: &[CompiledNote],
    automation: &Lanes,
    rack: Option<&RackInputs>,
    patch_json: &str,
    banks: &mut RecipeBanks,
    tempo: rizz_core::TempoBpm,
) -> Result<Arc<DecodedBuffer>, String> {
    if notes.is_empty() {
        return Err("Forge audition score is silent".into());
    }
    let mut patch = banks
        .bind(patch_json)
        .map_err(|e| format!("Forge audition patch rejected: {e}"))?;
    patch.automation = automation.clone();
    patch.rack = rack.cloned();
    let map = ConstantTempoMap::new(tempo, RATE)
        .map_err(|_| "Forge audition clock is invalid".to_owned())?;
    let mut node =
        ForgeNode::prepare(map, patch, notes).map_err(|e| format!("Forge audition: {e:?}"))?;
    let last_off = notes.iter().map(|n| n.off).max().unwrap_or(0) as usize;
    let frames = (last_off + TAIL_FRAMES).clamp(CHUNK, MAX_FRAMES);
    let (mut left, mut right) = (vec![0.; frames], vec![0.; frames]);
    let mut at = 0;
    while at < frames {
        let len = CHUNK.min(frames - at);
        let positions: Vec<i64> = (0..len).map(|i| (at + i) as i64).collect();
        node.render(
            &positions,
            &mut left[at..at + len],
            &mut right[at..at + len],
        );
        at += len;
    }
    // The render path is allocation-free inside the node; copying into the
    // audition buffer happens once here on the worker.
    let buffer = DecodedBuffer::new(vec![left, right], RATE)
        .ok_or("Forge audition produced an invalid buffer")?;
    Ok(Arc::new(buffer))
}

/// Test-only matching-audio oracle: render one patch against the session's
/// extracted score through the exact audition path. Comparing its output for
/// the auditioned preview serialization against the post-Apply document patch
/// proves the musician hears what they get, bit for bit.
#[cfg(test)]
pub(super) fn offline_render(
    doc: &Document,
    track: TrackId,
    device: DeviceId,
    patch_json: &str,
) -> Result<Arc<DecodedBuffer>, String> {
    let score = extract_score(doc, track, device)?;
    let mut banks = RecipeBanks::default();
    render(
        &score.notes,
        &score.automation,
        preview_rack(&score.owner, patch_json)?.as_ref(),
        patch_json,
        &mut banks,
        doc.tempo(),
    )
}

fn worker(
    rx: mpsc::Receiver<Job>,
    tx: mpsc::Sender<Completion>,
    doc: Arc<Document>,
    track: TrackId,
    device: DeviceId,
) -> JoinHandle<()> {
    std::thread::spawn(move || {
        let tempo = doc.tempo();
        let mut banks = RecipeBanks::default();
        let mut notes = None;
        while let Ok(first) = rx.recv() {
            // Drain to the newest request: only the settled draft state is
            // worth rendering, never the intermediate ones. Superseded jobs
            // still acknowledge so the caller's in-flight accounting balances;
            // their generations are always stale at reap time by construction.
            let mut job = first;
            while let Ok(newer) = rx.try_recv() {
                if tx
                    .send((job.generation, false, Err("superseded".into())))
                    .is_err()
                {
                    return;
                }
                job = newer;
            }
            if notes.is_none() {
                notes = Some(extract_score(&doc, track, device));
            }
            let result = match &notes {
                Some(Ok(score)) => preview_rack(&score.owner, &job.patch_json).and_then(|rack| {
                    render(
                        &score.notes,
                        &score.automation,
                        rack.as_ref(),
                        &job.patch_json,
                        &mut banks,
                        tempo,
                    )
                }),
                Some(Err(message)) => Err(message.clone()),
                None => unreachable!(),
            };
            if tx.send((job.generation, job.play, result)).is_err() {
                return;
            }
        }
    })
}

impl Audition {
    pub fn new(
        doc: &Arc<Document>,
        track: TrackId,
        device: DeviceId,
        original_patch: String,
    ) -> Self {
        Self::with_warmup(doc, track, device, original_patch, true)
    }

    fn with_warmup(
        doc: &Arc<Document>,
        track: TrackId,
        device: DeviceId,
        original_patch: String,
        warmup: bool,
    ) -> Self {
        let (job_tx, job_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        worker(job_rx, done_tx, Arc::clone(doc), track, device);
        // Warm the extraction, wavetable banks and render path with the
        // untouched patch while the musician is still reading the panel.
        // The result never plays; the first edit's render skips all of it.
        let in_flight = if warmup {
            let _ = job_tx.send(Job {
                generation: 0,
                patch_json: original_patch.clone(),
                play: false,
            });
            1
        } else {
            0
        };
        Self {
            enabled: true,
            original_patch,
            tx: job_tx,
            rx: done_rx,
            #[cfg(test)]
            manual: None,
            generation: 0,
            in_flight,
            revision: 0,
            changed: None,
            queued: 0,
            audible_edit: false,
            resume_draft: None,
            output: None,
            terminal: None,
            status: None,
            redraw: false,
            output_status: None,
        }
    }

    // The independent stream belongs to this player, not to the transport.
    // Drop it immediately on a driver transition, even between UI polls.
    pub(super) fn revoke_output(&mut self) {
        self.audible_edit = false;
        self.resume_draft = None;
        self.output = None;
        self.output_status = None;
    }

    fn request_output(&mut self) -> Option<&mut Output> {
        self.audible_edit
            .then(|| self.output.get_or_insert_default())
    }

    #[cfg(test)]
    pub(super) fn claim_test_player(&mut self) {
        self.audible_edit = true;
        assert!(self.request_output().is_some());
    }

    #[cfg(test)]
    pub(super) fn output_requested(&self) -> bool {
        self.output.is_some()
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if enabled {
            self.restart();
        } else {
            self.revoke_output();
            self.clear_status();
        }
    }

    /// Re-render the settled state now: enabling the toggle must answer with
    /// sound even before the next edit, and toggling an untouched draft
    /// auditions the original patch.
    pub fn restart(&mut self) {
        self.audible_edit = true;
        self.queued = u64::MAX;
        self.changed = Some(Instant::now());
    }

    /// Invalidate even a result already queued for this frame. The restored
    /// draft has a fresh edit revision and will settle normally in poll.
    pub(super) fn cancel_preview(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.revoke_output();
        self.clear_status();
        self.changed = None;
    }

    pub(super) fn output_changed(&mut self, revision: u64) {
        self.cancel_preview();
        self.revision = revision;
    }

    /// Retire both the installed loop and any completion already in the
    /// queue. Restart also covers A → B → A between two revision polls.
    pub(super) fn replace_preview(&mut self) {
        self.cancel_preview();
        if self.enabled {
            self.restart();
        }
    }

    pub(super) fn pause_for_print(&mut self, draft_revision: u64) {
        let resume = self.enabled && self.audible_edit && self.terminal.is_none();
        self.output_changed(draft_revision);
        self.resume_draft = resume.then_some(draft_revision);
    }

    pub(super) fn finish_print(&mut self, retry: Option<u64>) {
        if let Some(paused) = self.resume_draft.take()
            && retry == Some(paused)
            && self.enabled
        {
            self.restart();
        }
    }

    pub fn status(&self) -> Option<&str> {
        self.terminal.as_deref().or(self.status.as_deref())
    }

    fn clear_status(&mut self) {
        self.redraw |= self.status.take().is_some();
    }

    pub(super) fn take_redraw(&mut self) -> bool {
        std::mem::take(&mut self.redraw)
    }

    #[allow(dead_code)]
    pub fn output_status(&self) -> Option<&str> {
        self.output_status.as_deref()
    }

    /// Drive the speculative-render lifecycle from the studio poll. `patch`
    /// serializes the draft's current sound; `revision` is the shared layer's
    /// edit counter, so every edit path settles here without per-control
    /// wiring. Returns true while a render is in flight so the caller keeps
    /// the frame pump awake.
    /// `body` serializes the draft's current sound when it differs from the
    /// original; the original patch is the correct fallback because a
    /// revision bump can still land back on the opened state.
    pub fn maintain(
        &mut self,
        mut body: impl FnMut() -> Option<String>,
        revision: u64,
        output_allowed: bool,
    ) -> bool {
        // This player owns a stream independent of the transport. Revoke
        // before draining completions, even when there are no new edits.
        if !output_allowed {
            self.revoke_output();
        }
        while let Ok((generation, play, result)) = self.rx.try_recv() {
            self.in_flight = self.in_flight.saturating_sub(1);
            if generation != self.generation
                || self.queued != revision
                || !self.enabled
                || self.terminal.is_some()
                || !play
            {
                continue;
            }
            // Only a current, accepted result counts. This also covers
            // terminal errors and successful renders on a silent driver.
            self.redraw = true;
            match result {
                Ok(buffer) => {
                    self.status = None;
                    #[cfg(test)]
                    let manual = self.manual.is_some();
                    let Some(output) = self.request_output() else {
                        continue;
                    };
                    let frames = buffer.frames();
                    // Headless tests still perform the real speculative render.
                    #[cfg(test)]
                    if manual
                        || std::env::var_os("RIZZ_TEST_HEADLESS").as_deref()
                            == Some(std::ffi::OsStr::new("1"))
                    {
                        assert!(frames > 0, "empty audition render");
                        continue;
                    }
                    match output.play(buffer, true, 0.8, 0, frames) {
                        Ok(()) => self.output_status = None,
                        Err(message) => self.output_status = Some(message),
                    }
                }
                Err(message) => {
                    // A render failure never reaches Output::play, which
                    // normally stops the previous loop. Retire it here but
                    // keep the user's permission to retry the editable draft.
                    self.output = None;
                    self.output_status = None;
                    if message.contains("cannot use this score") || message.contains("silent") {
                        self.terminal = Some(message);
                    } else {
                        self.status = Some(message);
                    }
                }
            }
        }
        if !self.enabled || self.terminal.is_some() {
            self.changed = None;
            return false;
        }
        if revision != self.revision {
            self.revision = revision;
            self.clear_status();
            self.audible_edit = output_allowed;
            self.changed = Some(Instant::now());
        }
        if let Some(at) = self.changed {
            let elapsed = at.elapsed();
            #[cfg(test)]
            let elapsed = self.manual.as_ref().map_or(elapsed, |w| w.elapsed);
            if elapsed < SETTLE {
                return true;
            }
            self.changed = None;
            if self.queued == revision {
                return self.in_flight > 0;
            }
            self.generation = self.generation.wrapping_add(1);
            self.queued = revision;
            let patch_json = body().unwrap_or_else(|| self.original_patch.clone());
            let job = Job {
                generation: self.generation,
                patch_json,
                play: true,
            };
            if self.tx.send(job).is_ok() {
                self.in_flight += 1;
            }
        }
        self.in_flight > 0 || self.changed.is_some()
    }
}

// Drive the real enqueue/drain paths without racing the warm-up worker,
// waiting for wall time, or opening a stream, even on assertion failure.
#[cfg(test)]
struct ManualWorker {
    jobs: mpsc::Receiver<Job>,
    done: mpsc::Sender<Completion>,
    elapsed: Duration,
}

#[cfg(test)]
impl Audition {
    pub(super) fn use_manual_worker(&mut self) {
        let (tx, jobs) = mpsc::channel();
        let (done, rx) = mpsc::channel();
        self.tx = tx;
        self.rx = rx;
        self.in_flight = 0;
        self.manual = Some(ManualWorker {
            jobs,
            done,
            elapsed: Duration::ZERO,
        });
    }

    pub(super) fn set_elapsed_ms(&mut self, ms: u64) {
        self.manual.as_mut().unwrap().elapsed = Duration::from_millis(ms);
    }

    pub(super) fn take_job(&self) -> (u64, String) {
        let job = self.manual.as_ref().unwrap().jobs.try_recv().unwrap();
        assert!(job.play);
        (job.generation, job.patch_json)
    }

    pub(super) fn complete_job(&self, generation: u64, result: Result<(), &str>) {
        let buffer = result
            .map(|()| Arc::new(DecodedBuffer::new(vec![vec![0.25; 32]; 2], RATE).unwrap()))
            .map_err(str::to_owned);
        self.manual
            .as_ref()
            .unwrap()
            .done
            .send((generation, true, buffer))
            .unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{ProjectId, ProjectMeta};

    fn notes() -> Vec<CompiledNote> {
        (0..4)
            .map(|i| {
                let start = i as i64 * 24000;
                CompiledNote {
                    start,
                    off: start + 18000,
                    note_tick: start / 25,
                    lane: i as u8,
                    key: [36, 40, 31, 24][i],
                    velocity: 100,
                }
            })
            .collect()
    }

    fn empty_doc() -> Arc<Document> {
        Arc::new(Document::new(ProjectMeta::new(
            ProjectId::new(),
            "Audition",
            "2026-01-01T00:00:00Z",
            "0.1.0",
        )))
    }

    #[test]
    fn live_gold_finch_preview_changes_e4_and_matches_apply() -> anyhow::Result<()> {
        use rizzdaw_rune::controller::{Controller, MidiNote, forge::ForgeEdit};
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Song.rizz"))?;
        let mut ctl = Controller::open(path, true)?;
        let track = ctl.add_forge_track("Gold Finch")?;
        ctl.record_midi(
            track,
            0,
            vec![MidiNote {
                start: 0,
                duration: 960,
                key: 64,
                velocity: 90,
            }],
        )?;
        let snapshot = ctl.project().clone();
        let slot = snapshot.track(track).unwrap().native_instrument().unwrap();
        let hear = |doc: &Document, patch: &str| {
            offline_render(doc, track, slot.id, patch).map_err(anyhow::Error::msg)
        };
        let before = hear(&snapshot, &slot.patch_json)?;
        let mut draft: serde_json::Value = serde_json::from_str(&slot.patch_json)?;
        draft["set"]["filter1.cutoff"] = serde_json::json!(0.83);
        let heard = hear(&snapshot, &draft.to_string())?;
        assert!(
            before
                .channel(0)
                .iter()
                .zip(heard.channel(0))
                .any(|(a, b)| (a - b).abs() > 1e-4)
        );
        assert!(Arc::ptr_eq(&snapshot, ctl.project()));
        ctl.start_forge_edit(
            track,
            ForgeEdit::SetPatchValue {
                key: "filter1.cutoff".into(),
                value: 0.83,
            },
        )?;
        let applied = ctl
            .project()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap();
        let after = hear(ctl.project(), &applied.patch_json)?;
        for channel in 0..2 {
            assert!(heard.channel(channel) == after.channel(channel));
        }
        Ok(())
    }

    #[test]
    fn render_produces_non_silent_loop_shaped_audio() {
        let notes = notes();
        let patch_json = rizz_dsp::forge::presets::ALL[0].patch_json();
        let mut banks = RecipeBanks::default();
        let buffer = render(
            &notes,
            &Lanes::default(),
            None,
            &patch_json,
            &mut banks,
            rizz_core::TempoBpm::DEFAULT,
        )
        .expect("factory preset must render");
        assert_eq!(buffer.num_channels(), 2);
        let last_off = notes.iter().map(|n| n.off).max().unwrap() as usize;
        assert_eq!(buffer.frames(), last_off + TAIL_FRAMES);
        assert!(
            buffer.channel(0).iter().any(|sample| sample.abs() > 0.001),
            "audition render must not be digital silence"
        );
        assert!(buffer.channel(0).iter().all(|sample| sample.is_finite()));
    }

    #[test]
    fn render_caps_long_scores_and_rejects_empty_ones() {
        let long = vec![CompiledNote {
            start: 0,
            off: (RATE as i64) * 60,
            note_tick: 0,
            lane: 0,
            key: 36,
            velocity: 100,
        }];
        let patch_json = rizz_dsp::forge::presets::ALL[0].patch_json();
        let mut banks = RecipeBanks::default();
        let buffer = render(
            &long,
            &Lanes::default(),
            None,
            &patch_json,
            &mut banks,
            rizz_core::TempoBpm::DEFAULT,
        )
        .expect("long score must render capped");
        assert_eq!(buffer.frames(), MAX_FRAMES);
        assert!(
            render(
                &[],
                &Lanes::default(),
                None,
                &patch_json,
                &mut banks,
                rizz_core::TempoBpm::DEFAULT,
            )
            .is_err(),
            "an empty score is an audition error, never a silent loop"
        );
    }

    #[test]
    fn settled_revisions_coalesce_into_one_render() {
        let doc = empty_doc();
        let mut audition =
            Audition::with_warmup(&doc, TrackId::new(), DeviceId::new(), "{}".into(), false);
        let body = || None;
        // A burst of rapid edits inside one settle window queues exactly one
        // generation no matter how often the revision moves.
        for revision in 1..=5 {
            assert!(audition.maintain(body, revision, false));
        }
        assert_eq!(audition.generation, 0, "nothing renders before the settle");
        std::thread::sleep(SETTLE + Duration::from_millis(80));
        assert!(audition.maintain(body, 5, false));
        assert_eq!(audition.generation, 1);
        // The empty document has no score: the worker finishes quickly with a
        // terminal extraction error, which must surface exactly once and stop
        // further work instead of hammering renders.
        for _ in 0..100 {
            if audition.terminal.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            audition.maintain(body, 5, false);
        }
        assert!(
            audition.terminal.is_some(),
            "extraction failure must surface"
        );
        assert_eq!(audition.in_flight, 0);
        assert!(
            !audition.maintain(body, 6, false),
            "terminal sessions stay quiet"
        );
        assert_eq!(audition.generation, 1);
    }

    #[test]
    fn preview_serialization_binds_where_request_body_null_deletes() {
        // The Apply payload represents removal of an inherited rate pattern
        // as a JSON null deletion for the host merge; binding that payload
        // misrenders a valid draft. DraftPreview carries the whole canonical
        // patch instead — this is the exact factory-preset wobble-rate case
        // Interface flagged.
        use rizz_vm::forge::{Draft, Preset, Target};
        use serde_json::json;

        let target = Target {
            track: TrackId::new(),
            slot: DeviceId::new(),
            revision: 19,
        };
        let pattern = json!({"steps":[{"length":"1/2","rate":"1/4"}]});
        let preset = Preset {
            name: "Bass · Orbit".into(),
            patch: json!({"version":1,"preset":"Orbit","set":{"lfo1.pattern":pattern,"lfo1.sync":"1/8","osc1.table":"Basic","osc2.table":"Basic"}}),
            mappings: vec![],
        };
        let mut draft = Draft::new(target, json!({"version":1,"set":{}})).unwrap();
        draft.select(&preset).unwrap();
        draft.wobble_rate("1/4").unwrap();
        assert_eq!(
            draft.request().unwrap().body["set"].get("lfo1.pattern"),
            Some(&serde_json::Value::Null),
            "precondition: the Apply payload really does null-delete the inherited pattern"
        );

        let bytes = draft.preview().to_bounded_json().unwrap();
        let patch_json = String::from_utf8(bytes).unwrap();
        // The rate edit musically replaces the inherited stepped pattern, so
        // the canonical patch omits it — while the merge payload must still
        // say "delete" explicitly. Only the former is bindable patch text.
        let parsed: serde_json::Value = serde_json::from_str(&patch_json).unwrap();
        assert!(
            parsed["set"].get("lfo1.pattern").is_none(),
            "the canonical patch carries exactly the live keys, never null deletions"
        );
        assert_eq!(parsed["set"]["lfo1.sync"], json!("1/4"));
        let mut banks = RecipeBanks::default();
        render(
            &notes(),
            &Lanes::default(),
            None,
            &patch_json,
            &mut banks,
            rizz_core::TempoBpm::DEFAULT,
        )
        .expect("the preview patch must bind and render where the request body misrenders");
    }

    #[test]
    fn silent_edits_need_fresh_intent_after_output_returns() {
        let doc = empty_doc();
        let mut audition =
            Audition::with_warmup(&doc, TrackId::new(), DeviceId::new(), "{}".into(), false);
        let body = || None;
        audition.maintain(body, 1, true);
        assert!(audition.request_output().is_some());
        audition.maintain(body, 1, false);
        audition.maintain(body, 1, true);
        assert!(!audition.output_requested());
        assert!(audition.request_output().is_none());
        audition.maintain(body, 2, false);
        audition.maintain(body, 2, true);
        assert!(!audition.output_requested());
        assert!(audition.request_output().is_none());
        audition.maintain(body, 3, true);
        assert!(audition.request_output().is_some());
        audition.maintain(body, 3, false);
        audition.set_enabled(false);
        audition.set_enabled(true);
        audition.maintain(body, 3, true);
        assert!(audition.request_output().is_some());
    }

    #[test]
    fn output_change_consumes_unpolled_edit_until_a_fresh_gesture() {
        for revision in [2, 1 + (1 << 32)] {
            let doc = empty_doc();
            let mut player =
                Audition::with_warmup(&doc, TrackId::new(), DeviceId::new(), "{}".into(), false);
            player.maintain(|| None, 1, true);
            assert!(player.request_output().is_some());
            player.output_changed(revision);
            assert!(!player.output_requested());
            assert!(!player.maintain(|| None, revision, true));
            assert!(player.request_output().is_none());
            assert!(player.maintain(|| None, revision + 1, true));
            assert!(player.request_output().is_some());
            player.output_changed(revision + 1);
            player.restart();
            assert!(player.request_output().is_some());
        }
    }

    #[test]
    fn failed_replacement_stops_previous_loop_and_cancel_ignores_late_error() {
        let mut player = Audition::with_warmup(
            &empty_doc(),
            TrackId::new(),
            DeviceId::new(),
            "{}".into(),
            false,
        );
        player.use_manual_worker();
        player.set_elapsed_ms(350);
        let poll = |player: &mut Audition, revision| player.maintain(|| None, revision, true);
        assert!(poll(&mut player, 1));
        let (first, _) = player.take_job();
        player.complete_job(first, Ok(()));
        assert!(!poll(&mut player, 1));
        assert!(player.output_requested());

        // Ordinary draft changes retain the previous stream during settling.
        // A rejected replacement must end it before reporting silence.
        assert!(poll(&mut player, 2));
        assert!(player.output_requested());
        let (replacement, _) = player.take_job();
        player.complete_job(replacement, Err("patch rejected"));
        assert!(!poll(&mut player, 2));
        assert_eq!(player.status(), Some("patch rejected"));
        assert!(!player.output_requested());

        assert!(poll(&mut player, 3));
        assert_eq!(player.status(), None);
        let (late, _) = player.take_job();
        player.set_enabled(false);
        player.complete_job(late, Err("cancelled render failed"));
        assert!(!poll(&mut player, 3));
        assert_eq!(player.in_flight, 0);
        assert_eq!(player.status(), None);
        assert!(!player.output_requested());
    }

    #[test]
    fn toggle_off_stops_and_restart_requeues() {
        let doc = empty_doc();
        let mut audition =
            Audition::with_warmup(&doc, TrackId::new(), DeviceId::new(), "{}".into(), false);
        let body = || None;
        audition.maintain(body, 1, false);
        std::thread::sleep(SETTLE + Duration::from_millis(80));
        audition.maintain(body, 1, false);
        assert_eq!(audition.generation, 1);
        audition.set_enabled(false);
        assert!(
            !audition.maintain(body, 2, false),
            "disabled audition never queues"
        );
        assert_eq!(audition.generation, 1);
        audition.set_enabled(true);
        assert_eq!(audition.queued, u64::MAX, "enabling re-auditions as-is");
    }
}
