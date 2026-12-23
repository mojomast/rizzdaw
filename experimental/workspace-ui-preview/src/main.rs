//! Standalone preview harness for the reusable workspace chrome (UIW01).
//! Development fixture only: no Studio, no engine, no audio. The harness
//! plays the host role — it applies emitted intents to its own model truth
//! and re-supplies the passive view model — and records every intent in a
//! visible log so reviewers can watch exactly what the chrome emits. The
//! module itself never enters the Studio binary until Astra registers it.
#![forbid(unsafe_code)]

// The design token source is the same file the Studio binary compiles,
// included unmodified so `crate::design` resolves exactly as it will when
// Astra composes the module inside rizzdaw-rune.
#[path = "../../rune/src/design.rs"]
pub mod design;

#[allow(dead_code)]
#[path = "../../rune/src/studio/workspace_ui/mod.rs"]
mod workspace_ui;

use design::{CAPTION, Direction};
use rune::tok::space::{S2, S6};
use rune::{Cx, El, col, row, text};
use workspace_ui::cloud::{CloudHost, CloudIntent, CloudModel, CloudSize, CloudUi, GrainVoice};
use workspace_ui::precision::{PrecisionControl, PrecisionHost, PrecisionIntent, PrecisionUi};
use workspace_ui::eq::{EqBand, EqHost, EqIntent, EqModel, EqUi};
use workspace_ui::patterns::{PatternHost, PatternIntent, PatternModel, PatternUi};
use workspace_ui::strings::{StringsHost, StringsIntent, StringsModel, StringsUi};
use workspace_ui::multiband::{MultibandHost, MultibandIntent, MultibandModel, MultibandUi};
use workspace_ui::envelope::{EnvelopeHost, EnvelopeIntent, EnvelopeModel, EnvelopeStage, EnvelopeUi};
use workspace_ui::oscillator::{OscillatorHost, OscillatorIntent, OscillatorModel, OscillatorUi};
use workspace_ui::drop_overlay::{DropOverlayHost, DropOverlayIntent, DropOverlayModel, DropOverlayUi, DropTarget};
use workspace_ui::rack_gaps::{RackGapsHost, RackIntent, RackModel, RackSlot, RackUi};
use workspace_ui::panel_drop::{DropScope, DropZone, PanelDropHost, PanelDropIntent, PanelDropModel, PanelDropTarget, PanelDropUi};
use workspace_ui::console_nav::{ConsoleNavHost, ConsoleNavIntent, ConsoleNavModel, ConsoleNavUi, NavChannel, NavKind};
use workspace_ui::meter_detail::{MeterDetailHost, MeterDetailIntent, MeterDetailModel, MeterDetailUi, MeterStatus};
use workspace_ui::transfer::{TransferHost, TransferIntent, TransferMode, TransferModel, TransferUi};
use workspace_ui::mod_routes::{ModRoute, ModRoutesHost, ModRoutesIntent, ModRoutesModel, ModRoutesUi};
use workspace_ui::surface_picker::{Destination, SurfaceEntry, SurfacePickerHost, SurfacePickerIntent, SurfacePickerModel, SurfacePickerUi, SurfaceStatus};
use workspace_ui::preset_switcher::{PresetEntry, PresetIntent, PresetKind, PresetSwitcherHost, PresetSwitcherModel, PresetSwitcherUi};
use workspace_ui::automation_list::{AutomationLane, AutomationListHost, AutomationListIntent, AutomationListModel, AutomationListUi};
use workspace_ui::arp_lane::{ArpLaneHost, ArpLaneIntent, ArpLaneModel, ArpLaneUi, ArpStep};
use workspace_ui::create_track::{CreateTrackHost, CreateTrackIntent, CreateTrackModel, CreateTrackUi, TrackKind};
use workspace_ui::progress_list::{JobState, ProgressJob, ProgressListHost, ProgressListIntent, ProgressListModel, ProgressListUi};
use workspace_ui::{Host, Intent, Menu, MenuItem, State, Tab};

pub struct Preview {
    pub cue_meters: Vec<workspace_ui::cue_meter::CueMeterModel>,
    pub cue_compact_width: f32,
    pub export_issues: Vec<workspace_ui::export_issues::ExportIssueModel>,
    pub export_issues_width: f32,
    pub strip_meters: Vec<workspace_ui::strip_meter::StripMeterModel>,
    pub strip_intents: Vec<String>,
    pub automation_strips: Vec<workspace_ui::automation_strip::AutomationStripModel>,
    pub automation_intents: Vec<String>,
    pub recovery_reviews: Vec<workspace_ui::recovery_review::RecoveryReviewModel>,
    pub recovery_review_ui: workspace_ui::recovery_review::RecoveryReviewUi,
    pub recovery_intents: Vec<String>,
    pub narrow_strips: Vec<workspace_ui::strip_meter::NarrowStripModel>,
    pub narrow_intents: Vec<String>,
    pub native_parts: Vec<workspace_ui::native_part::NativePartModel>,
    pub native_part_intents: Vec<String>,
    pub group_precision: Vec<workspace_ui::strip_meter::GroupPrecisionModel>,
    pub group_precision_intents: Vec<String>,
    pub export_report_intents: Vec<String>,
    pub export_report_selection: Option<String>,
    pub export_report: workspace_ui::export_issues::ExportReportModel,
    pub notes_transforms: Vec<workspace_ui::transform_preview::NotesTransformModel>,
    pub matrix_curves: Vec<workspace_ui::transform_preview::MatrixCurveModel>,
    pub transform_intents: Vec<String>,
    pub transports: Vec<workspace_ui::transport_header::TransportModel>,
    pub transport_intents: Vec<String>,
    pub portabilities: Vec<workspace_ui::portability_collect::PortabilityModel>,
    pub portability_intents: Vec<String>,
    pub precisions: Vec<workspace_ui::automation_precision::AutomationPrecisionModel>,
    pub precision_intents: Vec<String>,
    pub stereo_reports: Vec<workspace_ui::stereo_report::StereoReportModel>,
    pub stereo_report_intents: Vec<String>,
    pub notes_toolbars: Vec<workspace_ui::notes_toolbar::NotesToolbarModel>,
    pub notes_toolbar_intents: Vec<String>,
    pub matrix_exts: Vec<workspace_ui::matrix_ext::MatrixExtModel>,
    pub matrix_ext_intents: Vec<String>,
    pub route_choosers: Vec<workspace_ui::route_chooser::RouteChooserModel>,
    pub route_chooser_ui: workspace_ui::route_chooser::RouteChooserUi,
    pub key_routes: Vec<workspace_ui::key_routes::KeyRoutesModel>,
    pub send_strips: Vec<workspace_ui::send_strip::SendStripModel>,
    pub send_strip_ui: workspace_ui::send_strip::SendStripUi,
    pub exact_entries: Vec<workspace_ui::exact_entry::ExactEntryModel>,
    pub exact_entry_uis: std::collections::HashMap<String, workspace_ui::exact_entry::ExactEntryUi>,
    pub compares: Vec<workspace_ui::compare::CompareModel>,
    pub compare_ui: workspace_ui::compare::CompareUi,
    pub param_lists: Vec<workspace_ui::param_list::ParamListModel>,
    pub param_list_ui: workspace_ui::param_list::ParamListUi,
    chrome: State,
    cloud_ui: CloudUi,
    clouds: Vec<CloudModel>,
    precision_ui: PrecisionUi,
    precision: Vec<PrecisionControl>,
    eq_ui: EqUi,
    eqs: Vec<EqModel>,
    pattern_ui: PatternUi,
    patterns: Vec<PatternModel>,
    strings_ui: StringsUi,
    strings: Vec<StringsModel>,
    multiband_ui: MultibandUi,
    multibands: Vec<MultibandModel>,
    envelope_ui: EnvelopeUi,
    envelopes: Vec<EnvelopeModel>,
    oscillator_ui: OscillatorUi,
    oscillators: Vec<OscillatorModel>,
    drop_overlay_ui: DropOverlayUi,
    drop_overlays: Vec<DropOverlayModel>,
    rack_ui: RackUi,
    racks: Vec<RackModel>,
    panel_drop_ui: PanelDropUi,
    panel_drops: Vec<PanelDropModel>,
    console_nav_ui: ConsoleNavUi,
    console_navs: Vec<ConsoleNavModel>,
    meter_detail_ui: MeterDetailUi,
    meters: Vec<MeterDetailModel>,
    transfer_ui: TransferUi,
    transfers: Vec<TransferModel>,
    mod_routes_ui: ModRoutesUi,
    mod_routes: Vec<ModRoutesModel>,
    surface_picker_ui: SurfacePickerUi,
    surface_pickers: Vec<SurfacePickerModel>,
    preset_switcher_ui: PresetSwitcherUi,
    preset_switchers: Vec<PresetSwitcherModel>,
    automation_list_ui: AutomationListUi,
    automation_lists: Vec<AutomationListModel>,
    automation_layout: workspace_ui::automation_list::AutomationNavLayout,
    mod_routes_width: f32,
    arp_lane_ui: ArpLaneUi,
    arp_lanes: Vec<ArpLaneModel>,
    create_track_ui: CreateTrackUi,
    create_tracks: Vec<CreateTrackModel>,
    progress_list_ui: ProgressListUi,
    progress_lists: Vec<ProgressListModel>,
    /// Every emitted intent, newest last — visible proof of the typed
    /// contract.
    log: Vec<String>,
    direction: Direction,
}

impl Default for Preview {
    fn default() -> Self {
        let mut notes = Tab::new("notes", "Notes");
        notes.modified = true;
        let mut devices = Tab::new("devices", "Devices");
        devices.disabled = Some("No audio device available".to_owned());
        let mut forge = Tab::new("forge", "Forge");
        forge.pinned = true;
        let mixer = Tab::new("mixer", "Mixer");
        let arrangement = Tab::new("arrangement", "Arrangement");
        let menus = vec![
            Menu {
                key: "view".to_owned(),
                label: "View".to_owned(),
                items: vec![
                    MenuItem {
                        shortcut_hint: Some("Ctrl+1".to_owned()),
                        ..MenuItem::new("arrangement", "Arrangement")
                    },
                    MenuItem {
                        shortcut_hint: Some("Ctrl+2".to_owned()),
                        ..MenuItem::new("notes", "Notes")
                    },
                    MenuItem {
                        shortcut_hint: Some("Ctrl+3".to_owned()),
                        ..MenuItem::new("mixer", "Mixer")
                    },
                ],
            },
            Menu {
                key: "panel".to_owned(),
                label: "Panel".to_owned(),
                items: vec![
                    MenuItem::new("pin", "Pin active tab"),
                    MenuItem::new("follow", "Follow active target"),
                    MenuItem {
                        key: "close-others".to_owned(),
                        label: "Close other tabs".to_owned(),
                        enabled: false,
                        shortcut_hint: None,
                    },
                ],
            },
        ];
        let chrome = State {
            tabs: vec![arrangement, notes, mixer, devices, forge],
            active: Some("arrangement".to_owned()),
            menus,
            capabilities: workspace_ui::ChromeCapabilities {
                reorder: true,
                close: true,
            },
            focus: 0,
            strip_width: 1500.0,
            overflow_open: false,
            open_menu: None,
            menu_cursor: 0,
            values: vec![
                workspace_ui::ValueControl {
                    key: "gain".to_owned(),
                    label: "Gain".to_owned(),
                    unit: Some("dB".to_owned()),
                    min: -60.0,
                    max: 12.0,
                    default: 0.0,
                    step: 0.5,
                    value: 0.0,
                },
                workspace_ui::ValueControl {
                    key: "cutoff".to_owned(),
                    label: "Cutoff".to_owned(),
                    unit: Some("Hz".to_owned()),
                    min: 20.0,
                    max: 20000.0,
                    default: 1200.0,
                    step: 10.0,
                    value: 1200.0,
                },
            ],
            entry: None,
            entry_edit: rune::TextEdit::default(),
            entry_error: None,
        };
        // Development fixture: generated PCM — one decaying sine burst
        // plus a silent tail so empty bins exercise the hairline path.
        // Peak bins are prepared exactly as a worker would: min/max of
        // the generated samples within each bin, in full-buffer order.
        let sample_count = 48000_usize;
        let bins = 192_usize;
        let pcm: Vec<f32> = (0..sample_count)
            .map(|i| {
                let t = i as f32 / 48000.0;
                if t < 0.6 {
                    (t * 220.0 * std::f32::consts::TAU).sin() * (-t * 3.0).exp() * 0.8
                } else {
                    0.0
                }
            })
            .collect();
        let per = sample_count / bins;
        let peaks: Vec<(f32, f32)> = (0..bins)
            .map(|b| {
                let slice = &pcm[b * per..(b + 1) * per];
                let lo = slice.iter().copied().fold(f32::INFINITY, f32::min);
                let hi = slice.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                (lo, hi)
            })
            .collect();
        let clouds = vec![CloudModel {
            key: "grain".to_owned(),
            peaks,
            crop_start: 0.1,
            crop_end: 0.7,
            position: 0.3,
            spray: 0.05,
            voices: vec![
                GrainVoice { normalized_position: 0.32, normalized_age: 0.1, envelope: 0.9 },
                GrainVoice { normalized_position: 0.45, normalized_age: 0.55, envelope: 0.6 },
                GrainVoice { normalized_position: 0.61, normalized_age: 0.9, envelope: 0.25 },
                // Zero-envelope voice: must never draw.
                GrainVoice { normalized_position: 0.5, normalized_age: 0.0, envelope: 0.0 },
            ],
            frame_count: sample_count as u64,
            data_revision: 1,
        }];
        let precision = vec![
            PrecisionControl {
                key: "cutoff".to_owned(),
                label: "Cutoff".to_owned(),
                unit: Some("Hz".to_owned()),
                min: 20.0,
                max: 20000.0,
                default: 1200.0,
                step: 10.0,
                value: 1200.0,
                bipolar: false,
                rotary: false,
                revision: 1,
            },
            PrecisionControl {
                key: "pan".to_owned(),
                label: "Pan".to_owned(),
                unit: None,
                min: -1.0,
                max: 1.0,
                default: 0.0,
                step: 0.05,
                value: 0.0,
                bipolar: true,
                rotary: true,
                revision: 1,
            },
        ];
        // EQ fixture: externally supplied response curve — generated
        // bell-ish shape in (hz, db) bins exactly as a host DSP thread
        // would prepare it; the module never evaluates it.
        let response: Vec<(f32, f32)> = (0..96)
            .map(|i| {
                let f = 20.0_f32 * (9600.0_f32 / 20.0).powf(i as f32 / 95.0);
                let center = 1000.0_f32;
                let width_oct = 1.2_f32;
                let dist = (f / center).log2().abs();
                let db = if dist < width_oct { 6.0 * (1.0 - dist / width_oct) } else { 0.0 };
                (f, db)
            })
            .collect();
        let eqs = vec![EqModel {
            key: "eq".to_owned(),
            bands: vec![
                EqBand {
                    key: "eq:low".to_owned(),
                    label: "Low".to_owned(),
                    freq_hz: 200.0,
                    gain_db: 0.0,
                    q: 0.9,
                    min_gain_db: -12.0,
                    max_gain_db: 12.0,
                    min_q: 0.3,
                    max_q: 8.0,
                    gain_capable: true,
                    min_freq_hz: None,
                    max_freq_hz: None,
                },
                EqBand {
                    key: "eq:mid".to_owned(),
                    label: "Mid".to_owned(),
                    freq_hz: 1000.0,
                    gain_db: 6.0,
                    q: 1.1,
                    min_gain_db: -12.0,
                    max_gain_db: 12.0,
                    min_q: 0.3,
                    max_q: 8.0,
                    gain_capable: true,
                    min_freq_hz: None,
                    max_freq_hz: None,
                },
            ],
            response,
            sample_rate: 48000.0,
            revision: 1,
        }];
        Self {
            chrome,
            cloud_ui: CloudUi::default(),
            clouds,
            precision_ui: PrecisionUi::default(),
            precision,
            eq_ui: EqUi::default(),
            eqs,
            pattern_ui: PatternUi::default(),
            patterns: vec![fixture_pattern()],
            progress_list_ui: ProgressListUi::default(),
            progress_lists: vec![{
                let mut failed = ProgressJob::new_uncancellable("j3".into(), "Analyze sample".into(), None);
                failed.state = JobState::Failed("decode error".into());
                ProgressListModel {
                    key: "prog".to_owned(),
                    jobs: vec![
                        { let mut j = ProgressJob::new_cancellable("j1".into(), "Export master".into(), Some(0.42)); j.output_path = Some("mixdown.wav".into()); j.path_editable = true; j },
                        ProgressJob::new_uncancellable("j2".into(), "Build peaks".into(), None),
                        failed,
                    ],
                    revision: 1,
                }
            }, {
                let mut j = ProgressJob::new_cancellable("d1".into(), "Export stems".into(), Some(0.1));
                j.output_path = Some("stems/".into());
                ProgressListModel {
                    key: "progdock".to_owned(),
                    jobs: vec![j],
                    revision: 1,
                }
            }],
            create_track_ui: CreateTrackUi::default(),
            create_tracks: vec![CreateTrackModel {
                key: "ct".to_owned(),
                kinds: vec![
                    TrackKind { kind: "forge".into(), label: "Forge Instrument".into(), unavailable_reason: None },
                    TrackKind { kind: "strings".into(), label: "Plucked Strings".into(), unavailable_reason: None },
                    TrackKind { kind: "drumrack".into(), label: "Drum Rack".into(), unavailable_reason: Some("no kit loaded".into()) },
                ],
                revision: 1,
            }],
            param_lists: vec![workspace_ui::param_list::ParamListModel {
                key: "pl".to_owned(),
                rows: (0..14).map(|i| workspace_ui::param_list::ParamRow {
                    param_id: format!("p{i}"),
                    label: format!("Parameter {i}"),
                    value_text: format!("{:.1} Hz", 100.0 + i as f32),
                    unavailable_reason: if i == 3 { Some("host disabled".into()) } else { None },
                }).collect(),
                revision: 1,
            }],
            param_list_ui: workspace_ui::param_list::ParamListUi::default(),
            compares: vec![workspace_ui::compare::CompareModel {
                key: "cmp".into(), unavailable_reason: None, active: false, revision: 1,
            }],
            compare_ui: workspace_ui::compare::CompareUi::default(),
            exact_entries: vec![
                workspace_ui::exact_entry::ExactEntryModel {
                    key: "ee".into(), label: "cutoff".into(), current_text: "1.500 kHz".into(),
                    parse_error: None, revision: 1,
                },
                // UIW107/108: exact entry composed with the send strip —
                // direct dB editing of send s1's gain.
                workspace_ui::exact_entry::ExactEntryModel {
                    key: "ee-gain-s1".into(), label: "send gain".into(), current_text: "-12.0 dB".into(),
                    parse_error: None, revision: 1,
                },
                workspace_ui::exact_entry::ExactEntryModel {
                    key: "ee-stmgain-stm".into(), label: "strip gain".into(), current_text: "-6.0 dB".into(),
                    parse_error: None, revision: 1,
                },
                workspace_ui::exact_entry::ExactEntryModel {
                    key: "ee-ngain-n1".into(), label: "narrow gain".into(), current_text: "-3.0 dB".into(),
                    parse_error: None, revision: 1,
                },
                workspace_ui::exact_entry::ExactEntryModel {
                    key: "ee-npan-n1".into(), label: "narrow pan".into(), current_text: "+10%".into(),
                    parse_error: None, revision: 1,
                },
            ],
            exact_entry_uis: std::collections::HashMap::new(),
            send_strips: vec![workspace_ui::send_strip::SendStripModel {
                key: "snd".into(),
                sends: vec![
                    workspace_ui::send_strip::SendSlotModel { send_id: "s1".into(), destination_label: "Reverb bus".into(), pre_fader: false, gain_db: -12.0 },
                    workspace_ui::send_strip::SendSlotModel { send_id: "s2".into(), destination_label: "Delay bus".into(), pre_fader: true, gain_db: -6.0 },
                ],
                revision: 1,
            }],
            send_strip_ui: workspace_ui::send_strip::SendStripUi::default(),
            cue_compact_width: 300.0,
            export_issues_width: 480.0,
            strip_intents: Vec::new(),
            automation_intents: Vec::new(),
            recovery_review_ui: workspace_ui::recovery_review::RecoveryReviewUi::default(),
            recovery_intents: Vec::new(),
            narrow_intents: Vec::new(),
            native_part_intents: Vec::new(),
            group_precision_intents: Vec::new(),
            export_report_intents: Vec::new(),
            export_report_selection: None,

            group_precision: vec![workspace_ui::strip_meter::GroupPrecisionModel {
                key: "gp".into(),
                members: vec![
                    workspace_ui::strip_meter::GroupMember { key: "m-pad".into(), label: "Pad".into(), gain_db: -3.0, pan: 10.0, muted: false, frozen_source: false, off_screen: false },
                    workspace_ui::strip_meter::GroupMember { key: "m-bass".into(), label: "Bass".into(), gain_db: 0.0, pan: 0.0, muted: true, frozen_source: false, off_screen: false },
                    workspace_ui::strip_meter::GroupMember { key: "m-lead".into(), label: "Lead".into(), gain_db: 2.0, pan: -20.0, muted: false, frozen_source: true, off_screen: false },
                    workspace_ui::strip_meter::GroupMember { key: "m-keys".into(), label: "Keys".into(), gain_db: -1.0, pan: 5.0, muted: false, frozen_source: false, off_screen: true },
                    workspace_ui::strip_meter::GroupMember { key: "m-flu".into(), label: "Flute".into(), gain_db: -5.0, pan: 0.0, muted: false, frozen_source: false, off_screen: true },
                ],
                anchor: Some("m-pad".into()),
                min_db: -60.0, max_db: 6.0,
                draft_delta_db: Some(4.0),
                revision: 1,
            }],
            transform_intents: Vec::new(),
            transport_intents: Vec::new(),
            portability_intents: Vec::new(),
            precision_intents: Vec::new(),
            stereo_report_intents: Vec::new(),
            notes_toolbar_intents: Vec::new(),
            matrix_ext_intents: Vec::new(),
            matrix_exts: {
                use workspace_ui::matrix_ext::*;
                vec![
                    MatrixExtModel {
                        key: "mtx".into(),
                        target: AdjustmentTarget::SelectedMembers { group: "drums".into(), count: 3 },
                        output: GroupOutput::NamedBus("drums".into()),
                        feedback: Some(RegionFeedback {
                            region_start_tick: 960, region_end_tick: 3840,
                            points_written: 12, points_removed: 2, outside_region_untouched: true,
                        }),
                        process: ProcessState::Bypassed { reason: "user bypassed for comparison".into() },
                        session: 9, revision: 1,
                    },
                    MatrixExtModel {
                        key: "mtx-off".into(),
                        target: AdjustmentTarget::WholeGroup { group: "keys".into() },
                        output: GroupOutput::Missing { reason: "bus deleted since the session opened".into() },
                        feedback: None,
                        process: ProcessState::Offline { reason: "plugin missing since project move".into() },
                        session: 9, revision: 1,
                    },
                ]
            },
            notes_toolbars: {
                use workspace_ui::notes_toolbar::*;
                vec![
                    NotesToolbarModel {
                        key: "ntb".into(), note_count: 47,
                        key_scale: Some(KeyScale { root: "C".into(), scale: "minor".into() }),
                        velocity: ValueState::Uniform(12.0),
                        expression: ValueState::Mixed,
                        humanize: ValueState::Uniform(8.0),
                        humanize_seed: Some(1234),
                        humanize_max_ticks: Some(30.0),
                        groove: ValueState::Uniform(54.0),
                        gate: ValueState::Uniform(85.0),
                        quantize_strength: ValueState::Uniform(75.0),
                        chord_inversion: ValueState::Unsupported,
                        before_after: Some(("47 notes · mean velocity 64 · span C1–G5".into(), "47 notes · mean velocity 76 · span C1–G5".into())),
                        session: 8, revision: 1,
                    },
                    NotesToolbarModel {
                        key: "ntb-e".into(), note_count: 0,
                        key_scale: None,
                        velocity: ValueState::Unsupported,
                        expression: ValueState::Unsupported,
                        humanize: ValueState::Unsupported,
                        humanize_seed: None, humanize_max_ticks: None,
                        groove: ValueState::Unsupported,
                        gate: ValueState::Unsupported,
                        quantize_strength: ValueState::Unsupported,
                        chord_inversion: ValueState::Unsupported,
                        before_after: None,
                        session: 8, revision: 1,
                    },
                ]
            },
            stereo_reports: {
                use workspace_ui::stereo_report::*;
                let mk = |id: &str, ix: u32, label: &str, measure: StemMeasure| StereoStem {
                    track_id: id.into(), track_index: ix, label: label.into(), measure,
                };
                let m = |pl: f32, pr: f32, rl: f32, rr: f32, cl: u64, cr: u64, pre: Option<[f32;2]>, zero: [bool;2]| StemMeasure::Measured(StereoMeasure {
                    peak: [pl, pr], rms: [rl, rr], clipped: [cl, cr], pre_clamp_overload: pre, pre_dither_zero: zero,
                });
                vec![
                    StereoReportModel {
                        key: "srp".into(), job: "job-17".into(), snapshot: 42,
                        master: m(-0.3, -0.4, -12.1, -12.3, 4, 1, Some([2.3, 1.8]), [false, false]),
                        stems: vec![
                            mk("trk-pad", 3, "Pad", m(-8.2, -8.5, -20.4, -20.9, 0, 0, None, [false, false])),
                            mk("trk-bass", 4, "Bass", m(-6.1, -6.1, -18.0, -18.0, 0, 0, None, [false, false])),
                            mk("trk-gtr", 8, "Guitar", m(-9.0, -9.2, -21.0, -21.2, 12, 7, None, [false, false])),
                            mk("trk-drums", 6, "Drums", StemMeasure::NoReport),
                            mk("trk-flute", 5, "Flute melody with a rather long descriptive track name", m(-10.3, -9.8, -22.5, -22.0, 0, 0, None, [true, false])),
                            mk("trk-vox", 7, "Voice", m(-30.0, -30.0, -40.0, -40.0, 0, 0, None, [true, true])),
                        ],
                        page: 0, page_size: 4,
                        session: 7, revision: 1,
                    },
                ]
            },
            precisions: {
                use workspace_ui::automation_precision::*;
                use workspace_ui::automation_strip::PointValueKind as K;
                vec![
                    AutomationPrecisionModel {
                        key: "apr".into(), param_id: "p-filter-cut".into(),
                        label: "filter cutoff".into(), kind: K::Hz,
                        current_value: Some(2400.0), pending_text: Some("+1.2 kHz".into()),
                        min: 20.0, max: 20000.0, default_value: Some(8000.0),
                        missing_target: None,
                        shape: Some(SegmentShape::Curve { curve: -0.5 }),
                        overlapping_selections: vec![(960, 2880), (1920, 3840)],
                        recording: RecordingState::Unavailable { reason: "track is record-disabled".into() },
                        frozen: None, stale_host: false, slow_drag: true,
                        supports_reset: true, supports_recording: true,
                        session: 6, revision: 1,
                    },
                    AutomationPrecisionModel {
                        key: "apr-f".into(), param_id: "p-pan".into(),
                        label: "pan".into(), kind: K::Plain,
                        current_value: Some(-0.25), pending_text: None,
                        min: -1.0, max: 1.0, default_value: None,
                        missing_target: Some("parameter removed when insert was bypassed".into()),
                        shape: Some(SegmentShape::Stepped),
                        overlapping_selections: vec![],
                        recording: RecordingState::Active,
                        frozen: Some("track is frozen to audio".into()),
                        stale_host: false, slow_drag: false,
                        supports_reset: false, supports_recording: true,
                        session: 6, revision: 1,
                    },
                ]
            },
            portabilities: {
                use workspace_ui::portability_collect::*;
                vec![
                    PortabilityModel {
                        key: "pc".into(),
                        items: vec![
                            MediaItem { key: "i1".into(), basename: "verse mic.wav".into(),
                                state: MediaState::Present, ownership: ItemOwnership::Original,
                                source_path: ellipsize_path("/media/audio/projects/paper/verse mic.wav", 28),
                                verified_copy: true, adopted: false, candidates: vec![] },
                            MediaItem { key: "i2".into(), basename: "pad stem.wav".into(),
                                state: MediaState::External { volume: "USB-MEDIA".into() },
                                ownership: ItemOwnership::Generated { generator: "freeze".into() },
                                source_path: ellipsize_path("/Volumes/USB-MEDIA/audio/pad stem.wav", 28),
                                verified_copy: false, adopted: false, candidates: vec![] },
                            MediaItem { key: "i3".into(), basename: "old take.wav".into(),
                                state: MediaState::Missing { reason: "file not found at recorded path".into() },
                                ownership: ItemOwnership::Original,
                                source_path: ellipsize_path("/home/sessions/demo/very/long/path/to/the/original/recording/folder/old take.wav", 30),
                                verified_copy: false, adopted: false,
                                candidates: vec!["/disk1/backups/old take.wav".into(), "/disk2/2023/old take.wav".into()] },
                            MediaItem { key: "i4".into(), basename: "pad stem.wav".into(),
                                state: MediaState::Changed { detail: "size differs from recorded reference".into() },
                                ownership: ItemOwnership::Generated { generator: "export".into() },
                                source_path: "out/pad stem.wav".into(),
                                verified_copy: true, adopted: true, candidates: vec![] },
                        ],
                        collect: CollectState::PendingPublication,
                        dest_path: Some("/collect/paper-satellites".into()),
                        existing_target: false,
                        dirty_after_publish: false,
                        copy_only_confirmed: false,
                        dirty_confirm_given: false,
                        supports_publication: true,
                        supports_reveal: true,
                        session: 5, revision: 1,
                    },
                    PortabilityModel {
                        key: "pc-e".into(),
                        items: vec![
                            MediaItem { key: "e1".into(), basename: "flute.wav".into(),
                                state: MediaState::Present, ownership: ItemOwnership::Original,
                                source_path: "a/flute.wav".into(),
                                verified_copy: false, adopted: false, candidates: vec![] },
                        ],
                        collect: CollectState::DiskError { reason: "no space left on destination".into() },
                        dest_path: Some("/collect/full-disk".into()),
                        existing_target: true,
                        dirty_after_publish: false,
                        copy_only_confirmed: false,
                        dirty_confirm_given: false,
                        supports_publication: false,
                        supports_reveal: false,
                        session: 5, revision: 1,
                    },
                ]
            },
            transports: vec![
                workspace_ui::transport_header::TransportModel {
                    key: "tsp".into(),
                    clock: workspace_ui::transport_header::ClockState::Running { beats: 34.25 },
                    record: workspace_ui::transport_header::RecordState::TakePending { take_label: "take 3".into() },
                    punch: Some((17.0, 33.0)), count_in_bars: Some(1),
                    input_label: Some("mic in 1".into()),
                    input_signal: workspace_ui::transport_header::InputSignal::Live { peak_dbfs: -8.3 },
                    monitor_muted: true,
                    driver: workspace_ui::transport_header::DriverState::Connected,
                    seconds: 71.2,
                    supports_punch: true, supports_count_in: true,
                    session: 4, revision: 1,
                },
                workspace_ui::transport_header::TransportModel {
                    key: "tsp-q".into(),
                    clock: workspace_ui::transport_header::ClockState::Queued { count_in_remaining: Some(1) },
                    record: workspace_ui::transport_header::RecordState::Armed,
                    punch: None, count_in_bars: Some(1),
                    input_label: Some("line in 2".into()),
                    input_signal: workspace_ui::transport_header::InputSignal::MeasuredSilence,
                    monitor_muted: false,
                    driver: workspace_ui::transport_header::DriverState::Disconnected { reason: "device unplugged".into() },
                    seconds: 0.0,
                    supports_punch: false, supports_count_in: true,
                    session: 4, revision: 1,
                },
            ],
            notes_transforms: vec![
                workspace_ui::transform_preview::NotesTransformModel {
                    key: "ntr".into(), label: "Pad clip".into(),
                    kind: workspace_ui::transform_preview::TransformKind::Transpose { semitones: 3 },
                    original: workspace_ui::transform_preview::NoteSetFacts {
                        count: 24, lowest: "C2".into(), highest: "G4".into(), duration_beats: 16.0, mean_velocity: Some(88.0),
                    },
                    result: workspace_ui::transform_preview::NoteSetFacts {
                        count: 24, lowest: "D#2".into(), highest: "A#4".into(), duration_beats: 16.0, mean_velocity: Some(88.0),
                    },
                    collisions: 0, collision_ticks: vec![],
                    enabled: true, revision: 1,
                },
                workspace_ui::transform_preview::NotesTransformModel {
                    key: "ntr-groove".into(), label: "Drum clip".into(),
                    kind: workspace_ui::transform_preview::TransformKind::Groove { template: "swing 16".into(), amount_percent: 62 },
                    original: workspace_ui::transform_preview::NoteSetFacts {
                        count: 64, lowest: "C1".into(), highest: "F#2".into(), duration_beats: 8.0, mean_velocity: Some(100.0),
                    },
                    result: workspace_ui::transform_preview::NoteSetFacts {
                        count: 64, lowest: "C1".into(), highest: "F#2".into(), duration_beats: 8.5, mean_velocity: Some(100.0),
                    },
                    collisions: 3, collision_ticks: vec![480, 960, 1440, 1920, 2400],
                    enabled: true, revision: 1,
                },
            ],
            matrix_curves: vec![
                workspace_ui::transform_preview::MatrixCurveModel {
                    key: "mcr".into(), label: "LFO1 → cutoff".into(),
                    shape: workspace_ui::transform_preview::CurveShape::Exponential,
                    start: -60.0, end: 80.0, scale: 1.25, unit: "%".into(), revision: 1,
                },
            ],
            export_report: {
                use workspace_ui::export_issues as ex;
                let stem = |key: &str, label: &str, meas: ex::StemMeasurement, ctx: ex::StemContext, clip: bool, inv: Option<u64>, idx: usize, ret: bool| ex::StemResult {
                    key: key.into(), label: label.into(), measurement: meas, context: ctx,
                    clipped: clip, invalid_samples: inv, track_index: Some(idx), is_return: ret,
                };
                ex::ExportReportModel {
                    key: "exr".into(), job: 3,
                    master_peak_dbfs: Some([-1.2, -1.4]),
                    master_clipped: false,
                    stems: vec![
                        stem("s01", "Pad", ex::StemMeasurement::Measured { peak_dbfs: [-6.2, -6.8], rms_dbfs: [-18.1, -18.4] }, ex::StemContext::Normal, false, None, 0, false),
                        stem("s02", "Bass", ex::StemMeasurement::SilentPreDither, ex::StemContext::Muted, false, None, 1, false),
                        stem("s03", "Lead", ex::StemMeasurement::Measured { peak_dbfs: [-3.1, -3.0], rms_dbfs: [-14.2, -14.0] }, ex::StemContext::Normal, true, Some(12), 2, false),
                        stem("s04", "Keys", ex::StemMeasurement::QuietTail { peak_dbfs: -58.2, rms_dbfs: -71.4 }, ex::StemContext::Normal, false, None, 3, false),
                        stem("s07", "Percussion", ex::StemMeasurement::Missing, ex::StemContext::Normal, false, None, 6, false),
                        stem("s06", "Drums", ex::StemMeasurement::Measured { peak_dbfs: [-2.0, -2.1], rms_dbfs: [-12.0, -12.1] }, ex::StemContext::Normal, false, None, 5, false),
                        stem("s09", "Guitar", ex::StemMeasurement::Measured { peak_dbfs: [-7.7, -7.9], rms_dbfs: [-19.0, -19.3] }, ex::StemContext::Soloed, false, None, 8, false),
                        stem("s08", "Vocal", ex::StemMeasurement::SilentPreDither, ex::StemContext::KeyOnly, false, None, 7, false),
                        stem("s05", "Flute", ex::StemMeasurement::Measured { peak_dbfs: [-9.0, -9.3], rms_dbfs: [-21.0, -21.2] }, ex::StemContext::Normal, false, None, 4, false),
                        stem("s10", "Strings", ex::StemMeasurement::Measured { peak_dbfs: [-8.0, -8.2], rms_dbfs: [-20.0, -20.1] }, ex::StemContext::Normal, false, None, 9, false),
                        stem("s11", "Brass", ex::StemMeasurement::Measured { peak_dbfs: [-5.5, -5.6], rms_dbfs: [-16.0, -16.2] }, ex::StemContext::Normal, false, None, 10, false),
                        stem("s12", "Arp", ex::StemMeasurement::Measured { peak_dbfs: [-10.1, -10.0], rms_dbfs: [-22.0, -21.8] }, ex::StemContext::Normal, false, None, 11, false),
                        stem("s13", "Pluck", ex::StemMeasurement::Measured { peak_dbfs: [-11.0, -11.2], rms_dbfs: [-23.0, -23.1] }, ex::StemContext::Normal, false, None, 12, false),
                        stem("s14", "Noise", ex::StemMeasurement::Measured { peak_dbfs: [-15.0, -15.1], rms_dbfs: [-28.0, -28.2] }, ex::StemContext::Normal, false, None, 13, false),
                        stem("s15", "Sub", ex::StemMeasurement::Measured { peak_dbfs: [-4.0, -4.0], rms_dbfs: [-13.0, -13.0] }, ex::StemContext::Normal, false, None, 14, false),
                        stem("r01", "RTN A", ex::StemMeasurement::Measured { peak_dbfs: [-12.0, -12.4], rms_dbfs: [-24.0, -24.3] }, ex::StemContext::Normal, false, None, 15, true),
                        stem("r02", "RTN B", ex::StemMeasurement::Measured { peak_dbfs: [-13.0, -12.8], rms_dbfs: [-25.0, -24.8] }, ex::StemContext::Normal, false, None, 16, true),
                    ],
                    completion: ex::ReportCompletion::Incomplete { missing: vec!["Percussion".into()] },
                    output_path: Some("/Volumes/music/projects/paper/Rune Stems/paper-2024".into()),
                    stale: false,
                    revision: 1,
                }
            },
            native_parts: vec![
                workspace_ui::native_part::NativePartModel {
                    key: "np-str".into(), label: "Strings A".into(),
                    identity: workspace_ui::native_part::PartIdentity::Editable,
                    source: workspace_ui::native_part::SourceState::Present,
                    print: workspace_ui::native_part::PrintState::Idle,
                    draft: Some("bowing +3 velocity".into()),
                    note_count: Some(142), extent_beats: Some(32.0),
                    articulation: Some("sustain".into()),
                    source_path: Some("/Volumes/music/projects/paper/strings-a.mid".into()),
                    enabled: true, revision: 1,
                },
                workspace_ui::native_part::NativePartModel {
                    key: "np-gr".into(), label: "Grains print".into(),
                    identity: workspace_ui::native_part::PartIdentity::Printed { source_label: "Grains A".into() },
                    source: workspace_ui::native_part::SourceState::Present,
                    print: workspace_ui::native_part::PrintState::Idle,
                    draft: None,
                    note_count: None, extent_beats: Some(16.0),
                    articulation: None,
                    source_path: Some("/Volumes/backup/projects/paper/grains-a.mid".into()),
                    enabled: true, revision: 1,
                },
                workspace_ui::native_part::NativePartModel {
                    key: "np-mid".into(), label: "Unknown clip".into(),
                    identity: workspace_ui::native_part::PartIdentity::UnrelatedMidi,
                    source: workspace_ui::native_part::SourceState::Missing { reason: "file moved outside project".into() },
                    print: workspace_ui::native_part::PrintState::Failed { reason: "no printable source — restore or relink first".into() },
                    draft: None,
                    note_count: Some(8), extent_beats: None,
                    articulation: None,
                    source_path: None,
                    enabled: true, revision: 1,
                },
            ],
            narrow_strips: vec![
                workspace_ui::strip_meter::NarrowStripModel {
                    key: "n1".into(), label: "Pad".into(),
                    levels: workspace_ui::cue_meter::CueLevels::Live([0.7, 0.5]),
                    held_peaks: Some([0.9, 0.6]),
                    clipped: [true, false],
                    tap_label: Some("pre-fader".into()),
                    source_summary: Some("keys · 2 sends".into()),
                    mono_phase_caveat: false, folded_return: None,
                    gain_db: -3.0, pan: 10.0, enabled: true, revision: 1,
                },
                workspace_ui::strip_meter::NarrowStripModel {
                    key: "n2".into(), label: "Bass".into(),
                    levels: workspace_ui::cue_meter::CueLevels::Stale([0.4, 0.4]),
                    held_peaks: None,
                    clipped: [false, false],
                    tap_label: None,
                    source_summary: Some("mic in".into()),
                    mono_phase_caveat: true, folded_return: Some("RTN A".into()),
                    gain_db: 0.0, pan: 0.0, enabled: true, revision: 1,
                },
            ],
            recovery_reviews: vec![
                workspace_ui::recovery_review::RecoveryReviewModel {
                    key: "rec".into(),
                    project_path: "/Volumes/music/projects/paper-satellites.rizz".into(),
                    saved_generation: 3, recovery_generation: 5,
                    unsaved_secs: Some(132),
                    revision: 1,
                    issues: vec![
                        workspace_ui::recovery_review::RecoveryIssue {
                            row_id: "iss-vox".into(), kind: workspace_ui::recovery_review::IssueKind::MissingRecording,
                            label: "vocal take 3.wav".into(),
                            path: Some("/Volumes/music/projects/paper-satellites/media/vocal take 3.wav".into()),
                            size_bytes: Some(4823040), modified: Some("2026-12-20 18:41".into()),
                            source: "project reference".into(),
                            candidate: Some(("/Volumes/backup/paper-satellites/media/vocal take 3.wav".into(), workspace_ui::recovery_review::CandidateTrust::VerifiedReplacement)),
                            available: true, external: false,
                        },
                        workspace_ui::recovery_review::RecoveryIssue {
                            row_id: "iss-grain".into(), kind: workspace_ui::recovery_review::IssueKind::GeneratedBacking,
                            label: "grain cloud print.wav".into(),
                            path: None, size_bytes: None, modified: None,
                            source: "media scan".into(),
                            candidate: Some(("generated cache/grain-print-9f2.wav".into(), workspace_ui::recovery_review::CandidateTrust::Unverified)),
                            available: true, external: false,
                        },
                        workspace_ui::recovery_review::RecoveryIssue {
                            row_id: "iss-vst".into(), kind: workspace_ui::recovery_review::IssueKind::MissingTrustedPlugin,
                            label: "Gold Finch".into(),
                            path: Some("C:\\VST3\\Gold Finch.vst3".into()),
                            size_bytes: None, modified: Some("2026-11-02 10:00".into()),
                            source: "plugin registry".into(),
                            candidate: None,
                            available: false, external: true,
                        },
                        workspace_ui::recovery_review::RecoveryIssue {
                            row_id: "iss-bus".into(), kind: workspace_ui::recovery_review::IssueKind::IncompatibleBus,
                            label: "sidechain reverb bus".into(),
                            path: None, size_bytes: None, modified: None,
                            source: "project reference".into(),
                            candidate: None,
                            available: true, external: false,
                        },
                        workspace_ui::recovery_review::RecoveryIssue {
                            row_id: "iss-changed".into(), kind: workspace_ui::recovery_review::IssueKind::ChangedFile,
                            label: "drum loop.wav".into(),
                            path: Some("/Volumes/music/shared/drum loop.wav".into()),
                            size_bytes: Some(1024000), modified: Some("2026-12-19 09:12".into()),
                            source: "content hash".into(),
                            candidate: Some(("/Volumes/music/projects/paper-satellites/media/drum loop (original).wav".into(), workspace_ui::recovery_review::CandidateTrust::VerifiedReplacement)),
                            available: true, external: true,
                        },
                    ],
                    busy: false,
                    rescan_available: true,
                    clock_uncertain: false,
                },
            ],
            automation_strips: vec![
                workspace_ui::automation_strip::AutomationStripModel {
                    key: "atm".into(), param_id: "filter1.cutoff".into(), label: "Cutoff automation".into(),
                    kind: workspace_ui::automation_strip::PointValueKind::Hz,
                    playhead: workspace_ui::automation_strip::PlayheadValue::OnPoint { tick: 960, value: 1200.0 },
                    playhead_tick: 960,
                    points: vec![(0, 800.0), (960, 1200.0), (1920, 400.0)],
                    focused_tick: Some(960),
                    min: 20.0, max: 20000.0, enabled: true, read_only: false, stale: false,
                    doc_revision: 1, revision: 1,
                },
                workspace_ui::automation_strip::AutomationStripModel {
                    key: "atm-ro".into(), param_id: "master.pan".into(), label: "Pan automation".into(),
                    kind: workspace_ui::automation_strip::PointValueKind::Percent,
                    playhead: workspace_ui::automation_strip::PlayheadValue::Interpolated { value: -25.0 },
                    playhead_tick: 480,
                    points: vec![(0, -50.0), (960, 0.0)],
                    focused_tick: None,
                    min: -100.0, max: 100.0, enabled: true, read_only: true, stale: false,
                    doc_revision: 1, revision: 1,
                },
            ],
            strip_meters: vec![
                workspace_ui::strip_meter::StripMeterModel {
                    key: "stm".into(), label: "Pad".into(),
                    levels: workspace_ui::cue_meter::CueLevels::Live([0.8, 0.35]),
                    held_peaks: Some([0.95, 0.5]),
                    overload_latched: [true, false],
                    gain_db: -6.0, pan: -0.3,
                    source_label: Some("Drum Rack".into()),
                    enabled: true, revision: 1,
                },
                workspace_ui::strip_meter::StripMeterModel {
                    key: "stm-v".into(), label: "Flute".into(),
                    levels: workspace_ui::cue_meter::CueLevels::Live([0.4, 0.6]),
                    held_peaks: None,
                    overload_latched: [false, false],
                    gain_db: 0.0, pan: 0.0,
                    source_label: None,
                    enabled: true, revision: 1,
                },
                workspace_ui::strip_meter::StripMeterModel {
                    key: "stm-n".into(), label: "Bass narrow".into(),
                    levels: workspace_ui::cue_meter::CueLevels::Live([0.5, 0.5]),
                    held_peaks: None,
                    overload_latched: [false, false],
                    gain_db: 0.0, pan: 0.0,
                    source_label: Some("sidechain comp".into()),
                    enabled: true, revision: 1,
                },
            ],
            export_issues: vec![
                workspace_ui::export_issues::ExportIssueModel {
                    key: "ex".into(), job: 1,
                    state: workspace_ui::export_issues::ExportIssueState::Silent(vec![
                        "bass stem.wav".into(), "pad stem.wav".into(), "flute stem.wav".into(),
                    ]),
                    master_clipped: false, expanded: true, revision: 1,
                },
                workspace_ui::export_issues::ExportIssueModel {
                    key: "ex2".into(), job: 1,
                    state: workspace_ui::export_issues::ExportIssueState::Pending,
                    master_clipped: false, expanded: false, revision: 1,
                },
            ],
            cue_meters: vec![
                // Asymmetric supplied blocks (UIW161): L hotter than R.
                workspace_ui::cue_meter::CueMeterModel {
                    key: "cue".into(), label: "grain cue".into(),
                    levels: workspace_ui::cue_meter::CueLevels::Live([0.8, 0.35]), revision: 1,
                },
                workspace_ui::cue_meter::CueMeterModel {
                    key: "cue2".into(), label: "import cue".into(),
                    levels: workspace_ui::cue_meter::CueLevels::Unavailable, revision: 1,
                },
            ],
            route_choosers: vec![workspace_ui::route_chooser::RouteChooserModel {
                key: "rc".into(),
                sources: vec![
                    workspace_ui::route_chooser::RouteEndpoint { endpoint_id: "src-a".into(), label: "Pad".into(), unsupported_reason: None, connection: workspace_ui::route_chooser::RouteConnection::Connected },
                ],
                destinations: (0..30).map(|i| workspace_ui::route_chooser::RouteEndpoint {
                    endpoint_id: format!("dst-{i}"), label: format!("Bus {i}"), unsupported_reason: None,
                    connection: match i { 5 => workspace_ui::route_chooser::RouteConnection::Disconnected, 7 => workspace_ui::route_chooser::RouteConnection::Offline, _ => workspace_ui::route_chooser::RouteConnection::Connected },
                }).collect(),
                active: None,
                pair_blocks: vec![("src-a".into(), "dst-3".into(), "would create a feedback cycle".into())],
                revision: 1,
            }],
            route_chooser_ui: workspace_ui::route_chooser::RouteChooserUi::default(),
            key_routes: vec![workspace_ui::key_routes::KeyRoutesModel {
                key: "kr".into(),
                routes: vec![
                    workspace_ui::key_routes::KeyRoute { route_id: "r1".into(), source_name: "Kick".into(), target_name: "Bass".into(), pre_fader: true, resolved: true, meter: workspace_ui::key_routes::KeyMeter::Level(0.5) },
                    workspace_ui::key_routes::KeyRoute { route_id: "r2".into(), source_name: "Snare".into(), target_name: "Pad".into(), pre_fader: false, resolved: true, meter: workspace_ui::key_routes::KeyMeter::NoSignal },
                    workspace_ui::key_routes::KeyRoute { route_id: "r3".into(), source_name: "Ghost".into(), target_name: "Lead".into(), pre_fader: false, resolved: false, meter: workspace_ui::key_routes::KeyMeter::NoReading },
                ],
                revision: 1,
            }],
            arp_lane_ui: ArpLaneUi::default(),
            arp_lanes: vec![ArpLaneModel {
                key: "arp".to_owned(),
                steps: vec![
                    ArpStep { offset: Some(0), gate: 0.8 },
                    ArpStep { offset: Some(7), gate: 0.5 },
                    ArpStep { offset: None, gate: 0.0 },
                    ArpStep { offset: Some(12), gate: 1.0 },
                ],
                offsets_supported: true,
                gates_supported: true,
                base_key: None,
                min_offset: -24,
                max_offset: 24,
                playback_step: None,
                revision: 1,
            }],
            automation_list_ui: AutomationListUi::default(),
            automation_layout: workspace_ui::automation_list::AutomationNavLayout::PANE_320,
            mod_routes_width: 1200.0,
            automation_lists: vec![AutomationListModel {
                key: "al".to_owned(),
                lanes: vec![
                    AutomationLane { lane_id: "l1".into(), track: "Pad".into(), device: Some("Forge".into()), parameter: "cutoff".into(), writable: true, readable: true, bypassable: true, bypassed: false, has_data: true, selected_range: Some((4.0, 8.0)) },
                    AutomationLane { lane_id: "l2".into(), track: "Pad".into(), device: None, parameter: "volume".into(), writable: true, readable: true, bypassable: true, bypassed: true, has_data: true, selected_range: None },
                    AutomationLane { lane_id: "l3".into(), track: "Master".into(), device: None, parameter: "tempo".into(), writable: false, readable: true, bypassable: false, bypassed: false, has_data: false, selected_range: None },
                ],
                revision: 1,
            }],
            preset_switcher_ui: PresetSwitcherUi::default(),
            preset_switchers: vec![PresetSwitcherModel {
                key: "ps".to_owned(),
                presets: vec![
                    PresetEntry { preset_id: "f-velvet".into(), name: "Velvet Bow".into(), kind: PresetKind::Factory },
                    PresetEntry { preset_id: "f-glass".into(), name: "Glass Keys".into(), kind: PresetKind::Factory },
                    PresetEntry { preset_id: "c-mine".into(), name: "My Lead".into(), kind: PresetKind::Custom },
                ],
                active: Some("f-velvet".to_owned()),
                last_error: None,
                revision: 1,
            }],
            surface_picker_ui: SurfacePickerUi::default(),
            surface_pickers: vec![SurfacePickerModel {
                key: "sp".to_owned(),
                surfaces: vec![
                    SurfaceEntry { surface_id: "mixer".into(), title: "Mixer".into(), status: SurfaceStatus::OpenFocused, destinations: vec![Destination::ExistingGroup, Destination::SplitRight, Destination::Float], aliases: vec![], category: Some("mix".into()), focuses_existing: true },
                    SurfaceEntry { surface_id: "eq".into(), title: "EQ Panel".into(), status: SurfaceStatus::Closed, destinations: vec![Destination::ExistingGroup, Destination::SplitLeft, Destination::SplitRight, Destination::Float], aliases: vec![], category: Some("mix".into()), focuses_existing: false },
                    SurfaceEntry { surface_id: "forge".into(), title: "Forge Editor".into(), status: SurfaceStatus::OpenUnfocused, destinations: vec![Destination::ExistingGroup, Destination::Float], aliases: vec![], category: None, focuses_existing: false },
                    SurfaceEntry { surface_id: "strings".into(), title: "String Machine".into(), status: SurfaceStatus::Closed, destinations: vec![Destination::ExistingGroup, Destination::Float], aliases: vec!["Strings".into(), "Plucked".into(), "Plucked Strings".into()], category: Some("instrument".into()), focuses_existing: false },
                    SurfaceEntry { surface_id: "compose".into(), title: "Compose View".into(), status: SurfaceStatus::Closed, destinations: vec![Destination::ExistingGroup], aliases: vec!["Composer".into()], category: Some("editors".into()), focuses_existing: false },
                    SurfaceEntry { surface_id: "tape".into(), title: "Tape Archive".into(), status: SurfaceStatus::Disabled("requires audio device".into()), destinations: vec![], aliases: vec![], category: None, focuses_existing: false },
                ],
                revision: 1,
            }],
            mod_routes_ui: ModRoutesUi::default(),
            mod_routes: vec![ModRoutesModel {
                key: "mod".to_owned(),
                routes: vec![
                    ModRoute { route_id: "r1".into(), source: "lfo1".into(), destination: "cutoff".into(), depth: 0.4, bipolar: true, base: 0.6, disabled_reason: None },
                    ModRoute { route_id: "r2".into(), source: "env2".into(), destination: "resonance".into(), depth: -0.3, bipolar: false, base: 0.5, disabled_reason: None },
                    ModRoute { route_id: "r3".into(), source: "lfo2".into(), destination: "pan".into(), depth: 0.8, bipolar: false, base: 0.0, disabled_reason: Some("lfo2 is not running".into()) },
                ],
                available_sources: vec!["lfo1".into(), "lfo2".into(), "env1".into()],
                available_destinations: vec!["cutoff".into(), "resonance".into(), "pan".into()],
                revision: 1,
            }],
            transfer_ui: TransferUi::default(),
            transfers: vec![{
                // Analytical: exact sine-fold curve. Measured: slightly
                // different — a real experiment never matches exactly.
                let analytical: Vec<(f32, f32)> = (0..64).map(|i| {
                    let x = -1.0 + 2.0 * i as f32 / 63.0;
                    (x, (x * std::f32::consts::FRAC_PI_2).sin())
                }).collect();
                let measured: Vec<(f32, f32)> = analytical.iter().map(|(x, y)| {
                    (*x, y * 0.94 + 0.01)
                }).collect();
                TransferModel {
                    key: "tf".to_owned(),
                    mode: TransferMode::Analytical,
                    analytical,
                    measured,
                    revision: 1,
                }
            }],
            meter_detail_ui: MeterDetailUi::default(),
            meters: vec![MeterDetailModel {
                key: "meter".to_owned(),
                channel: "ch20".to_owned(),
                status: MeterStatus::Live,
                left: workspace_ui::meter_detail::SideMeters { peak_db: Some(-3.2), hold_db: Some(-1.5), rms_db: Some(-18.7) },
                right: workspace_ui::meter_detail::SideMeters { peak_db: Some(-4.1), hold_db: Some(-2.0), rms_db: Some(-19.3) },
                muted: false,
                gain_reduction_db: Some(-4.6),
                revision: 1,
            }],
            console_nav_ui: ConsoleNavUi::default(),
            console_navs: vec![{
                // 32 synthetic bank channels: 8 in group "drums", 8 in
                // group "keys", 16 ungrouped; plus 2 returns + master.
                let mut channels: Vec<NavChannel> = (1..=32u32).map(|i| {
                    let group = if i <= 8 { Some("drums".to_owned()) } else if i <= 16 { Some("keys".to_owned()) } else { None };
                    NavChannel { id: format!("ch{i}"), label: format!("Channel {i}"), kind: NavKind::Channel, group }
                }).collect();
                channels.push(NavChannel { id: "ret-a".into(), label: "Reverb".into(), kind: NavKind::Return, group: None });
                channels.push(NavChannel { id: "ret-b".into(), label: "Delay".into(), kind: NavKind::Return, group: None });
                channels.push(NavChannel { id: "master".into(), label: "Master".into(), kind: NavKind::Master, group: None });
                ConsoleNavModel {
                    key: "nav".to_owned(),
                    channels,
                    folded: vec!["drums".to_owned()],
                    selected: None,
                    revision: 1,
                }
            }],
            panel_drop_ui: PanelDropUi::default(),
            panel_drops: vec![PanelDropModel {
                key: "pd".to_owned(),
                active: true,
                targets: vec![
                    // Nested nonzero client-space offsets, host-computed.
                    PanelDropTarget { target_id: "dock-center".into(), rect: [132.0, 214.0, 300.0, 160.0], zone: DropZone::Center, scope: DropScope::Panel, disabled_reason: None },
                    PanelDropTarget { target_id: "dock-left".into(), rect: [132.0, 214.0, 300.0, 160.0], zone: DropZone::Left, scope: DropScope::Group, disabled_reason: None },
                    PanelDropTarget { target_id: "dock-top".into(), rect: [500.0, 96.0, 220.0, 140.0], zone: DropZone::Top, scope: DropScope::Panel, disabled_reason: Some("group is locked".into()) },
                ],
                selected: Some("dock-center".to_owned()),
                generation: 7,
            }],
            rack_ui: RackUi::default(),
            racks: vec![RackModel {
                key: "rack".to_owned(),
                slots: vec![
                    RackSlot { slot_id: "slot-eq".into(), label: "EQ".into(), bypassed: false, locked: false },
                    RackSlot { slot_id: "slot-comp".into(), label: "Comp".into(), bypassed: true, locked: false },
                    RackSlot { slot_id: "slot-input".into(), label: "Input".into(), bypassed: false, locked: true },
                ],
                width: 480.0,
                revision: 1,
            }],
            drop_overlay_ui: DropOverlayUi::default(),
            drop_overlays: vec![DropOverlayModel {
                key: "drop".to_owned(),
                active: true,
                payload_label: Some("bass.wav".to_owned()),
                targets: vec![
                    DropTarget { key: "new-track".into(), label: "New track".into(), accepts: true },
                    DropTarget { key: "replacer".into(), label: "Replace selection".into(), accepts: true },
                    DropTarget { key: "frozen-lane".into(), label: "Frozen lane".into(), accepts: false },
                ],
                revision: 1,
            }],
            oscillator_ui: OscillatorUi::default(),
            oscillators: vec![{
                // Supplied-slice fixture: a saw-ish and sine-ish stack,
                // current slice a blend — all externally generated PCM.
                let sine: Vec<f32> = (0..128).map(|i| (i as f32 / 128.0 * std::f32::consts::TAU).sin()).collect();
                let saw: Vec<f32> = (0..128).map(|i| 2.0 * (i as f32 / 128.0) - 1.0).collect();
                let tri: Vec<f32> = (0..128).map(|i| {
                    let f = i as f32 / 128.0;
                    if f < 0.5 { 4.0 * f - 1.0 } else { 3.0 - 4.0 * f }
                }).collect();
                let current: Vec<f32> = sine.iter().zip(&saw).map(|(a, b)| (a + b) * 0.5).collect();
                OscillatorModel {
                    key: "osc".to_owned(),
                    position: 0.35,
                    slice: current,
                    stack: vec![(0.0, sine), (0.5, tri), (1.0, saw)],
                    revision: 1,
                }
            }],
            envelope_ui: EnvelopeUi::default(),
            envelopes: vec![EnvelopeModel {
                key: "env".to_owned(),
                // ADSR-style host truth: attack/decay time-capable, sustain
                // level-only, release time-capable.
                stages: vec![
                    EnvelopeStage {
                        key: "attack", label: "Attack",
                        time_ms: 80.0, level: 1.0, min_ms: 0.5, max_ms: 2000.0,
                        time_capable: true,
                    },
                    EnvelopeStage {
                        key: "decay", label: "Decay",
                        time_ms: 240.0, level: 0.6, min_ms: 1.0, max_ms: 4000.0,
                        time_capable: true,
                    },
                    EnvelopeStage {
                        key: "sustain", label: "Sustain",
                        time_ms: 0.0, level: 0.6, min_ms: 0.0, max_ms: 0.0,
                        time_capable: false,
                    },
                    EnvelopeStage {
                        key: "release", label: "Release",
                        time_ms: 300.0, level: 0.0, min_ms: 1.0, max_ms: 8000.0,
                        time_capable: true,
                    },
                ],
                // Externally supplied curve samples.
                curve: (0..=64).map(|i| {
                    let f = i as f32 / 64.0;
                    let l = if f < 0.13 { f / 0.13 }
                        else if f < 0.5 { 1.0 - (f - 0.13) / 0.37 * 0.4 }
                        else if f < 0.8 { 0.6 }
                        else { 0.6 * (1.0 - (f - 0.8) / 0.2) };
                    (f, l)
                }).collect(),
                revision: 1,
            }],
            multiband_ui: MultibandUi::default(),
            multibands: vec![MultibandModel {
                key: "mb".to_owned(),
                crossover_low: 200.0,
                crossover_high: 2500.0,
                // Exactly three supplied signed readings; high band
                // unsupplied for the no-data path.
                gain_reduction: [Some(-3.2), Some(-6.5), None],
                sample_rate: 48000.0,
                revision: 1,
                // Preview fixture keeps the open 20 Hz–Nyquist editing axis.
                low_min_hz: 20.0,
                low_max_hz: 20000.0,
                high_min_hz: 20.0,
                high_max_hz: 20000.0,
            }],
            strings_ui: StringsUi::default(),
            strings: vec![StringsModel {
                key: "strings".to_owned(),
                // Velvet-Bow-ish supplied values — real preset domain.
                values: [9.0, 0.52, 0.42, 0.18, 0.52, 0.48, 0.72],
                saved: [9.0, 0.52, 0.42, 0.18, 0.52, 0.48, 0.72],
                preset: Some("Velvet Bow".to_owned()),
                revision: 1,
            }],
            log: Vec::new(),
            direction: Direction::Instrument,
        }
    }
}

impl Host for Preview {
    fn workspace_ui(&self) -> &State {
        &self.chrome
    }
    fn workspace_ui_mut(&mut self) -> &mut State {
        &mut self.chrome
    }
    fn emit(&mut self, intent: Intent) {
        self.log.push(format!("{intent:?}"));
        // The host role: apply the intent to host-owned truth, which the
        // passive model then reflects. This is the integration contract in
        // miniature — the chrome itself never mutates the model.
        match intent {
            Intent::ActivateTab { tab } => {
                self.chrome.active = Some(tab);
            }
            Intent::ReorderTab { tab, delta } => {
                if let Some(index) = self.chrome.tabs.iter().position(|t| t.key == tab) {
                    let count = self.chrome.tabs.len() as isize;
                    let target = (index as isize + delta).clamp(0, count - 1) as usize;
                    let tb = self.chrome.tabs.remove(index);
                    self.chrome.tabs.insert(target, tb);
                }
            }
            Intent::CloseTab { tab } => {
                self.chrome.tabs.retain(|t| t.key != tab);
                if self.chrome.active.as_deref() == Some(tab.as_str()) {
                    self.chrome.active = self.chrome.tabs.first().map(|t| t.key.clone());
                }
                if self.chrome.focus >= self.chrome.tabs.len() {
                    self.chrome.focus = self.chrome.tabs.len().saturating_sub(1);
                }
            }
            Intent::TogglePin { tab } => {
                if let Some(tb) = self.chrome.tabs.iter_mut().find(|t| t.key == tab) {
                    tb.pinned = !tb.pinned;
                }
            }
            Intent::ToggleFollow { tab } => {
                if let Some(tb) = self.chrome.tabs.iter_mut().find(|t| t.key == tab) {
                    tb.follow = !tb.follow;
                }
            }
            Intent::ToggleMaximize { tab } => {
                if let Some(tb) = self.chrome.tabs.iter_mut().find(|t| t.key == tab) {
                    tb.maximized = !tb.maximized;
                }
            }
            Intent::MenuAction { .. } => {}
            Intent::SetValue { control, value } => {
                if let Some(vc) = self.chrome.values.iter_mut().find(|v| v.key == control) {
                    vc.value = value;
                }
            }
        }
    }
}

fn view(s: &Preview, _cx: &mut Cx<Preview>) -> El {
    let t = s.direction.tokens();
    let mut root = col()
        .key("wui-preview")
        .fill(t.background)
        .child(workspace_ui::menu::bar::<Preview>(s, t))
        .child(
            row()
                .key("wui-toolbar")
                .center_y()
                .child(workspace_ui::strip::view::<Preview>(s, t))
                .child(workspace_ui::create_track::view::<Preview>(s, _cx, t, &s.create_tracks[0], "wui-ct-ct-trigger")),
        );
    if !s.log.is_empty() {
        let mut log = col().padding(S6).gap(S2 / 2.0).child(
            text("Emitted intents").font(CAPTION).color(t.secondary),
        );
        for line in s.log.iter().rev().take(8).rev() {
            log = log.child(text(line.clone()).font(CAPTION).color(t.accent));
        }
    root = root.child(log);
    }
    root = root.child(workspace_ui::value::view::<Preview>(s, _cx, t));
    root = root.child(workspace_ui::cloud::view::<Preview>(
        s,
        _cx,
        t,
        &s.clouds[0],
        CloudSize::Standard,
    ));
    root = root.child(workspace_ui::precision::view_all::<Preview>(s, _cx, t, &s.precision));
    root = root.child(workspace_ui::eq::view::<Preview>(s, _cx, t, &s.eqs[0]));
    root = root.child(workspace_ui::patterns::view::<Preview>(s, _cx, t, &s.patterns[0]));
    root = root.child(workspace_ui::strings::view::<Preview>(s, _cx, t, &s.strings[0]));
    root = root.child(workspace_ui::multiband::view::<Preview>(s, _cx, t, &s.multibands[0]));
    root = root.child(workspace_ui::envelope::view::<Preview>(s, _cx, t, &s.envelopes[0]));
    root = root.child(workspace_ui::oscillator::view::<Preview>(s, _cx, t, &s.oscillators[0]));
    root = root.child(workspace_ui::drop_overlay::view::<Preview>(s, _cx, t, &s.drop_overlays[0]));
    root = root.child(workspace_ui::rack_gaps::view::<Preview>(s, _cx, t, &s.racks[0]));
    root = root.child(workspace_ui::panel_drop::view::<Preview>(s, _cx, t, &s.panel_drops[0]));
    root = root.child(workspace_ui::console_nav::view::<Preview>(s, _cx, t, &s.console_navs[0]));
    root = root.child(workspace_ui::meter_detail::view::<Preview>(s, _cx, t, &s.meters[0]));
    root = root.child(workspace_ui::transfer::view::<Preview>(s, _cx, t, &s.transfers[0]));
    root = root.child(workspace_ui::mod_routes::view::<Preview>(s, _cx, t, &s.mod_routes[0], workspace_ui::mod_routes::ModRoutesLayout::for_width(s.mod_routes_width)));
    root = root.child(workspace_ui::surface_picker::view::<Preview>(s, _cx, t, &s.surface_pickers[0]));
    root = root.child(workspace_ui::preset_switcher::view::<Preview>(s, _cx, t, &s.preset_switchers[0]));
    root = root.child(workspace_ui::automation_list::view::<Preview>(s, _cx, t, &s.automation_lists[0], s.automation_layout));
    root = root.child(workspace_ui::param_list::view::<Preview>(s, _cx, t, &s.param_lists[0]));
    root = root.child(workspace_ui::arp_lane::view::<Preview>(s, _cx, t, &s.arp_lanes[0]));
    root = root.child(workspace_ui::progress_list::view::<Preview>(s, _cx, t, &s.progress_lists[0], workspace_ui::progress_list::ProgressLayout::Sidecar));
    if s.progress_lists.len() > 1 {
        root = root.child(workspace_ui::progress_list::view::<Preview>(s, _cx, t, &s.progress_lists[1], workspace_ui::progress_list::ProgressLayout::Dock));
    }
    // The dropdown overlay mounts last: paint and hit order above the bar.
    root = root.child(workspace_ui::compare::view::<Preview>(s, _cx, t, &s.compares[0]));
    root = root.child(workspace_ui::exact_entry::view::<Preview>(s, _cx, t, &s.exact_entries[0]));
    root = root.child(workspace_ui::send_strip::view::<Preview>(s, _cx, t, &s.send_strips[0]));
    root = root.child(workspace_ui::exact_entry::view::<Preview>(s, _cx, t, &s.exact_entries[1]));
    root = root.child(workspace_ui::key_routes::view::<Preview>(s, _cx, t, &s.key_routes[0]));
    root = root.child(workspace_ui::route_chooser::view::<Preview>(s, _cx, t, &s.route_choosers[0]));
    // Compact variants (UIW165–174): the third meter is driven by the
    // harness with changing levels/revisions to prove generation-safe
    // re-rendering; width 300 matches the mid-width contract case.
    for m in s.cue_meters.iter() {
        root = root.child(workspace_ui::cue_meter::compact(t, m, s.cue_compact_width));
    }
    for m in s.export_issues.iter() {
        root = root.child(workspace_ui::export_issues::view(t, m, s.export_issues_width));
    }
    root = root.child(workspace_ui::cue_meter::view::<Preview>(s, _cx, t, &s.cue_meters[0]));
    root = root.child(workspace_ui::cue_meter::view::<Preview>(s, _cx, t, &s.cue_meters[1]));
    for m in s.recovery_reviews.iter() {
        root = root.child(workspace_ui::recovery_review::view::<Preview>(s, _cx, t, m, 480.0));
    }
    for m in s.automation_strips.iter() {
        root = root.child(workspace_ui::automation_strip::view::<Preview>(s, _cx, t, m, 480.0));
    }
    for m in s.narrow_strips.iter() {
        root = root.child(workspace_ui::strip_meter::narrow::<Preview>(s, _cx, t, m, 64.0));
    }
    {
        let group = workspace_ui::strip_meter::NarrowGroupModel {
            key: "grp".into(), count: 3,
            gain: workspace_ui::strip_meter::GroupValue::Mixed { min: -6.0, max: 2.0 },
            pan: workspace_ui::strip_meter::GroupValue::Uniform(0.0),
            min_db: -60.0, max_db: 6.0, revision: 1,
        };
        root = root.child(workspace_ui::strip_meter::group_view::<Preview>(s, _cx, t, &group, 480.0));
    }
    root = root.child(workspace_ui::exact_entry::view::<Preview>(s, _cx, t, &s.exact_entries[3]));
    root = root.child(workspace_ui::exact_entry::view::<Preview>(s, _cx, t, &s.exact_entries[4]));
    for m in s.native_parts.iter() {
        root = root.child(workspace_ui::native_part::view::<Preview>(s, _cx, t, m, 420.0));
    }
    for m in s.group_precision.iter() {
        root = root.child(workspace_ui::strip_meter::precision_view::<Preview>(s, _cx, t, m, 420.0));
    }
    root = root.child(workspace_ui::export_issues::report_view::<Preview>(s, _cx, t, &s.export_report, 480.0));
    for m in s.notes_transforms.iter() {
        root = root.child(workspace_ui::transform_preview::notes_view::<Preview>(s, _cx, t, m, 420.0));
    }
    for m in s.matrix_curves.iter() {
        root = root.child(workspace_ui::transform_preview::curve_view::<Preview>(s, _cx, t, m, 420.0));
    }
    for m in s.transports.iter() {
        root = root.child(workspace_ui::transport_header::view::<Preview>(s, _cx, t, m, 420.0));
    }
    for m in s.portabilities.iter() {
        root = root.child(workspace_ui::portability_collect::view::<Preview>(s, _cx, t, m, 420.0));
    }
    for m in s.precisions.iter() {
        root = root.child(workspace_ui::automation_precision::view::<Preview>(s, _cx, t, m, 420.0));
    }
    for m in s.stereo_reports.iter() {
        root = root.child(workspace_ui::stereo_report::view::<Preview>(s, _cx, t, m, 420.0));
    }
    for m in s.notes_toolbars.iter() {
        root = root.child(workspace_ui::notes_toolbar::view::<Preview>(s, _cx, t, m, 420.0));
    }
    for m in s.matrix_exts.iter() {
        root = root.child(workspace_ui::matrix_ext::view::<Preview>(s, _cx, t, m, 420.0));
    }
    // UIW199/200: compact strip numeric entry composed through exact_entry.
    root = root.child(workspace_ui::exact_entry::view::<Preview>(s, _cx, t, &s.exact_entries[2]));
        for (i, m) in s.strip_meters.iter().enumerate() {
        let orient = if i == 1 {
            workspace_ui::strip_meter::StripOrientation::Vertical
        } else {
            workspace_ui::strip_meter::StripOrientation::Horizontal
        };
        let w = if i == 2 { 140.0 } else { 220.0 };
        root = root.child(workspace_ui::strip_meter::view::<Preview>(s, _cx, t, m, orient, w));
    }
    root.child(workspace_ui::menu::overlay::<Preview>(s, t))
}

fn main() {
    rune::run(rune::AppSpec::new(
        "RizzDAW / workspace chrome preview",
        (1920.0, 1080.0),
        Preview::default,
        view,
    ));
}

#[cfg(test)]
mod harness_tests;

impl CloudHost for Preview {
    fn cloud_ui(&self) -> &CloudUi {
        &self.cloud_ui
    }
    fn cloud_ui_mut(&mut self) -> &mut CloudUi {
        &mut self.cloud_ui
    }
    fn cloud_model(&self, key: &str) -> Option<&CloudModel> {
        self.clouds.iter().find(|c| c.key == key)
    }
    fn emit_cloud(&mut self, intent: CloudIntent) {
        self.log.push(format!("{intent:?}"));
        // Host role: apply the commit to host-owned truth and bump the
        // data revision, exactly the re-supply contract.
        match intent {
            CloudIntent::SetCrop { cloud, start, end, .. } => {
                if let Some(m) = self.clouds.iter_mut().find(|c| c.key == cloud) {
                    m.crop_start = start;
                    m.crop_end = end;
                    m.data_revision += 1;
                }
            }
            CloudIntent::SetPosition { cloud, value, .. } => {
                if let Some(m) = self.clouds.iter_mut().find(|c| c.key == cloud) {
                    m.position = value;
                    m.data_revision += 1;
                }
            }
            CloudIntent::SetSpray { cloud, value, .. } => {
                if let Some(m) = self.clouds.iter_mut().find(|c| c.key == cloud) {
                    m.spray = value;
                    m.data_revision += 1;
                }
            }
        }
    }
}

impl PrecisionHost for Preview {
    fn precision_ui(&self) -> &PrecisionUi {
        &self.precision_ui
    }
    fn precision_ui_mut(&mut self) -> &mut PrecisionUi {
        &mut self.precision_ui
    }
    fn precision_model(&self, key: &str) -> Option<&PrecisionControl> {
        self.precision.iter().find(|c| c.key == key)
    }
    fn emit_precision(&mut self, intent: PrecisionIntent) {
        self.log.push(format!("{intent:?}"));
        if let PrecisionIntent::SetValue { control, value, .. } = intent {
            if let Some(m) = self.precision.iter_mut().find(|c| c.key == control) {
                m.value = value;
                m.revision += 1;
            }
        }
    }
}

impl EqHost for Preview {
    fn eq_ui(&self) -> &EqUi {
        &self.eq_ui
    }
    fn eq_ui_mut(&mut self) -> &mut EqUi {
        &mut self.eq_ui
    }
    fn eq_model(&self, key: &str) -> Option<&EqModel> {
        self.eqs.iter().find(|m| m.key == key)
    }
    fn emit_eq(&mut self, intent: EqIntent) {
        self.log.push(format!("{intent:?}"));
        // Host role: apply absolute writes and bump the revision.
        match intent {
            EqIntent::SetFreq { band, hz, .. } => {
                if let Some(b) = self.eqs[0].bands.iter_mut().find(|b| b.key == band) {
                    b.freq_hz = hz;
                    self.eqs[0].revision += 1;
                }
            }
            EqIntent::SetGain { band, db, .. } => {
                if let Some(b) = self.eqs[0].bands.iter_mut().find(|b| b.key == band) {
                    b.gain_db = db;
                    self.eqs[0].revision += 1;
                }
            }
            EqIntent::SetQ { band, q, .. } => {
                if let Some(b) = self.eqs[0].bands.iter_mut().find(|b| b.key == band) {
                    b.q = q;
                    self.eqs[0].revision += 1;
                }
            }
            _ => {}
        }
    }
}

/// Pattern fixture: hits computed by the REAL upstream
/// `compute_euclidean` — the exact function the Studio controller uses,
/// never a reimplementation.
pub fn fixture_pattern() -> PatternModel {
    let mut hits = [false; 32];
    manifold_pack_compose::euclidean_seq::compute_euclidean(8, 3, 0, &mut hits);
    PatternModel {
        key: "pat".to_owned(),
        steps: 8,
        pulses: 3,
        rotation: 0,
        hits: hits[..8].to_vec(),
        bars: 1,
        swing_percent: 50,
        gate_percent: 80,
        note_key: 36,
        velocity: 100,
        accent: 110,
        arp: vec![Some(0), None, Some(7), None, None, Some(12), None, None],
        commit_block_reason: None,
        revision: 1,
    }
}

impl PatternHost for Preview {
    fn pattern_ui(&self) -> &PatternUi {
        &self.pattern_ui
    }
    fn pattern_ui_mut(&mut self) -> &mut PatternUi {
        &mut self.pattern_ui
    }
    fn pattern_model(&self, key: &str) -> Option<&PatternModel> {
        self.patterns.iter().find(|p| p.key == key)
    }
    fn emit_pattern(&mut self, intent: PatternIntent) {
        self.log.push(format!("{intent:?}"));
        let m = &mut self.patterns[0];
        match intent {
            PatternIntent::SetSteps { value, .. } => {
                m.steps = value;
                // Host re-computes hits through the real algorithm on any
                // structural change — exactly what the Studio host would do.
                let mut hits = [false; 32];
                manifold_pack_compose::euclidean_seq::compute_euclidean(
                    value.into(),
                    m.pulses.min(value).into(),
                    m.rotation.min(value - 1).into(),
                    &mut hits,
                );
                m.pulses = m.pulses.min(value);
                m.rotation = m.rotation.min(value - 1);
                m.hits = hits[..value as usize].to_vec();
                m.revision += 1;
            }
            PatternIntent::SetPulses { value, .. } => {
                m.pulses = value;
                let mut hits = [false; 32];
                manifold_pack_compose::euclidean_seq::compute_euclidean(
                    m.steps.into(),
                    value.into(),
                    m.rotation.into(),
                    &mut hits,
                );
                m.hits = hits[..m.steps as usize].to_vec();
                m.revision += 1;
            }
            PatternIntent::SetRotation { value, .. } => {
                m.rotation = value;
                let mut hits = [false; 32];
                manifold_pack_compose::euclidean_seq::compute_euclidean(
                    m.steps.into(),
                    m.pulses.into(),
                    value.into(),
                    &mut hits,
                );
                m.hits = hits[..m.steps as usize].to_vec();
                m.revision += 1;
            }
            PatternIntent::SetSwing { percent, .. } => {
                m.swing_percent = percent;
                m.revision += 1;
            }
            PatternIntent::SetGate { percent, .. } => {
                m.gate_percent = percent;
                m.revision += 1;
            }
            PatternIntent::SetAccent { value, .. } => {
                m.accent = value;
                m.revision += 1;
            }
            PatternIntent::SetHit { step, hit, .. } => {
                if step < m.hits.len() {
                    m.hits[step] = hit;
                    m.revision += 1;
                }
            }
            PatternIntent::SetArpStep { step, offset, .. } => {
                if step < m.arp.len() {
                    m.arp[step] = offset;
                    m.revision += 1;
                }
            }
            PatternIntent::PreviewPattern { .. } | PatternIntent::CommitPattern { .. } => {
                // Preview/commit stay as logged intents in this harness —
                // the real Take path belongs to the Studio host.
            }
        }
    }
}

impl StringsHost for Preview {
    fn strings_ui(&self) -> &StringsUi {
        &self.strings_ui
    }
    fn strings_ui_mut(&mut self) -> &mut StringsUi {
        &mut self.strings_ui
    }
    fn strings_model(&self, key: &str) -> Option<&StringsModel> {
        self.strings.iter().find(|m| m.key == key)
    }
    fn emit_strings(&mut self, intent: StringsIntent) {
        self.log.push(format!("{intent:?}"));
        if let StringsIntent::SetParam { param, value, .. } = intent {
            self.strings[0].values[param] = value;
            self.strings[0].revision += 1;
        }
    }
}

impl MultibandHost for Preview {
    fn multiband_ui(&self) -> &MultibandUi {
        &self.multiband_ui
    }
    fn multiband_ui_mut(&mut self) -> &mut MultibandUi {
        &mut self.multiband_ui
    }
    fn multiband_model(&self, key: &str) -> Option<MultibandModel> {
        self.multibands.iter().find(|m| m.key == key).cloned()
    }
    fn emit_multiband(&mut self, intent: MultibandIntent) {
        self.log.push(format!("{intent:?}"));
        if let MultibandIntent::SetCrossover { crossover, hz, .. } = intent {
            match crossover {
                workspace_ui::multiband::Crossover::Low => self.multibands[0].crossover_low = hz,
                workspace_ui::multiband::Crossover::High => self.multibands[0].crossover_high = hz,
            }
            self.multibands[0].revision += 1;
        }
    }
}

impl EnvelopeHost for Preview {
    fn envelope_ui(&self) -> &EnvelopeUi {
        &self.envelope_ui
    }
    fn envelope_ui_mut(&mut self) -> &mut EnvelopeUi {
        &mut self.envelope_ui
    }
    fn envelope_model(&self, key: &str) -> Option<&EnvelopeModel> {
        self.envelopes.iter().find(|m| m.key == key)
    }
    fn emit_envelope(&mut self, intent: EnvelopeIntent) {
        self.log.push(format!("{intent:?}"));
        match intent {
            EnvelopeIntent::SetTime { stage, ms, .. } => {
                self.envelopes[0].stages[stage].time_ms = ms;
                self.envelopes[0].revision += 1;
            }
            EnvelopeIntent::SetLevel { stage, level, .. } => {
                self.envelopes[0].stages[stage].level = level;
                self.envelopes[0].revision += 1;
            }
            EnvelopeIntent::ResetRequested { .. } => {
                // Host owns defaults: fixture reset restores the initial ADSR.
                let defaults = [(80.0, 1.0), (240.0, 0.6), (0.0, 0.6), (300.0, 0.0)];
                for (i, (ms, lv)) in defaults.iter().enumerate() {
                    self.envelopes[0].stages[i].time_ms = *ms;
                    self.envelopes[0].stages[i].level = *lv;
                }
                self.envelopes[0].revision += 1;
            }
            _ => {}
        }
    }
}

impl OscillatorHost for Preview {
    fn oscillator_ui(&self) -> &OscillatorUi {
        &self.oscillator_ui
    }
    fn oscillator_ui_mut(&mut self) -> &mut OscillatorUi {
        &mut self.oscillator_ui
    }
    fn oscillator_model(&self, key: &str) -> Option<&OscillatorModel> {
        self.oscillators.iter().find(|m| m.key == key)
    }
    fn emit_oscillator(&mut self, intent: OscillatorIntent) {
        self.log.push(format!("{intent:?}"));
        let OscillatorIntent::SetPosition { position, .. } = intent;
        self.oscillators[0].position = position;
        self.oscillators[0].revision += 1;
    }
}

impl DropOverlayHost for Preview {
    fn drop_overlay_ui(&self) -> &DropOverlayUi {
        &self.drop_overlay_ui
    }
    fn drop_overlay_ui_mut(&mut self) -> &mut DropOverlayUi {
        &mut self.drop_overlay_ui
    }
    fn drop_overlay_model(&self, key: &str) -> Option<&DropOverlayModel> {
        self.drop_overlays.iter().find(|m| m.key == key)
    }
    fn emit_drop_overlay(&mut self, intent: DropOverlayIntent) {
        self.log.push(format!("{intent:?}"));
        // Host truth: a delivered drop or cancel ends the gesture.
        self.drop_overlays[0].active = false;
        self.drop_overlays[0].revision += 1;
    }
}

impl RackGapsHost for Preview {
    fn rack_ui(&self) -> &RackUi {
        &self.rack_ui
    }
    fn rack_ui_mut(&mut self) -> &mut RackUi {
        &mut self.rack_ui
    }
    fn rack_model(&self, key: &str) -> Option<&RackModel> {
        self.racks.iter().find(|m| m.key == key)
    }
    fn emit_rack(&mut self, intent: RackIntent) {
        self.log.push(format!("{intent:?}"));
        // Host truth: apply same-chain reorders; autoscroll/insert are
        // external concerns the fixture does not perform.
        if let RackIntent::Reorder { slot, gap, .. } = intent {
            let slots = &mut self.racks[0].slots;
            if let Some(from) = slots.iter().position(|sl| sl.slot_id == slot) {
                let item = slots.remove(from);
                let to = gap.min(slots.len());
                slots.insert(to, item);
            }
            self.racks[0].revision += 1;
        }
    }
}

impl PanelDropHost for Preview {
    fn panel_drop_ui(&self) -> &PanelDropUi {
        &self.panel_drop_ui
    }
    fn panel_drop_ui_mut(&mut self) -> &mut PanelDropUi {
        &mut self.panel_drop_ui
    }
    fn panel_drop_model(&self, key: &str) -> Option<&PanelDropModel> {
        self.panel_drops.iter().find(|m| m.key == key)
    }
    fn emit_panel_drop(&mut self, intent: PanelDropIntent) {
        self.log.push(format!("{intent:?}"));
        // Host truth: commit or cancel ends the drag and bumps generation.
        self.panel_drops[0].active = false;
        self.panel_drops[0].generation += 1;
    }
}

impl ConsoleNavHost for Preview {
    fn console_nav_ui(&self) -> &ConsoleNavUi {
        &self.console_nav_ui
    }
    fn console_nav_ui_mut(&mut self) -> &mut ConsoleNavUi {
        &mut self.console_nav_ui
    }
    fn console_nav_model(&self, key: &str) -> Option<&ConsoleNavModel> {
        self.console_navs.iter().find(|m| m.key == key)
    }
    fn emit_console_nav(&mut self, intent: ConsoleNavIntent) {
        self.log.push(format!("{intent:?}"));
        match intent {
            ConsoleNavIntent::Select { channel, .. } => {
                self.console_navs[0].selected = Some(channel);
                self.console_navs[0].revision += 1;
            }
            ConsoleNavIntent::GroupFold { group, folded, .. } => {
                if folded {
                    if !self.console_navs[0].folded.contains(&group) {
                        self.console_navs[0].folded.push(group);
                    }
                } else {
                    self.console_navs[0].folded.retain(|x| x != &group);
                }
                self.console_navs[0].revision += 1;
            }
            ConsoleNavIntent::Reveal { .. } => {
                // Scrolling is host-external; the fixture records only.
            }
        }
    }
}

impl MeterDetailHost for Preview {
    fn meter_detail_ui(&self) -> &MeterDetailUi {
        &self.meter_detail_ui
    }
    fn meter_detail_ui_mut(&mut self) -> &mut MeterDetailUi {
        &mut self.meter_detail_ui
    }
    fn meter_detail_model(&self, key: &str) -> Option<&MeterDetailModel> {
        self.meters.iter().find(|m| m.key == key)
    }
    fn emit_meter_detail(&mut self, intent: MeterDetailIntent) {
        self.log.push(format!("{intent:?}"));
        // Host truth: reset clears peak+hold, RMS (a continuous window)
        // is untouched.
        self.meters[0].left.peak_db = None;
        self.meters[0].left.hold_db = None;
        self.meters[0].right.peak_db = None;
        self.meters[0].right.hold_db = None;
        self.meters[0].revision += 1;
    }
}

impl TransferHost for Preview {
    fn transfer_ui(&self) -> &TransferUi {
        &self.transfer_ui
    }
    fn transfer_ui_mut(&mut self) -> &mut TransferUi {
        &mut self.transfer_ui
    }
    fn transfer_model(&self, key: &str) -> Option<TransferModel> {
        self.transfers.iter().find(|m| m.key == key).cloned()
    }
    fn emit_transfer(&mut self, intent: TransferIntent) {
        self.log.push(format!("{intent:?}"));
        let TransferIntent::ModeSelect { mode, .. } = intent;
        self.transfers[0].mode = mode;
        self.transfers[0].revision += 1;
    }
}

impl ModRoutesHost for Preview {
    fn mod_routes_ui(&self) -> &ModRoutesUi {
        &self.mod_routes_ui
    }
    fn mod_routes_ui_mut(&mut self) -> &mut ModRoutesUi {
        &mut self.mod_routes_ui
    }
    fn mod_routes_model(&self, key: &str) -> Option<&ModRoutesModel> {
        self.mod_routes.iter().find(|m| m.key == key)
    }
    fn emit_mod_routes(&mut self, intent: ModRoutesIntent) {
        self.log.push(format!("{intent:?}"));
        match intent {
            ModRoutesIntent::DepthSet { route, depth, .. } => {
                if let Some(r) = self.mod_routes[0].routes.iter_mut().find(|r| r.route_id == route) {
                    r.depth = depth;
                }
                self.mod_routes[0].revision += 1;
            }
            ModRoutesIntent::RemoveRequested { route, .. } => {
                self.mod_routes[0].routes.retain(|r| r.route_id != route);
                self.mod_routes[0].revision += 1;
            }
            ModRoutesIntent::AddRequested { .. } => {
                self.mod_routes[0].revision += 1;
            }
        }
    }
}

impl SurfacePickerHost for Preview {
    fn surface_picker_ui(&self) -> &SurfacePickerUi {
        &self.surface_picker_ui
    }
    fn surface_picker_ui_mut(&mut self) -> &mut SurfacePickerUi {
        &mut self.surface_picker_ui
    }
    fn surface_picker_model(&self, key: &str) -> Option<&SurfacePickerModel> {
        self.surface_pickers.iter().find(|m| m.key == key)
    }
    fn emit_surface_picker(&mut self, intent: SurfacePickerIntent) {
        self.log.push(format!("{intent:?}"));
        self.surface_pickers[0].revision += 1;
    }
}

impl PresetSwitcherHost for Preview {
    fn preset_switcher_ui(&self) -> &PresetSwitcherUi {
        &self.preset_switcher_ui
    }
    fn preset_switcher_ui_mut(&mut self) -> &mut PresetSwitcherUi {
        &mut self.preset_switcher_ui
    }
    fn preset_switcher_model(&self, key: &str) -> Option<&PresetSwitcherModel> {
        self.preset_switchers.iter().find(|m| m.key == key)
    }
    fn emit_preset_switcher(&mut self, intent: PresetIntent) {
        self.log.push(format!("{intent:?}"));
        self.preset_switchers[0].revision += 1;
    }
}

impl AutomationListHost for Preview {
    fn automation_list_ui(&self) -> &AutomationListUi {
        &self.automation_list_ui
    }
    fn automation_list_ui_mut(&mut self) -> &mut AutomationListUi {
        &mut self.automation_list_ui
    }
    fn automation_list_model(&self, key: &str) -> Option<&AutomationListModel> {
        self.automation_lists.iter().find(|m| m.key == key)
    }
    fn emit_automation_list(&mut self, intent: AutomationListIntent) {
        self.log.push(format!("{intent:?}"));
        self.automation_lists[0].revision += 1;
    }
}

impl ArpLaneHost for Preview {
    fn arp_lane_ui(&self) -> &ArpLaneUi {
        &self.arp_lane_ui
    }
    fn arp_lane_ui_mut(&mut self) -> &mut ArpLaneUi {
        &mut self.arp_lane_ui
    }
    fn arp_lane_model(&self, key: &str) -> Option<&ArpLaneModel> {
        self.arp_lanes.iter().find(|m| m.key == key)
    }
    fn emit_arp_lane(&mut self, intent: ArpLaneIntent) {
        self.log.push(format!("{intent:?}"));
        match intent {
            ArpLaneIntent::PitchSet { step, offset, .. } => {
                self.arp_lanes[0].steps[step].offset = Some(offset);
                self.arp_lanes[0].revision += 1;
            }
            ArpLaneIntent::GateSet { step, gate, .. } => {
                self.arp_lanes[0].steps[step].gate = gate;
                self.arp_lanes[0].revision += 1;
            }
        }
    }
}

impl ProgressListHost for Preview {
    fn progress_list_ui(&self) -> &ProgressListUi {
        &self.progress_list_ui
    }
    fn progress_list_ui_mut(&mut self) -> &mut ProgressListUi {
        &mut self.progress_list_ui
    }
    fn progress_list_model(&self, key: &str) -> Option<&ProgressListModel> {
        self.progress_lists.iter().find(|m| m.key == key)
    }
    fn emit_progress_list(&mut self, intent: ProgressListIntent) {
        self.log.push(format!("{intent:?}"));
        self.progress_lists[0].revision += 1;
    }
}

impl CreateTrackHost for Preview {
    fn create_track_ui(&self) -> &CreateTrackUi {
        &self.create_track_ui
    }
    fn create_track_ui_mut(&mut self) -> &mut CreateTrackUi {
        &mut self.create_track_ui
    }
    fn create_track_model(&self, key: &str) -> Option<&CreateTrackModel> {
        self.create_tracks.iter().find(|m| m.key == key)
    }
    fn emit_create_track(&mut self, intent: CreateTrackIntent) {
        self.log.push(format!("{intent:?}"));
        // Host truth: creation itself is Astra's; the harness records only.
    }
}


impl workspace_ui::param_list::ParamListHost for Preview {
    fn param_list_ui(&self) -> &workspace_ui::param_list::ParamListUi {
        &self.param_list_ui
    }
    fn param_list_ui_mut(&mut self) -> &mut workspace_ui::param_list::ParamListUi {
        &mut self.param_list_ui
    }
    fn param_list_model(&self, key: &str) -> Option<&workspace_ui::param_list::ParamListModel> {
        self.param_lists.iter().find(|m| m.key == key)
    }
    fn emit_param_list(&mut self, intent: workspace_ui::param_list::ParamListIntent) {
        self.log.push(format!("{intent:?}"));
    }
}


impl workspace_ui::compare::CompareHost for Preview {
    fn compare_ui(&self) -> &workspace_ui::compare::CompareUi { &self.compare_ui }
    fn compare_ui_mut(&mut self) -> &mut workspace_ui::compare::CompareUi { &mut self.compare_ui }
    fn compare_model(&self, key: &str) -> Option<&workspace_ui::compare::CompareModel> {
        self.compares.iter().find(|m| m.key == key)
    }
    fn emit_compare(&mut self, intent: workspace_ui::compare::CompareIntent) {
        self.log.push(format!("{intent:?}"));
    }
}


impl workspace_ui::exact_entry::ExactEntryHost for Preview {
    fn exact_entry_ui(&self, key: &str) -> Option<&workspace_ui::exact_entry::ExactEntryUi> {
        self.exact_entry_uis.get(key)
    }
    fn exact_entry_ui_mut(&mut self, key: &str) -> Option<&mut workspace_ui::exact_entry::ExactEntryUi> {
        if self.exact_entries.iter().any(|m| m.key == key) { Some(self.exact_entry_uis.entry(key.to_owned()).or_default()) } else { None }
    }
    fn exact_entry_model(&self, key: &str) -> Option<&workspace_ui::exact_entry::ExactEntryModel> {
        self.exact_entries.iter().find(|m| m.key == key)
    }
    fn emit_exact_entry(&mut self, intent: workspace_ui::exact_entry::ExactEntryIntent) {
        self.log.push(format!("{intent:?}"));
        // UIW107/108 composition: send-gain entries parse host-side and
        // either apply through the send strip path or report exact error.
        if let workspace_ui::exact_entry::ExactEntryIntent::SubmitText { entry, text, .. } = &intent {
            if let Some(send_id) = entry.strip_prefix("ee-gain-") {
                let body = text.trim().trim_end_matches("dB").trim();
                if let Ok(db) = body.parse::<f32>() {
                    let rev = self.send_strips[0].revision;
                    workspace_ui::send_strip::dispatch_send_strip(self, workspace_ui::send_strip::SendStripAction::SetGain {
                        strip: "snd".into(), send_id: send_id.to_owned(), gain_db: db, revision: rev,
                    });
                    // host applies truth
                    if let Some(slot) = self.send_strips[0].sends.iter_mut().find(|sd| sd.send_id == send_id) {
                        slot.gain_db = db;
                    }
                    if let Some(m) = self.exact_entries.iter_mut().find(|m| m.key == *entry) {
                        m.current_text = format!("{:+.1} dB", db);
                        m.parse_error = None;
                        m.revision += 1;
                    }
                } else if let Some(m) = self.exact_entries.iter_mut().find(|m| m.key == *entry) {
                    m.parse_error = Some(format!("not a decibel value: {:?}", text));
                }
            } else if let Some(nk) = entry.strip_prefix("ee-ngain-") {
                let body = text.trim().trim_end_matches("dB").trim();
                if let Ok(db) = body.parse::<f32>() {
                    if let Some(m) = self.narrow_strips.iter_mut().find(|m| m.key == nk) {
                        m.gain_db = db;
                        m.revision += 1;
                    }
                    if let Some(m) = self.exact_entries.iter_mut().find(|m| m.key == *entry) {
                        m.current_text = format!("{:+.1} dB", db);
                        m.parse_error = None;
                        m.revision += 1;
                    }
                } else if let Some(m) = self.exact_entries.iter_mut().find(|m| m.key == *entry) {
                    m.parse_error = Some(format!("not a decibel value: {:?}", text));
                }
            } else if let Some(nk) = entry.strip_prefix("ee-npan-") {
                let body = text.trim().trim_end_matches('%').trim();
                if let Ok(p) = body.parse::<f32>() {
                    if p.abs() <= 100.0 {
                        if let Some(m) = self.narrow_strips.iter_mut().find(|m| m.key == nk) {
                            m.pan = p;
                            m.revision += 1;
                        }
                        if let Some(m) = self.exact_entries.iter_mut().find(|m| m.key == *entry) {
                            m.current_text = format!("{:+.0}%", p);
                            m.parse_error = None;
                            m.revision += 1;
                        }
                    } else if let Some(m) = self.exact_entries.iter_mut().find(|m| m.key == *entry) {
                        m.parse_error = Some("pan out of range ±100%".into());
                    }
                } else if let Some(m) = self.exact_entries.iter_mut().find(|m| m.key == *entry) {
                    m.parse_error = Some(format!("not a pan value: {:?}", text));
                }
            } else if let Some(strip_key) = entry.strip_prefix("ee-stmgain-") {
                let body = text.trim().trim_end_matches("dB").trim();
                if let Ok(db) = body.parse::<f32>() {
                    if let Some(m) = self.strip_meters.iter_mut().find(|m| m.key == strip_key) {
                        m.gain_db = db;
                        m.revision += 1;
                    }
                    if let Some(m) = self.exact_entries.iter_mut().find(|m| m.key == *entry) {
                        m.current_text = format!("{:+.1} dB", db);
                        m.parse_error = None;
                        m.revision += 1;
                    }
                } else if let Some(m) = self.exact_entries.iter_mut().find(|m| m.key == *entry) {
                    m.parse_error = Some(format!("not a decibel value: {:?}", text));
                }
            }
        }
    }
}




impl workspace_ui::send_strip::SendStripHost for Preview {
    fn send_strip_ui(&self) -> &workspace_ui::send_strip::SendStripUi { &self.send_strip_ui }
    fn send_strip_ui_mut(&mut self) -> &mut workspace_ui::send_strip::SendStripUi { &mut self.send_strip_ui }
    fn send_strip_model(&self, key: &str) -> Option<&workspace_ui::send_strip::SendStripModel> {
        self.send_strips.iter().find(|m| m.key == key)
    }
    fn emit_send_strip(&mut self, intent: workspace_ui::send_strip::SendStripIntent) {
        self.log.push(format!("{intent:?}"));
    }
}


impl workspace_ui::route_chooser::RouteChooserHost for Preview {
    fn route_chooser_ui(&self) -> &workspace_ui::route_chooser::RouteChooserUi { &self.route_chooser_ui }
    fn route_chooser_ui_mut(&mut self) -> &mut workspace_ui::route_chooser::RouteChooserUi { &mut self.route_chooser_ui }
    fn route_chooser_model(&self, key: &str) -> Option<&workspace_ui::route_chooser::RouteChooserModel> {
        self.route_choosers.iter().find(|m| m.key == key)
    }
    fn emit_route_chooser(&mut self, intent: workspace_ui::route_chooser::RouteChooserIntent) {
        self.log.push(format!("{intent:?}"));
    }
}

impl workspace_ui::strip_meter::StripMeterHost for Preview {
    fn strip_meter_intent(&mut self, action: workspace_ui::strip_meter::StripMeterAction) {
        use workspace_ui::strip_meter::StripMeterAction as A;
        match action {
            A::ResetOverload { key } => {
                self.strip_intents.push(format!("reset-overload:{key}"));
                if let Some(m) = self.strip_meters.iter_mut().find(|m| m.key == key) {
                    m.overload_latched = [false, false];
                    m.revision += 1;
                }
            }
            A::NudgeGain { key, delta_db } => {
                self.strip_intents.push(format!("nudge:{key}:{delta_db}"));
                if let Some(m) = self.strip_meters.iter_mut().find(|m| m.key == key) {
                    m.gain_db = ((m.gain_db + delta_db) * 10.0).round() / 10.0;
                    m.revision += 1;
                }
            }
            A::CenterPan { key } => {
                self.strip_intents.push(format!("center-pan:{key}"));
                if let Some(m) = self.strip_meters.iter_mut().find(|m| m.key == key) {
                    m.pan = 0.0;
                    m.revision += 1;
                }
            }
        }
    }
}

impl workspace_ui::automation_strip::AutomationStripHost for Preview {
    fn automation_strip_intent(&mut self, action: workspace_ui::automation_strip::AutomationStripAction) {
        use workspace_ui::automation_strip::AutomationStripAction as A;
        match action {
            A::StepValue { key, delta, doc_revision, .. } => {
                if let Some(m) = self.automation_strips.iter_mut().find(|m| m.key == key) {
                    if m.doc_revision != doc_revision {
                        self.automation_intents.push(format!("retired-stale-doc:{key}"));
                        return;
                    }
                    self.automation_intents.push(format!("step:{key}:{delta:.2}"));
                    if let workspace_ui::automation_strip::PlayheadValue::OnPoint { tick, value } = m.playhead.clone() {
                        let nv = (value + delta).clamp(m.min, m.max);
                        m.playhead = workspace_ui::automation_strip::PlayheadValue::OnPoint { tick, value: nv };
                        m.revision += 1;
                    }
                }
            }
            A::InsertOrReplace { key, tick, value, doc_revision, .. } => {
                if let Some(m) = self.automation_strips.iter_mut().find(|m| m.key == key) {
                    if m.doc_revision != doc_revision {
                        self.automation_intents.push(format!("retired-stale-doc:{key}"));
                        return;
                    }
                    self.automation_intents.push(format!("write:{key}@{tick}:{value:.2}"));
                    if let Some(p) = m.points.iter_mut().find(|(pt, _)| *pt == tick) {
                        p.1 = value;
                    } else {
                        m.points.push((tick, value));
                        m.points.sort_by_key(|(pt, _)| *pt);
                    }
                    m.playhead = workspace_ui::automation_strip::PlayheadValue::OnPoint { tick, value };
                    m.revision += 1;
                }
            }
            A::DeletePoint { key, tick, doc_revision, .. } => {
                if let Some(m) = self.automation_strips.iter_mut().find(|m| m.key == key) {
                    if m.doc_revision != doc_revision {
                        self.automation_intents.push(format!("retired-stale-doc:{key}"));
                        return;
                    }
                    self.automation_intents.push(format!("delete-point:{key}@{tick}"));
                    m.points.retain(|(pt, _)| *pt != tick);
                    m.playhead = workspace_ui::automation_strip::PlayheadValue::Interpolated { value: 0.0 };
                    m.revision += 1;
                }
            }
            A::ClearLane { key, doc_revision, .. } => {
                if let Some(m) = self.automation_strips.iter_mut().find(|m| m.key == key) {
                    if m.doc_revision != doc_revision {
                        self.automation_intents.push(format!("retired-stale-doc:{key}"));
                        return;
                    }
                    self.automation_intents.push(format!("clear-lane:{key}"));
                    m.points.clear();
                    m.playhead = workspace_ui::automation_strip::PlayheadValue::Empty;
                    m.revision += 1;
                }
            }
            A::Navigate { key, next, .. } => {
                self.automation_intents.push(format!("nav:{key}:{}", if next { "next" } else { "prev" }));
                if let Some(m) = self.automation_strips.iter_mut().find(|m| m.key == key) {
                    let ticks: Vec<u64> = m.points.iter().map(|(pt, _)| *pt).collect();
                    let cur = m.focused_tick.unwrap_or(m.playhead_tick);
                    let target = if next {
                        ticks.iter().copied().filter(|t| *t > cur).min()
                    } else {
                        ticks.iter().copied().filter(|t| *t < cur).max()
                    };
                    if let Some(tick) = target {
                        m.focused_tick = Some(tick);
                        if let Some((_, v)) = m.points.iter().find(|(pt, _)| *pt == tick) {
                            m.playhead = workspace_ui::automation_strip::PlayheadValue::OnPoint { tick, value: *v };
                            m.playhead_tick = tick;
                        }
                        m.revision += 1;
                    }
                }
            }
        }
    }
}

impl workspace_ui::recovery_review::RecoveryReviewHost for Preview {
    fn recovery_review_ui(&self) -> &workspace_ui::recovery_review::RecoveryReviewUi { &self.recovery_review_ui }
    fn recovery_review_ui_mut(&mut self) -> &mut workspace_ui::recovery_review::RecoveryReviewUi { &mut self.recovery_review_ui }
    fn recovery_review_intent(&mut self, action: workspace_ui::recovery_review::RecoveryAction) {
        use workspace_ui::recovery_review::RecoveryAction as A;
        match &action {
            A::OpenCopy { key, row_id, revision } | A::Locate { key, row_id, revision } | A::KeepOriginal { key, row_id, revision } => {
                // Retire confirmation on project/revision swap (UIW224):
                // intents carrying a stale revision are refused, never applied.
                if let Some(m) = self.recovery_reviews.iter().find(|m| m.key == *key) {
                    if m.revision != *revision {
                        self.recovery_intents.push(format!("retired-stale:{row_id}"));
                        return;
                    }
                }
                let tag = match &action {
                    A::OpenCopy { .. } => "open-copy",
                    A::Locate { .. } => "locate",
                    A::KeepOriginal { .. } => "keep-original",
                    A::Rescan { .. } | A::Cancel { .. } => unreachable!(),
                };
                self.recovery_intents.push(format!("{tag}:{row_id}"));
            }
            A::Rescan { key, revision } | A::Cancel { key, revision } => {
                let is_rescan = matches!(&action, A::Rescan { .. });
                if let Some(m) = self.recovery_reviews.iter_mut().find(|m| m.key == *key) {
                    if m.revision != *revision {
                        self.recovery_intents.push("retired-stale:scan".to_owned());
                        return;
                    }
                    if is_rescan {
                        self.recovery_intents.push("rescan".to_owned());
                        m.busy = true;
                    } else {
                        self.recovery_intents.push("cancel-scan".to_owned());
                        m.busy = false;
                    }
                    m.revision += 1;
                }
            }
        }
    }
}

impl workspace_ui::strip_meter::NarrowStripHost for Preview {
    fn narrow_strip_intent(&mut self, action: workspace_ui::strip_meter::NarrowStripAction) {
        use workspace_ui::strip_meter::NarrowStripAction as A;
        match action {
            A::ResetClip { key, revision } => {
                // Revision retirement: stale intent refused (UIW239).
                if let Some(m) = self.narrow_strips.iter_mut().find(|m| m.key == key) {
                    if m.revision != revision {
                        self.narrow_intents.push(format!("retired-stale:{key}"));
                        return;
                    }
                    self.narrow_intents.push(format!("reset-clip:{key}"));
                    m.clipped = [false, false];
                    m.revision += 1;
                }
            }
        }
    }
}

impl workspace_ui::native_part::NativePartHost for Preview {
    fn native_part_intent(&mut self, action: workspace_ui::native_part::NativePartAction) {
        use workspace_ui::native_part::NativePartAction as A;
        let (kind, key, revision) = match &action {
            A::Print { key, revision } => ("print", key, revision),
            A::Restore { key, revision } => ("restore", key, revision),
            A::ApplyDraft { key, revision } => ("apply-draft", key, revision),
            A::DiscardDraft { key, revision } => ("discard-draft", key, revision),
        };
        let key = key.clone();
        let revision = *revision;
        if let Some(m) = self.native_parts.iter_mut().find(|m| m.key == key) {
            if m.revision != revision {
                self.native_part_intents.push(format!("retired-stale:{key}"));
                return;
            }
            self.native_part_intents.push(format!("{kind}:{key}"));
            match kind {
                "print" => { m.print = workspace_ui::native_part::PrintState::Busy; }
                "restore" => { m.identity = workspace_ui::native_part::PartIdentity::Editable; }
                "apply-draft" | "discard-draft" => { m.draft = None; }
                _ => {}
            }
            m.revision += 1;
        }
    }
}

impl workspace_ui::strip_meter::GroupPrecisionHost for Preview {
    fn group_precision_intent(&mut self, action: workspace_ui::strip_meter::GroupPrecisionAction) {
        use workspace_ui::strip_meter::GroupPrecisionAction as A;
        let (_kind, key, revision) = match &action {
            A::RelativeGainDelta { key, revision, .. } => ("rel-gain", key.clone(), *revision),
            A::AbsoluteGainSet { key, revision, .. } => ("abs-gain", key.clone(), *revision),
            A::PanDelta { key, revision, .. } => ("pan-delta", key.clone(), *revision),
            A::ExtendRange { key, revision, anchor, dir } => {
                let (key, revision, anchor, dir) = (key.clone(), *revision, anchor.clone(), *dir);
                if let Some(m) = self.group_precision.iter_mut().find(|m| m.key == key) {
                    if m.revision != revision {
                        self.group_precision_intents.push(format!("retired-stale:{key}"));
                        return;
                    }
                    // 268: anchor preservation is host truth — record it exactly.
                    self.group_precision_intents.push(format!("extend:{key}:anchor={anchor}:dir={dir}"));
                    m.revision += 1;
                }
                return;
            }
            A::RevealOffScreen { key, revision } => ("reveal", key.clone(), *revision),
        };
        if let Some(m) = self.group_precision.iter_mut().find(|m| m.key == key) {
            if m.revision != revision {
                self.group_precision_intents.push(format!("retired-stale:{key}"));
                return;
            }
            match &action {
                A::RelativeGainDelta { delta_db, .. } => {
                    let delta_db = *delta_db;
                    self.group_precision_intents.push(format!("rel-gain:{key}:{delta_db:+.1}"));
                    let (minb, maxb) = (m.min_db, m.max_db);
                    for mem in m.members.iter_mut() {
                        if !mem.frozen_source {
                            mem.gain_db = (mem.gain_db + delta_db).clamp(minb, maxb);
                        }
                    }
                }
                A::AbsoluteGainSet { value_db, .. } => {
                    self.group_precision_intents.push(format!("abs-gain:{key}:{value_db:+.1}"));
                    for mem in m.members.iter_mut() {
                        if !mem.frozen_source { mem.gain_db = *value_db; }
                    }
                }
                A::PanDelta { delta_percent, .. } => {
                    let dp = *delta_percent;
                    self.group_precision_intents.push(format!("pan-delta:{key}:{dp:+.0}"));
                    for mem in m.members.iter_mut() {
                        if !mem.frozen_source { mem.pan = (mem.pan + dp).clamp(-100.0, 100.0); }
                    }
                }
                A::RevealOffScreen { .. } => {
                    self.group_precision_intents.push(format!("reveal:{key}"));
                    for mem in m.members.iter_mut() { mem.off_screen = false; }
                }
                _ => {}
            }
            m.revision += 1;
        }
    }
}

impl workspace_ui::export_issues::ExportReportHost for Preview {
    fn export_report_intent(&mut self, action: workspace_ui::export_issues::ExportReportAction) {
        use workspace_ui::export_issues::ExportReportAction as A;
        match action {
            A::NavigateToTrack { report, stem, track_index, job, revision } => {
                let m = &self.export_report;
                if m.revision != revision || m.job != job {
                    self.export_report_intents.push(format!("retired-stale:{stem}"));
                    return;
                }
                self.export_report_intents.push(format!("navigate:{stem}:track={track_index}:job={job}"));
                self.export_report_selection = Some(stem);
                let _ = report;
                self.export_report.revision += 1;
            }
        }
    }
}

impl workspace_ui::transform_preview::TransformPreviewHost for Preview {
    fn transform_intent(&mut self, action: workspace_ui::transform_preview::TransformAction) {
        use workspace_ui::transform_preview::TransformAction as A;
        let (tag, key, revision) = match &action {
            A::Apply { key, revision } => ("apply", key, revision),
            A::Cancel { key, revision } => ("cancel", key, revision),
        };
        if let Some(m) = self.notes_transforms.iter_mut().find(|m| m.key == *key) {
            if m.revision != *revision {
                self.transform_intents.push(format!("retired-stale:{key}"));
                return;
            }
            self.transform_intents.push(format!("{tag}:{key}"));
            m.enabled = false;
            m.revision += 1;
        }
    }
}

impl workspace_ui::transport_header::TransportHeaderHost for Preview {
    fn transport_intent(&mut self, action: workspace_ui::transport_header::TransportAction) {
        use workspace_ui::transport_header::TransportAction as A;
        let (tag, key, session, revision) = match &action {
            A::Stop { key, session, revision } => ("stop", key, *session, *revision),
            A::CommitTake { key, session, revision } => ("commit", key, *session, *revision),
            A::DiscardTake { key, session, revision } => ("discard", key, *session, *revision),
        };
        if let Some(m) = self.transports.iter_mut().find(|m| m.key == *key) {
            // stale change-of-session refusal — session mismatch retires.
            if m.session != session || m.revision != revision {
                self.transport_intents.push(format!("retired-stale:{key}"));
                return;
            }
            self.transport_intents.push(format!("{tag}:{key}"));
            match tag {
                "stop" => { m.clock = workspace_ui::transport_header::ClockState::Stopped; }
                "commit" | "discard" => { m.record = workspace_ui::transport_header::RecordState::Unarmed; }
                _ => {}
            }
            m.revision += 1;
        }
    }
}

impl workspace_ui::portability_collect::PortabilityHost for Preview {
    fn portability_intent(&mut self, action: workspace_ui::portability_collect::PortabilityAction) {
        use workspace_ui::portability_collect::{PortabilityAction as A, CollectState};
        let (tag, key, session, revision) = match &action {
            A::ChooseDestination { key, session, revision } => ("choosedest", key, *session, *revision),
            A::Retry { key, session, revision } => ("retry", key, *session, *revision),
            A::Cancel { key, session, revision } => ("cancel", key, *session, *revision),
            A::RevealOriginal { key, item, session, revision } => {
                if let Some(m) = self.portabilities.iter_mut().find(|m| m.key == *key) {
                    if m.session != *session || m.revision != *revision {
                        self.portability_intents.push(format!("retired-stale:{key}"));
                    } else {
                        self.portability_intents.push(format!("reveal:{key}:{item}"));
                        m.revision += 1;
                    }
                }
                return;
            }
            A::ConfirmCopyOnly { key, session, revision } => ("copyonly", key, *session, *revision),
            A::PublishAdopt { key, session, revision } => ("publish", key, *session, *revision),
            A::ConfirmDirtyPublish { key, session, revision } => ("dirtyconfirm", key, *session, *revision),
        };
        if let Some(m) = self.portabilities.iter_mut().find(|m| m.key == *key) {
            if m.session != session || m.revision != revision {
                self.portability_intents.push(format!("retired-stale:{key}"));
                return;
            }
            self.portability_intents.push(format!("{tag}:{key}"));
            match tag {
                "choosedest" => { m.dest_path = Some("/collect/new".into()); m.collect = CollectState::DestinationChosen; }
                "retry" => { m.collect = CollectState::Copying { done: 0, total: m.items.len() as u32 }; }
                "cancel" => { m.collect = CollectState::Cancelled; }
                "copyonly" => { m.copy_only_confirmed = true; }
                "publish" => {
                    m.collect = CollectState::Published;
                    for it in m.items.iter_mut() { if it.verified_copy { it.adopted = true; } }
                }
                "dirtyconfirm" => { m.dirty_confirm_given = true; }
                _ => {}
            }
            m.revision += 1;
        }
    }
}

impl workspace_ui::automation_precision::AutomationPrecisionHost for Preview {
    fn automation_precision_intent(&mut self, action: workspace_ui::automation_precision::AutomationPrecisionAction) {
        use workspace_ui::automation_precision::AutomationPrecisionAction as A;
        let (tag, key, session, revision, text) = match &action {
            A::SubmitText { key, session, revision, text, .. } => ("submit", key.clone(), *session, *revision, text.clone()),
            A::Reset { key, session, revision, .. } => ("reset", key.clone(), *session, *revision, String::new()),
        };
        if let Some(m) = self.precisions.iter_mut().find(|m| m.key == key) {
            if m.session != session || m.revision != revision {
                self.precision_intents.push(format!("retired-stale:{key}"));
                return;
            }
            self.precision_intents.push(format!("{tag}:{key}:{text}"));
            if tag == "submit" {
                // host parses signed/plain unit input, enforces exact bounds —
                // refused writes never move the value.
                if let Ok(v) = workspace_ui::automation_precision::parse_within_bounds(m.kind, &text, m.min, m.max) {
                    m.current_value = Some(v);
                    m.pending_text = None;
                } else {
                    self.precision_intents.push(format!("refused:{key}"));
                }
            } else if let Some(d) = m.default_value {
                m.current_value = Some(d);
            }
            m.revision += 1;
        }
    }
}

impl workspace_ui::stereo_report::StereoReportHost for Preview {
    fn stereo_report_intent(&mut self, action: workspace_ui::stereo_report::StereoReportAction) {
        use workspace_ui::stereo_report::StereoReportAction as A;
        match action {
            A::Inspect { key, track_id, track_index, snapshot, session, revision } => {
                if let Some(m) = self.stereo_reports.iter_mut().find(|m| m.key == key) {
                    if m.session != session || m.revision != revision {
                        self.stereo_report_intents.push(format!("retired-stale:{key}"));
                        return;
                    }
                    if m.snapshot != snapshot {
                        self.stereo_report_intents.push(format!("retired-snapshot:{key}"));
                        return;
                    }
                    // 358: index validated against stable id — mismatch refuses.
                    let valid = m.stems.iter().any(|st| st.track_id == track_id && st.track_index == track_index);
                    if !valid {
                        self.stereo_report_intents.push(format!("refused-index:{key}:{track_id}"));
                        return;
                    }
                    self.stereo_report_intents.push(format!("inspect:{key}:{track_id}"));
                    m.revision += 1;
                }
            }
            A::Page { key, page, session, revision } => {
                if let Some(m) = self.stereo_reports.iter_mut().find(|m| m.key == key) {
                    if m.session != session || m.revision != revision {
                        self.stereo_report_intents.push(format!("retired-stale:{key}"));
                        return;
                    }
                    self.stereo_report_intents.push(format!("page:{key}:{page}"));
                    m.page = page;
                    m.revision += 1;
                }
            }
        }
    }
}

impl workspace_ui::notes_toolbar::NotesToolbarHost for Preview {
    fn notes_toolbar_intent(&mut self, action: workspace_ui::notes_toolbar::NotesToolbarAction) {
        use workspace_ui::notes_toolbar::NotesToolbarAction as A;
        let (tag, key, session, revision) = match &action {
            A::SubmitEntry { key, session, revision, .. } => ("submit".to_owned(), key.clone(), *session, *revision),
            A::Cancel { key, session, revision } => ("cancel".to_owned(), key.clone(), *session, *revision),
            A::Reset { key, param, session, revision } => {
                (format!("reset-{}", param.name().replace(' ', "-")), key.clone(), *session, *revision)
            }
        };
        if let Some(m) = self.notes_toolbars.iter_mut().find(|m| m.key == key) {
            if m.session != session || m.revision != revision {
                self.notes_toolbar_intents.push(format!("retired-stale:{key}"));
                return;
            }
            self.notes_toolbar_intents.push(format!("{tag}:{key}"));
            m.revision += 1;
        }
    }
}

impl workspace_ui::matrix_ext::MatrixExtHost for Preview {
    fn matrix_ext_intent(&mut self, action: workspace_ui::matrix_ext::MatrixExtAction) {
        use workspace_ui::matrix_ext::MatrixExtAction as A;
        match action {
            A::DismissFeedback { key, session, revision } => {
                if let Some(m) = self.matrix_exts.iter_mut().find(|m| m.key == key) {
                    if m.session != session || m.revision != revision {
                        self.matrix_ext_intents.push(format!("retired-stale:{key}"));
                        return;
                    }
                    self.matrix_ext_intents.push(format!("dismiss:{key}"));
                    m.feedback = None;
                    m.revision += 1;
                }
            }
        }
    }
}
