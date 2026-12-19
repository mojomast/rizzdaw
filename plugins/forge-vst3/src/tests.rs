use super::*;
use rizz_core::{ConstantTempoMap, DeviceId, TempoBpm, TrackId};
use rizz_dsp::forge::recipes;
use rizz_engine::{
    forge_live::ControlHook,
    forge_node::{ForgeNode, LiveEvent, LiveGate},
    forge_patch::{RecipeBanks, table_references},
};
use sha2::{Digest, Sha256};
use std::cell::{Cell, RefCell};
use std::mem::zeroed;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

#[global_allocator]
static ALLOC: rizz_engine::alloc_guard::CountingAllocator =
    rizz_engine::alloc_guard::CountingAllocator;

fn instance_from_factory(factory: ComPtr<IPluginFactory>) -> ComPtr<IComponent> {
    unsafe {
        let mut info: PClassInfo = zeroed();
        assert_eq!(factory.getClassInfo(0, &mut info), kResultOk);
        let mut raw = null_mut();
        assert_eq!(
            factory.createInstance(info.cid.as_ptr(), IComponent_iid.as_ptr(), &mut raw),
            kResultOk
        );
        let component = ComPtr::<IComponent>::from_raw(raw.cast()).unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        component
    }
}

fn instance() -> ComPtr<IComponent> {
    unsafe { instance_from_factory(ComPtr::from_raw(GetPluginFactory()).unwrap()) }
}

fn bus(channels: &mut [*mut f32; 2]) -> AudioBusBuffers {
    AudioBusBuffers {
        numChannels: 2,
        silenceFlags: 0,
        __field0: AudioBusBuffers__type0 {
            channelBuffers32: channels.as_mut_ptr(),
        },
    }
}

fn states_and_flags_to_ffi(flags: ProcessContext_::StatesAndFlags) -> u32 {
    #[cfg(target_os = "windows")]
    {
        flags as u32
    }
    #[cfg(not(target_os = "windows"))]
    {
        flags
    }
}

fn process_mode_to_ffi(mode: ProcessModes) -> i32 {
    #[cfg(target_os = "windows")]
    {
        mode
    }
    #[cfg(not(target_os = "windows"))]
    {
        mode as i32
    }
}

fn prepare_custom(
    c: &ComPtr<IComponent>,
    p: &ComPtr<IAudioProcessor>,
    frames: i32,
    sample_rate: f64,
    mode: ProcessModes,
) {
    unsafe {
        let mut setup = ProcessSetup {
            processMode: process_mode_to_ffi(mode),
            symbolicSampleSize: FLOAT,
            maxSamplesPerBlock: frames,
            sampleRate: sample_rate,
        };
        assert_eq!(p.setupProcessing(&mut setup), kResultOk);
        assert_eq!(c.setActive(1), kResultOk);
        assert_eq!(p.setProcessing(1), kResultOk);
    }
}

fn prepare(c: &ComPtr<IComponent>, p: &ComPtr<IAudioProcessor>, frames: i32) {
    prepare_custom(c, p, frames, 48000., ProcessModes_::kRealtime);
}

struct Events(Vec<Event>);
impl Class for Events {
    type Interfaces = (IEventList,);
}
impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> i32 {
        self.0.len() as i32
    }
    unsafe fn getEvent(&self, i: i32, e: *mut Event) -> tresult {
        let Some(event) = self.0.get(i as usize) else {
            return kResultFalse;
        };
        unsafe { e.write(*event) };
        kResultOk
    }
    unsafe fn addEvent(&self, _: *mut Event) -> tresult {
        kNotImplemented
    }
}

#[derive(Default)]
struct RecordingComponentHandler(RefCell<Vec<(u8, ParamID, f64)>>);

impl Class for RecordingComponentHandler {
    type Interfaces = (IComponentHandler,);
}

impl IComponentHandlerTrait for RecordingComponentHandler {
    unsafe fn beginEdit(&self, id: ParamID) -> tresult {
        self.0.borrow_mut().push((0, id, 0.));
        kResultOk
    }
    unsafe fn performEdit(&self, id: ParamID, value: f64) -> tresult {
        self.0.borrow_mut().push((1, id, value));
        kResultOk
    }
    unsafe fn endEdit(&self, id: ParamID) -> tresult {
        self.0.borrow_mut().push((2, id, 0.));
        kResultOk
    }
    unsafe fn restartComponent(&self, flags: i32) -> tresult {
        self.0.borrow_mut().push((3, 0, flags as f64));
        kResultOk
    }
}

type ResizeRequest = (usize, i32, i32, i32, i32);

#[derive(Default)]
struct RecordingPlugFrame {
    requests: RefCell<Vec<ResizeRequest>>,
    acknowledge: Cell<bool>,
    skip_when_size_matches: Cell<bool>,
    registered_events: RefCell<Vec<(usize, i32)>>,
    unregistered_events: RefCell<Vec<usize>>,
    registered_timers: RefCell<Vec<(usize, u64)>>,
    unregistered_timers: RefCell<Vec<usize>>,
}

impl Class for RecordingPlugFrame {
    type Interfaces = (IPlugFrame, Linux::IRunLoop);
}

impl IPlugFrameTrait for RecordingPlugFrame {
    unsafe fn resizeView(&self, view: *mut IPlugView, new_size: *mut ViewRect) -> tresult {
        if view.is_null() || new_size.is_null() {
            return kInvalidArgument;
        }
        let rect = unsafe { *new_size };
        self.requests.borrow_mut().push((
            view as usize,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
        ));
        let Some(view) = (unsafe { ComRef::from_raw(view) }) else {
            return kResultFalse;
        };
        if self.skip_when_size_matches.get() {
            let mut current: ViewRect = unsafe { zeroed() };
            if unsafe { view.getSize(&mut current) } == kResultOk
                && current.right.saturating_sub(current.left)
                    == rect.right.saturating_sub(rect.left)
                && current.bottom.saturating_sub(current.top)
                    == rect.bottom.saturating_sub(rect.top)
            {
                return kResultOk;
            }
        }
        if !self.acknowledge.get() {
            return kResultOk;
        }
        unsafe { view.onSize(new_size) }
    }
}

impl Linux::IRunLoopTrait for RecordingPlugFrame {
    unsafe fn registerEventHandler(
        &self,
        handler: *mut Linux::IEventHandler,
        fd: Linux::FileDescriptor,
    ) -> tresult {
        if handler.is_null() || fd < 0 {
            return kInvalidArgument;
        }
        self.registered_events
            .borrow_mut()
            .push((handler as usize, fd));
        kResultOk
    }

    unsafe fn unregisterEventHandler(&self, handler: *mut Linux::IEventHandler) -> tresult {
        if handler.is_null() {
            return kInvalidArgument;
        }
        self.unregistered_events.borrow_mut().push(handler as usize);
        kResultOk
    }

    unsafe fn registerTimer(
        &self,
        handler: *mut Linux::ITimerHandler,
        milliseconds: Linux::TimerInterval,
    ) -> tresult {
        if handler.is_null() || milliseconds == 0 {
            return kInvalidArgument;
        }
        self.registered_timers
            .borrow_mut()
            .push((handler as usize, milliseconds));
        kResultOk
    }

    unsafe fn unregisterTimer(&self, handler: *mut Linux::ITimerHandler) -> tresult {
        if handler.is_null() {
            return kInvalidArgument;
        }
        self.unregistered_timers.borrow_mut().push(handler as usize);
        kResultOk
    }
}

#[test]
fn editor_binding_forwards_osc1_pos_gestures_to_host_handler() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        let descriptor = DESCRIPTORS[index];
        assert_eq!(descriptor.key, "osc1.pos");
        assert_eq!(
            (descriptor.min, descriptor.max, descriptor.default),
            (0., 1., 0.)
        );
        let plain = edit.normalizedParamToPlain(ID_OSC1_POS, 0.62);
        assert!((plain - 0.62).abs() < 1e-12);
        assert!((edit.plainParamToNormalized(ID_OSC1_POS, plain) - 0.62).abs() < 1e-12);
        assert_eq!(plugin.host_begin_edit(PARAM_COUNT), kInvalidArgument);
        assert_eq!(plugin.host_perform_edit(PROGRAM, 0.), kInvalidArgument);
        assert_eq!(plugin.host_begin_edit(index), kResultOk);
        assert_eq!(plugin.host_perform_edit(index, 0.62), kResultOk);
        assert_eq!(plugin.host_end_edit(index), kResultOk);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            &[
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.62),
                (2, ID_OSC1_POS, 0.)
            ]
        );
        assert_eq!(plugin.value(index), 0.62);

        recorder.0.borrow_mut().clear();
        assert_eq!(edit.setComponentHandler(null_mut()), kResultOk);
        assert_eq!(plugin.host_perform_edit(index, 0.5), kResultFalse);
        assert_eq!(plugin.value(index), 0.5);
        assert!(recorder.0.borrow().is_empty());
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

fn recording_editor(plugin: &ComWrapper<Plugin>) -> ComWrapper<editor::EditorView> {
    let view = ComWrapper::new(editor::EditorView::new(
        plugin.editor_scalar_adapter(),
        plugin.output_peak_meter.clone(),
        plugin.output_peak_revision.clone(),
    ));
    if let Some(ptr) = view.to_com_ptr::<IPlugView>() {
        view.set_view_ptr(ptr.as_ptr());
    }
    let event_handler = view.to_com_ptr::<Linux::IEventHandler>();
    let timer_handler = view.to_com_ptr::<Linux::ITimerHandler>();
    view.set_runloop_handler_ptrs(
        event_handler
            .as_ref()
            .map_or(null_mut(), |ptr| ptr.as_ptr()),
        timer_handler
            .as_ref()
            .map_or(null_mut(), |ptr| ptr.as_ptr()),
    );
    view
}

fn editor_platform() -> FIDString {
    #[cfg(target_os = "windows")]
    {
        kPlatformTypeHWND
    }
    #[cfg(target_os = "macos")]
    {
        kPlatformTypeNSView
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        kPlatformTypeX11EmbedWindowID
    }
}

struct PluginRig {
    plugin: ComWrapper<Plugin>,
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    recorder: ComWrapper<RecordingComponentHandler>,
}

fn plugin_rig(frames: i32) -> PluginRig {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, frames);
        PluginRig {
            plugin,
            component,
            processor,
            recorder,
        }
    }
}

impl PluginRig {
    fn render_note_bits(&self) -> (Vec<u32>, Vec<u32>) {
        let events = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        stereo_bits(&process(&self.processor, events.as_ptr(), 64))
    }

    fn shutdown(&self) {
        unsafe {
            let _ = self.processor.setProcessing(0);
            assert_eq!(self.component.setActive(0), kResultOk);
            assert_eq!(self.plugin.terminate(), kResultOk);
        }
    }
}

fn process_note_partitioned_bits(
    processor: &ComPtr<IAudioProcessor>,
    partitions: &[i32],
) -> (Vec<u32>, Vec<u32>) {
    let events = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
        .to_com_ptr::<IEventList>()
        .unwrap();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for (block, frames) in partitions.iter().enumerate() {
        let input = if block == 0 {
            events.as_ptr()
        } else {
            null_mut()
        };
        let (block_left, block_right) = process(processor, input, *frames);
        left.extend(block_left);
        right.extend(block_right);
    }
    stereo_bits(&(left, right))
}

fn scalar_gesture_events(
    recorder: &ComWrapper<RecordingComponentHandler>,
) -> Vec<(u8, ParamID, f64)> {
    recorder
        .0
        .borrow()
        .iter()
        .filter(|(_, id, _)| *id == ID_OSC1_POS)
        .copied()
        .collect()
}

fn assert_one_balanced_osc1_gesture(
    recorder: &ComWrapper<RecordingComponentHandler>,
    expected_perform: f64,
) {
    let events = scalar_gesture_events(recorder);
    assert_eq!(events.first().map(|(kind, _, _)| *kind), Some(0));
    assert_eq!(events.last().map(|(kind, _, _)| *kind), Some(2));
    assert_eq!(
        events.iter().filter(|(kind, _, _)| *kind == 0).count(),
        1,
        "stale host races must not duplicate beginEdit: {events:?}"
    );
    assert_eq!(
        events.iter().filter(|(kind, _, _)| *kind == 2).count(),
        1,
        "stale host races must close exactly one host gesture: {events:?}"
    );
    assert_eq!(
        events.iter().filter(|(kind, _, _)| *kind == 1).count(),
        1,
        "the original automated drag must have exactly one pre-race performEdit: {events:?}"
    );
    assert_eq!(
        events
            .iter()
            .filter(|(kind, _, _)| *kind == 1)
            .map(|(_, _, value)| *value)
            .collect::<Vec<_>>(),
        [expected_perform],
        "no stale post-race writeback may be emitted: {events:?}"
    );
}

fn native_test_parent() -> native_view::NativeWindow {
    native_view::NativeWindow::create_test_parent(640, 360)
        .expect("native editor lifecycle tests require a display/window system")
}

fn native_window_test_guard() -> std::sync::MutexGuard<'static, ()> {
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
    SERIAL.lock().unwrap_or_else(|error| error.into_inner())
}

#[cfg(target_os = "linux")]
struct PrivateXvfb {
    server: std::process::Child,
    atom_primer: std::process::Child,
    display: String,
    auth_file: std::path::PathBuf,
}

#[cfg(target_os = "linux")]
impl PrivateXvfb {
    fn start() -> Option<Self> {
        for server_number in 120..200 {
            let display = format!(":{server_number}");
            let lock = std::path::PathBuf::from(format!("/tmp/.X{server_number}-lock"));
            let socket = std::path::PathBuf::from(format!("/tmp/.X11-unix/X{server_number}"));
            if lock.exists() || socket.exists() {
                continue;
            }
            let auth_file = Self::create_authority_file(server_number)?;
            let mut server = match std::process::Command::new("Xvfb")
                .arg(&display)
                .args(["-screen", "0", "1280x1024x24", "-nolisten", "tcp"])
                .arg("-auth")
                .arg(&auth_file)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                Ok(child) => child,
                Err(_) => {
                    let _ = std::fs::remove_file(auth_file);
                    return None;
                }
            };
            let mut ready = false;
            for _ in 0..200 {
                if socket.exists()
                    && std::process::Command::new("xset")
                        .arg("q")
                        .env("DISPLAY", &display)
                        .env("XAUTHORITY", &auth_file)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .is_ok_and(|status| status.success())
                {
                    ready = true;
                    break;
                }
                match server.try_wait() {
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
            if ready
                && let Some(atom_primer) =
                    Self::spawn_atom_primer(&display, server_number, &auth_file)
            {
                return Some(Self {
                    server,
                    atom_primer,
                    display,
                    auth_file,
                });
            }
            let _ = server.kill();
            let _ = server.wait();
            let _ = std::fs::remove_file(auth_file);
        }
        None
    }

    fn create_authority_file(server_number: i32) -> Option<std::path::PathBuf> {
        use std::os::unix::fs::OpenOptionsExt;

        let auth_file = std::env::temp_dir().join(format!(
            "forge-xvfb-auth-{}-{server_number}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&auth_file);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&auth_file)
            .ok()?;
        use std::io::{Read as _, Write as _};
        let mut random = [0_u8; 16];
        if std::fs::File::open("/dev/urandom")
            .and_then(|mut file| file.read_exact(&mut random))
            .is_err()
        {
            let _ = std::fs::remove_file(&auth_file);
            return None;
        }
        let cookie = random
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let spawned = std::process::Command::new("xauth")
            .arg("-f")
            .arg(&auth_file)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        let Ok(mut child) = spawned else {
            let _ = std::fs::remove_file(&auth_file);
            return None;
        };
        let write_result = child
            .stdin
            .take()
            .map(|mut stdin| writeln!(stdin, "add :{server_number} . {cookie}"));
        if !matches!(write_result, Some(Ok(()))) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&auth_file);
            return None;
        }
        let Ok(status) = child.wait() else {
            let _ = std::fs::remove_file(&auth_file);
            return None;
        };
        if status.success() {
            Some(auth_file)
        } else {
            let _ = std::fs::remove_file(&auth_file);
            None
        }
    }

    fn spawn_atom_primer(
        display: &str,
        server_number: i32,
        auth_file: &std::path::Path,
    ) -> Option<std::process::Child> {
        const SCRIPT: &str = r#"
import ctypes
import pathlib
import sys
import time

lib = ctypes.CDLL('libX11.so')
lib.XOpenDisplay.argtypes = [ctypes.c_char_p]
lib.XOpenDisplay.restype = ctypes.c_void_p
lib.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
lib.XInternAtom.restype = ctypes.c_ulong
lib.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
display = lib.XOpenDisplay(sys.argv[1].encode())
if not display:
    raise SystemExit(2)
atoms = [
    'WM_STATE', 'WM_PROTOCOLS', 'WM_TAKE_FOCUS', 'WM_DELETE_WINDOW',
    '_NET_WM_PING', '_NET_WM_WINDOW_TYPE', '_NET_WM_WINDOW_TYPE_NORMAL',
    '_NET_WM_WINDOW_TYPE_DIALOG', '_NET_WM_WINDOW_TYPE_UTILITY',
    '_NET_WM_WINDOW_TYPE_COMBO', '_NET_WM_WINDOW_TYPE_TOOLTIP',
    '_NET_WM_STATE', '_NET_WM_STATE_HIDDEN', '_NET_WM_STATE_FULLSCREEN',
    '_NET_WM_STATE_MAXIMIZED_HORZ', '_NET_WM_STATE_MAXIMIZED_VERT',
    '_NET_WM_ALLOWED_ACTIONS', '_NET_WM_MOVERESIZE', '_NET_FRAME_EXTENTS',
    '_NET_WORKAREA', '_MOTIF_WM_HINTS', '_WIN_HINTS', 'KWM_WIN_DECORATION',
    '_KDE_NET_WM_WINDOW_TYPE_OVERRIDE',
]
for atom in atoms:
    lib.XInternAtom(display, atom.encode(), 0)
lib.XSync(display, 0)
pathlib.Path(sys.argv[2]).write_text('ready')
while True:
    time.sleep(3600)
"#;
        let ready_file = std::env::temp_dir().join(format!(
            "forge-xvfb-atom-primer-{}-{server_number}",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&ready_file);
        let mut primer = std::process::Command::new("python3")
            .arg("-c")
            .arg(SCRIPT)
            .arg(display)
            .arg(&ready_file)
            .env("XAUTHORITY", auth_file)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .ok()?;
        for _ in 0..200 {
            if ready_file.exists() {
                let _ = std::fs::remove_file(&ready_file);
                return Some(primer);
            }
            match primer.try_wait() {
                Ok(Some(_)) | Err(_) => break,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        let _ = primer.kill();
        let _ = primer.wait();
        let _ = std::fs::remove_file(&ready_file);
        None
    }
}

#[cfg(target_os = "linux")]
impl Drop for PrivateXvfb {
    fn drop(&mut self) {
        let _ = self.atom_primer.kill();
        let _ = self.atom_primer.wait();
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = std::fs::remove_file(&self.auth_file);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn private_xvfb_requires_authority() {
    let _native_window_serial = native_window_test_guard();
    let Some(xvfb) = PrivateXvfb::start() else {
        eprintln!("skipping private Xvfb authority probe: Xvfb/xauth is unavailable");
        return;
    };
    let unauthorized = std::process::Command::new("xset")
        .arg("q")
        .env("DISPLAY", &xvfb.display)
        .env_remove("XAUTHORITY")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("run unauthorized xset probe");
    assert!(
        !unauthorized.success(),
        "private validation display accepted an unauthenticated local client"
    );
    let authorized = std::process::Command::new("xset")
        .arg("q")
        .env("DISPLAY", &xvfb.display)
        .env("XAUTHORITY", &xvfb.auth_file)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("run authorized xset probe");
    assert!(
        authorized.success(),
        "private validation display rejected its generated authority file"
    );
}

#[test]
fn editor_osc1_position_view_consumer_uses_shared_geometry_text_and_accessibility() {
    use rizz_vm::forge::control::{
        LogicalPoint, LogicalRect, OSC1_POSITION_KEY, OSC1_POSITION_PREFERRED_SIZE,
        ScalarGestureVisualState, osc1_position_hit, osc1_position_view,
    };

    let plugin = ComWrapper::new(Plugin::new());
    let adapter = plugin.editor_scalar_adapter();
    let (snapshot, revision) = adapter
        .lock()
        .unwrap()
        .osc1_position_snapshot()
        .expect("osc1.pos snapshot");
    assert_eq!(revision, 0);
    let bounds = LogicalRect::new(
        0.,
        0.,
        OSC1_POSITION_PREFERRED_SIZE.width,
        OSC1_POSITION_PREFERRED_SIZE.height,
    );
    let view = osc1_position_view(bounds, &snapshot, true, ScalarGestureVisualState::Idle)
        .expect("shared osc1 position view");
    assert_eq!(view.key, OSC1_POSITION_KEY);
    assert_eq!(view.normalized, 0.5);
    assert_eq!(view.text.caption, "Position");
    assert_eq!(view.text.value, "0.500");
    assert_eq!(view.accessibility.label, "Position · osc1.pos");
    assert_eq!(view.accessibility.numeric_minimum, 0.);
    assert_eq!(view.accessibility.numeric_maximum, 1.);
    assert!(osc1_position_hit(&view.layout, LogicalPoint::new(30., 47.)));
    assert!(!osc1_position_hit(
        &view.layout,
        LogicalPoint::new(-1., -1.)
    ));
    assert!(view.paint.focus_rect.is_some());
    assert!(view.paint.track_arc.points.len() > 2);
    unsafe {
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn editor_timer_invalidates_visual_state_after_host_write() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let timer = view.to_com_ptr::<Linux::ITimerHandler>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        assert_eq!(view.visual_test_state(), (true, 0, 0.5));

        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.62), kResultOk);
        Linux::ITimerHandlerTrait::onTimer(&timer);
        let (hit, revision, value) = view.visual_test_state();
        assert!(hit);
        assert_eq!(revision, 1);
        assert_eq!(value, 0.62);

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn editor_paint_overlap_stays_dirty_and_repaints_quiet_host_value() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let timer = view.to_com_ptr::<Linux::ITimerHandler>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        assert_eq!(view.visual_test_state(), (true, 0, 0.5));
        // Drain the asynchronous exposure generated by attachment before the
        // deterministic probe. Otherwise that exposure and the host-write
        // repaint can coalesce inside one timer callback, hiding the stale
        // intermediate batch behind the converged repaint.
        Linux::ITimerHandlerTrait::onTimer(&timer);

        let fired = std::rc::Rc::new(std::cell::Cell::new(false));
        let probe_fired = fired.clone();
        let probe_edit = edit.clone();
        view.set_paint_probe(std::rc::Rc::new(move || {
            if !probe_fired.replace(true) {
                assert_eq!(probe_edit.setParamNormalized(ID_OSC1_POS, 0.62), kResultOk);
            }
        }));
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.4), kResultOk);
        Linux::ITimerHandlerTrait::onTimer(&timer);

        let first_texts: Vec<_> = view
            .last_paint_commands()
            .into_iter()
            .filter_map(|command| match command {
                crate::native_view::PaintCommand::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        assert!(
            first_texts.iter().any(|text| text == "0.400"),
            "first emitted paint must still represent the snapshotted value: {first_texts:?}"
        );
        assert!(
            !first_texts.iter().any(|text| text == "0.620"),
            "the overlapping host write must not appear in already-emitted paint commands"
        );
        let (_, revision_after_overlap, value_after_overlap) = view.visual_test_state();
        assert_eq!(revision_after_overlap, 1);
        assert_eq!(value_after_overlap, 0.4);

        Linux::ITimerHandlerTrait::onTimer(&timer);
        let converged_texts: Vec<_> = view
            .last_paint_commands()
            .into_iter()
            .filter_map(|command| match command {
                crate::native_view::PaintCommand::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        assert!(
            converged_texts.iter().any(|text| text == "0.620"),
            "the next quiet timer must emit the overlapping host value: {converged_texts:?}"
        );
        let (_, revision_converged, value_converged) = view.visual_test_state();
        assert_eq!(revision_converged, 2);
        assert_eq!(value_converged, 0.62);

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn editor_timer_tracks_per_control_host_invalidation() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let timer = view.to_com_ptr::<Linux::ITimerHandler>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let filter_index = param_index(ID_FILTER1_CUTOFF).unwrap();
        let (_, revision_before, value_before) = view.visual_state_for_control(filter_index);
        assert_eq!(revision_before, 0);

        assert_eq!(edit.setParamNormalized(ID_FILTER1_CUTOFF, 0.62), kResultOk);
        Linux::ITimerHandlerTrait::onTimer(&timer);
        let (_, revision_after, value_after) = view.visual_state_for_control(filter_index);
        assert_eq!(revision_after, 1);
        assert_eq!(value_after, 0.62);
        assert_ne!(value_before.to_bits(), value_after.to_bits());

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn editor_registers_native_input_and_timer_with_host_run_loop() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let raw_view = edit.createView(ViewType::kEditor);
        assert!(!raw_view.is_null());
        let view_ptr = ComPtr::<IPlugView>::from_raw(raw_view).unwrap();
        let frame = ComWrapper::new(RecordingPlugFrame::default());
        let frame_ptr = frame.to_com_ptr::<IPlugFrame>().unwrap();
        assert_eq!(view_ptr.setFrame(frame_ptr.as_ptr()), kResultOk);
        assert!(frame.registered_events.borrow().is_empty());
        assert!(frame.registered_timers.borrow().is_empty());

        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        assert_eq!(frame.registered_events.borrow().len(), 1);
        assert!(frame.registered_events.borrow()[0].1 >= 0);
        assert_eq!(
            frame.registered_timers.borrow().as_slice(),
            &[(frame.registered_timers.borrow()[0].0, 33)]
        );

        assert_eq!(view_ptr.setFrame(null_mut()), kResultOk);
        assert_eq!(frame.unregistered_events.borrow().len(), 1);
        assert_eq!(frame.unregistered_timers.borrow().len(), 1);
        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_scalar_grid_arranges_seven_controls_deterministically() {
    let compact: Vec<_> = (0..7)
        .map(|index| crate::editor::scalar_control_bounds(index, 7, 288., 224.))
        .collect();
    assert_eq!(compact[0].x, 12.);
    assert_eq!(compact[0].y, 30.);
    assert_eq!(compact[3].right(), 276.);
    assert_eq!(compact[4].x, 12.);
    assert_eq!(compact[4].y, 144.);
    assert_eq!(compact[6].right(), 208.);
    for rect in &compact {
        assert_eq!(rect.width, 60.);
        assert_eq!(rect.height, 94.);
    }
    for (left_index, left) in compact.iter().enumerate() {
        for right in compact.iter().skip(left_index + 1) {
            let separated = left.right() <= right.x
                || right.right() <= left.x
                || left.bottom() <= right.y
                || right.bottom() <= left.y;
            assert!(
                separated,
                "control bounds must not overlap: {left:?} {right:?}"
            );
        }
    }

    let expanded: Vec<_> = (0..7)
        .map(|index| crate::editor::scalar_control_bounds(index, 7, 600., 448.))
        .collect();
    for rect in &expanded {
        assert_eq!(rect.width, 76.);
        assert_eq!(rect.height, 110.);
    }
    assert_eq!(expanded[0].x, 10.);
    assert_eq!(expanded[0].y, 178.);
    assert_eq!(expanded[6].x, 514.);
    assert_eq!(expanded[6].y, 178.);
    assert!(expanded[6].bottom() + 12. <= 448.);
}

#[test]
fn editor_content_scale_uses_shared_logical_geometry_before_frame() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let scale = view_ptr
            .cast::<IPlugViewContentScaleSupport>()
            .expect("editor must expose VST3 content scale support");
        let mut size: ViewRect = zeroed();

        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!(
            (size.left, size.top, size.right, size.bottom),
            (0, 0, 1280, 720)
        );
        assert_eq!(scale.setContentScaleFactor(1.5), kResultOk);
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!((size.right, size.bottom), (1920, 1080));

        let mut constrained = ViewRect {
            left: 3,
            top: 4,
            right: 20,
            bottom: 9000,
        };
        assert_eq!(view_ptr.checkSizeConstraint(&mut constrained), kResultOk);
        assert_eq!((constrained.right, constrained.bottom), (633, 4100));

        assert_eq!(scale.setContentScaleFactor(0.), kResultOk);
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!((size.right, size.bottom), (1280, 720));
        assert_eq!(scale.setContentScaleFactor(f32::NAN), kResultOk);
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!((size.right, size.bottom), (1280, 720));
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_content_scale_notifies_frame_and_preserves_logical_size() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let raw_view = edit.createView(ViewType::kEditor);
        assert!(!raw_view.is_null());
        let view_ptr = ComPtr::<IPlugView>::from_raw(raw_view).unwrap();
        let scale = view_ptr
            .cast::<IPlugViewContentScaleSupport>()
            .expect("editor must expose VST3 content scale support");
        let frame = ComWrapper::new(RecordingPlugFrame::default());
        frame.acknowledge.set(true);
        let frame_ptr = frame.to_com_ptr::<IPlugFrame>().unwrap();
        assert_eq!(view_ptr.setFrame(frame_ptr.as_ptr()), kResultOk);

        assert_eq!(scale.setContentScaleFactor(2.), kResultOk);
        assert_eq!(
            frame.requests.borrow().as_slice(),
            [(view_ptr.as_ptr() as usize, 0, 0, 2560, 1440),]
        );
        let mut size: ViewRect = zeroed();
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!((size.right, size.bottom), (2560, 1440));

        let mut host_size = ViewRect {
            left: 0,
            top: 0,
            right: 1000,
            bottom: 600,
        };
        assert_eq!(view_ptr.onSize(&mut host_size), kResultOk);
        assert_eq!(scale.setContentScaleFactor(1.5), kResultOk);
        assert_eq!(frame.requests.borrow().len(), 2);
        assert_eq!(
            frame.requests.borrow()[1],
            (view_ptr.as_ptr() as usize, 0, 0, 750, 450)
        );

        assert_eq!(view_ptr.setFrame(null_mut()), kResultOk);
        assert_eq!(scale.setContentScaleFactor(1.), kResultOk);
        assert_eq!(frame.requests.borrow().len(), 2);
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!((size.right, size.bottom), (500, 300));
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_content_scale_waits_for_host_confirmation_when_frame_exists() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let raw_view = edit.createView(ViewType::kEditor);
        assert!(!raw_view.is_null());
        let view_ptr = ComPtr::<IPlugView>::from_raw(raw_view).unwrap();
        let scale = view_ptr
            .cast::<IPlugViewContentScaleSupport>()
            .expect("editor must expose VST3 content scale support");
        let frame = ComWrapper::new(RecordingPlugFrame::default());
        frame.acknowledge.set(true);
        frame.skip_when_size_matches.set(true);
        let frame_ptr = frame.to_com_ptr::<IPlugFrame>().unwrap();
        assert_eq!(view_ptr.setFrame(frame_ptr.as_ptr()), kResultOk);

        assert_eq!(scale.setContentScaleFactor(1.5), kResultOk);
        let mut size: ViewRect = zeroed();
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!(
            (size.right, size.bottom),
            (1920, 1080),
            "a host that optimizes repeated sizes must still apply the scale resize"
        );
        assert_eq!(frame.requests.borrow().len(), 1);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_native_commit_cancel_supersession_and_close_preserve_host_values() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.host_perform_edit(index, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        let view = recording_editor(&plugin);
        assert_eq!(view.begin_osc1_pos(), kResultOk);
        assert_eq!(view.change_osc1_pos(0.62), kResultOk);
        assert_eq!(view.commit_osc1_pos(), kResultOk);
        assert_eq!(plugin.value(index), 0.62);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            &[
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.62),
                (2, ID_OSC1_POS, 0.)
            ]
        );

        recorder.0.borrow_mut().clear();
        assert_eq!(view.begin_osc1_pos(), kResultOk);
        assert_eq!(view.change_osc1_pos(0.75), kResultOk);
        assert_eq!(view.cancel_osc1_pos(), kResultOk);
        assert_eq!(plugin.value(index), 0.62);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            &[
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.75),
                (1, ID_OSC1_POS, 0.62),
                (2, ID_OSC1_POS, 0.)
            ]
        );

        recorder.0.borrow_mut().clear();
        assert_eq!(view.begin_osc1_pos(), kResultOk);
        assert_eq!(view.change_osc1_pos(0.3), kResultOk);
        assert_eq!(
            edit.setParamNormalized(ID_OSC1_POS, 0.9),
            kResultOk,
            "host write should supersede the editor gesture"
        );
        assert_eq!(view.cancel_osc1_pos(), kResultFalse);
        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            &[
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.3),
                (2, ID_OSC1_POS, 0.)
            ],
            "stale cancellation must end the host gesture without restoring its baseline"
        );

        recorder.0.borrow_mut().clear();
        assert_eq!(view.begin_osc1_pos(), kResultOk);
        assert_eq!(view.change_osc1_pos(0.68), kResultOk);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.value(index), 0.68);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            &[
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.68),
                (2, ID_OSC1_POS, 0.)
            ],
            "closing the editor must end the host gesture without writeback"
        );
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_native_all_stable_scalar_ids_have_balanced_commit_and_cancel_gestures() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let mut expected = Vec::new();

        for index in 0..7 {
            let key = DESCRIPTORS[index].key;
            let id = PARAM_IDS[index];
            let target = 0.62;
            let changed = 0.91 - index as f64 * 0.02;

            assert_eq!(view.begin_scalar(key), kResultOk);
            assert_eq!(view.change_scalar(target), kResultOk);
            assert_eq!(view.commit_scalar(), kResultOk);
            assert_eq!(plugin.value(index), target);
            expected.extend([(0, id, 0.), (1, id, target), (2, id, 0.)]);

            assert_eq!(view.begin_scalar(key), kResultOk);
            assert_eq!(view.change_scalar(changed), kResultOk);
            assert_eq!(view.cancel_scalar(), kResultOk);
            assert_eq!(plugin.value(index), target);
            expected.extend([(0, id, 0.), (1, id, changed), (1, id, target), (2, id, 0.)]);
        }

        assert_eq!(recorder.0.borrow().as_slice(), expected.as_slice());
        assert_eq!(view.begin_scalar("performance.bend"), kInvalidArgument);
        assert_eq!(view.begin_scalar("programs.factory"), kInvalidArgument);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_views_have_independent_scalar_gesture_lifetimes() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view1 = recording_editor(&plugin);
        let view2 = recording_editor(&plugin);
        let view1_ptr = view1.to_com_ptr::<IPlugView>().unwrap();
        let view2_ptr = view2.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        let parent_handle = parent.handle() as *mut c_void;
        assert_eq!(
            view1_ptr.attached(parent_handle, editor_platform()),
            kResultOk
        );
        assert_eq!(
            view2_ptr.attached(parent_handle, editor_platform()),
            kResultOk
        );

        let osc = param_index(ID_OSC1_POS).unwrap();
        let cutoff = param_index(ID_FILTER1_CUTOFF).unwrap();
        assert_eq!(view1.begin_scalar("osc1.pos"), kResultOk);
        assert_eq!(view2.begin_scalar("filter1.cutoff"), kResultOk);
        assert_eq!(view1.change_scalar(0.62), kResultOk);
        assert_eq!(view2.change_scalar(0.7), kResultOk);
        assert_eq!(view2_ptr.removed(), kResultOk);
        assert_eq!(view1.commit_scalar(), kResultOk);
        assert!((plugin.value(osc) - 0.62).abs() < 1e-12);
        assert!((plugin.value(cutoff) - 0.7).abs() < 1e-12);
        assert_eq!(view1_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn overlapping_native_views_negotiate_nonunit_scale_independently() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let view1 = recording_editor(&plugin);
        let view2 = recording_editor(&plugin);
        let view1_ptr = view1.to_com_ptr::<IPlugView>().unwrap();
        let view2_ptr = view2.to_com_ptr::<IPlugView>().unwrap();
        assert_ne!(view1_ptr.as_ptr(), view2_ptr.as_ptr());
        let scale1 = view1_ptr
            .cast::<IPlugViewContentScaleSupport>()
            .expect("first editor must expose content scale support");
        let scale2 = view2_ptr
            .cast::<IPlugViewContentScaleSupport>()
            .expect("second editor must expose content scale support");
        let frame1 = ComWrapper::new(RecordingPlugFrame::default());
        let frame2 = ComWrapper::new(RecordingPlugFrame::default());
        frame1.acknowledge.set(true);
        frame2.acknowledge.set(true);
        let frame1_ptr = frame1.to_com_ptr::<IPlugFrame>().unwrap();
        let frame2_ptr = frame2.to_com_ptr::<IPlugFrame>().unwrap();
        assert_eq!(view1_ptr.setFrame(frame1_ptr.as_ptr()), kResultOk);
        assert_eq!(view2_ptr.setFrame(frame2_ptr.as_ptr()), kResultOk);
        let parent = native_test_parent();
        let parent_handle = parent.handle() as *mut c_void;
        assert_eq!(
            view1_ptr.attached(parent_handle, editor_platform()),
            kResultOk
        );
        assert_eq!(
            view2_ptr.attached(parent_handle, editor_platform()),
            kResultOk
        );
        let child1 = view1.native_handle();
        let child2 = view2.native_handle();
        assert_ne!(child1, 0);
        assert_ne!(child2, 0);
        assert_ne!(child1, child2);
        assert_eq!(parent.child_size(child1), Some((1280, 720)));
        assert_eq!(parent.child_size(child2), Some((1280, 720)));

        assert_eq!(scale1.setContentScaleFactor(1.5), kResultOk);
        assert_eq!(parent.child_size(child1), Some((1920, 1080)));
        assert_eq!(parent.child_size(child2), Some((1280, 720)));
        assert_eq!(scale2.setContentScaleFactor(1.25), kResultOk);
        assert_eq!(parent.child_size(child1), Some((1920, 1080)));
        assert_eq!(parent.child_size(child2), Some((1600, 900)));
        assert_eq!(frame1.requests.borrow().len(), 1);
        assert_eq!(frame2.requests.borrow().len(), 1);
        assert_eq!(
            frame1.requests.borrow()[0],
            (view1_ptr.as_ptr() as usize, 0, 0, 1920, 1080)
        );
        assert_eq!(
            frame2.requests.borrow()[0],
            (view2_ptr.as_ptr() as usize, 0, 0, 1600, 900)
        );

        assert_eq!(view2_ptr.removed(), kResultOk);
        assert!(!parent.has_child(child2));
        assert_eq!(parent.child_size(child1), Some((1920, 1080)));
        assert_eq!(view1_ptr.removed(), kResultOk);
        assert!(!parent.has_child(child1));
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn rotary_invalid_exact_entry_is_nonmutating_and_retryable_in_the_same_gesture() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let index = param_index(ID_OSC1_POS).unwrap();
        let opening = plugin.value(index);

        assert_eq!(view.begin_scalar("osc1.pos"), kResultOk);
        assert_eq!(view.type_scalar("not a number"), kResultFalse);
        assert_eq!(
            plugin.value(index),
            opening,
            "invalid exact input must not mutate the host-backed value"
        );
        assert_eq!(
            view.type_scalar("0.625"),
            kResultOk,
            "the rejected transaction must remain retryable"
        );
        assert_eq!(view.commit_scalar(), kResultOk);
        assert!((plugin.value(index) - 0.625).abs() < 1e-12);

        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_exact_entry_invalid_retry_commit_focus_loss_and_host_chord() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let index = param_index(ID_OSC1_POS).unwrap();
        let opening = plugin.value(index);

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        assert_eq!(
            view.test_exact_entry_state(),
            Some((2, "0.5".into(), None)),
            "focused Enter must open the osc1.pos exact-entry transaction"
        );
        let replace_text = |text: &str| {
            assert_eq!(
                view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_HOME as int16, 0),
                kResultOk
            );
            for _ in 0..16 {
                assert_eq!(
                    view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_DELETE as int16, 0),
                    kResultOk
                );
            }
            for character in text.chars() {
                assert_eq!(
                    view_ptr.onKeyDown(character as u32 as char16, 0, 0),
                    kResultOk
                );
            }
        };

        replace_text("bad");
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        let (_, _, error) = view.test_exact_entry_state().unwrap();
        assert!(
            error.is_some(),
            "invalid exact input must stay visibly retryable"
        );
        assert_eq!(
            plugin.value(index),
            opening,
            "invalid exact input must not mutate the host-backed value"
        );
        assert!(
            recorder.0.borrow().iter().all(|(kind, _, _)| *kind != 1),
            "invalid exact input must not emit performEdit"
        );

        replace_text("0.50");
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        assert_eq!(
            view.test_exact_entry_state(),
            None,
            "unchanged valid correction must close and clear transient feedback"
        );
        assert_eq!(plugin.value(index), opening);

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        replace_text("0.625");
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        assert_eq!(view.test_exact_entry_state(), None);
        assert!((plugin.value(index) - 0.625).abs() < 1e-12);

        let mut balanced_commits = 0;
        for events in recorder.0.borrow().split(|(kind, _, _)| *kind == 2) {
            if events.is_empty() {
                continue;
            }
            assert_eq!(events[0].0, 0, "every exact-entry gesture must begin first");
            balanced_commits += 1;
        }
        assert!(balanced_commits >= 2);

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        replace_text("0.9");
        assert_eq!(view_ptr.onFocus(0), kResultOk);
        assert_eq!(
            view.test_exact_entry_state(),
            None,
            "focus loss before confirmation must cancel exact entry"
        );
        assert!(
            (plugin.value(index) - 0.625).abs() < 1e-12,
            "focus-loss cancellation must not commit the edited text"
        );

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        replace_text("0.9");
        assert_eq!(
            view_ptr.onKeyDown('s' as u32 as char16, 0, KeyModifier_::kControlKey as int16,),
            kResultFalse,
            "host-reserved chords must remain host-owned"
        );
        assert_eq!(view.test_exact_entry_state(), None);
        assert!((plugin.value(index) - 0.625).abs() < 1e-12);

        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn editor_exact_entry_error_paints_inside_readout_box() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let timer = view.to_com_ptr::<Linux::ITimerHandler>().unwrap();
        let parent = native_view::NativeWindow::create_test_parent(1280, 720)
            .expect("native exact-entry paint test requires a display/window system");
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        for character in "bad".chars() {
            assert_eq!(
                view_ptr.onKeyDown(character as u32 as char16, 0, 0),
                kResultOk
            );
        }
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        Linux::ITimerHandlerTrait::onTimer(&timer);

        let paint = view.last_paint_commands();
        let entry_rect = paint
            .iter()
            .find_map(|command| match command {
                crate::native_view::PaintCommand::FillRect {
                    x,
                    y,
                    width,
                    height,
                    color,
                } if *color == 0x000b_1015 => Some((*x, *y, *width, *height)),
                _ => None,
            })
            .expect("exact entry must paint its readout box");
        let error_text = paint
            .iter()
            .find_map(|command| match command {
                crate::native_view::PaintCommand::Text {
                    x, y, text, color, ..
                } if *color == 0x00e0_6155 && text.contains("Enter a number") => {
                    Some((*x, *y, text.clone()))
                }
                _ => None,
            })
            .expect("invalid exact input must paint transient parse feedback");
        assert!(
            error_text.0 >= entry_rect.0 && error_text.1 <= entry_rect.1 + entry_rect.3 as i32,
            "parse feedback {:?} must remain inside exact-entry rect {:?}",
            error_text,
            entry_rect
        );

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_exact_entry_escape_and_tab_cancel_or_move_focus() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let index = param_index(ID_OSC1_POS).unwrap();
        let opening = plugin.value(index);

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        assert_eq!(view_ptr.onKeyDown('7' as u32 as char16, 0, 0), kResultOk);
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultOk
        );
        assert_eq!(view.test_exact_entry_state(), None);
        assert_eq!(plugin.value(index), opening);
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultOk,
            "the exact-entry Escape key-down must consume its matching key-up"
        );

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        assert_eq!(view_ptr.onKeyDown('7' as u32 as char16, 0, 0), kResultOk);
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
            kResultOk
        );
        assert_eq!(
            view.test_exact_entry_state(),
            None,
            "Tab focus movement must cancel the unconfirmed transaction"
        );
        assert_eq!(view.test_focused_control(), 3);
        assert_eq!(plugin.value(index), opening);

        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn rotary_home_reset_matches_delete_and_modifier_chords_remain_host_owned() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.host_perform_edit(index, 0.25), kResultOk);
        let default = DESCRIPTORS[index]
            .normalize(f64::from(DESCRIPTORS[index].default))
            .unwrap();

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_HOME as int16, 0),
            kResultOk
        );
        assert_eq!(plugin.value(index), default);
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_HOME as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_HOME as int16,
                KeyModifier_::kShiftKey as int16,
            ),
            kResultFalse
        );
        assert_eq!(plugin.value(index), default);

        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_shared_plain_and_type_inputs_use_canonical_log_conversion() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let index = param_index(ID_FILTER1_CUTOFF).unwrap();
        let two_khz = DESCRIPTORS[index].normalize(2000.).unwrap();
        let five_hundred = DESCRIPTORS[index].normalize(500.).unwrap();
        let default = DESCRIPTORS[index]
            .normalize(f64::from(DESCRIPTORS[index].default))
            .unwrap();

        assert_eq!(view.begin_scalar("filter1.cutoff"), kResultOk);
        assert_eq!(view.type_scalar("2.0 kHz"), kResultOk);
        assert_eq!(plugin.value(index), two_khz);
        assert_eq!(view.commit_scalar(), kResultOk);

        assert_eq!(view.begin_scalar("filter1.cutoff"), kResultOk);
        assert_eq!(view.change_plain_scalar(500.), kResultOk);
        assert_eq!(plugin.value(index), five_hundred);
        assert_eq!(view.cancel_scalar(), kResultOk);
        assert_eq!(plugin.value(index), two_khz);

        assert_eq!(view.begin_scalar("filter1.cutoff"), kResultOk);
        assert_eq!(view.reset_scalar(), kResultOk);
        assert_eq!(plugin.value(index), default);
        assert_eq!(view.commit_scalar(), kResultOk);

        assert_eq!(
            recorder.0.borrow().as_slice(),
            [
                (0, ID_FILTER1_CUTOFF, 0.),
                (1, ID_FILTER1_CUTOFF, two_khz),
                (2, ID_FILTER1_CUTOFF, 0.),
                (0, ID_FILTER1_CUTOFF, 0.),
                (1, ID_FILTER1_CUTOFF, five_hundred),
                (1, ID_FILTER1_CUTOFF, two_khz),
                (2, ID_FILTER1_CUTOFF, 0.),
                (0, ID_FILTER1_CUTOFF, 0.),
                (1, ID_FILTER1_CUTOFF, default),
                (2, ID_FILTER1_CUTOFF, 0.),
            ]
        );
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_wheel_uses_canonical_fractional_step_input() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.host_perform_edit(index, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        assert_eq!(view_ptr.onWheel(0.5), kResultOk);
        assert!((plugin.value(index) - 0.255).abs() < 1e-12);
        assert_eq!(view_ptr.onWheel(-0.25), kResultOk);
        assert!((plugin.value(index) - 0.2525).abs() < 1e-12);
        assert_eq!(view_ptr.onWheel(0.), kResultFalse);
        assert_eq!(view_ptr.onWheel(f32::NAN), kResultFalse);
        assert!((plugin.value(index) - 0.2525).abs() < 1e-12);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn playable_rotary_tab_traversal_matches_canonical_cyclic_order() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        assert_eq!(
            view.test_focused_control(),
            2,
            "initial playable focus must remain osc1.pos"
        );
        for expected in [3, 4, 5, 6, 0, 1, 2] {
            assert_eq!(
                view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
                kResultOk
            );
            assert_eq!(view.test_focused_control(), expected);
        }
        for expected in [1, 0, 6, 5, 4, 3, 2] {
            assert_eq!(
                view_ptr.onKeyDown(
                    0,
                    VirtualKeyCodes_::KEY_TAB as int16,
                    KeyModifier_::kShiftKey as int16,
                ),
                kResultOk
            );
            assert_eq!(view.test_focused_control(), expected);
        }
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_TAB as int16,
                KeyModifier_::kControlKey as int16,
            ),
            kResultFalse
        );
        assert_eq!(view.test_focused_control(), 2);
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultFalse,
            "Escape with no active rotary edit must remain available to leave the surface"
        );
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_arrows_use_canonical_keyboard_step_input() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.host_perform_edit(index, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_UP as int16, 0),
            kResultOk
        );
        assert!((plugin.value(index) - 0.26).abs() < 1e-12);
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_UP as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_DOWN as int16,
                KeyModifier_::kShiftKey as int16,
            ),
            kResultOk
        );
        assert!((plugin.value(index) - 0.259).abs() < 1e-12);
        assert_eq!(
            view_ptr.onKeyUp(
                0,
                VirtualKeyCodes_::KEY_DOWN as int16,
                KeyModifier_::kShiftKey as int16,
            ),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_LEFT as int16, 0),
            kResultOk
        );
        assert!((plugin.value(index) - 0.249).abs() < 1e-12);
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_LEFT as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_RIGHT as int16,
                KeyModifier_::kShiftKey as int16,
            ),
            kResultOk
        );
        assert!((plugin.value(index) - 0.25).abs() < 1e-12);
        assert_eq!(
            view_ptr.onKeyUp(
                0,
                VirtualKeyCodes_::KEY_RIGHT as int16,
                KeyModifier_::kShiftKey as int16,
            ),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
            kResultOk
        );
        assert_eq!(view.test_focused_control(), 3);
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
            kResultFalse
        );
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_TAB as int16,
                KeyModifier_::kShiftKey as int16,
            ),
            kResultOk
        );
        assert_eq!(view.test_focused_control(), 2);
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_RIGHT as int16,
                KeyModifier_::kControlKey as int16,
            ),
            kResultFalse
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultFalse,
            "releasing Ctrl before Right must not make a host-reserved release consumable"
        );
        for modifier in [
            KeyModifier_::kControlKey as int16,
            KeyModifier_::kCommandKey as int16,
            KeyModifier_::kAlternateKey as int16,
            KeyModifier_::kShiftKey as int16 | KeyModifier_::kControlKey as int16,
        ] {
            assert_eq!(
                view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RIGHT as int16, modifier),
                kResultFalse
            );
            assert_eq!(
                view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RIGHT as int16, modifier),
                kResultFalse
            );
        }
        assert!((plugin.value(index) - 0.25).abs() < 1e-12);

        let default = DESCRIPTORS[index]
            .normalize(f64::from(DESCRIPTORS[index].default))
            .unwrap();
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_DELETE as int16, 0),
            kResultOk
        );
        assert_eq!(plugin.value(index), default);
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_DELETE as int16, 0),
            kResultOk,
            "an accepted unmodified Delete reset must own its matching key release"
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultOk
        );
        assert_ne!(plugin.value(index), default);
        let before_reserved_delete = plugin.value(index);
        for modifier in [
            KeyModifier_::kControlKey as int16,
            KeyModifier_::kCommandKey as int16,
            KeyModifier_::kAlternateKey as int16,
            KeyModifier_::kShiftKey as int16,
            KeyModifier_::kShiftKey as int16 | KeyModifier_::kControlKey as int16,
        ] {
            assert_eq!(
                view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_DELETE as int16, modifier),
                kResultFalse,
                "host-reserved Delete chords must not reset the scalar"
            );
            assert_eq!(
                view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_DELETE as int16, modifier),
                kResultFalse
            );
        }
        assert_eq!(plugin.value(index), before_reserved_delete);
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_DELETE as int16, 0),
            kResultOk
        );
        assert_eq!(plugin.value(index), default);
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_DELETE as int16, 0),
            kResultOk,
            "releasing an overlapping arrow must not drop Delete release ownership"
        );
        assert_eq!(recorder.0.borrow().len(), 24);
        assert!(
            recorder
                .0
                .borrow()
                .iter()
                .enumerate()
                .all(|(index, (kind, id, _))| { *id == ID_OSC1_POS && *kind == (index % 3) as u8 })
        );
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_native_modified_pointer_is_rejected_and_escape_cancels_drag() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.value(index), 0.50);

        let mut size: ViewRect = zeroed();
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        let scale = rizz_vm::forge::embedding::FALLBACK_SCALE_FACTOR;
        let logical_width = (size.right - size.left) as f32 / scale;
        let logical_height = (size.bottom - size.top) as f32 / scale;
        let bounds = editor::scalar_control_bounds(2, 7, logical_width, logical_height);
        let center = bounds.center();
        eprintln!(
            "capture geometry scale={scale} logical=({logical_width},{logical_height}) bounds={bounds:?} center={center:?}"
        );
        let x = (center.x * scale).round() as i32;
        let y = (center.y * scale).round() as i32;

        for modifiers in [4, 8, 64] {
            recorder.0.borrow_mut().clear();
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x,
                y,
                button: 1,
                state: modifiers,
            });
            assert!(
                recorder.0.borrow().is_empty(),
                "Ctrl/Alt/Command-modified pointer presses must not begin a scalar drag"
            );
            assert_eq!(plugin.value(index), 0.50);
        }

        recorder.0.borrow_mut().clear();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 4,
            state: 4,
        });
        assert!(
            recorder.0.borrow().is_empty(),
            "Ctrl-modified wheel input must not step the focused scalar"
        );

        view.handle_native_event(native_view::NativeInputEvent::Wheel {
            x,
            y,
            delta: 0.25,
            state: 0,
        });
        assert!(
            (plugin.value(index) - 0.5025).abs() < 1e-12,
            "fractional wheel detents must preserve fractional step distance"
        );
        assert_eq!(
            recorder
                .0
                .borrow()
                .iter()
                .map(|(kind, _, _)| *kind)
                .collect::<Vec<_>>(),
            [0, 1, 2],
            "fractional wheel input must produce one balanced host gesture"
        );
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.5), kResultOk);
        recorder.0.borrow_mut().clear();

        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 1,
            state: 0,
        });
        assert_eq!(recorder.0.borrow().len(), 1);
        let accepted_y = y + (18.0 * scale).round() as i32;
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: accepted_y,
            state: 0,
        });
        assert_eq!(recorder.0.borrow().len(), 2);
        let accepted_value = plugin.value(index);
        assert_ne!(accepted_value, 0.50);

        for state in [1, 0] {
            let transition_y = y + ((if state == 1 { 36.0 } else { 54.0 }) * scale).round() as i32;
            view.handle_native_event(native_view::NativeInputEvent::Motion {
                x,
                y: transition_y,
                state,
            });
            assert_eq!(
                plugin.value(index),
                accepted_value,
                "toggling Shift during a continuous drag must not retroactively rescale accepted travel"
            );
        }
        assert_eq!(
            recorder.0.borrow().len(),
            2,
            "fine-mode continuity transitions must not emit extra host edits"
        );

        let modified_y = y + (90.0 * scale).round() as i32;
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: modified_y,
            state: 8,
        });
        assert_eq!(
            recorder.0.borrow().len(),
            2,
            "Alt-modified motion noise must not become scalar drag input"
        );
        assert_eq!(plugin.value(index), accepted_value);

        let resume_y = y + (108.0 * scale).round() as i32;
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: resume_y,
            state: 1,
        });
        assert_eq!(
            plugin.value(index),
            accepted_value,
            "releasing Alt with Shift held must resume from the frozen drag value instead of replaying travel at fine sensitivity"
        );
        assert_eq!(recorder.0.borrow().len(), 2);

        let continued_y = y + (126.0 * scale).round() as i32;
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: continued_y,
            state: 1,
        });
        assert_eq!(recorder.0.borrow().len(), 3);
        assert_ne!(plugin.value(index), accepted_value);

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultFalse,
            "Escape is host input again once no native drag is active"
        );
        assert_eq!(plugin.value(index), 0.50);
        let events = recorder.0.borrow();
        let kinds = events.iter().map(|(kind, _, _)| *kind).collect::<Vec<_>>();
        assert_eq!(kinds, [0, 1, 1, 1, 2]);
        assert!(events.iter().all(|(_, id, _)| *id == ID_OSC1_POS));
        assert_eq!(events[3].2, 0.50);
        drop(events);
        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_native_ctrl_click_readout_opens_exact_entry_and_click_away_cancels() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let index = param_index(ID_OSC1_POS).unwrap();
        let opening = plugin.value(index);
        let scale = rizz_vm::forge::embedding::FALLBACK_SCALE_FACTOR;
        let center = view
            .test_playable_readout_center(2)
            .expect("painted playable rotary readout geometry");
        let x = (center.x * scale).round() as i32;
        let y = (center.y * scale).round() as i32;

        recorder.0.borrow_mut().clear();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 1,
            state: 4,
        });
        assert_eq!(
            view.test_exact_entry_state().map(|(control, _, _)| control),
            Some(2),
            "Ctrl+click in the canonical readout must open exact entry"
        );
        assert_eq!(
            recorder
                .0
                .borrow()
                .iter()
                .map(|(kind, _, _)| *kind)
                .collect::<Vec<_>>(),
            [0],
            "opening exact entry must begin one host transaction"
        );

        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: 4,
            y: 4,
            button: 1,
            state: 0,
        });
        assert_eq!(
            view.test_exact_entry_state(),
            None,
            "clicking away before confirmation must cancel exact entry"
        );
        assert_eq!(plugin.value(index), opening);
        assert_eq!(
            recorder
                .0
                .borrow()
                .iter()
                .map(|(kind, _, _)| *kind)
                .collect::<Vec<_>>(),
            [0, 2],
            "click-away cancellation must close the host transaction without performEdit"
        );

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_focus_loss_cancels_fresh_drag_but_not_host_superseded_value() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let index = param_index(ID_OSC1_POS).unwrap();

        let mut size: ViewRect = zeroed();
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        let scale = rizz_vm::forge::embedding::FALLBACK_SCALE_FACTOR;
        let logical_width = (size.right - size.left) as f32 / scale;
        let logical_height = (size.bottom - size.top) as f32 / scale;
        let bounds = editor::scalar_control_bounds(2, 7, logical_width, logical_height);
        let center = bounds.center();
        let x = (center.x * scale).round() as i32;
        let y = (center.y * scale).round() as i32;
        let moved_y = y + (36.0 * scale).round() as i32;

        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: moved_y,
            state: 0,
        });
        assert_ne!(plugin.value(index), 0.50);
        assert_eq!(view_ptr.onFocus(0), kResultOk);
        assert_eq!(
            plugin.value(index),
            0.50,
            "fresh focus-loss cancellation must restore the pre-drag baseline"
        );
        let events = recorder.0.borrow();
        let kinds = events.iter().map(|(kind, _, _)| *kind).collect::<Vec<_>>();
        assert_eq!(kinds, [0, 1, 1, 2]);
        drop(events);

        recorder.0.borrow_mut().clear();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: moved_y,
            state: 0,
        });
        assert_ne!(plugin.value(index), 0.50);
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.40), kResultOk);
        assert_eq!(view_ptr.onFocus(0), kResultOk);
        assert_eq!(
            plugin.value(index),
            0.40,
            "a host-superseded focus-loss cancellation must not overwrite the host value"
        );
        let events = recorder.0.borrow();
        let kinds = events.iter().map(|(kind, _, _)| *kind).collect::<Vec<_>>();
        assert_eq!(kinds, [0, 1, 2]);
        drop(events);

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_capture_loss_cancels_fresh_drag_but_not_host_superseded_value() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let index = param_index(ID_OSC1_POS).unwrap();

        let mut size: ViewRect = zeroed();
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        let scale = rizz_vm::forge::embedding::FALLBACK_SCALE_FACTOR;
        let logical_width = (size.right - size.left) as f32 / scale;
        let logical_height = (size.bottom - size.top) as f32 / scale;
        let bounds = editor::scalar_control_bounds(2, 7, logical_width, logical_height);
        let center = bounds.center();
        let x = (center.x * scale).round() as i32;
        let y = (center.y * scale).round() as i32;
        let moved_y = y + (36.0 * scale).round() as i32;

        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: moved_y,
            state: 0,
        });
        assert_ne!(plugin.value(index), 0.50);
        view.handle_native_event(native_view::NativeInputEvent::CaptureLost);
        assert_eq!(
            plugin.value(index),
            0.50,
            "fresh capture-loss cancellation must restore the pre-drag baseline"
        );
        let events = recorder.0.borrow();
        let kinds = events.iter().map(|(kind, _, _)| *kind).collect::<Vec<_>>();
        assert_eq!(kinds, [0, 1, 1, 2]);
        drop(events);

        recorder.0.borrow_mut().clear();
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: moved_y + 20,
            state: 0,
        });
        assert!(
            recorder.0.borrow().is_empty(),
            "motion after capture loss must not continue the cancelled drag"
        );

        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: moved_y,
            state: 0,
        });
        assert_ne!(plugin.value(index), 0.50);
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.40), kResultOk);
        view.handle_native_event(native_view::NativeInputEvent::CaptureLost);
        assert_eq!(
            plugin.value(index),
            0.40,
            "host-superseded capture-loss cancellation must not overwrite the host value"
        );
        let events = recorder.0.borrow();
        let kinds = events.iter().map(|(kind, _, _)| *kind).collect::<Vec<_>>();
        assert_eq!(kinds, [0, 1, 2]);
        assert_eq!(
            events.iter().filter(|(kind, _, _)| *kind == 2).count(),
            1,
            "capture loss must close exactly one host gesture"
        );
        drop(events);

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_arrow_keyup_requires_consumed_matching_keydown() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.host_perform_edit(index, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultOk
        );
        assert!((plugin.value(index) - 0.26).abs() < 1e-12);
        assert_eq!(
            view_ptr.onKeyUp(
                0,
                VirtualKeyCodes_::KEY_RIGHT as int16,
                KeyModifier_::kShiftKey as int16,
            ),
            kResultFalse,
            "a different key-up chord is not the consumed key-down complement"
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultFalse,
            "the physical release already cleared the consumed key-down state"
        );
        assert_eq!(recorder.0.borrow().len(), 3);
        assert_eq!(plugin.terminate(), kResultOk);

        let without_handler = ComWrapper::new(Plugin::new());
        let unhandled_view = recording_editor(&without_handler);
        let unhandled_ptr = unhandled_view.to_com_ptr::<IPlugView>().unwrap();
        assert_eq!(
            unhandled_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultFalse
        );
        assert_eq!(
            unhandled_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultFalse,
            "a failed key-down must not make its key-up consumable"
        );
        assert_eq!(without_handler.terminate(), kResultOk);
    }
}

#[test]
fn editor_native_factory_browser_selects_rows_and_tracks_modified_state() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        assert_eq!(
            view.test_factory_status(),
            Some(("Wobble 1/8T".into(), "Factory".into(), "Saved patch".into()))
        );

        let click = |point: rizz_vm::forge::control::LogicalPoint| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: 0,
            });
        };
        let (button, _, _) = view.test_browser_geometry();
        click(button);
        let (open, query, matches, rows) = view.test_browser_state();
        assert!(open);
        assert_eq!(query, "");
        assert_eq!(matches, 128);
        assert!(rows > 0);
        let paint = view.last_paint_commands();
        let panel_index = paint
            .iter()
            .position(|command| {
                matches!(
                    command,
                    crate::native_view::PaintCommand::FillRect {
                        color: 0x001b_222a,
                        ..
                    }
                )
            })
            .expect("browser panel paint");
        let rotary_index = paint
            .iter()
            .position(|command| matches!(command, crate::native_view::PaintCommand::FillArc { .. }))
            .expect("rotary paint");
        assert!(
            panel_index > rotary_index,
            "the browser overlay must paint above rotary controls at overlapping geometry"
        );

        let (_, _, first_row) = view.test_browser_geometry();
        let (first_match, first_center) = first_row.expect("initial factory row");
        assert_eq!(first_match, 0);
        recorder.0.borrow_mut().clear();
        for _ in 0..2 {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: first_center.x.round() as i32,
                y: first_center.y.round() as i32,
                button: 5,
                state: 0,
            });
        }
        let (_, browser_scroll) = view.test_browser_cursor_and_scroll();
        assert!(
            browser_scroll > 0.,
            "mouse-wheel scrolling must move through the 128-program list"
        );
        assert!(
            recorder.0.borrow().is_empty(),
            "browser scrolling must not become scalar automation"
        );
        for _ in 0..2 {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: first_center.x.round() as i32,
                y: first_center.y.round() as i32,
                button: 4,
                state: 0,
            });
        }
        let (_, _, restored_row) = view.test_browser_geometry();
        assert_eq!(restored_row.expect("restored factory row").0, first_match);

        let (_, search, _) = view.test_browser_geometry();
        click(search);
        assert!(view.test_browser_search_focused());
        view.handle_native_event(native_view::NativeInputEvent::KeyPress {
            keysym: 0xffe3,
            text: 0,
            state: 0,
        });
        assert!(
            !view.test_browser_search_focused(),
            "a host-reserved modifier must return keyboard focus before its shortcut key"
        );
        click(search);
        assert!(view.test_browser_search_focused());
        for character in "rain chain".chars() {
            assert!(character.is_ascii());
            view.handle_native_event(native_view::NativeInputEvent::KeyPress {
                keysym: character as u32,
                text: character as u8,
                state: 0,
            });
        }
        let (_, query, matches, rows) = view.test_browser_state();
        assert_eq!(query, "rain chain");
        assert_eq!(matches, 1);
        assert_eq!(rows, 1);
        let (_, _, row) = view.test_browser_geometry();
        let (_, row_center) = row.expect("visible Rain Chain row");
        recorder.0.borrow_mut().clear();
        click(row_center);
        let (open, query, _, _) = view.test_browser_state();
        assert!(!open);
        assert_eq!(query, "");
        let patch: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(patch["preset"], "Rain Chain");
        assert_eq!(
            view.test_factory_status(),
            Some(("Rain Chain".into(), "Factory".into(), "Saved patch".into()))
        );
        assert!(recorder.0.borrow().iter().any(|(kind, _, flags)| *kind == 3
            && *flags == f64::from(RestartFlags_::kParamValuesChanged)));

        assert_eq!(edit.setParamNormalized(ID_OSC2_LEVEL, 0.73), kResultOk);
        assert_eq!(
            view.test_factory_status(),
            Some((
                "Rain Chain".into(),
                "Modified".into(),
                "Local changes".into()
            ))
        );

        let (button, _, _) = view.test_browser_geometry();
        click(button);
        let (_, search, _) = view.test_browser_geometry();
        click(search);
        recorder.0.borrow_mut().clear();
        for key_code in [
            VirtualKeyCodes_::KEY_LEFT as int16,
            VirtualKeyCodes_::KEY_RIGHT as int16,
        ] {
            assert_eq!(view_ptr.onKeyDown(0, key_code, 0), kResultOk);
            assert_eq!(view_ptr.onKeyUp(0, key_code, 0), kResultOk);
        }
        assert!(
            recorder.0.borrow().is_empty(),
            "left/right search keys must not fall through to rotary automation"
        );
        for character in "wobble".chars() {
            assert_eq!(
                view_ptr.onKeyDown(character as u32 as char16, 0, 0),
                kResultOk
            );
        }
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        let patch: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(patch["preset"], "Wobble 1/8T");
        assert_eq!(
            view.test_factory_status(),
            Some(("Wobble 1/8T".into(), "Factory".into(), "Saved patch".into()))
        );
        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_native_browser_search_editing_clear_escape_and_reserved_chord_release() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let press_point = |point: rizz_vm::forge::control::LogicalPoint| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: 0,
            });
        };
        let key = |keysym: u32, text: u8, state: u32| {
            view.handle_native_event(native_view::NativeInputEvent::KeyPress {
                keysym,
                text,
                state,
            });
        };

        let (button, _, _) = view.test_browser_geometry();
        press_point(button);
        let (_, search, _) = view.test_browser_geometry();
        press_point(search);
        assert!(view.test_browser_search_focused());
        recorder.0.borrow_mut().clear();

        for character in "wobblex".chars() {
            key(character as u32, character as u8, 0);
        }
        key(0xff08, 0, 0);
        let (_, query, _, _) = view.test_browser_state();
        assert_eq!(query, "wobble", "Backspace must edit native browser search");
        key(0xffff, 0, 0);
        let (_, query, _, _) = view.test_browser_state();
        assert_eq!(query, "", "Delete must clear native browser search");

        for character in "rain".chars() {
            key(character as u32, character as u8, 0);
        }
        key(u32::from(b's'), b's', 4);
        assert!(
            !view.test_browser_search_focused(),
            "a host-reserved shortcut chord must release browser search focus"
        );
        let (open, query, _, _) = view.test_browser_state();
        assert!(open);
        assert_eq!(
            query, "rain",
            "host-reserved chords must not edit the query"
        );

        let (_, search, _) = view.test_browser_geometry();
        press_point(search);
        assert!(view.test_browser_search_focused());
        let osc_before_home = plugin.value(param_index(ID_OSC1_POS).unwrap());
        key(0xff50, 0, 0);
        assert_eq!(
            plugin.value(param_index(ID_OSC1_POS).unwrap()),
            osc_before_home,
            "browser-scoped Home must not reset the underlying rotary"
        );
        key(0xff1b, 0, 0);
        let (open, query, _, _) = view.test_browser_state();
        assert!(
            open,
            "Escape must keep the browser open while clearing scoped navigation"
        );
        assert_eq!(query, "");
        assert!(view.test_browser_search_focused());
        let (cursor, _) = view.test_browser_cursor_and_scroll();
        assert_eq!(
            cursor,
            Some(0),
            "Escape must restore the keyboard cursor to the selected factory identity"
        );
        key(0xff1b, 0, 0);
        assert!(
            !view.test_browser_search_focused(),
            "Escape with an already-empty query must release search focus to the host"
        );
        assert!(
            recorder.0.borrow().is_empty(),
            "browser search keys must not create parameter gestures or automation"
        );

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_host_modifier_bits_distinguish_ctrl_escape_from_plain_escape() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let press_point = |point: rizz_vm::forge::control::LogicalPoint| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: 0,
            });
        };
        let (button, _, _) = view.test_browser_geometry();
        press_point(button);
        let (_, search, _) = view.test_browser_geometry();
        press_point(search);
        assert!(view.test_browser_search_focused());
        for character in "rain".chars() {
            assert_eq!(
                view_ptr.onKeyDown(character as u32 as char16, 0, 0),
                kResultOk
            );
        }

        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_ESCAPE as int16,
                KeyModifier_::kControlKey as int16,
            ),
            kResultFalse,
            "explicit host Control bits must keep Ctrl+Escape host-owned"
        );
        assert!(
            !view.test_browser_search_focused(),
            "the host-reserved chord must still release browser keyboard capture"
        );
        let (_, query, _, _) = view.test_browser_state();
        assert_eq!(
            query, "rain",
            "Ctrl+Escape must not be treated as plain scoped Escape input"
        );

        let (_, search, _) = view.test_browser_geometry();
        press_point(search);
        assert!(view.test_browser_search_focused());
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultOk
        );
        let (_, query, _, _) = view.test_browser_state();
        assert_eq!(query, "", "plain Escape must clear the non-empty query");
        assert!(view.test_browser_search_focused());
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultOk
        );
        assert!(
            !view.test_browser_search_focused(),
            "plain Escape with an empty query must release focus"
        );

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[cfg(windows)]
#[test]
fn windows_child_key_messages_drive_browser_search_and_release_focus() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_CONTROL, VK_ESCAPE};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SendMessageW, WM_CHAR, WM_KEYDOWN};

    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let press_point = |point: rizz_vm::forge::control::LogicalPoint| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: 0,
            });
        };
        let (button, _, _) = view.test_browser_geometry();
        press_point(button);
        let (_, search, _) = view.test_browser_geometry();
        press_point(search);
        assert!(view.test_browser_search_focused());
        let child = view
            .test_native_child_handle()
            .expect("Windows editor child window");

        for character in "rainx".bytes() {
            SendMessageW(child as _, WM_CHAR, usize::from(character), 0);
        }
        let (_, query, _, _) = view.test_browser_state();
        assert_eq!(query, "rainx");
        SendMessageW(child as _, WM_KEYDOWN, VK_BACK as usize, 0);
        let (_, query, _, _) = view.test_browser_state();
        assert_eq!(query, "rain", "native Backspace must edit browser search");
        SendMessageW(child as _, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        let (open, query, _, _) = view.test_browser_state();
        assert!(
            open,
            "native Escape must keep the browser open while clearing search"
        );
        assert_eq!(query, "");
        assert!(view.test_browser_search_focused());
        SendMessageW(child as _, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        assert!(
            !view.test_browser_search_focused(),
            "plain Escape with an empty query must release search focus"
        );

        let (_, search, _) = view.test_browser_geometry();
        press_point(search);
        assert!(view.test_browser_search_focused());
        for character in "rain".bytes() {
            SendMessageW(child as _, WM_CHAR, usize::from(character), 0);
        }
        native_view::set_test_key_modifier_state(Some(4));
        SendMessageW(child as _, WM_KEYDOWN, VK_CONTROL as usize, 0);
        assert!(
            view.test_browser_search_focused(),
            "a bare native modifier must keep search focused until an actual chord arrives"
        );
        SendMessageW(child as _, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        native_view::set_test_key_modifier_state(None);
        assert!(
            !view.test_browser_search_focused(),
            "Ctrl+Escape must release keyboard capture back to the host"
        );
        let (_, query, _, _) = view.test_browser_state();
        assert_eq!(
            query, "rain",
            "Ctrl+Escape must be classified as host-reserved and must not clear search text"
        );

        let (_, search, _) = view.test_browser_geometry();
        press_point(search);
        assert!(view.test_browser_search_focused());
        SendMessageW(child as _, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        let (_, query, _, _) = view.test_browser_state();
        assert_eq!(
            query, "",
            "plain Escape separately clears the non-empty browser query"
        );
        assert!(view.test_browser_search_focused());
        SendMessageW(child as _, WM_KEYDOWN, VK_ESCAPE as usize, 0);
        assert!(!view.test_browser_search_focused());

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_compact_browser_overlay_intercepts_covered_rotary_input() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut compact = ViewRect {
            left: 0,
            top: 0,
            right: 720,
            bottom: 532,
        };
        assert_eq!(view_ptr.onSize(&mut compact), kResultOk);

        let control_bounds = crate::editor::scalar_control_bounds(2, 7, 720., 532.);
        let covered_point = control_bounds.center();
        assert_eq!(covered_point.x, 292.);
        assert_eq!(covered_point.y, 77.);
        assert!(
            (8. ..=308.).contains(&covered_point.x) && (34. ..=274.).contains(&covered_point.y),
            "test point must be inside the compact browser overlay"
        );

        let press = |point: rizz_vm::forge::control::LogicalPoint| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: 0,
            });
        };
        let release = |point: rizz_vm::forge::control::LogicalPoint| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: 0,
            });
        };
        let (button, _, _) = view.test_browser_geometry();
        press(button);
        assert!(view.test_browser_state().0);

        let osc1 = param_index(ID_OSC1_POS).unwrap();
        recorder.0.borrow_mut().clear();
        press(covered_point);
        assert!(
            recorder.0.borrow().is_empty(),
            "covered rotary input reached the scalar adapter through the browser overlay"
        );
        assert_eq!(plugin.value(osc1), 0.5);
        assert!(
            view.test_browser_state().0,
            "status-panel input must remain inside the open browser"
        );

        let (button, _, _) = view.test_browser_geometry();
        press(button);
        assert!(!view.test_browser_state().0);
        recorder.0.borrow_mut().clear();
        press(covered_point);
        release(covered_point);
        let events = recorder.0.borrow();
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0].0, 0,
            "uncovered rotary press must begin one gesture"
        );
        assert_eq!(events[1].0, 2, "rotary release must end that gesture");
        assert!(events.iter().all(|(_, id, _)| *id == ID_OSC1_POS));
        drop(events);

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn factory_browser_zero_match_keeps_clear_and_status_then_clear_restores_selection() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let press_point = |point: rizz_vm::forge::control::LogicalPoint| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: 0,
            });
        };
        let key = |keysym: u32, text: u8| {
            view.handle_native_event(native_view::NativeInputEvent::KeyPress {
                keysym,
                text,
                state: 0,
            });
        };

        let patch_before = plugin.control.lock().unwrap().patch_json.clone();
        let (button, _, _) = view.test_browser_geometry();
        press_point(button);
        let (_, search, _) = view.test_browser_geometry();
        press_point(search);
        for character in "zzzz-none".chars() {
            key(character as u32, character as u8);
        }

        let (open, query, matches, rows) = view.test_browser_state();
        assert!(open);
        assert_eq!(query, "zzzz-none");
        assert_eq!(matches, 0);
        assert_eq!(rows, 0);
        assert!(view.test_paint_has_text("No presets match"));
        assert!(view.test_paint_has_text("Clear"));
        assert!(view.test_paint_has_text("0 /"));

        press_point(view.test_browser_clear_center());
        let (open, query, matches, _) = view.test_browser_state();
        assert!(open);
        assert_eq!(query, "");
        assert!(matches > 0);
        assert!(view.test_browser_search_focused());
        let (cursor, _) = view.test_browser_cursor_and_scroll();
        assert_eq!(
            cursor,
            Some(0),
            "Clear must restore the cursor to the selected factory preset without mutating it"
        );
        assert_eq!(plugin.control.lock().unwrap().patch_json, patch_before);

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn factory_browser_cursor_scrolls_into_view_once_without_manual_snap_back() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let press_point = |point: rizz_vm::forge::control::LogicalPoint| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: 0,
            });
        };

        let (button, _, _) = view.test_browser_geometry();
        press_point(button);
        let (_, search, _) = view.test_browser_geometry();
        press_point(search);
        for _ in 0..12 {
            view.handle_native_event(native_view::NativeInputEvent::KeyPress {
                keysym: 0xff54,
                text: 0,
                state: 0,
            });
        }
        let (cursor, scrolled) = view.test_browser_cursor_and_scroll();
        assert_eq!(cursor, Some(11));
        assert!(
            scrolled > 0.,
            "moving the keyboard cursor below the viewport must scroll it into view once"
        );

        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: search.x.round() as i32,
            y: search.y.round() as i32,
            button: 4,
            state: 0,
        });
        let (_, manual_scroll) = view.test_browser_cursor_and_scroll();
        assert!(
            manual_scroll < scrolled,
            "manual mouse-wheel scrolling must be able to move away from the cursor row"
        );
        view.handle_native_event(native_view::NativeInputEvent::Expose);
        let (_, after_repaint) = view.test_browser_cursor_and_scroll();
        assert_eq!(
            after_repaint, manual_scroll,
            "a repaint without cursor movement must not recenter or snap back"
        );

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn factory_browser_stale_row_indices_fail_before_patch_mutation() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        assert!(view.test_choose_factory_match("rain chain", 0, None));
        let before = plugin.control.lock().unwrap().patch_json.clone();
        assert!(!view.test_choose_factory_match("rain chain", 1, None));
        assert_eq!(plugin.control.lock().unwrap().patch_json, before);
        assert!(!view.test_choose_factory_match("rain chain", 0, Some("Wobble 1/8T")));
        assert_eq!(
            plugin.control.lock().unwrap().patch_json,
            before,
            "an in-range row with a stale identity must not activate a different preset"
        );
        assert!(!view.test_choose_factory_match("no such factory preset", 0, None));
        assert_eq!(plugin.control.lock().unwrap().patch_json, before);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn shared_interaction_vectors_validate_against_plugin_conformance_target() {
    let target = rizz_vm::forge::Target {
        track: TrackId::new(),
        slot: DeviceId::new(),
        revision: 1,
    };
    let scalar = rizz_vm::forge::vectors::scalar_vectors();
    let direct = rizz_vm::forge::vectors::direct_vectors();
    let topology = rizz_vm::forge::vectors::topology_vectors();
    assert_eq!(scalar.len(), 18);
    assert_eq!(direct.len(), 9);
    assert_eq!(topology.len(), 6);

    for vector in scalar {
        let report = rizz_vm::forge::vectors::validate_scalar_vector(vector, target)
            .unwrap_or_else(|error| panic!("{}: {error}", vector.id));
        assert_eq!(report.vector_id, vector.id);
    }
    for vector in direct {
        let report = rizz_vm::forge::vectors::validate_direct_vector(vector, target)
            .unwrap_or_else(|error| panic!("{}: {error}", vector.id));
        assert_eq!(report.vector_id, vector.id);
    }
    for vector in topology {
        let report = rizz_vm::forge::vectors::validate_topology_vector(vector, target)
            .unwrap_or_else(|error| panic!("{}: {error}", vector.id));
        assert_eq!(report.vector_id, vector.id);
    }
    let rotary = rizz_vm::forge::vectors::validate_rotary_control_vectors(target)
        .unwrap_or_else(|error| panic!("rotary control vectors: {error}"));
    assert_eq!(rotary.host_backed_keys.len(), 7);
    assert!(rotary.modifiers.shift.fine);
    assert!(!rotary.modifiers.shift.host_reserved);
    assert!(rotary.modifiers.control.host_reserved);
    assert!(rotary.modifiers.alternate.host_reserved);
    assert!(rotary.modifiers.command.host_reserved);
    assert!((rotary.drag_continuity.coarse_after_first_move - 0.1).abs() < 1e-12);
    assert_eq!(
        rotary.drag_continuity.shift_press_position, rotary.drag_continuity.coarse_after_first_move,
        "shared vectors forbid retroactive Shift rescaling"
    );
    assert_eq!(
        rotary.drag_continuity.unreserved_resume_position,
        rotary.drag_continuity.reserved_noise_position,
        "shared vectors require re-anchoring after host-reserved drag noise"
    );
    assert!(rotary.drag_continuity.cancel_restored);
    let browser = rizz_vm::forge::vectors::validate_factory_browser_vectors(target)
        .unwrap_or_else(|error| panic!("factory browser vectors: {error}"));
    assert!(browser.cancel_restored_opening_patch);
    assert!(browser.explicit_choice_cleared_query);
    assert!(browser.explicit_choice_cleared_cursor);
    let session = rizz_vm::forge::vectors::validate_session_workflow(target)
        .unwrap_or_else(|error| panic!("factory session workflow: {error}"));
    assert!(session.cancel_restored_opening_patch);
    assert!(session.apply_replaced_patch);
    assert!(session.stale_editor_apply_rejected);
    let stale = rizz_vm::forge::vectors::validate_stale_apply_fixture(target)
        .unwrap_or_else(|error| panic!("stale Apply fixture: {error}"));
    assert!(stale.dirty_preserved);
    let envelope = rizz_vm::forge::vectors::validate_envelope_adsr_vectors(target)
        .unwrap_or_else(|error| panic!("envelope ADSR vectors: {error}"));
    assert_eq!(envelope.focus_keys.len(), 8);
    assert_eq!(envelope.focus_keys[0], "env1.attack");
    assert_eq!(envelope.focus_keys[7], "env1.retrigger");
    assert!(envelope.sustain_cancel_restored_opening_patch);
    assert_eq!(envelope.preview_sample_count, 192);
    assert_eq!(envelope.retrigger_mode, "legato");
    let filter = rizz_vm::forge::vectors::validate_filter_response_vectors(target)
        .unwrap_or_else(|error| panic!("filter response vectors: {error}"));
    assert_eq!(filter.focus_order, [1, 2, 3, 4, 5]);
    assert!(filter.off_preview_flat);
    assert!(!filter.off_direct_manipulation_enabled);
    assert!(filter.resonance_cancel_restored_opening_patch);
    let oscillator = rizz_vm::forge::vectors::validate_oscillator_section_vectors(target)
        .unwrap_or_else(|error| panic!("oscillator section vectors: {error}"));
    assert_eq!(oscillator.focus_order, (1..=11).collect::<Vec<_>>());
    assert!(oscillator.preview_matches_canonical_analysis);
    assert!(oscillator.active_frames_follow_independent_positions);
    assert!(oscillator.position_cancel_restored_opening_patch);
    assert!(oscillator.stale_frame_bank_rejected);
    let lfo = rizz_vm::forge::vectors::validate_lfo_section_vectors(target)
        .unwrap_or_else(|error| panic!("LFO section vectors: {error}"));
    assert_eq!(lfo.focus_order, (1..=12).collect::<Vec<_>>());
    assert_eq!(lfo.focus_keys[0], "lfo1.shape");
    assert_eq!(lfo.focus_keys[11], "lfo1.count");
    assert!(lfo.free_rate_enabled_after_free_sync);
    assert!(lfo.division_disabled_while_origin_free);
    assert!(lfo.width_enabled_for_pulse);
    assert!(lfo.count_enabled_for_steps);
    assert!(lfo.waveform_hidden_for_pattern);
    assert!(lfo.preview_matches_canonical_analysis);
    assert!(lfo.gate_matches_canonical_analysis);
    assert!(lfo.phase_cancel_restored_opening_patch);
    assert_eq!(lfo.independent_rate_labels, ["2.00 Hz", "4.00 Hz"]);
    assert!(lfo.compact_hit_geometry_valid);
    assert!(lfo.expanded_hit_geometry_valid);
    let matrix = rizz_vm::forge::vectors::validate_matrix_section_vectors(target)
        .unwrap_or_else(|error| panic!("matrix section vectors: {error}"));
    assert_eq!(matrix.default_add_slot, 1);
    assert_eq!(matrix.source_choice_count, 22);
    assert_eq!(matrix.via_choice_count, 23);
    assert_eq!(
        matrix.exact_edit_values,
        ["lfo2", "macro1", "osc1.pos", "-0.250"]
    );
    assert!((matrix.negative_depth_normalized - 0.375).abs() < 1e-12);
    assert!(matrix.removal_cleared_route_and_override);
    assert!(matrix.cancel_restored_opening_patch);
    assert!(matrix.depth_cancel_restored_implicit_representation);
    assert_eq!(matrix.depth_cancel_restored_readout, "0.320");
    assert!(matrix.full_matrix_full);
    assert!(matrix.full_matrix_add_hidden);
    assert_eq!(matrix.full_matrix_last_remove_focus_order, 80);
    assert_eq!(matrix.full_matrix_add_after_removal_slot, Some(16));
    assert!(matrix.invalid_input_preserved_patch);
    assert!(matrix.compact_hit_geometry_valid);
    assert!(matrix.expanded_hit_geometry_valid);
    assert_eq!(matrix.compact_focus_orders, [1, 2, 3, 4, 5]);
    assert_eq!(matrix.unordered_file_slot_order, [1, 2]);
    assert!(matrix.unordered_file_focus_order_valid);
    let peak = rizz_vm::forge::vectors::validate_peak_indicator_vectors()
        .unwrap_or_else(|error| panic!("peak indicator vectors: {error}"));
    assert!(peak.over_latch_survives_lower_current);
    assert!(peak.reset_cleared_over_latch);
    assert!(peak.reset_over_baseline_survives_quieter_input);
    assert!(peak.invalid_input_preserved_state);
    assert!(peak.unavailable_after_mark);
    assert_eq!(peak.reset_focus_order, 1);
    let accessibility = rizz_vm::forge::vectors::validate_accessibility_vectors(target)
        .unwrap_or_else(|error| panic!("accessibility vectors: {error}"));
    assert!(!accessibility.sections.is_empty());
    assert_eq!(accessibility.controls.len(), 8);
    assert_eq!(accessibility.typed_entry_vectors.len(), 5);
    assert_eq!(accessibility.editable_value_vectors.len(), 5);
    let rotary_keys = [
        "filter1.cutoff",
        "filter2.cutoff",
        "osc1.pos",
        "osc2.pos",
        "osc1.level",
        "osc2.level",
        "glide.time",
    ];
    assert_eq!(accessibility.rotary_surface.ordered_keys, rotary_keys);
    assert_eq!(accessibility.rotary_surface.controls.len(), 7);
    for (index, control) in accessibility.rotary_surface.controls.iter().enumerate() {
        assert_eq!(control.key, rotary_keys[index]);
        assert_eq!(control.focus_index, index);
        assert_eq!(
            control.previous_focus_key,
            rotary_keys[(index + rotary_keys.len() - 1) % rotary_keys.len()]
        );
        assert_eq!(
            control.next_focus_key,
            rotary_keys[(index + 1) % rotary_keys.len()]
        );
        assert!(!control.accessibility_label.is_empty());
        assert!(!control.accessibility_help.is_empty());
        assert!(!control.default_readout.is_empty());
        assert!(!control.value_announcement.is_empty());
        assert!(control.invalid_rejected);
        assert!(control.invalid_retry_committed);
        assert!(control.fine_step_is_tighter);
        assert!(control.escape_cancel_restored);
        assert!(control.reset_committed);
        assert!(control.reset_restored_default);
    }
}

#[test]
fn env1_local_scalar_edits_publish_patch_without_host_automation_events() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        assert_eq!(edit.getParameterCount(), PARAM_COUNT as i32);
        let view = recording_editor(&plugin);
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.73), kResultOk);

        assert_eq!(view.begin_scalar("env1.attack"), kResultOk);
        assert_eq!(view.type_scalar("0.25"), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);
        let patch: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(patch["set"]["env1.attack"], serde_json::json!(0.025));
        assert_eq!(
            patch["set"]["osc1.pos"],
            serde_json::json!(0.73),
            "local ENV publication must preserve the current host-backed scalar overlay"
        );
        assert_eq!(
            view.test_factory_status(),
            Some((
                "Wobble 1/8T".into(),
                "Modified".into(),
                "Local changes".into()
            ))
        );

        assert_eq!(view.begin_scalar("env1.decay"), kResultOk);
        assert_eq!(view.change_plain_scalar(2.), kResultOk);
        assert_eq!(view.cancel_scalar(), kResultOk);
        let patch: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert!(
            patch["set"].get("env1.decay").is_none(),
            "local cancellation must restore the original implicit decay entry"
        );

        assert_eq!(view.begin_scalar("env1.attack"), kResultOk);
        assert_eq!(view.step_active_scalar(1., true), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);
        let patch: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert!(
            (patch["set"]["env1.attack"].as_f64().unwrap() - 0.026).abs() < 1e-12,
            "Shift-fine ENV movement must use the canonical 0.001 normalized step"
        );

        assert_eq!(view.begin_scalar("env1.retrigger"), kResultOk);
        assert_eq!(view.step_active_scalar(1., false), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);
        let patch: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(patch["set"]["env1.retrigger"], serde_json::json!("legato"));
        let events = recorder.0.borrow();
        assert_eq!(
            events.len(),
            3,
            "one dirty restart per commit: {:?}",
            events
        );
        assert!(
            events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "ENV1 local lanes must emit only dirty restarts, never host automation gestures: {:?}",
            events
        );
        drop(events);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn env1_local_patch_swap_preserves_pending_host_write_over_prior_writeback() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        let audio = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        prepare(&component, &audio, 128);
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.2), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();

        {
            let outgoing = &mut *plugin.exchange.generation_ptr();
            outgoing.render.automation.count[index] = 1;
            outgoing.render.automation.points[index][0] = (0, 0.91);
            plugin
                .exchange
                .note_automation_writeback(&outgoing.render.automation);
            outgoing.params.values[index].store(0.91f64.to_bits(), Relaxed);
        }

        let view = recording_editor(&plugin);
        assert_eq!(view.begin_scalar("env1.attack"), kResultOk);
        assert_eq!(view.type_scalar("0.25"), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);

        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.7), kResultOk);
        plugin.apply_published();
        assert_eq!(
            plugin.value(index),
            0.7,
            "writeback from before the ENV publication must not overwrite a newer pending host edit"
        );
        let session = decode_session_state(&save_state_bytes(&component)).unwrap();
        assert_eq!(session.params[index], 0.7);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn env1_edit_over_pending_preset_does_not_carry_prior_preset_automation() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        let audio = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        prepare(&component, &audio, 128);
        let index = param_index(ID_OSC1_POS).unwrap();

        assert!(plugin.select_factory_preset("Rain Chain"));
        let preset_value = plugin.value(index);
        assert_ne!(preset_value, 0.91);
        {
            let outgoing = &mut *plugin.exchange.generation_ptr();
            outgoing.render.automation.count[index] = 1;
            outgoing.render.automation.points[index][0] = (0, 0.91);
            plugin
                .exchange
                .note_automation_writeback(&outgoing.render.automation);
            outgoing.params.values[index].store(0.91f64.to_bits(), Relaxed);
        }

        let view = recording_editor(&plugin);
        assert_eq!(view.begin_scalar("env1.attack"), kResultOk);
        assert_eq!(view.type_scalar("0.25"), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);
        plugin.apply_published();

        assert_eq!(
            plugin.value(index),
            preset_value,
            "automation belonging to the prior preset must not contaminate the pending replacement"
        );
        let session = decode_session_state(&save_state_bytes(&component)).unwrap();
        assert_eq!(session.params[index], preset_value);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn env1_local_patch_swap_carries_racing_host_automation_writeback() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        let audio = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        prepare(&component, &audio, 128);
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.2), kResultOk);
        let view = recording_editor(&plugin);

        assert_eq!(view.begin_scalar("env1.attack"), kResultOk);
        assert_eq!(view.type_scalar("0.25"), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);

        let outgoing = &mut *plugin.exchange.generation_ptr();
        outgoing.render.automation.count[2] = 1;
        outgoing.render.automation.points[2][0] = (0, 0.91);
        outgoing.params.values[2].store(0.91f64.to_bits(), Relaxed);
        plugin
            .exchange
            .note_automation_writeback(&outgoing.render.automation);
        plugin.apply_published();

        let carried =
            f64::from_bits(plugin.control.lock().unwrap().current_params.values[2].load(Relaxed));
        assert_eq!(
            carried, 0.91,
            "automation written to the outgoing generation before adoption must survive the local ENV swap"
        );
        let session = decode_session_state(&save_state_bytes(&component)).unwrap();
        assert_eq!(
            session.params[2], 0.91,
            "the carried host value must also be the value serialized in session state"
        );
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_env1_section_renders_canonical_curve_and_binds_native_lane_input() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut wide = ViewRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        assert_eq!(view_ptr.onSize(&mut wide), kResultOk);
        let (expanded_centers, expanded_attack, expanded_retrigger) = view.test_env_geometry();
        assert_eq!(expanded_centers.len(), 7);
        let expanded_attack = expanded_attack.expect("expanded ENV1 attack hit region");
        assert_eq!(expanded_attack.width, 76.);
        assert!(expanded_retrigger.x > 0.);
        assert!(view.test_paint_has_text("ENV 1 / ADSR"));
        assert!(view.test_paint_has_text("Retrigger ·"));
        let curve_lines = view
            .last_paint_commands()
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    crate::native_view::PaintCommand::Line {
                        color: 0x0075_c7aa,
                        width: 1,
                        ..
                    }
                )
            })
            .count();
        assert!(
            curve_lines >= 150,
            "canonical 192-point envelope preview must paint as a dense polyline, got {curve_lines} qualifying segments"
        );

        recorder.0.borrow_mut().clear();
        let before = plugin.control.lock().unwrap().patch_json.clone();
        let attack_center = expanded_centers[0];
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: attack_center.x.round() as i32,
            y: attack_center.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: attack_center.x.round() as i32,
            y: attack_center.y.round() as i32 - 30,
            state: 1,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: attack_center.x.round() as i32,
            y: attack_center.y.round() as i32 - 30,
            button: 1,
            state: 0,
        });
        let after = plugin.control.lock().unwrap().patch_json.clone();
        assert_ne!(
            before, after,
            "native ENV1 attack hit/drag must reach the local canonical lane"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "native ENV1 lane input must emit only its dirty restart, never host automation: {:?}",
            events
        );
        drop(events);

        let mut compact = ViewRect {
            left: 0,
            top: 0,
            right: 720,
            bottom: 532,
        };
        assert_eq!(view_ptr.onSize(&mut compact), kResultOk);
        let (compact_centers, compact_attack, compact_retrigger) = view.test_env_geometry();
        assert_eq!(compact_centers.len(), 7);
        let compact_attack = compact_attack.expect("compact ENV1 attack hit region");
        assert_eq!(compact_attack.width, 60.);
        assert!(compact_retrigger.y < 532.);
        assert!(compact_centers.iter().all(|point| point.y < 532.));
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: compact_retrigger.x.round() as i32,
            y: compact_retrigger.y.round() as i32,
            button: 1,
            state: 0,
        });
        let patch: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(
            patch["set"]["env1.retrigger"],
            serde_json::json!("legato"),
            "native retrigger choice input must cycle the DSP-backed canonical choice"
        );
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: compact_retrigger.x.round() as i32,
            y: compact_retrigger.y.round() as i32,
            button: 1,
            state: 1,
        });
        let reversed: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(
            reversed["set"]["env1.retrigger"],
            serde_json::json!("restart"),
            "Shift+click must reverse-cycle the retrigger choice"
        );

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_filter_sections_bind_canonical_controls_and_atomic_direct_drag() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut wide = ViewRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        assert_eq!(view_ptr.onSize(&mut wide), kResultOk);
        let filter_geometry = view.test_filter_geometry();
        let page_button = filter_geometry.page_button;
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: page_button.x.round() as i32,
            y: page_button.y.round() as i32,
            button: 1,
            state: 0,
        });
        assert!(view.test_paint_has_text("FILTER 1 / RESPONSE"));
        assert!(view.test_paint_has_text("FILTER 2 / RESPONSE"));
        assert!(view.test_paint_has_text("Small-signal response peak"));
        let response_lines = view
            .last_paint_commands()
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    crate::native_view::PaintCommand::Line {
                        color: 0x0075_c7aa,
                        width: 1,
                        ..
                    }
                )
            })
            .count();
        assert!(
            response_lines >= 250,
            "both canonical 128-point response previews must paint as dense polylines, got {response_lines} qualifying segments"
        );

        let filter_geometry = view.test_filter_geometry();
        let cutoff_centers = filter_geometry.cutoff_centers;
        let resonance_centers = filter_geometry.resonance_centers;
        let previews = filter_geometry.preview_bounds;
        let choice_centers = filter_geometry.choice_centers;
        assert_eq!(cutoff_centers.len(), 2);
        assert_eq!(resonance_centers.len(), 2);
        assert_eq!(choice_centers.len(), 6);
        assert!(previews[0].width >= 600.);
        assert!(previews[1].width >= 600.);

        recorder.0.borrow_mut().clear();
        let before = plugin.control.lock().unwrap().patch_json.clone();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: choice_centers[1].x.round() as i32,
            y: choice_centers[1].y.round() as i32,
            button: 1,
            state: 0,
        });
        let cascade_patch: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(
            cascade_patch["set"]["filter1.cascade"],
            serde_json::json!(true),
            "native cascade choice input must cycle the canonical structural lane"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "filter choice input must emit only its dirty restart, never host automation: {:?}",
            events
        );
        drop(events);

        recorder.0.borrow_mut().clear();
        let resonance_before: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        let resonance_before = resonance_before["set"].get("filter1.resonance").cloned();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: resonance_centers[0].x.round() as i32,
            y: resonance_centers[0].y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: resonance_centers[0].x.round() as i32,
            y: resonance_centers[0].y.round() as i32 - 24,
            state: 1,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: resonance_centers[0].x.round() as i32,
            y: resonance_centers[0].y.round() as i32 - 24,
            button: 1,
            state: 0,
        });
        let resonance_after: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_ne!(
            resonance_before,
            resonance_after["set"].get("filter1.resonance").cloned(),
            "native resonance rotary input must edit the structural canonical lane"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "resonance rotary input must emit only its dirty restart, never host automation: {:?}",
            events
        );
        drop(events);

        recorder.0.borrow_mut().clear();
        let direct_before: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        let direct_cutoff_before = direct_before["set"].get("filter1.cutoff").cloned();
        let direct_resonance_before = direct_before["set"].get("filter1.resonance").cloned();
        let start = previews[0].center();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: start.x.round() as i32,
            y: start.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: start.x.round() as i32 + 80,
            y: start.y.round() as i32 - 40,
            state: 1,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: start.x.round() as i32 + 80,
            y: start.y.round() as i32 - 40,
            button: 1,
            state: 0,
        });
        let direct_after: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_ne!(
            direct_cutoff_before,
            direct_after["set"].get("filter1.cutoff").cloned(),
            "horizontal response drag must edit cutoff"
        );
        assert_ne!(
            direct_resonance_before,
            direct_after["set"].get("filter1.resonance").cloned(),
            "vertical response drag must edit resonance atomically in the same local patch edit"
        );
        assert_ne!(
            before,
            plugin.control.lock().unwrap().patch_json,
            "filter direct and choice input must publish complete patch replacements"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "direct response drag must not open cutoff host automation: {:?}",
            events
        );
        drop(events);
        let published_cutoff = direct_after["set"]["filter1.cutoff"]
            .as_f64()
            .expect("direct drag must publish cutoff into the patch");
        assert!(
            (edit.getParamNormalized(ID_FILTER1_CUTOFF) - published_cutoff).abs() < 1e-12,
            "direct local publication must refresh the host-visible cutoff value without an automation gesture"
        );

        recorder.0.borrow_mut().clear();
        let cancel_before = plugin.control.lock().unwrap().patch_json.clone();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: start.x.round() as i32,
            y: start.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: start.x.round() as i32 - 70,
            y: start.y.round() as i32 + 35,
            state: 1,
        });
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultOk,
            "Escape must cancel the active response drag"
        );
        assert_eq!(
            plugin.control.lock().unwrap().patch_json,
            cancel_before,
            "cancelled response drags must restore exact opening state without publishing a replacement"
        );
        assert!(
            recorder.0.borrow().is_empty(),
            "cancelled response drags must emit neither automation nor dirty restarts"
        );

        let off_before = plugin.control.lock().unwrap().patch_json.clone();
        let off_start = previews[1].center();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: off_start.x.round() as i32,
            y: off_start.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: off_start.x.round() as i32 + 70,
            y: off_start.y.round() as i32 - 35,
            state: 1,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: off_start.x.round() as i32 + 70,
            y: off_start.y.round() as i32 - 35,
            button: 1,
            state: 0,
        });
        assert_eq!(
            plugin.control.lock().unwrap().patch_json,
            off_before,
            "filter2 is off in the factory patch, so its flat response preview must reject direct manipulation"
        );

        recorder.0.borrow_mut().clear();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: cutoff_centers[0].x.round() as i32,
            y: cutoff_centers[0].y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: cutoff_centers[0].x.round() as i32,
            y: cutoff_centers[0].y.round() as i32 - 12,
            state: 1,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: cutoff_centers[0].x.round() as i32,
            y: cutoff_centers[0].y.round() as i32 - 12,
            button: 1,
            state: 0,
        });
        let events = recorder.0.borrow();
        assert_eq!(
            events
                .iter()
                .filter(|(kind, id, _)| *kind == 0 && *id == ID_FILTER1_CUTOFF)
                .count(),
            1,
            "independent cutoff rotary input must open host automation: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|(kind, id, _)| *kind == 1 && *id == ID_FILTER1_CUTOFF),
            "independent cutoff rotary input must perform host automation: {events:?}"
        );
        assert_eq!(
            events
                .iter()
                .filter(|(kind, id, _)| *kind == 2 && *id == ID_FILTER1_CUTOFF)
                .count(),
            1,
            "independent cutoff rotary input must close host automation: {events:?}"
        );
        drop(events);

        let mut narrow = ViewRect {
            left: 0,
            top: 0,
            right: 500,
            bottom: 532,
        };
        assert_eq!(view_ptr.onSize(&mut narrow), kResultOk);
        let narrow_geometry = view.test_filter_geometry();
        let narrow_previews = narrow_geometry.preview_bounds;
        let selectors = narrow_geometry.selector_centers;
        assert_eq!(
            selectors.len(),
            2,
            "single-column narrow filter layout must expose the F1/F2 selector"
        );
        assert!(narrow_previews[0].width >= 280.);
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: selectors[1].x.round() as i32,
            y: selectors[1].y.round() as i32,
            button: 1,
            state: 0,
        });
        assert!(view.test_paint_has_text("FILTER 2 / RESPONSE"));

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_oscillator_sections_bind_canonical_controls_and_host_backed_direct_position() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut wide = ViewRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        assert_eq!(view_ptr.onSize(&mut wide), kResultOk);
        let page_button = view.test_oscillator_geometry().page_button;
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: page_button.x.round() as i32,
            y: page_button.y.round() as i32,
            button: 1,
            state: 0,
        });
        assert!(view.test_paint_has_text("OSC 1 / SOURCE"));
        assert!(view.test_paint_has_text("OSC 2 / SOURCE"));
        assert_eq!(view.test_focused_control(), 2);
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
            kResultOk
        );
        assert_eq!(
            view.test_focused_control(),
            4,
            "Tab must advance from oscillator position focus order 3 to level focus order 4"
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
            kResultOk
        );
        assert_eq!(
            view.test_focused_control(),
            25,
            "Tab must then reach warp amount focus order 5 before the tuning lanes"
        );
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_TAB as int16,
                KeyModifier_::kShiftKey as int16,
            ),
            kResultOk
        );
        assert_eq!(
            view.test_focused_control(),
            4,
            "Shift+Tab must reverse the canonical oscillator focus order"
        );

        let waveform_lines = view
            .last_paint_commands()
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    crate::native_view::PaintCommand::Line {
                        color: 0x0075_c7aa,
                        width: 1,
                        ..
                    }
                )
            })
            .count();
        assert!(
            waveform_lines >= 400,
            "both canonical wavetable previews must paint as dense downsampled polylines, got {waveform_lines}"
        );

        let geometry = view.test_oscillator_geometry();
        let position_centers = geometry.position_centers;
        let level_centers = geometry.level_centers;
        let local_centers = geometry.local_centers;
        let previews = geometry.preview_bounds;
        let choice_centers = geometry.choice_centers;
        assert_eq!(position_centers.len(), 2);
        assert_eq!(level_centers.len(), 2);
        assert_eq!(local_centers.len(), 12);
        assert_eq!(geometry.integer_centers.len(), 2);
        assert_eq!(choice_centers.len(), 4);
        assert!(previews[0].width >= 600.);
        assert!(previews[1].width >= 600.);

        recorder.0.borrow_mut().clear();
        let warp_before: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        let warp_before = warp_before["set"].get("osc1.warp.mode").cloned();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: choice_centers[1].x.round() as i32,
            y: choice_centers[1].y.round() as i32,
            button: 1,
            state: 0,
        });
        let warp_after: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_ne!(
            warp_before,
            warp_after["set"].get("osc1.warp.mode").cloned(),
            "native warp-mode choice input must cycle the canonical structural choice"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "oscillator choice input must emit only its dirty restart, never host automation: {:?}",
            events
        );
        drop(events);

        recorder.0.borrow_mut().clear();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: choice_centers[0].x.round() as i32,
            y: choice_centers[0].y.round() as i32,
            button: 1,
            state: 0,
        });
        let table_after: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(
            table_after["set"]["osc1.table"].as_str(),
            Some("Felt Tooth"),
            "table choice input must cycle the canonical oscillator recipe"
        );
        assert!(view.test_paint_has_text("Wavetable · Felt Tooth"));
        assert!(
            view.last_paint_commands()
                .iter()
                .filter(|command| {
                    matches!(
                        command,
                        crate::native_view::PaintCommand::Line {
                            color: 0x0075_c7aa,
                            width: 1,
                            ..
                        }
                    )
                })
                .count()
                >= 400,
            "changing table must rebuild the cached canonical analysis frame bank"
        );
        recorder.0.borrow_mut().clear();

        recorder.0.borrow_mut().clear();
        let detune_before: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        let detune_before = detune_before["set"].get("osc1.detune").cloned();
        let detune = local_centers[1];
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: detune.x.round() as i32,
            y: detune.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: detune.x.round() as i32,
            y: detune.y.round() as i32 - 24,
            state: 1,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: detune.x.round() as i32,
            y: detune.y.round() as i32 - 24,
            button: 1,
            state: 0,
        });
        let detune_after: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_ne!(
            detune_before,
            detune_after["set"].get("osc1.detune").cloned(),
            "native detune rotary input must edit the structural canonical lane"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "oscillator tuning rotary input must emit only its dirty restart, never host automation: {:?}",
            events
        );
        drop(events);

        assert_eq!(view.begin_scalar("osc1.detune"), kResultOk);
        assert_eq!(view.type_scalar("25 cents"), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);
        let typed: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert!(
            (typed["set"]["osc1.detune"].as_f64().unwrap() - 0.25).abs() < 1e-12,
            "exact detune entry must use canonical physical-unit parsing and write normalized wire state"
        );
        assert_eq!(view.begin_scalar("osc1.detune"), kResultOk);
        assert_eq!(view.reset_scalar(), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);
        let reset: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert!(
            (reset["set"]["osc1.detune"].as_f64().unwrap() - 0.1).abs() < 1e-12,
            "canonical detune reset must restore 10 cents without disturbing independent oscillator state"
        );

        recorder.0.borrow_mut().clear();
        let unison_bounds = geometry.integer_bounds[0];
        let unison_center = unison_bounds.center();
        let click = |x: f32, y: f32| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: x.round() as i32,
                y: y.round() as i32,
                button: 1,
                state: 0,
            });
        };
        click(unison_center.x, unison_center.y);
        let center_unison: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(
            center_unison["set"]["osc1.unison"].as_u64().unwrap_or(1),
            1,
            "a center click on the integer stepper must focus without editing"
        );
        assert!(
            recorder.0.borrow().is_empty(),
            "a no-edit integer-stepper center click must not publish a structural replacement"
        );
        click(unison_center.x, unison_bounds.y + 21.);
        let stepped_unison: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(
            stepped_unison["set"]["osc1.unison"].as_u64(),
            Some(2),
            "the upper integer-stepper zone must step unison by exactly one voice"
        );
        click(unison_center.x, unison_center.y);
        click(unison_center.x, unison_center.y);
        let reset_unison: serde_json::Value =
            serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
        assert_eq!(
            reset_unison["set"]["osc1.unison"].as_u64(),
            Some(1),
            "a rapid double-click in the integer-stepper center zone must reset canonically"
        );
        let events = recorder.0.borrow();
        assert!(
            !events.is_empty() && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "integer unison input must use structural dirty restarts only: {:?}",
            events
        );
        drop(events);

        recorder.0.borrow_mut().clear();
        let osc1_pos_before = edit.getParamNormalized(ID_OSC1_POS);
        let osc2_pos_before = edit.getParamNormalized(ID_OSC2_POS);
        let start = previews[0].center();
        let end_x = start.x + previews[0].width * 0.25;
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: start.x.round() as i32,
            y: start.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: end_x.round() as i32,
            y: start.y.round() as i32,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: end_x.round() as i32,
            y: start.y.round() as i32,
            button: 1,
            state: 0,
        });
        let osc1_pos_after = edit.getParamNormalized(ID_OSC1_POS);
        assert!(osc1_pos_after > osc1_pos_before);
        assert_eq!(
            edit.getParamNormalized(ID_OSC2_POS),
            osc2_pos_before,
            "oscillator preview drags must remain independent per oscillator"
        );
        assert!(
            (edit.getParamNormalized(ID_OSC1_POS) - osc1_pos_after).abs() < 1e-12,
            "direct oscillator position input must publish through the host-backed parameter bank"
        );
        let events = recorder.0.borrow();
        assert_eq!(
            events
                .iter()
                .filter(|(kind, id, _)| *kind == 0 && *id == ID_OSC1_POS)
                .count(),
            1,
            "direct oscillator position input must open host automation: {events:?}"
        );
        assert!(
            events
                .iter()
                .any(|(kind, id, _)| *kind == 1 && *id == ID_OSC1_POS),
            "direct oscillator position input must perform host automation: {events:?}"
        );
        assert_eq!(
            events
                .iter()
                .filter(|(kind, id, _)| *kind == 2 && *id == ID_OSC1_POS)
                .count(),
            1,
            "direct oscillator position input must close host automation: {events:?}"
        );
        assert!(
            events.iter().all(|(_, id, _)| *id == ID_OSC1_POS),
            "direct oscillator position input must not create structural or unrelated host events: {events:?}"
        );
        drop(events);

        let center_osc1_before = edit.getParamNormalized(ID_OSC1_POS);
        let center_osc2_before = edit.getParamNormalized(ID_OSC2_POS);
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: start.x.round() as i32,
            y: start.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: start.x.round() as i32,
            y: start.y.round() as i32,
            button: 1,
            state: 0,
        });
        assert_eq!(
            edit.getParamNormalized(ID_OSC1_POS),
            center_osc1_before,
            "a center click without travel must not edit oscillator position"
        );
        assert_eq!(edit.getParamNormalized(ID_OSC2_POS), center_osc2_before);

        recorder.0.borrow_mut().clear();
        let cancel_host_before = edit.getParamNormalized(ID_OSC1_POS);
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: start.x.round() as i32,
            y: start.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: (start.x - previews[0].width * 0.2).round() as i32,
            y: start.y.round() as i32,
            state: 0,
        });
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultOk,
            "Escape must cancel the active oscillator preview drag"
        );
        assert!(
            (edit.getParamNormalized(ID_OSC1_POS) - cancel_host_before).abs() < 1e-12,
            "cancelled oscillator preview drags must restore the host-backed opening representation"
        );

        let mut narrow = ViewRect {
            left: 0,
            top: 0,
            right: 500,
            bottom: 720,
        };
        assert_eq!(view_ptr.onSize(&mut narrow), kResultOk);
        let narrow_geometry = view.test_oscillator_geometry();
        let selectors = narrow_geometry.selector_centers;
        assert_eq!(
            selectors.len(),
            2,
            "single-column narrow oscillator layout must expose the O1/O2 selector"
        );
        assert!(narrow_geometry.preview_bounds[0].width >= 280.);
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: selectors[1].x.round() as i32,
            y: selectors[1].y.round() as i32,
            button: 1,
            state: 0,
        });
        assert!(view.test_paint_has_text("OSC 2 / SOURCE"));

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_lfo_sections_bind_conditional_choices_scalars_and_independent_instances() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut wide = ViewRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        assert_eq!(view_ptr.onSize(&mut wide), kResultOk);
        let page_button = view.test_lfo_geometry().page_button;
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: page_button.x.round() as i32,
            y: page_button.y.round() as i32,
            button: 1,
            state: 0,
        });
        assert!(view.test_paint_has_text("LFO 1 / RATE + PHASE"));
        assert!(view.test_paint_has_text("transport · On"));
        assert_eq!(view.test_focused_control(), 41);
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
            kResultOk
        );
        assert_eq!(view.test_focused_control(), 42);
        for _ in 0..4 {
            assert_eq!(
                view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
                kResultOk
            );
        }
        assert_eq!(
            view.test_focused_control(),
            47,
            "default Tab order must skip inactive free-rate, width and step-count lanes"
        );

        let geometry = view.test_lfo_geometry();
        assert_eq!(geometry.choice_centers.len(), 5);
        assert_eq!(geometry.scalar_centers.len(), 6);
        assert!(geometry.integer_center.is_some());
        assert_eq!(geometry.selector_centers.len(), 4);
        let waveform_lines = view
            .last_paint_commands()
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    crate::native_view::PaintCommand::Line {
                        color: 0x0075_c7aa,
                        width: 1,
                        ..
                    }
                )
            })
            .count();
        assert!(
            waveform_lines >= 100,
            "the canonical LFO waveform preview must paint as a dense polyline, got {waveform_lines}"
        );

        let patch_value = |key: &str| {
            let patch: serde_json::Value =
                serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
            patch["set"]
                .get(key)
                .cloned()
                .unwrap_or(serde_json::Value::Null)
        };
        let click = |point: rizz_vm::forge::control::LogicalPoint, modifiers: u32| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: modifiers,
            });
        };

        recorder.0.borrow_mut().clear();
        assert_eq!(patch_value("lfo1.sync"), serde_json::json!("1/8T"));
        click(geometry.choice_centers[1], 0);
        assert_eq!(
            patch_value("lfo1.sync"),
            serde_json::json!("1/16"),
            "division choice input must use the next exact supplied wire value"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "LFO choice input must emit only its dirty restart, never host automation: {:?}",
            events
        );
        drop(events);
        click(geometry.choice_centers[1], 1);
        assert_eq!(patch_value("lfo1.sync"), serde_json::json!("1/8T"));

        assert_eq!(view.begin_scalar("lfo1.sync"), kResultOk);
        assert_eq!(view.type_scalar("free"), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);
        assert_eq!(patch_value("lfo1.sync"), serde_json::json!("free"));
        view.test_process_visual_timer();
        let free_geometry = view.test_lfo_geometry();
        click(free_geometry.selector_centers[0], 0);
        for _ in 0..5 {
            assert_eq!(
                view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
                kResultOk
            );
        }
        assert_eq!(
            view.test_focused_control(),
            46,
            "free sync must make the free-rate lane active in canonical focus order"
        );

        recorder.0.borrow_mut().clear();
        click(free_geometry.choice_centers[3], 0);
        assert_eq!(
            patch_value("lfo1.global"),
            serde_json::json!(false),
            "the boolean Global lane must toggle to its exact supplied wire value"
        );
        click(free_geometry.choice_centers[2], 0);
        assert_eq!(patch_value("lfo1.origin"), serde_json::json!("note"));
        click(free_geometry.choice_centers[2], 0);
        assert_eq!(
            patch_value("lfo1.origin"),
            serde_json::json!("free"),
            "free sync must make the exact free-origin wire value available"
        );
        let division_before = patch_value("lfo1.sync");
        let events_before = recorder.0.borrow().len();
        let _ = events_before;
        click(free_geometry.choice_centers[1], 0);
        assert_eq!(
            patch_value("lfo1.sync"),
            division_before,
            "musical divisions must remain blocked while free origin is selected"
        );

        recorder.0.borrow_mut().clear();
        let rate_before = patch_value("lfo1.rate");
        let rate = free_geometry.scalar_centers[0];
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: rate.x.round() as i32,
            y: rate.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: rate.x.round() as i32,
            y: rate.y.round() as i32 - 24,
            state: 1,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: rate.x.round() as i32,
            y: rate.y.round() as i32 - 24,
            button: 1,
            state: 0,
        });
        assert_ne!(
            rate_before,
            patch_value("lfo1.rate"),
            "active free-rate input must edit through the canonical scalar transaction"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "LFO scalar input must emit only its dirty restart, never host automation: {:?}",
            events
        );
        drop(events);

        recorder.0.borrow_mut().clear();
        let opening_phase_patch = plugin.control.lock().unwrap().patch_json.clone();
        let phase = free_geometry.scalar_centers[2];
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: phase.x.round() as i32,
            y: phase.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: phase.x.round() as i32,
            y: phase.y.round() as i32 - 18,
            state: 1,
        });
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ESCAPE as int16, 0),
            kResultOk,
            "Escape must cancel the active LFO scalar drag"
        );
        assert_eq!(
            plugin.control.lock().unwrap().patch_json,
            opening_phase_patch,
            "cancelled LFO scalar input must restore the exact opening patch representation"
        );
        assert!(
            recorder.0.borrow().is_empty(),
            "cancelled LFO scalar input must not publish partial structural state"
        );

        recorder.0.borrow_mut().clear();
        let width_before = patch_value("lfo1.width");
        let opening_patch = plugin.control.lock().unwrap().patch_json.clone();
        let width = free_geometry.scalar_centers[5];
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: width.x.round() as i32,
            y: width.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: width.x.round() as i32,
            y: width.y.round() as i32 - 24,
            state: 1,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: width.x.round() as i32,
            y: width.y.round() as i32 - 24,
            button: 1,
            state: 0,
        });
        assert_eq!(patch_value("lfo1.width"), width_before);
        assert_eq!(
            plugin.control.lock().unwrap().patch_json,
            opening_patch,
            "inactive width input must be visibly present but disabled for the sine shape"
        );
        assert!(recorder.0.borrow().is_empty());

        let inactive_patch_before = plugin.control.lock().unwrap().patch_json.clone();
        let inactive_focus_before = view.test_focused_control();
        recorder.0.borrow_mut().clear();
        click(free_geometry.integer_center.unwrap(), 0);
        assert_eq!(
            plugin.control.lock().unwrap().patch_json,
            inactive_patch_before,
            "clicking inactive step count must not mutate the patch"
        );
        assert_eq!(
            view.test_focused_control(),
            inactive_focus_before,
            "inactive step count must not take keyboard focus"
        );
        assert!(recorder.0.borrow().is_empty());

        for _ in 0..5 {
            click(free_geometry.choice_centers[0], 0);
        }
        assert_eq!(patch_value("lfo1.shape"), serde_json::json!("pulse"));
        view.test_process_visual_timer();
        let pulse_geometry = view.test_lfo_geometry();
        recorder.0.borrow_mut().clear();
        let width = pulse_geometry.scalar_centers[5];
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: width.x.round() as i32,
            y: width.y.round() as i32,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x: width.x.round() as i32,
            y: width.y.round() as i32 - 20,
            state: 1,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x: width.x.round() as i32,
            y: width.y.round() as i32 - 20,
            button: 1,
            state: 0,
        });
        assert_ne!(
            width_before,
            patch_value("lfo1.width"),
            "pulse shape must activate width through the same canonical scalar lane"
        );

        for _ in 0..3 {
            click(pulse_geometry.choice_centers[0], 0);
        }
        assert_eq!(patch_value("lfo1.shape"), serde_json::json!("steps"));
        view.test_process_visual_timer();
        let steps_geometry = view.test_lfo_geometry();
        let count_bounds = steps_geometry.integer_bounds;
        assert!(count_bounds.width > 0.);
        recorder.0.borrow_mut().clear();
        click(
            rizz_vm::forge::control::LogicalPoint::new(
                count_bounds.center().x,
                count_bounds.y + 21.,
            ),
            0,
        );
        assert_eq!(
            patch_value("lfo1.count"),
            serde_json::json!(3),
            "the step-count integer lane must step by exactly one when steps shape is active"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "step-count input must emit only structural restarts: {:?}",
            events
        );
        drop(events);
        recorder.0.borrow_mut().clear();
        let count_center = rizz_vm::forge::control::LogicalPoint::new(
            count_bounds.center().x,
            count_bounds.y + 53.,
        );
        click(count_center, 0);
        assert_eq!(
            patch_value("lfo1.count"),
            serde_json::json!(3),
            "one center click must focus rather than edit the step-count lane"
        );
        click(count_center, 0);
        assert_eq!(
            patch_value("lfo1.count"),
            serde_json::json!(2),
            "a rapid center double-click must reset step count canonically"
        );
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "step-count reset must emit exactly one structural restart: {:?}",
            events
        );
        drop(events);

        let lfo1_sync_before = patch_value("lfo1.sync");
        click(steps_geometry.selector_centers[1], 0);
        assert!(view.test_paint_has_text("LFO 2 / RATE + PHASE"));
        assert_ne!(
            patch_value("lfo2.sync"),
            patch_value("lfo1.sync"),
            "switching LFO sections must expose independent per-LFO patch state"
        );
        let lfo2_geometry = view.test_lfo_geometry();
        click(lfo2_geometry.choice_centers[1], 0);
        assert_eq!(patch_value("lfo2.sync"), serde_json::json!("1/4D"));
        assert_eq!(
            patch_value("lfo1.sync"),
            lfo1_sync_before,
            "editing LFO 2 must not rewrite LFO 1 state"
        );

        let mut narrow = ViewRect {
            left: 0,
            top: 0,
            right: 520,
            bottom: 532,
        };
        assert_eq!(view_ptr.onSize(&mut narrow), kResultOk);
        let narrow_geometry = view.test_lfo_geometry();
        assert_eq!(
            narrow_geometry.selector_centers.len(),
            4,
            "compact modulation layout must retain the LFO1-LFO4 selector"
        );
        assert!(
            view.test_paint_has_text("Modified"),
            "the compact 520 px header must retain factory-modification status after compacting page navigation"
        );
        let paint = view.last_paint_commands();
        let text_x = |needle: &str| {
            paint.iter().find_map(|command| match command {
                crate::native_view::PaintCommand::Text { x, text, .. } if text == needle => {
                    Some(*x)
                }
                _ => None,
            })
        };
        let factory_x = text_x("Modified").expect("factory-modification status text");
        let edit_x = text_x("Local changes").expect("local edit status text");
        let osc_x = text_x("Osc").expect("Osc page button text");
        assert!(
            factory_x + 48 + 4 <= edit_x,
            "factory status must not overlap edit status at 520 px: factory_x={factory_x}, edit_x={edit_x}"
        );
        assert!(
            edit_x + 78 + 8 <= osc_x - 13,
            "edit status must not overlap compact page navigation at 520 px: edit_x={edit_x}, osc_x={osc_x}"
        );
        click(narrow_geometry.selector_centers[0], 0);
        assert!(view.test_paint_has_text("LFO 1 / RATE + PHASE"));

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn oscillator_local_edits_restore_per_instance_without_host_ids_and_alter_pcm() {
    {
        let edit_unison = |view: &ComWrapper<editor::EditorView>, text: &str| {
            assert_eq!(view.begin_scalar("osc1.unison"), kResultOk);
            assert_eq!(view.type_scalar(text), kResultOk);
            assert_eq!(view.commit_scalar(), kResultOk);
        };
        let state_unison = |bytes: &[u8]| {
            let state: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let patch: serde_json::Value =
                serde_json::from_str(state["patch"].as_str().unwrap()).unwrap();
            patch["set"]["osc1.unison"].clone()
        };
        let rig_a = plugin_rig(1024);
        let rig_b = plugin_rig(1024);
        let view_a = recording_editor(&rig_a.plugin);
        let view_b = recording_editor(&rig_b.plugin);
        edit_unison(&view_a, "2");
        edit_unison(&view_b, "9");
        for (label, recorder) in [("A", &rig_a.recorder), ("B", &rig_b.recorder)] {
            let events = recorder.0.borrow();
            assert!(
                events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
                "instance {label} oscillator edit must emit only its dirty restart, never host automation: {:?}",
                events
            );
        }

        let saved_a = save_state_bytes(&rig_a.component);
        let saved_b = save_state_bytes(&rig_b.component);
        assert_eq!(state_unison(&saved_a), serde_json::json!(2));
        assert_eq!(state_unison(&saved_b), serde_json::json!(9));
        let partitions = [1024, 1024, 1024, 1024];
        let expected_a = process_note_partitioned_bits(&rig_a.processor, &partitions);
        let expected_b = process_note_partitioned_bits(&rig_b.processor, &partitions);
        assert_ne!(
            expected_a, expected_b,
            "distinct oscillator unison lanes must alter the shared-runtime audio"
        );
        rig_a.shutdown();
        rig_b.shutdown();

        let restored_b = instance();
        let restored_a = instance();
        assert_eq!(restore_state_bytes(&restored_b, &saved_b), kResultOk);
        assert_eq!(restore_state_bytes(&restored_a, &saved_a), kResultOk);
        let processor_a = restored_a.cast::<IAudioProcessor>().unwrap();
        let processor_b = restored_b.cast::<IAudioProcessor>().unwrap();
        prepare(&restored_a, &processor_a, 1024);
        prepare(&restored_b, &processor_b, 1024);
        assert_eq!(
            process_note_partitioned_bits(&processor_a, &partitions),
            expected_a,
            "reversed restore of instance A must reproduce its pre-save oscillator PCM"
        );
        assert_eq!(
            process_note_partitioned_bits(&processor_b, &partitions),
            expected_b,
            "reversed restore of instance B must reproduce its pre-save oscillator PCM"
        );
        terminate_instance(&restored_a);
        terminate_instance(&restored_b);
    }
}

#[test]
fn editor_lfo_structural_rate_pattern_does_not_approximate_waveform_phase() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        assert!(plugin.select_factory_preset("Crosswalk"));
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut wide = ViewRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        assert_eq!(view_ptr.onSize(&mut wide), kResultOk);
        let page_button = view.test_lfo_geometry().page_button;
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: page_button.x.round() as i32,
            y: page_button.y.round() as i32,
            button: 1,
            state: 0,
        });
        assert!(view.test_paint_has_text("LFO 1 / RATE + PHASE"));
        let waveform_lines = view
            .last_paint_commands()
            .iter()
            .filter(|command| {
                matches!(
                    command,
                    crate::native_view::PaintCommand::Line {
                        color: 0x0075_c7aa,
                        width: 1,
                        ..
                    }
                )
            })
            .count();
        assert!(
            (1..40).contains(&waveform_lines),
            "structural rate patterns must paint coarse truthful segments, not a dense approximated waveform: {waveform_lines}"
        );
        assert!(!view.test_paint_has_text("Modulation preview unavailable"));

        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn lfo_local_edits_restore_per_instance_without_host_ids_and_alter_pcm() {
    {
        let edit_shape = |view: &ComWrapper<editor::EditorView>, text: &str| {
            assert_eq!(view.begin_scalar("lfo1.shape"), kResultOk);
            assert_eq!(view.type_scalar(text), kResultOk);
            assert_eq!(view.commit_scalar(), kResultOk);
        };
        let state_shape = |bytes: &[u8]| {
            let state: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let patch: serde_json::Value =
                serde_json::from_str(state["patch"].as_str().unwrap()).unwrap();
            patch["set"]["lfo1.shape"].clone()
        };
        let rig_a = plugin_rig(1024);
        let rig_b = plugin_rig(1024);
        let view_a = recording_editor(&rig_a.plugin);
        let view_b = recording_editor(&rig_b.plugin);
        edit_shape(&view_a, "saw-up");
        edit_shape(&view_b, "steps");
        for (label, recorder) in [("A", &rig_a.recorder), ("B", &rig_b.recorder)] {
            let events = recorder.0.borrow();
            assert!(
                events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
                "instance {label} LFO edit must emit only its dirty restart, never host automation: {:?}",
                events
            );
        }

        let saved_a = save_state_bytes(&rig_a.component);
        let saved_b = save_state_bytes(&rig_b.component);
        assert_eq!(state_shape(&saved_a), serde_json::json!("saw-up"));
        assert_eq!(state_shape(&saved_b), serde_json::json!("steps"));
        let partitions = [1024, 1024, 1024, 1024];
        let expected_a = process_note_partitioned_bits(&rig_a.processor, &partitions);
        let expected_b = process_note_partitioned_bits(&rig_b.processor, &partitions);
        assert_ne!(
            expected_a, expected_b,
            "distinct LFO shape lanes must alter the shared-runtime audio"
        );
        rig_a.shutdown();
        rig_b.shutdown();

        let restored_b = instance();
        let restored_a = instance();
        assert_eq!(restore_state_bytes(&restored_b, &saved_b), kResultOk);
        assert_eq!(restore_state_bytes(&restored_a, &saved_a), kResultOk);
        let processor_a = restored_a.cast::<IAudioProcessor>().unwrap();
        let processor_b = restored_b.cast::<IAudioProcessor>().unwrap();
        prepare(&restored_a, &processor_a, 1024);
        prepare(&restored_b, &processor_b, 1024);
        assert_eq!(
            process_note_partitioned_bits(&processor_a, &partitions),
            expected_a,
            "reversed restore of instance A must reproduce its pre-save LFO PCM"
        );
        assert_eq!(
            process_note_partitioned_bits(&processor_b, &partitions),
            expected_b,
            "reversed restore of instance B must reproduce its pre-save LFO PCM"
        );
        terminate_instance(&restored_a);
        terminate_instance(&restored_b);
    }
}

#[test]
fn editor_matrix_section_binds_exact_choices_depth_topology_and_row_major_focus() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        assert_eq!(edit.getParameterCount(), PARAM_COUNT as i32);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut wide = ViewRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        assert_eq!(view_ptr.onSize(&mut wide), kResultOk);
        let page_button = view.test_matrix_geometry().page_button;
        let click = |point: rizz_vm::forge::control::LogicalPoint, modifiers: u32| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: modifiers,
            });
        };
        click(page_button, 0);
        assert!(view.test_paint_has_text("Modulation matrix"));
        assert!(view.test_paint_has_text("1 of 16 modulation routes"));

        let patch_value = |key: &str| {
            let patch: serde_json::Value =
                serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
            patch["set"]
                .get(key)
                .cloned()
                .unwrap_or(serde_json::Value::Null)
        };
        let route_row = |slot: u64| {
            let patch: serde_json::Value =
                serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
            patch["route"].as_array().and_then(|routes| {
                routes
                    .iter()
                    .find(|row| row["slot"].as_u64() == Some(slot))
                    .cloned()
            })
        };
        let route_count = || {
            let patch: serde_json::Value =
                serde_json::from_str(&plugin.control.lock().unwrap().patch_json).unwrap();
            patch["route"].as_array().map_or(0, Vec::len)
        };

        let geometry = view.test_matrix_geometry();
        let depth_baseline = view
            .last_paint_commands()
            .iter()
            .find_map(|command| match command {
                native_view::PaintCommand::Text { y, text, .. } if text == "Depth" => Some(*y),
                _ => None,
            })
            .expect("matrix depth caption paint");
        let viewport_top = geometry.viewport_bounds.y.round() as i32;
        assert!(
            depth_baseline - viewport_top >= 9,
            "the first expanded matrix depth caption must use its canonical top edge instead of clipping above the viewport"
        );
        assert_eq!(geometry.choice_centers.len(), 3);
        assert_eq!(geometry.scalar_centers.len(), 1);
        assert_eq!(geometry.remove_centers.len(), 1);
        assert!(geometry.add_center.is_some());
        assert!(geometry.section_selector_centers.is_empty());
        for center in geometry
            .choice_centers
            .iter()
            .chain(geometry.scalar_centers.iter())
            .chain(geometry.remove_centers.iter())
        {
            assert!(
                geometry.viewport_bounds.contains(*center),
                "matrix hit target must remain inside the scrolling viewport: {center:?}"
            );
        }
        let initial = route_row(1).unwrap();
        assert_eq!(initial["source"], serde_json::json!("lfo1"));
        assert_eq!(initial["dest"], serde_json::json!("filter1.cutoff"));
        assert!(initial.get("via").is_none());

        recorder.0.borrow_mut().clear();
        click(geometry.choice_centers[1], 0);
        assert_eq!(
            route_row(1).unwrap()["via"],
            serde_json::json!("lfo1"),
            "via activation must use the next exact supplied canonical wire value"
        );
        click(geometry.choice_centers[1], 1);
        assert!(
            route_row(1).unwrap().get("via").is_none(),
            "via none must omit the optional route field rather than serializing a string"
        );
        click(geometry.choice_centers[0], 0);
        assert_eq!(route_row(1).unwrap()["source"], serde_json::json!("lfo2"));
        assert_eq!(
            view.test_factory_status(),
            Some((
                "Wobble 1/8T".into(),
                "Modified".into(),
                "Local changes".into()
            )),
            "matrix structural edits must use the same local-modification session state as other lanes"
        );
        let events = recorder.0.borrow();
        assert!(
            !events.is_empty() && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "matrix structural input must emit only dirty restarts, never host automation: {:?}",
            events
        );
        drop(events);

        assert_eq!(patch_value("matrix.1.depth"), serde_json::Value::Null);
        assert_eq!(view.begin_scalar("matrix.1.depth"), kResultOk);
        assert_eq!(view.type_scalar("0.60"), kResultOk);
        assert_eq!(view.cancel_scalar(), kResultOk);
        assert_eq!(
            patch_value("matrix.1.depth"),
            serde_json::Value::Null,
            "cancelling an unedited route depth must restore the implicit representation without a wire override"
        );
        assert_eq!(view.begin_scalar("matrix.1.depth"), kResultOk);
        assert_eq!(view.type_scalar("-0.25"), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);
        assert_eq!(patch_value("matrix.1.depth"), serde_json::json!(0.375));
        assert_eq!(view.begin_scalar("matrix.1.depth"), kResultOk);
        assert_eq!(view.type_scalar("0.60"), kResultOk);
        assert_eq!(view.cancel_scalar(), kResultOk);
        assert_eq!(
            patch_value("matrix.1.depth"),
            serde_json::json!(0.375),
            "matrix depth cancellation must restore the exact opening host representation"
        );

        click(geometry.choice_centers[0], 0);
        assert_eq!(view.test_focused_control(), 90);
        for expected in [91, 92, 93, 94, 170] {
            assert_eq!(
                view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
                kResultOk
            );
            assert_eq!(
                view.test_focused_control(),
                expected,
                "matrix focus must remain row-major source/via/destination/depth/remove then Add"
            );
        }
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
            kResultOk
        );
        assert_eq!(
            view.test_focused_control(),
            90,
            "matrix keyboard focus must wrap inside the matrix section"
        );

        let geometry = view.test_matrix_geometry();
        click(geometry.add_center.unwrap(), 0);
        assert_eq!(route_count(), 2);
        let added = route_row(2).unwrap();
        assert_eq!(added["source"], serde_json::json!("lfo1"));
        assert_eq!(added["dest"], serde_json::json!("filter1.cutoff"));
        assert_eq!(added["depth"], serde_json::json!(0.));
        assert_eq!(view.begin_scalar("matrix.2.depth"), kResultOk);
        assert_eq!(view.type_scalar("0.25"), kResultOk);
        assert_eq!(view.commit_scalar(), kResultOk);
        assert_eq!(patch_value("matrix.2.depth"), serde_json::json!(0.625));

        let geometry = view.test_matrix_geometry();
        assert_eq!(geometry.remove_centers.len(), 2);
        click(geometry.remove_centers[1], 0);
        assert_eq!(route_count(), 1);
        assert!(route_row(2).is_none());
        assert_eq!(
            patch_value("matrix.2.depth"),
            serde_json::Value::Null,
            "removal must clear only the removed slot's depth override"
        );
        assert_eq!(patch_value("matrix.1.depth"), serde_json::json!(0.375));
        assert_eq!(
            view.test_focused_control(),
            93,
            "removing a focused row must move focus to a safe control on the neighboring row"
        );

        recorder.0.borrow_mut().clear();
        let geometry = view.test_matrix_geometry();
        click(geometry.add_center.unwrap(), 0);
        assert_eq!(route_count(), 2);
        let events = recorder.0.borrow();
        assert!(
            events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
            "matrix topology input must emit one dirty restart and no host parameter events: {:?}",
            events
        );
        drop(events);
        assert_eq!(view.test_focused_control(), 170);
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_TAB as int16,
                KeyModifier_::kShiftKey as int16,
            ),
            kResultOk
        );
        assert_eq!(
            view.test_focused_control(),
            99,
            "Shift+Tab from Add must focus the second row's Remove route button"
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_ENTER as int16, 0),
            kResultOk
        );
        assert_eq!(
            route_count(),
            1,
            "keyboard activation must remove the focused matrix route"
        );
        assert!(route_row(2).is_none());
        assert_eq!(
            view.test_focused_control(),
            93,
            "keyboard removal must not leave focus on an invisible row or on another destructive button"
        );
    }
}

#[test]
fn editor_matrix_narrow_selector_and_full_matrix_hide_add() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut narrow = ViewRect {
            left: 0,
            top: 0,
            right: 520,
            bottom: 532,
        };
        assert_eq!(view_ptr.onSize(&mut narrow), kResultOk);
        let click = |point: rizz_vm::forge::control::LogicalPoint| {
            view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
                button: 1,
                state: 0,
            });
        };
        click(view.test_matrix_geometry().page_button);
        let geometry = view.test_matrix_geometry();
        assert_eq!(
            geometry.section_selector_centers.len(),
            2,
            "narrow modulation layout must expose the LFO/Matrix subsection selector"
        );
        assert!(view.test_paint_has_text("LFO 1 / RATE + PHASE"));
        assert!(!view.test_paint_has_text("Modulation matrix"));

        click(geometry.section_selector_centers[1]);
        assert!(view.test_paint_has_text("Modulation matrix"));
        assert_eq!(
            view.test_focused_control(),
            90,
            "switching to the narrow matrix subsection must focus a visible matrix control"
        );
        let geometry = view.test_matrix_geometry();
        assert_eq!(geometry.choice_centers.len(), 3);
        assert_eq!(geometry.scalar_centers.len(), 1);
        assert!(geometry.add_center.is_some());

        let saved = save_state_bytes(&component);
        let mut state: serde_json::Value = serde_json::from_slice(&saved).unwrap();
        let mut patch: serde_json::Value =
            serde_json::from_str(state["patch"].as_str().unwrap()).unwrap();
        patch["route"] = serde_json::json!(
            (1..=16u64)
                .rev()
                .map(|slot| {
                    serde_json::json!({
                        "slot": slot,
                        "source": "lfo1",
                        "dest": "filter1.cutoff",
                        "depth": 0.
                    })
                })
                .collect::<Vec<_>>()
        );
        state["patch"] = serde_json::Value::String(patch.to_string());
        assert_eq!(
            restore_state_bytes(&component, &serde_json::to_vec(&state).unwrap()),
            kResultOk
        );
        view.test_process_visual_timer();
        assert!(view.test_paint_has_text("16 of 16 modulation routes · matrix full"));
        let geometry = view.test_matrix_geometry();
        assert_eq!(geometry.choice_centers.len(), 48);
        assert_eq!(geometry.scalar_centers.len(), 16);
        assert_eq!(geometry.remove_centers.len(), 16);
        assert!(
            geometry.add_center.is_none(),
            "a full matrix must hide Add rather than shrinking or overflowing hit targets"
        );
        assert_eq!(geometry.scroll, 0.);
        click(geometry.choice_centers[0]);
        assert_eq!(view.test_focused_control(), 90);
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
            kResultOk
        );
        assert_eq!(
            view.test_focused_control(),
            91,
            "an unordered saved route array must still present and focus slot 1 first"
        );
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_TAB as int16,
                KeyModifier_::kShiftKey as int16
            ),
            kResultOk
        );
        assert_eq!(view.test_focused_control(), 90);
        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_TAB as int16,
                KeyModifier_::kShiftKey as int16
            ),
            kResultOk
        );
        assert_eq!(view.test_focused_control(), 169);
        assert!(
            view.test_matrix_geometry().scroll > 0.,
            "wrapping to the final full-matrix row must auto-scroll the host viewport downward"
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_TAB as int16, 0),
            kResultOk
        );
        assert_eq!(view.test_focused_control(), 90);
        assert_eq!(
            view.test_matrix_geometry().scroll,
            0.,
            "cycling back to the first matrix row must restore the top of the host viewport"
        );
        let wheel_point = geometry.viewport_bounds.center();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: wheel_point.x.round() as i32,
            y: wheel_point.y.round() as i32,
            button: 5,
            state: 0,
        });
        assert!(
            view.test_matrix_geometry().scroll > 0.,
            "the host-owned matrix viewport must scroll full logical content"
        );
        let (clips, unclips) = view.last_paint_commands().iter().fold(
            (0usize, 0usize),
            |(clips, unclips), command| match command {
                native_view::PaintCommand::PushClip { .. } => (clips + 1, unclips),
                native_view::PaintCommand::PopClip => (clips, unclips + 1),
                _ => (clips, unclips),
            },
        );
        assert_eq!(
            (clips, unclips),
            (1, 1),
            "scrolled matrix rows must use balanced native clipping instead of shrinking logical hit targets"
        );

        click(view.test_matrix_geometry().section_selector_centers[0]);
        assert!(view.test_paint_has_text("LFO 1 / RATE + PHASE"));
    }
}

#[test]
fn editor_matrix_two_column_compact_layout_coexists_with_lfo() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut compact = ViewRect {
            left: 0,
            top: 0,
            right: 640,
            bottom: 532,
        };
        assert_eq!(view_ptr.onSize(&mut compact), kResultOk);
        let page_button = view.test_matrix_geometry().page_button;
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: page_button.x.round() as i32,
            y: page_button.y.round() as i32,
            button: 1,
            state: 0,
        });
        assert!(view.test_paint_has_text("LFO 1 / RATE + PHASE"));
        assert!(view.test_paint_has_text("Modulation matrix"));
        let geometry = view.test_matrix_geometry();
        assert!(
            geometry.section_selector_centers.is_empty(),
            "two-column compact width must show LFO and matrix without subsection navigation"
        );
        assert_eq!(geometry.choice_centers.len(), 3);
        assert_eq!(geometry.scalar_centers.len(), 1);
        assert!(
            geometry
                .choice_centers
                .iter()
                .all(|center| center.x >= 320.),
            "matrix controls must remain in the right-hand column: {:?}",
            geometry.choice_centers
        );
    }
}

#[test]
fn matrix_local_edits_restore_per_instance_without_host_ids_and_alter_pcm() {
    {
        let edit_depth = |view: &ComWrapper<editor::EditorView>, text: &str| {
            assert_eq!(view.begin_scalar("matrix.1.depth"), kResultOk);
            assert_eq!(view.type_scalar(text), kResultOk);
            assert_eq!(view.commit_scalar(), kResultOk);
        };
        let state_depth = |bytes: &[u8]| {
            let state: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let patch: serde_json::Value =
                serde_json::from_str(state["patch"].as_str().unwrap()).unwrap();
            patch["set"]["matrix.1.depth"].clone()
        };
        let rig_a = plugin_rig(1024);
        let rig_b = plugin_rig(1024);
        let view_a = recording_editor(&rig_a.plugin);
        let view_b = recording_editor(&rig_b.plugin);
        edit_depth(&view_a, "0.75");
        edit_depth(&view_b, "-0.75");
        for (label, recorder) in [("A", &rig_a.recorder), ("B", &rig_b.recorder)] {
            let events = recorder.0.borrow();
            assert!(
                events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
                "instance {label} matrix edit must emit only its dirty restart, never host automation: {:?}",
                events
            );
        }

        let saved_a = save_state_bytes(&rig_a.component);
        let saved_b = save_state_bytes(&rig_b.component);
        assert_eq!(state_depth(&saved_a), serde_json::json!(0.875));
        assert_eq!(state_depth(&saved_b), serde_json::json!(0.125));
        let partitions = [1024, 1024, 1024, 1024];
        let expected_a = process_note_partitioned_bits(&rig_a.processor, &partitions);
        let expected_b = process_note_partitioned_bits(&rig_b.processor, &partitions);
        assert_ne!(
            expected_a, expected_b,
            "distinct matrix depth lanes must alter the shared-runtime audio"
        );
        rig_a.shutdown();
        rig_b.shutdown();

        let restored_b = instance();
        let restored_a = instance();
        assert_eq!(restore_state_bytes(&restored_b, &saved_b), kResultOk);
        assert_eq!(restore_state_bytes(&restored_a, &saved_a), kResultOk);
        let processor_a = restored_a.cast::<IAudioProcessor>().unwrap();
        let processor_b = restored_b.cast::<IAudioProcessor>().unwrap();
        prepare(&restored_a, &processor_a, 1024);
        prepare(&restored_b, &processor_b, 1024);
        assert_eq!(
            process_note_partitioned_bits(&processor_a, &partitions),
            expected_a,
            "reversed restore of instance A must reproduce its pre-save matrix PCM"
        );
        assert_eq!(
            process_note_partitioned_bits(&processor_b, &partitions),
            expected_b,
            "reversed restore of instance B must reproduce its pre-save matrix PCM"
        );
        terminate_instance(&restored_a);
        terminate_instance(&restored_b);
    }
}

fn wait_for_peak_meter(
    plugin: &ComWrapper<Plugin>,
    label: &str,
    predicate: impl Fn(OutputPeakMeter) -> bool,
) -> OutputPeakMeter {
    for _ in 0..160 {
        let meter = *plugin.output_peak_meter.lock().unwrap();
        if predicate(meter) {
            return meter;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("timed out waiting for output peak meter condition: {label}");
}

#[test]
fn output_peak_feed_accumulates_blocks_and_rejects_nonfinite_input() {
    let feed = OutputPeakFeed::new();
    feed.publish_output_block(&[0.2, -0.4], &[0.1, 0.3]);
    feed.publish_output_block(&[0.25, -0.1], &[-0.5, 0.2]);
    let first = feed.take_measurement().unwrap();
    let measurement = first.measurement.unwrap();
    assert_eq!(measurement.left_peak, 0.4);
    assert_eq!(measurement.right_peak, 0.5);
    assert_ne!(first.sequence, 0);

    feed.publish_output_block(&[0.05], &[0.075]);
    let quieter = feed.take_measurement().unwrap();
    let measurement = quieter.measurement.unwrap();
    assert_eq!(measurement.left_peak, 0.05);
    assert_eq!(measurement.right_peak, 0.075);

    let before = quieter.sequence;
    feed.publish_output_block(&[f32::NAN], &[0.25]);
    let unchanged = feed.take_measurement().unwrap();
    assert_eq!(unchanged.sequence, before);
    let measurement = unchanged.measurement.unwrap();
    assert_eq!(measurement.left_peak, 0.);
    assert_eq!(measurement.right_peak, 0.);
}

#[test]
fn output_peak_service_marks_absent_host_measurement_unavailable() {
    let feed = OutputPeakFeed::new();
    let meter = Arc::new(Mutex::new(OutputPeakMeter::default()));
    let revision = Arc::new(AtomicU64::new(0));
    let mut last_sequence = 0;
    let mut stale_polls = 0;

    feed.publish_output_block(&[0.25, -0.5], &[0.125]);
    service_output_peak_meter(
        &feed,
        &meter,
        &revision,
        &mut last_sequence,
        &mut stale_polls,
    );
    assert!(meter.lock().unwrap().available());
    let available_revision = revision.load(SeqCst);

    for _ in 0..50 {
        service_output_peak_meter(
            &feed,
            &meter,
            &revision,
            &mut last_sequence,
            &mut stale_polls,
        );
    }
    assert!(!meter.lock().unwrap().available());
    assert!(revision.load(SeqCst) > available_revision);
}

#[test]
fn measured_plugin_output_reaches_one_per_instance_peak_meter() {
    let rig = plugin_rig(64);
    let silent = plugin_rig(64);
    let events = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
        .to_com_ptr::<IEventList>()
        .unwrap();
    let (left, right) = process(&rig.processor, events.as_ptr(), 64);
    let expected_left = left.iter().copied().map(f32::abs).fold(0f32, f32::max);
    let expected_right = right.iter().copied().map(f32::abs).fold(0f32, f32::max);
    assert!(expected_left > 0. || expected_right > 0.);

    let meter = wait_for_peak_meter(&rig.plugin, "measured process output", |meter| {
        meter.current().is_some_and(|current| {
            (current.left_peak - expected_left).abs() < 1e-7
                && (current.right_peak - expected_right).abs() < 1e-7
        })
    });
    let current = meter.current().unwrap();
    assert!(meter.held().unwrap().left_peak >= current.left_peak);
    assert!(meter.held().unwrap().right_peak >= current.right_peak);
    assert!(
        silent
            .plugin
            .output_peak_meter
            .lock()
            .unwrap()
            .current()
            .is_none(),
        "an unprocessed independent instance must remain explicitly unavailable"
    );
    rig.shutdown();
    silent.shutdown();
}

#[test]
fn editor_output_peak_page_paints_measurements_and_reset_is_indicator_only() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let rig = plugin_rig(64);
        let view = recording_editor(&rig.plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let mut wide = ViewRect {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        };
        assert_eq!(view_ptr.onSize(&mut wide), kResultOk);
        let geometry = view.test_output_peak_geometry();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: geometry.page_button.x.round() as i32,
            y: geometry.page_button.y.round() as i32,
            button: 1,
            state: 0,
        });
        assert!(view.test_paint_has_text("OUTPUT / MEASURED PEAK"));
        assert!(view.test_paint_has_text("measurement unavailable"));
        let patch_before = rig.plugin.control.lock().unwrap().patch_json.clone();

        rig.plugin
            .output_peak_feed
            .publish_output_block(&[0.3, -0.2], &[1.2, 0.1]);
        wait_for_peak_meter(&rig.plugin, "over-range measurement", |meter| {
            meter
                .current()
                .is_some_and(|current| current.maximum() == 1.2)
                && meter.status() == rizz_vm::forge::peak::PeakIndicatorStatus::OverFullScale
        });
        view.test_process_visual_timer();
        assert!(view.test_paint_has_text("over full scale"));
        assert!(view.test_paint_has_text("+1.6 dBFS"));

        rig.plugin
            .output_peak_feed
            .publish_output_block(&[0.2], &[0.1]);
        wait_for_peak_meter(&rig.plugin, "quieter current measurement", |meter| {
            meter.current().is_some_and(|current| {
                (current.left_peak - 0.2).abs() < 1e-7 && (current.right_peak - 0.1).abs() < 1e-7
            })
        });
        let geometry = view.test_output_peak_geometry();
        assert!(geometry.reset_bounds.width > 0.);
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x: geometry.reset_center.x.round() as i32,
            y: geometry.reset_center.y.round() as i32,
            button: 1,
            state: 0,
        });
        let meter = *rig.plugin.output_peak_meter.lock().unwrap();
        assert_eq!(
            meter.status(),
            rizz_vm::forge::peak::PeakIndicatorStatus::WithinFullScale
        );
        assert!((meter.held().unwrap().maximum() - 0.2).abs() < 1e-7);
        assert!(view.test_paint_has_text("within full scale"));
        assert_eq!(
            rig.plugin.control.lock().unwrap().patch_json,
            patch_before,
            "peak reset must never write patch or document state"
        );
        assert!(
            rig.recorder.0.borrow().is_empty(),
            "peak display/reset must never write host automation or restart patch state: {:?}",
            rig.recorder.0.borrow()
        );

        rig.plugin
            .output_peak_feed
            .publish_output_block(&[1.1], &[0.2]);
        wait_for_peak_meter(&rig.plugin, "second over-range measurement", |meter| {
            meter.status() == rizz_vm::forge::peak::PeakIndicatorStatus::OverFullScale
        });
        rig.plugin
            .output_peak_feed
            .publish_output_block(&[1.05], &[0.2]);
        wait_for_peak_meter(&rig.plugin, "lower over-range current", |meter| {
            meter
                .current()
                .is_some_and(|current| current.left_peak == 1.05)
                && meter.held().is_some_and(|held| held.left_peak == 1.1)
        });
        view.test_process_visual_timer();
        assert_eq!(view.test_focused_control(), editor::PEAK_RESET_CONTROL);
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RETURN as int16, 0),
            kResultOk
        );
        let meter = *rig.plugin.output_peak_meter.lock().unwrap();
        assert_eq!(
            meter.status(),
            rizz_vm::forge::peak::PeakIndicatorStatus::OverFullScale,
            "reset during an over-range current measurement keeps the corrected truthful baseline"
        );
        assert!(
            meter.held().is_some_and(|held| held.left_peak == 1.05),
            "the keyboard reset must replace the older 1.1 held peak with the measured 1.05 baseline: {:?}",
            meter.held()
        );
        assert!(rig.recorder.0.borrow().is_empty());
        assert_eq!(view_ptr.removed(), kResultOk);
        assert_eq!(rig.plugin.terminate(), kResultOk);
    }
}

#[test]
fn output_peak_meters_are_independent_per_plugin_instance() {
    let first = plugin_rig(64);
    let second = plugin_rig(64);
    first
        .plugin
        .output_peak_feed
        .publish_output_block(&[0.75], &[0.5]);
    wait_for_peak_meter(&first.plugin, "first instance measurement", |meter| {
        meter
            .current()
            .is_some_and(|current| current.left_peak == 0.75)
    });
    assert!(
        second
            .plugin
            .output_peak_meter
            .lock()
            .unwrap()
            .current()
            .is_none(),
        "the second instance must not observe the first instance's measured output"
    );
    first.shutdown();
    second.shutdown();
}

#[test]
fn env1_local_edits_restore_per_instance_without_host_ids_and_preserve_pcm() {
    {
        let edit_attack = |view: &ComWrapper<editor::EditorView>, text: &str| {
            assert_eq!(view.begin_scalar("env1.attack"), kResultOk);
            assert_eq!(view.type_scalar(text), kResultOk);
            assert_eq!(view.commit_scalar(), kResultOk);
        };
        let state_attack = |bytes: &[u8]| {
            let state: serde_json::Value = serde_json::from_slice(bytes).unwrap();
            let patch: serde_json::Value =
                serde_json::from_str(state["patch"].as_str().unwrap()).unwrap();
            patch["set"]["env1.attack"].clone()
        };
        let rig_a = plugin_rig(1024);
        let rig_b = plugin_rig(1024);
        let view_a = recording_editor(&rig_a.plugin);
        let view_b = recording_editor(&rig_b.plugin);
        edit_attack(&view_a, "0.01");
        edit_attack(&view_b, "1");
        for (label, recorder) in [("A", &rig_a.recorder), ("B", &rig_b.recorder)] {
            let events = recorder.0.borrow();
            assert!(
                events.len() == 1 && events.iter().all(|(kind, id, _)| *kind == 3 && *id == 0),
                "instance {label} ENV edit must emit only its dirty restart, never host automation: {:?}",
                events
            );
        }

        let saved_a = save_state_bytes(&rig_a.component);
        let saved_b = save_state_bytes(&rig_b.component);
        assert_eq!(state_attack(&saved_a), serde_json::json!(0.001));
        assert_eq!(state_attack(&saved_b), serde_json::json!(0.1));
        assert_ne!(
            state_attack(&saved_a),
            state_attack(&saved_b),
            "the two ENV1 edits must remain instance-local"
        );
        let partitions = [1024, 1024, 1024, 1024];
        let expected_a = process_note_partitioned_bits(&rig_a.processor, &partitions);
        let expected_b = process_note_partitioned_bits(&rig_b.processor, &partitions);
        assert_ne!(
            expected_a, expected_b,
            "distinct ENV1 attack lanes must alter the shared-runtime audio"
        );
        rig_a.shutdown();
        rig_b.shutdown();

        let restored_b = instance();
        let restored_a = instance();
        assert_eq!(restore_state_bytes(&restored_b, &saved_b), kResultOk);
        assert_eq!(restore_state_bytes(&restored_a, &saved_a), kResultOk);
        assert_eq!(
            state_attack(&save_state_bytes(&restored_a)),
            serde_json::json!(0.001)
        );
        assert_eq!(
            state_attack(&save_state_bytes(&restored_b)),
            serde_json::json!(0.1)
        );
        let processor_a = restored_a.cast::<IAudioProcessor>().unwrap();
        let processor_b = restored_b.cast::<IAudioProcessor>().unwrap();
        prepare(&restored_a, &processor_a, 1024);
        prepare(&restored_b, &processor_b, 1024);
        assert_eq!(
            process_note_partitioned_bits(&processor_a, &partitions),
            expected_a,
            "reversed restore of instance A must reproduce its pre-save ENV PCM"
        );
        assert_eq!(
            process_note_partitioned_bits(&processor_b, &partitions),
            expected_b,
            "reversed restore of instance B must reproduce its pre-save ENV PCM"
        );
        terminate_instance(&restored_a);
        terminate_instance(&restored_b);
    }
}

#[test]
fn overlapping_arrows_and_focus_loss_keep_release_ownership() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.host_perform_edit(index, 0.25), kResultOk);

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_LEFT as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultOk,
            "the overlapping Left press must not steal the consumed Right release"
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_LEFT as int16, 0),
            kResultOk
        );
        assert!((plugin.value(index) - 0.25).abs() < 1e-12);

        assert_eq!(
            view_ptr.onKeyDown(
                0,
                VirtualKeyCodes_::KEY_RIGHT as int16,
                KeyModifier_::kControlKey as int16,
            ),
            kResultFalse
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_LEFT as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultFalse,
            "the host-reserved Right release remains host-available"
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_LEFT as int16, 0),
            kResultOk,
            "an unrelated host-reserved release must not clear the consumed Left release"
        );

        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultOk
        );
        assert_eq!(
            view_ptr.onKeyDown(0, VirtualKeyCodes_::KEY_LEFT as int16, 0),
            kResultOk
        );
        assert_eq!(view_ptr.onFocus(0), kResultOk);
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_RIGHT as int16, 0),
            kResultFalse,
            "focus loss clears stale consumed key ownership"
        );
        assert_eq!(
            view_ptr.onKeyUp(0, VirtualKeyCodes_::KEY_LEFT as int16, 0),
            kResultFalse
        );
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_teardown_closes_open_scalar_gesture_without_writeback() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let index = param_index(ID_OSC1_POS).unwrap();

        assert_eq!(view.begin_osc1_pos(), kResultOk);
        assert_eq!(view.change_osc1_pos(0.68), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);

        assert_eq!(plugin.value(index), 0.68);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            [
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.68),
                (2, ID_OSC1_POS, 0.),
            ]
        );
    }
}

#[test]
fn editor_native_parent_resize_detach_reopen_and_ui_thread_confinement() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        assert!(edit.createView(c"not-editor".as_ptr()).is_null());
        let raw_view = edit.createView(ViewType::kEditor);
        assert!(!raw_view.is_null());
        let production_view = ComPtr::<IPlugView>::from_raw(raw_view).unwrap();
        assert_eq!(
            production_view.isPlatformTypeSupported(editor_platform()),
            kResultOk
        );
        drop(production_view);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let parent = native_test_parent();
        let parent_handle = parent.handle() as *mut c_void;
        assert_eq!(
            view_ptr.isPlatformTypeSupported(editor_platform()),
            kResultOk
        );
        let unsupported = c"UnsupportedPlatform".as_ptr().cast();
        assert_eq!(view_ptr.isPlatformTypeSupported(unsupported), kResultFalse);
        assert_eq!(
            view_ptr.attached(std::ptr::null_mut(), editor_platform()),
            kResultFalse
        );
        assert_eq!(
            view_ptr.attached(parent_handle, editor_platform()),
            kResultOk
        );
        assert_eq!(
            view_ptr.attached(parent_handle, editor_platform()),
            kResultFalse
        );
        let first_native = view.native_handle();
        assert_ne!(first_native, 0);
        assert!(parent.has_child(first_native));
        assert_eq!(parent.child_size(first_native), Some((1280, 720)));
        #[cfg(all(unix, not(target_os = "macos")))]
        assert_eq!(parent.child_xembed_info(first_native), Some((0, 1)));

        let mut size: ViewRect = zeroed();
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!(
            (size.left, size.top, size.right, size.bottom),
            (0, 0, 1280, 720)
        );
        let scale = view_ptr
            .cast::<IPlugViewContentScaleSupport>()
            .expect("editor must expose VST3 content scale support");
        assert_eq!(scale.setContentScaleFactor(1.5), kResultOk);
        assert_eq!(parent.child_size(first_native), Some((1920, 1080)));
        assert_eq!(scale.setContentScaleFactor(0.), kResultOk);
        assert_eq!(parent.child_size(first_native), Some((1280, 720)));
        let mut resized = ViewRect {
            left: 10,
            top: 20,
            right: 810,
            bottom: 520,
        };
        assert_eq!(view_ptr.onSize(&mut resized), kResultOk);
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!(
            (size.left, size.top, size.right, size.bottom),
            (10, 20, 810, 520)
        );
        assert_eq!(parent.child_size(first_native), Some((800, 500)));
        let mut invalid = ViewRect {
            left: 5,
            top: 5,
            right: 5,
            bottom: 20,
        };
        assert_eq!(view_ptr.onSize(&mut invalid), kInvalidArgument);
        let mut constrained = ViewRect {
            left: 3,
            top: 4,
            right: 20,
            bottom: 9000,
        };
        assert_eq!(view_ptr.checkSizeConstraint(&mut constrained), kResultOk);
        assert_eq!((constrained.right, constrained.bottom), (423, 4100));
        assert_eq!(view_ptr.canResize(), kResultOk);
        assert_eq!(view_ptr.setFrame(null_mut()), kResultOk);
        assert_eq!(view_ptr.removed(), kResultOk);
        assert!(!parent.has_child(first_native));
        assert_eq!(view_ptr.removed(), kResultFalse);
        assert_eq!(
            view_ptr.attached(parent_handle, editor_platform()),
            kResultOk
        );
        let second_native = view.native_handle();
        assert_ne!(second_native, 0);
        assert!(parent.has_child(second_native));

        let cross_thread = {
            let view_ptr = view_ptr.clone();
            std::thread::spawn(move || {
                let mut rect = ViewRect {
                    left: 0,
                    top: 0,
                    right: 700,
                    bottom: 400,
                };
                view_ptr.onSize(&mut rect)
            })
            .join()
            .unwrap()
        };
        assert_eq!(cross_thread, kResultFalse);
        assert_eq!(view_ptr.getSize(&mut size), kResultOk);
        assert_eq!((size.right, size.bottom), (810, 520));
        assert_eq!(view_ptr.removed(), kResultOk);
        assert!(!parent.has_child(second_native));
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn editor_lifecycle_resize_detach_reattach_and_queued_input_are_bounded() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        let frame = ComWrapper::new(RecordingPlugFrame::default());
        let frame_ptr = frame.to_com_ptr::<IPlugFrame>().unwrap();
        assert_eq!(view_ptr.setFrame(frame_ptr.as_ptr()), kResultOk);
        let parent_a = native_test_parent();
        let parent_b = native_test_parent();
        assert_eq!(
            view_ptr.attached(parent_a.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        assert_eq!(frame.registered_events.borrow().len(), 1);
        assert_eq!(frame.registered_timers.borrow().len(), 1);
        let first_child = view.native_handle();
        assert_ne!(first_child, 0);
        let index = param_index(ID_OSC1_POS).unwrap();
        let scale = rizz_vm::forge::embedding::FALLBACK_SCALE_FACTOR;

        let control_center = |width: i32, height: i32| {
            let logical_width = width as f32 / scale;
            let logical_height = height as f32 / scale;
            let center =
                editor::scalar_control_bounds(2, 7, logical_width, logical_height).center();
            (
                (center.x * scale).round() as i32,
                (center.y * scale).round() as i32,
            )
        };
        let (x, y) = control_center(1280, 720);
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 1,
            state: 0,
        });
        assert!(view.test_pointer_capture_active());
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: y + 36,
            state: 0,
        });
        assert_ne!(plugin.value(index), 0.5);

        let mut resized = ViewRect {
            left: 0,
            top: 0,
            right: 800,
            bottom: 500,
        };
        assert_eq!(view_ptr.onSize(&mut resized), kResultOk);
        assert_eq!(parent_a.child_size(first_child), Some((800, 500)));
        assert!(
            view.test_pointer_capture_active(),
            "resize while dragging must not strand or implicitly cancel capture"
        );
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: y + 54,
            state: 0,
        });
        let resized_value = plugin.value(index);
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x,
            y: y + 54,
            button: 1,
            state: 0,
        });
        assert_eq!(plugin.value(index), resized_value);
        assert!(!view.test_pointer_capture_active());
        let events = recorder.0.borrow();
        assert_eq!(events.first().map(|event| event.0), Some(0));
        assert_eq!(events.last().map(|event| event.0), Some(2));
        assert_eq!(events.iter().filter(|event| event.0 == 0).count(), 1);
        assert_eq!(events.iter().filter(|event| event.0 == 2).count(), 1);
        assert!(events.iter().any(|event| event.0 == 1));
        drop(events);

        recorder.0.borrow_mut().clear();
        let (x, y) = control_center(800, 500);
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: y + 36,
            state: 0,
        });
        let detached_value = plugin.value(index);
        assert_ne!(detached_value, resized_value);
        let events_before_detach = recorder.0.borrow().len();
        assert!(view.test_pointer_capture_active());

        assert_eq!(view_ptr.removed(), kResultOk);
        assert!(!parent_a.has_child(first_child));
        assert!(
            !view.test_pointer_capture_active(),
            "detach must release pointer capture instead of leaving it stuck"
        );
        assert_eq!(frame.unregistered_events.borrow().len(), 1);
        assert_eq!(frame.unregistered_timers.borrow().len(), 1);
        let events_after_detach = recorder.0.borrow().len();
        assert_eq!(
            events_after_detach,
            events_before_detach + 1,
            "detach may only close the open host gesture, not write values"
        );
        assert_eq!(recorder.0.borrow().last().map(|event| event.0), Some(2));

        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: y + 90,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x,
            y: y + 90,
            button: 1,
            state: 0,
        });
        assert_eq!(plugin.value(index), detached_value);
        assert_eq!(
            recorder.0.borrow().len(),
            events_after_detach,
            "queued input belonging to the detached native view must not write late"
        );

        assert_eq!(
            view_ptr.attached(parent_b.handle() as *mut c_void, editor_platform()),
            kResultOk
        );
        let second_child = view.native_handle();
        assert_ne!(second_child, 0);
        assert!(parent_b.has_child(second_child));
        assert_eq!(parent_b.child_size(second_child), Some((800, 500)));
        assert_eq!(
            frame.registered_events.borrow().len(),
            2,
            "reattach must re-register input using the still-live host frame"
        );
        assert_eq!(
            frame.registered_timers.borrow().len(),
            2,
            "reattach must re-register the visual timer using the still-live host frame"
        );
        assert_eq!(frame.unregistered_events.borrow().len(), 1);
        assert_eq!(frame.unregistered_timers.borrow().len(), 1);

        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.5), kResultOk);
        recorder.0.borrow_mut().clear();
        view.handle_native_event(native_view::NativeInputEvent::ButtonPress {
            x,
            y,
            button: 1,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::Motion {
            x,
            y: y + 24,
            state: 0,
        });
        view.handle_native_event(native_view::NativeInputEvent::ButtonRelease {
            x,
            y: y + 24,
            button: 1,
            state: 0,
        });
        let events = recorder.0.borrow();
        assert_eq!(events.first().map(|event| event.0), Some(0));
        assert_eq!(events.last().map(|event| event.0), Some(2));
        assert!(events.iter().any(|event| event.0 == 1));
        drop(events);

        assert_eq!(view_ptr.removed(), kResultOk);
        assert!(!parent_b.has_child(second_child));
        assert_eq!(frame.unregistered_events.borrow().len(), 2);
        assert_eq!(frame.unregistered_timers.borrow().len(), 2);
        assert_eq!(view_ptr.setFrame(null_mut()), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_native_parent_destroyed_before_view_drop_does_not_crash_host() {
    unsafe {
        let _native_window_serial = native_window_test_guard();
        let plugin = ComWrapper::new(Plugin::new());
        let view = recording_editor(&plugin);
        let view_ptr = view.to_com_ptr::<IPlugView>().unwrap();
        {
            let parent = native_test_parent();
            assert_eq!(
                view_ptr.attached(parent.handle() as *mut c_void, editor_platform()),
                kResultOk
            );
            assert_ne!(view.native_handle(), 0);
            drop(parent);
        }
        drop(view_ptr);
        drop(view);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_native_queued_host_automation_supersedes_stale_cancel() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 256);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.host_perform_edit(index, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        let view = recording_editor(&plugin);
        assert_eq!(view.begin_osc1_pos(), kResultOk);
        assert_eq!(view.change_osc1_pos(0.3), kResultOk);
        let automation = changes(ID_OSC1_POS, &[(0, 0.9)]);
        let mut data = ProcessData {
            numSamples: 0,
            numOutputs: 0,
            outputs: null_mut(),
            inputParameterChanges: automation.as_ptr(),
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        assert_eq!(processor.process(&mut data), kResultOk);
        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(view.cancel_osc1_pos(), kResultFalse);
        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            &[
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.3),
                (2, ID_OSC1_POS, 0.)
            ],
            "queued host automation superseded the gesture; cancel must not restore its baseline"
        );
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(component.terminate(), kResultOk);
    }
}

#[test]
fn scalar_begin_probe_retries_a_queued_host_update_before_revision_capture() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        let mut injected = false;
        let mut probe = |_stage: &'static str| {
            if injected {
                return;
            }
            injected = true;
            let automation = changes(ID_OSC1_POS, &[(0, 0.9)]);
            let mut data = ProcessData {
                numSamples: 0,
                numOutputs: 0,
                outputs: null_mut(),
                inputParameterChanges: automation.as_ptr(),
                symbolicSampleSize: FLOAT,
                ..zeroed()
            };
            assert_eq!(processor.process(&mut data), kResultOk);
        };
        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin_with_probe("osc1.pos", &mut probe), kResultOk);
        assert!(injected);
        assert_eq!(scalar.change_position(0.3), kResultOk);
        assert_eq!(scalar.cancel(), kResultOk);

        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            [
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.3),
                (1, ID_OSC1_POS, 0.9),
                (2, ID_OSC1_POS, 0.),
            ]
        );
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_exact_host_echo_does_not_invalidate_cumulative_drag() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        recorder.0.borrow_mut().clear();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.drag_osc1_position(0., -10., true), kResultOk);
        assert_eq!(plugin.value(index), 0.5055555555555555);
        let revision_before_echo = plugin.param_revisions[index].load(SeqCst);
        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.5055555555555555)]);
        assert_eq!(
            plugin.param_revisions[index].load(SeqCst),
            revision_before_echo,
            "an exact host echo of the editor-published value must not supersede the open drag"
        );
        assert_eq!(scalar.drag_osc1_position(0., -20., true), kResultOk);
        assert_eq!(plugin.value(index), 0.5111111111111111);
        assert_eq!(scalar.commit(), kResultOk);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            [
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.5055555555555555),
                (1, ID_OSC1_POS, 0.5111111111111111),
                (2, ID_OSC1_POS, 0.),
            ]
        );
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_adapter_rotary_modifier_continuity_matches_shared_vector_and_balanced_cancel() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        recorder.0.borrow_mut().clear();
        let plain = rizz_vm::forge::control::rotary_input_modifiers(false, false, false, false);
        let fine = rizz_vm::forge::control::rotary_input_modifiers(true, false, false, false);
        let reserved = rizz_vm::forge::control::rotary_input_modifiers(false, true, false, false);

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.drag_rotary(18., 0., plain), kResultOk);
        assert!((plugin.value(index) - 0.60).abs() < 1e-12);
        assert_eq!(scalar.drag_rotary(18., 0., fine), kResultOk);
        assert_eq!(
            plugin.value(index),
            0.60,
            "pressing Shift must re-anchor without retroactively rescaling accepted travel"
        );
        assert_eq!(scalar.drag_rotary(36., 0., fine), kResultOk);
        assert!((plugin.value(index) - 0.61).abs() < 1e-12);
        assert_eq!(scalar.drag_rotary(72., 0., reserved), kResultOk);
        assert_eq!(
            plugin.value(index),
            0.61,
            "host-reserved drag noise must be ignored"
        );
        assert_eq!(scalar.drag_rotary(72., 0., plain), kResultOk);
        assert_eq!(
            plugin.value(index),
            0.61,
            "the first unreserved position must re-anchor skipped travel"
        );
        assert_eq!(scalar.drag_rotary(90., 0., plain), kResultOk);
        assert!((plugin.value(index) - 0.71).abs() < 1e-12);
        assert_eq!(scalar.cancel(), kResultOk);
        assert_eq!(plugin.value(index), 0.50);

        let events = recorder.0.borrow();
        let kinds = events.iter().map(|(kind, _, _)| *kind).collect::<Vec<_>>();
        assert_eq!(kinds, [0, 1, 1, 1, 1, 2]);
        assert!(events.iter().all(|(_, id, _)| *id == ID_OSC1_POS));
        assert_eq!(
            events.iter().filter(|(kind, _, _)| *kind == 0).count(),
            1,
            "modifier continuity must not duplicate beginEdit"
        );
        assert_eq!(
            events.iter().filter(|(kind, _, _)| *kind == 2).count(),
            1,
            "cancellation must close exactly one host gesture"
        );
        drop(events);
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_delayed_host_echo_does_not_invalidate_cumulative_drag() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.drag_osc1_position(0., -10., true), kResultOk);
        let first = plugin.value(index);
        assert_eq!(scalar.drag_osc1_position(0., -20., true), kResultOk);
        let second = plugin.value(index);
        assert_ne!(first.to_bits(), second.to_bits());
        let revision_before_echo = plugin.param_revisions[index].load(SeqCst);
        assert_eq!(plugin.editor_gestures_active[index].load(SeqCst), 1);
        assert!(plugin.is_tracked_editor_echo(index, first));

        let first_points = Box::leak(Box::new([(0, first)]));
        flush_zero_frame_param(&processor, ID_OSC1_POS, first_points);
        assert_eq!(
            plugin.param_revisions[index].load(SeqCst),
            revision_before_echo,
            "a delayed echo of an earlier editor-published drag value must not supersede the newer drag"
        );
        assert_eq!(plugin.value(index).to_bits(), second.to_bits());
        assert_eq!(scalar.drag_osc1_position(0., -30., true), kResultOk);
        assert_eq!(scalar.commit(), kResultOk);
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_mixed_host_queue_with_echo_endpoint_invalidates_drag() {
    static MIXED: [(i32, f64); 2] = [(0, 0.10), (63, 0.40)];
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 64);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.40), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        let revision_before_host = plugin.param_revisions[index].load(SeqCst);

        let automation = changes(ID_OSC1_POS, &MIXED);
        let _ = process_with(&processor, null_mut(), automation.as_ptr(), 64);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_host,
            "a mixed host queue must invalidate the drag even when its endpoint matches an editor echo"
        );
        assert_eq!(plugin.value(index), 0.40);
        assert_eq!(scalar.change_position(0.55), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        assert_eq!(plugin.value(index), 0.40);
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_prior_gesture_history_does_not_filter_restarted_zero_frame_host_edit() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        for value in [0.40, 0.50, 0.62] {
            assert_eq!(scalar.begin("osc1.pos"), kResultOk);
            assert_eq!(scalar.change_position(value), kResultOk);
            assert_eq!(scalar.commit(), kResultOk);
        }
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        let revision_before_host = plugin.param_revisions[index].load(SeqCst);

        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.62)]);
        assert_eq!(
            plugin.param_revisions[index].load(SeqCst),
            revision_before_host,
            "the final in-flight perform echo may arrive just after endEdit without becoming authoritative"
        );
        assert_eq!(plugin.value(index), 0.62);

        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.40)]);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_host,
            "a value echoed only by a prior gesture is authoritative host input in the restarted gesture"
        );
        assert_eq!(plugin.value(index), 0.40);
        assert_eq!(scalar.change_position(0.55), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_prior_gesture_history_does_not_filter_active_multipoint_ramp() {
    static RAMP: [(i32, f64); 2] = [(0, 0.40), (63, 0.50)];
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 64);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        for value in [0.40, 0.50, 0.62] {
            assert_eq!(scalar.begin("osc1.pos"), kResultOk);
            assert_eq!(scalar.change_position(value), kResultOk);
            assert_eq!(scalar.commit(), kResultOk);
        }
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        let revision_before_host = plugin.param_revisions[index].load(SeqCst);

        let automation = changes(ID_OSC1_POS, &RAMP);
        let _ = process_with(&processor, null_mut(), automation.as_ptr(), 64);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_host,
            "an authoritative multi-point ramp must remain host input even when its values appeared in prior gestures"
        );
        assert_eq!(plugin.value(index), 0.50);
        assert_eq!(scalar.change_position(0.55), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_same_order_time_varying_queue_is_authoritative_host_input() {
    static ECHO_QUEUE: [(i32, f64); 4] = [(0, 0.50), (21, 0.51), (42, 0.55), (63, 0.60)];
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 64);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        for value in [0.51, 0.55, 0.60] {
            assert_eq!(scalar.change_position(value), kResultOk);
        }
        let revision_before_echo = plugin.param_revisions[index].load(SeqCst);

        let notes = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let automation = changes(ID_OSC1_POS, &ECHO_QUEUE);
        let rendered = process_with(&processor, notes.as_ptr(), automation.as_ptr(), 64);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_echo,
            "a sample-timed multi-point queue is authoritative even when its values match ordered editor notifications"
        );
        assert_eq!(plugin.value(index), 0.60);
        let direct = direct_forge_automated_control(64, index, 0.60, &ECHO_QUEUE);
        assert_eq!(
            stereo_bits(&rendered),
            stereo_bits(&direct),
            "the accepted same-order queue must retain its sample-timed ramp rather than collapse to the endpoint"
        );
        let constant = direct_forge_automated_control(64, index, 0.60, &[]);
        assert_ne!(stereo_bits(&rendered), stereo_bits(&constant));
        assert_eq!(scalar.change_position(0.62), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        assert_eq!(plugin.value(index), 0.60);
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_active_reverse_time_ramp_is_authoritative_and_sample_accurate() {
    static REVERSE_RAMP: [(i32, f64); 2] = [(0, 0.50), (63, 0.40)];
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 64);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.40), kResultOk);
        assert_eq!(scalar.change_position(0.50), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        let revision_before_host = plugin.param_revisions[index].load(SeqCst);

        let notes = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let automation = changes(ID_OSC1_POS, &REVERSE_RAMP);
        let rendered = process_with(&processor, notes.as_ptr(), automation.as_ptr(), 64);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_host,
            "a time-varying host ramp must be authoritative even when all values are in the active echo ring"
        );
        assert_eq!(plugin.value(index), 0.40);
        let direct = direct_forge_automated_control(64, index, 0.62, &REVERSE_RAMP);
        assert_eq!(
            stereo_bits(&rendered),
            stereo_bits(&direct),
            "the accepted reverse ramp must drive midpoint PCM/control values sample-accurately"
        );
        let constant = direct_forge_automated_control(64, index, 0.62, &[]);
        assert_ne!(
            stereo_bits(&rendered),
            stereo_bits(&constant),
            "the render must not remain at the pre-ramp editor value"
        );
        assert_eq!(scalar.change_position(0.55), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        assert_eq!(plugin.value(index), 0.40);
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_active_endpoint_reverse_time_ramp_is_authoritative() {
    static REVERSE_RAMP: [(i32, f64); 2] = [(0, 0.62), (63, 0.40)];
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 64);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.40), kResultOk);
        assert_eq!(scalar.change_position(0.50), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        let revision_before_host = plugin.param_revisions[index].load(SeqCst);

        let automation = changes(ID_OSC1_POS, &REVERSE_RAMP);
        let _ = process_with(&processor, null_mut(), automation.as_ptr(), 64);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_host,
            "a reverse ramp from the exact current editor value must remain authoritative"
        );
        assert_eq!(plugin.value(index), 0.40);
        assert_eq!(scalar.change_position(0.55), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_inactive_baseline_lifecycle_echo_does_not_overwrite_commit() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 1024);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        assert_eq!(scalar.commit(), kResultOk);
        let revision_before_echo = plugin.param_revisions[index].load(SeqCst);

        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.50)]);
        assert_eq!(
            plugin.param_revisions[index].load(SeqCst),
            revision_before_echo,
            "a zero-frame restoration of the just-ended gesture baseline is a lifecycle echo"
        );
        assert_eq!(plugin.value(index), 0.62);

        let constant_baseline = changes(ID_OSC1_POS, &[(0, 0.50), (1023, 0.50)]);
        let _ = process_with(&processor, null_mut(), constant_baseline.as_ptr(), 1024);
        assert_eq!(
            plugin.param_revisions[index].load(SeqCst),
            revision_before_echo,
            "a constant full-block restoration of the just-ended gesture baseline is also a lifecycle echo"
        );
        assert_eq!(plugin.value(index), 0.62);

        // The same lifecycle pattern can also arrive as an immediate direct
        // controller synchronization. It is bounded by both host process
        // callbacks and wall time, so quiet processing expires it even when the
        // offline test finishes in far less than the wall-clock bound.
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.50), kResultOk);
        assert_eq!(plugin.value(index), 0.62);
        assert_eq!(
            plugin.param_revisions[index].load(SeqCst),
            revision_before_echo
        );
        for _ in 0..1024 {
            let _ = process_with(&processor, null_mut(), null_mut(), 64);
        }
        let revision_after_quiet = plugin.param_revisions[index].load(SeqCst);
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.50), kResultOk);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_after_quiet,
            "after quiet processing, a direct return to the baseline is ordinary undo/reset input"
        );
        assert_eq!(plugin.value(index), 0.50);

        let revision_before_timed = plugin.param_revisions[index].load(SeqCst);
        let timed_baseline = changes(ID_OSC1_POS, &[(31, 0.50)]);
        let _ = process_with(&processor, null_mut(), timed_baseline.as_ptr(), 64);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_timed,
            "a nonzero-offset baseline point is sample-accurate host automation even when it repeats the current value"
        );
        assert_eq!(plugin.value(index), 0.50);
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_repeated_endpoint_echo_preserves_commit_and_lifecycle_window() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 64);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        assert_eq!(scalar.change_position(0.50), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        assert_eq!(scalar.commit(), kResultOk);
        let revision_before_echo = plugin.param_revisions[index].load(SeqCst);

        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.62)]);
        assert_eq!(
            plugin.param_revisions[index].load(SeqCst),
            revision_before_echo,
            "a repeated final endpoint must resolve to the newest perform notification, not an older ring entry"
        );
        assert_eq!(plugin.value(index), 0.62);
        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.50)]);
        assert_eq!(
            plugin.param_revisions[index].load(SeqCst),
            revision_before_echo,
            "because the final endpoint echo was consumed, the immediate baseline restoration remains lifecycle synchronization"
        );
        assert_eq!(plugin.value(index), 0.62);
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_lifecycle_baseline_window_expires_while_stopped() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        assert_eq!(scalar.commit(), kResultOk);
        let revision_before_host = plugin.param_revisions[index].load(SeqCst);
        std::thread::sleep(Duration::from_millis(EDITOR_LIFECYCLE_MILLISECONDS + 20));
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.50), kResultOk);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_host,
            "without process callbacks, wall-clock expiry preserves a later stopped-host undo/reset write"
        );
        assert_eq!(plugin.value(index), 0.50);
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_preset_replacement_invalidates_stale_endpoint_echoes() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 64);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        assert!(plugin.select_factory_preset("Wobble 1/8T"));
        assert_eq!(plugin.value(index), 0.50);
        let revision_before_automation = plugin.param_revisions[index].load(SeqCst);

        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.62)]);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_automation,
            "post-preset automation matching a stale drag endpoint is authoritative, not an editor echo"
        );
        assert_eq!(plugin.value(index), 0.62);
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_stopped_or_restarted_baseline_write_is_not_lifecycle_echo() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 64);
        assert_eq!(processor.setProcessing(0), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        assert_eq!(scalar.commit(), kResultOk);
        let revision_before_flush = plugin.param_revisions[index].load(SeqCst);
        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.50)]);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_flush,
            "a zero-frame baseline flush while processing is stopped is authoritative reset input"
        );
        assert_eq!(plugin.value(index), 0.50);
        drop(scalar);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);

        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 64);
        assert_eq!(processor.setProcessing(0), kResultOk);

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        assert_eq!(scalar.commit(), kResultOk);
        assert_eq!(processor.setProcessing(1), kResultOk);
        let revision_before_restart = plugin.param_revisions[index].load(SeqCst);
        let baseline = changes(ID_OSC1_POS, &[(0, 0.50)]);
        let _ = process_with(&processor, null_mut(), baseline.as_ptr(), 64);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_restart,
            "the first restarted-epoch baseline block is authoritative reset input, not stale pre-stop synchronization"
        );
        assert_eq!(plugin.value(index), 0.50);
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_active_direct_baseline_host_write_is_authoritative() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        let revision_before_host = plugin.param_revisions[index].load(SeqCst);
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.50), kResultOk);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_host,
            "an active host return to the gesture baseline is authoritative input, not lifecycle synchronization"
        );
        assert_eq!(plugin.value(index), 0.50);
        assert_eq!(scalar.change_position(0.55), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        assert_eq!(plugin.value(index), 0.50);
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_post_contention_baseline_process_write_remains_authoritative() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.40)]);
        assert!(plugin.editor_channel().write_value_only(index, 0.5255));
        assert_eq!(scalar.commit(), kResultFalse);
        assert_eq!(
            plugin.value(index),
            0.40,
            "a superseded local draft left by a perform race must not remain serialized state"
        );

        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.50)]);
        assert_eq!(
            plugin.value(index),
            0.50,
            "after authoritative contention, returning to the original baseline is not a lifecycle echo"
        );
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_inactive_prior_echo_value_is_authoritative_host_input() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.40), kResultOk);
        assert_eq!(scalar.change_position(0.62), kResultOk);
        assert_eq!(scalar.commit(), kResultOk);
        let revision_before_host = plugin.param_revisions[index].load(SeqCst);

        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.40)]);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_host,
            "once the gesture is inactive the same value is ordinary authoritative host automation"
        );
        assert_eq!(plugin.value(index), 0.40);
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_different_host_automation_still_invalidates_cumulative_drag() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        recorder.0.borrow_mut().clear();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.drag_osc1_position(0., -10., true), kResultOk);
        let revision_before_host = plugin.param_revisions[index].load(SeqCst);
        flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.9)]);
        assert!(
            plugin.param_revisions[index].load(SeqCst) > revision_before_host,
            "a different host-originated value must remain authoritative"
        );
        assert_eq!(scalar.drag_osc1_position(0., -20., true), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        assert_eq!(plugin.value(index), 0.9);
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_cancel_probe_preserves_a_queued_host_update_after_freshness_check() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.3), kResultOk);
        let mut injected = false;
        let mut probe = |_stage: &'static str| {
            if injected {
                return;
            }
            injected = true;
            let automation = changes(ID_OSC1_POS, &[(0, 0.9)]);
            let mut data = ProcessData {
                numSamples: 0,
                numOutputs: 0,
                outputs: null_mut(),
                inputParameterChanges: automation.as_ptr(),
                symbolicSampleSize: FLOAT,
                ..zeroed()
            };
            assert_eq!(processor.process(&mut data), kResultOk);
        };
        assert_eq!(scalar.cancel_with_probe(&mut probe), kResultFalse);
        assert!(injected);

        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            [
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.3),
                (2, ID_OSC1_POS, 0.),
            ]
        );
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_reconcile_probe_retries_a_newer_host_mirror_before_repair() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.3), kResultOk);
        let mut injected_a = false;
        let mut injected_b = false;
        let mut probe = |stage: &'static str| {
            if stage == "perform_after_write_before_validate" && !injected_a {
                injected_a = true;
                flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.8)]);
            }
            if stage == "reconcile_after_mirror_before_write" && injected_a && !injected_b {
                injected_b = true;
                flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.9)]);
            }
        };
        assert_eq!(scalar.cancel_with_probe(&mut probe), kResultFalse);
        assert!(injected_a && injected_b);
        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            [
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.3),
                (2, ID_OSC1_POS, 0.),
            ]
        );

        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.4), kResultOk);
        assert_eq!(scalar.cancel(), kResultOk);
        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            [
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.3),
                (2, ID_OSC1_POS, 0.),
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.4),
                (1, ID_OSC1_POS, 0.9),
                (2, ID_OSC1_POS, 0.),
            ]
        );
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_reconcile_probe_guarded_cas_rejects_host_bank_write_before_repair() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.3), kResultOk);
        let mut injected_a = false;
        let mut injected_b = false;
        let mut mirror_reads = 0usize;
        let mut probe = |stage: &'static str| {
            if stage == "perform_after_write_before_validate" && !injected_a {
                injected_a = true;
                flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.8)]);
            }
            if stage == "reconcile_after_mirror_before_write" {
                if mirror_reads == 1 {
                    assert_eq!(
                        plugin.value(index),
                        0.9,
                        "the first repair attempt must not store stale mirror 0.8 over host 0.9"
                    );
                }
                mirror_reads += 1;
            }
            if stage == "reconcile_after_validation_before_write" && injected_a && !injected_b {
                injected_b = true;
                flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.9)]);
            }
        };
        assert_eq!(scalar.cancel_with_probe(&mut probe), kResultFalse);
        assert!(injected_a && injected_b);
        assert_eq!(mirror_reads, 2);
        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            [
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.3),
                (2, ID_OSC1_POS, 0.),
            ]
        );
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn scalar_reconcile_retry_exhaustion_leaves_latest_host_value_in_bank_snapshot_and_audio() {
    unsafe {
        const HOST_VALUES: [f64; 4] = [0.4, 0.5, 0.6, 0.7];
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 256);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.3), kResultOk);
        let mut injected_initial = false;
        let mut reconcile_reads = 0usize;
        let mut probe = |stage: &'static str| {
            if stage == "perform_after_write_before_validate" && !injected_initial {
                injected_initial = true;
                flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.35)]);
            }
            if stage == "reconcile_after_mirror_before_write" && reconcile_reads < 4 {
                if reconcile_reads > 0 {
                    assert_eq!(
                        plugin.value(index),
                        HOST_VALUES[reconcile_reads - 1],
                        "retry {} must begin with the prior host value intact",
                        reconcile_reads + 1
                    );
                }
                let value = HOST_VALUES[reconcile_reads];
                reconcile_reads += 1;
                match reconcile_reads {
                    1 => flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.4)]),
                    2 => flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.5)]),
                    3 => flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.6)]),
                    4 => flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.7)]),
                    _ => unreachable!(),
                }
                assert_eq!(plugin.value(index), value);
            }
        };
        assert_eq!(scalar.cancel_with_probe(&mut probe), kResultFalse);
        assert!(injected_initial);
        assert_eq!(reconcile_reads, 4);
        assert_eq!(plugin.value(index), 0.7);

        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.2), kResultOk);
        assert_eq!(scalar.cancel(), kResultOk);
        assert_eq!(plugin.value(index), 0.7);

        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let rendered = process(&processor, on.as_ptr(), 256);
        let direct = direct_forge_automated_control(256, index, 0.7, &[]);
        assert_eq!(stereo_bits(&rendered), stereo_bits(&direct));
        drop(scalar);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(component.terminate(), kResultOk);
    }
}

#[test]
fn scalar_cancel_probe_repairs_but_cannot_unsend_late_perform_edit() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(edit.setParamNormalized(ID_OSC1_POS, 0.25), kResultOk);
        recorder.0.borrow_mut().clear();

        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.change_position(0.3), kResultOk);
        let mut injected = false;
        let mut probe = |stage: &'static str| {
            if stage == "perform_after_validation_before_notify" && !injected {
                injected = true;
                flush_zero_frame_param(&processor, ID_OSC1_POS, &[(0, 0.9)]);
            }
        };
        assert_eq!(scalar.cancel_with_probe(&mut probe), kResultFalse);
        assert!(injected);
        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            [
                (0, ID_OSC1_POS, 0.),
                (1, ID_OSC1_POS, 0.3),
                (1, ID_OSC1_POS, 0.25),
                (2, ID_OSC1_POS, 0.),
            ]
        );
        drop(scalar);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn overlapping_host_writes_stay_active_when_write_sequence_is_even() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let index = param_index(ID_OSC1_POS).unwrap();
        let channel = plugin.editor_channel();

        plugin.begin_host_value_write(index, 0.8);
        plugin.begin_host_value_write(index, 0.9);
        assert_eq!(channel.host_write_sequence(index), 2);
        assert!(channel.host_write_in_progress(index));
        let adapter = plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultFalse);
        drop(scalar);

        {
            let control = plugin.control.lock().unwrap();
            control.current_params.values[index].store(0.8f64.to_bits(), Relaxed);
        }
        plugin.end_host_value_write(index);
        assert!(channel.host_write_in_progress(index));
        {
            let control = plugin.control.lock().unwrap();
            control.current_params.values[index].store(0.9f64.to_bits(), Relaxed);
        }
        plugin.end_host_value_write(index);
        assert_eq!(channel.host_write_sequence(index), 4);
        assert!(!channel.host_write_in_progress(index));
        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn editor_native_committed_osc1_pos_survives_session_round_trip() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        let index = param_index(ID_OSC1_POS).unwrap();
        let view = recording_editor(&plugin);
        assert_eq!(view.begin_osc1_pos(), kResultOk);
        assert_eq!(view.change_osc1_pos(0.62), kResultOk);
        assert_eq!(view.commit_osc1_pos(), kResultOk);
        let saved = save_state_bytes(&component);
        assert_eq!(
            edit.setParamNormalized(ID_OSC1_POS, 0.2),
            kResultOk,
            "host write before restore"
        );
        assert_eq!(restore_state_bytes(&component, &saved), kResultOk);
        assert_eq!(plugin.value(index), 0.62);
        terminate_instance(&component);
    }
}

fn note_on(offset: i32, pitch: i16, velocity: f32) -> Event {
    note_on_id(offset, pitch, 1, velocity)
}

fn note_on_id(offset: i32, pitch: i16, note_id: i32, velocity: f32) -> Event {
    note_on_id_channel(offset, pitch, note_id, velocity, 0)
}

fn note_on_id_channel(offset: i32, pitch: i16, note_id: i32, velocity: f32, channel: i16) -> Event {
    let mut event: Event = unsafe { zeroed() };
    event.r#type = Event_::EventTypes_::kNoteOnEvent as u16;
    event.sampleOffset = offset;
    event.__field0.noteOn = NoteOnEvent {
        channel,
        pitch,
        velocity,
        noteId: note_id,
        tuning: 0.,
        length: 0,
    };
    event
}

fn note_off(offset: i32, pitch: i16) -> Event {
    note_off_id(offset, pitch, 1)
}

fn note_off_id(offset: i32, pitch: i16, note_id: i32) -> Event {
    note_off_id_channel(offset, pitch, note_id, 0)
}

fn note_off_id_channel(offset: i32, pitch: i16, note_id: i32, channel: i16) -> Event {
    let mut event: Event = unsafe { zeroed() };
    event.r#type = Event_::EventTypes_::kNoteOffEvent as u16;
    event.sampleOffset = offset;
    event.__field0.noteOff = NoteOffEvent {
        channel,
        pitch,
        velocity: 0.,
        noteId: note_id,
        tuning: 0.,
    };
    event
}

fn process_into(
    p: &ComPtr<IAudioProcessor>,
    events: *mut IEventList,
    frames: i32,
    left: &mut [f32],
    right: &mut [f32],
) {
    unsafe {
        let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut output = bus(&mut channels);
        let mut data = ProcessData {
            numSamples: frames,
            numOutputs: 1,
            outputs: &mut output,
            inputEvents: events,
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        assert_eq!(p.process(&mut data), kResultOk);
    }
}

fn process_into_context(
    p: &ComPtr<IAudioProcessor>,
    events: *mut IEventList,
    frames: i32,
    left: &mut [f32],
    right: &mut [f32],
    context: &mut ProcessContext,
) {
    unsafe {
        let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut output = bus(&mut channels);
        let mut data = ProcessData {
            numSamples: frames,
            numOutputs: 1,
            outputs: &mut output,
            inputEvents: events,
            processContext: context,
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        assert_eq!(p.process(&mut data), kResultOk);
    }
}

fn process(
    p: &ComPtr<IAudioProcessor>,
    events: *mut IEventList,
    frames: i32,
) -> (Vec<f32>, Vec<f32>) {
    let mut left = vec![0.; frames as usize];
    let mut right = vec![0.; frames as usize];
    process_into(p, events, frames, &mut left, &mut right);
    (left, right)
}

fn stereo_bits(stereo: &(Vec<f32>, Vec<f32>)) -> (Vec<u32>, Vec<u32>) {
    assert!(stereo.0.iter().chain(&stereo.1).all(|x| x.is_finite()));
    (
        stereo.0.iter().map(|x| x.to_bits()).collect(),
        stereo.1.iter().map(|x| x.to_bits()).collect(),
    )
}

fn stereo_fingerprint(left: &[f32], right: &[f32]) -> String {
    assert!(left.iter().chain(right).all(|x| x.is_finite()));
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for sample in left.iter().chain(right) {
        for byte in sample.to_bits().to_le_bytes() {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

fn utf16_text(text: &[u16]) -> String {
    let len = text
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(text.len());
    String::from_utf16_lossy(&text[..len])
}

fn wide_text(text: &String128) -> String {
    utf16_text(text)
}

#[test]
fn stable_parameter_ids_are_append_only_and_unique() {
    let mut ids = PARAM_IDS;
    ids.sort_unstable();
    assert!(ids.windows(2).all(|w| w[0] != w[1]));
    assert_eq!(param_index(ID_FILTER1_CUTOFF), Some(0));
    assert_eq!(param_index(ID_GLIDE_TIME), Some(6));
    assert_eq!(param_index(ID_PANIC), Some(PANIC));
    assert_eq!(
        DESCRIPTORS[..7].iter().map(|d| d.key).collect::<Vec<_>>(),
        [
            "filter1.cutoff",
            "filter2.cutoff",
            "osc1.pos",
            "osc2.pos",
            "osc1.level",
            "osc2.level",
            "glide.time"
        ]
    );
}

#[test]
fn factory_patch_expands_and_exposes_live_values() {
    let raw = factory_patch();
    assert!(raw.contains("Wobble 1/8T"));
    let values = patch_parameters(&raw);
    assert!(values[0] > 0.5);
    assert_eq!(values[BEND], 0.5);
    assert_eq!(values[SUSTAIN], 0.);
}

#[test]
fn factory_bus_mapping_and_parameter_contracts() {
    unsafe {
        let base_factory = ComPtr::from_raw(GetPluginFactory()).unwrap();
        let factory = base_factory.cast::<IPluginFactory2>().unwrap();
        let factory3 = base_factory.cast::<IPluginFactory3>().unwrap();
        let mut factory_info: PFactoryInfo = zeroed();
        assert_eq!(factory.getFactoryInfo(&mut factory_info), kResultOk);
        assert_ne!(
            factory_info.flags & PFactoryInfo_::FactoryFlags_::kUnicode as i32,
            0
        );
        assert_eq!(factory.countClasses(), 1);
        let mut class: PClassInfo2 = zeroed();
        assert_eq!(factory.getClassInfo2(0, &mut class), kResultOk);
        assert_eq!(class.subCategories, ascii("Instrument|Synth"));
        assert_eq!(class.cid, CLASS_ID);
        let mut unicode: PClassInfoW = zeroed();
        assert_eq!(factory3.getClassInfoUnicode(0, &mut unicode), kResultOk);
        assert_eq!(unicode.cid, CLASS_ID);
        assert_eq!(unicode.category, ascii("Audio Module Class"));
        assert_eq!(unicode.subCategories, ascii("Instrument|Synth"));
        assert_eq!(utf16_text(&unicode.name), "Forge");
        assert_eq!(utf16_text(&unicode.vendor), "RizzDAW");
        assert_eq!(utf16_text(&unicode.version), env!("CARGO_PKG_VERSION"));
        assert_eq!(utf16_text(&unicode.sdkVersion), "VST 3.8.0");
        assert_eq!(factory3.setHostContext(null_mut()), kResultOk);
        assert_eq!(
            factory3.getClassInfoUnicode(1, &mut unicode),
            kInvalidArgument
        );
        let c = instance();
        assert_eq!(c.getBusCount(AUDIO, INPUT), 0);
        assert_eq!(c.getBusCount(AUDIO, OUTPUT), 1);
        assert_eq!(c.getBusCount(EVENT, INPUT), 1);
        assert_eq!(c.getBusCount(EVENT, OUTPUT), 0);
        let ctrl = c.cast::<IEditController>().unwrap();
        assert_eq!(ctrl.getParameterCount(), PARAM_COUNT as i32);
        for index in 0..PARAM_COUNT as i32 {
            let mut info: ParameterInfo = zeroed();
            assert_eq!(ctrl.getParameterInfo(index, &mut info), kResultOk);
            assert_eq!(info.id, PARAM_IDS[index as usize]);
            if index == 0 {
                assert_eq!(
                    info.defaultNormalizedValue,
                    ctrl.getParamNormalized(info.id)
                );
            }
        }
        let midi = c.cast::<IMidiMapping>().unwrap();
        let mut id = 0;
        for (controller, expected) in [
            (ControllerNumbers_::kCtrlModWheel, ID_WHEEL),
            (ControllerNumbers_::kAfterTouch, ID_PRESSURE),
            (ControllerNumbers_::kPitchBend, ID_BEND),
            (ControllerNumbers_::kCtrlSustainOnOff, ID_SUSTAIN),
            (ControllerNumbers_::kCtrlAllNotesOff, ID_ALL_NOTES_OFF),
            (ControllerNumbers_::kCtrlAllSoundsOff, ID_PANIC),
        ] {
            assert_eq!(
                midi.getMidiControllerAssignment(0, 0, controller as i16, &mut id),
                kResultOk
            );
            assert_eq!(id, expected);
        }
        let remap = c.cast::<IRemapParamID>().unwrap();
        for expected in PARAM_IDS {
            let mut remapped = 0;
            assert_eq!(
                remap.getCompatibleParamID((&CLASS_ID) as *const TUID, expected, &mut remapped),
                kResultTrue
            );
            assert_eq!(remapped, expected);
        }
        let mut remapped = 0;
        let foreign_uid: TUID = zeroed();
        assert_eq!(
            remap.getCompatibleParamID((&foreign_uid) as *const TUID, PARAM_IDS[0], &mut remapped),
            kResultFalse
        );
        assert_eq!(
            remap.getCompatibleParamID((&CLASS_ID) as *const TUID, u32::MAX, &mut remapped),
            kResultFalse
        );
        assert_eq!(
            remap.getCompatibleParamID(null_mut(), PARAM_IDS[0], &mut remapped),
            kInvalidArgument
        );
        assert_eq!(
            remap.getCompatibleParamID((&CLASS_ID) as *const TUID, PARAM_IDS[0], null_mut()),
            kInvalidArgument
        );
        for (id, text, expected) in [
            (ID_BEND, "+0.0%", 0.5),
            (ID_BEND, "+50.0%", 0.75),
            (ID_BEND, "-50.0%", 0.25),
            (ID_SUSTAIN, "Off", 0.),
            (ID_SUSTAIN, "On", 1.),
            (ID_ALL_NOTES_OFF, "Off", 0.),
            (ID_PANIC, "On", 1.),
            (ID_SUSTAIN, "1", 1.),
        ] {
            let mut input = wide(text);
            let mut value = 0.;
            assert_eq!(
                ctrl.getParamValueByString(id, input.as_mut_ptr(), &mut value),
                kResultOk,
                "parse {text}"
            );
            assert_eq!(value, expected, "parse {text}");
        }
        let prefetch = c.cast::<IPrefetchableSupport>().unwrap();
        let mut support = 0;
        assert_eq!(prefetch.getPrefetchableSupport(&mut support), kResultOk);
        assert_eq!(
            support,
            ePrefetchableSupport_::kIsYetPrefetchable as PrefetchableSupport
        );
        assert_eq!(
            prefetch.getPrefetchableSupport(null_mut()),
            kInvalidArgument
        );
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn scalar_parameter_strings_use_canonical_units_and_host_compatibility() {
    unsafe {
        let c = instance();
        let ctrl = c.cast::<IEditController>().unwrap();
        let mut text: String128 = zeroed();
        let mut input;
        let mut value;

        let cutoff_1k = DESCRIPTORS[0].normalize(1000.).unwrap();
        assert_eq!(
            ctrl.getParamStringByValue(ID_FILTER1_CUTOFF, cutoff_1k, &mut text),
            kResultOk
        );
        assert_eq!(wide_text(&text), "1.000 kHz");
        for source in ["1.000 kHz", "1000 Hz"] {
            input = wide(source);
            value = 0.;
            assert_eq!(
                ctrl.getParamValueByString(ID_FILTER1_CUTOFF, input.as_mut_ptr(), &mut value),
                kResultOk,
                "parse {source}"
            );
            assert!((value - cutoff_1k).abs() < 1e-12, "parse {source}");
        }
        input = wide("0.5");
        value = 0.;
        assert_eq!(
            ctrl.getParamValueByString(ID_FILTER1_CUTOFF, input.as_mut_ptr(), &mut value),
            kResultOk,
            "bare normalized host input remains compatible"
        );
        assert_eq!(value, 0.5);

        let glide_250ms = DESCRIPTORS[6].normalize(0.25).unwrap();
        assert_eq!(
            ctrl.getParamStringByValue(ID_GLIDE_TIME, glide_250ms, &mut text),
            kResultOk
        );
        assert_eq!(wide_text(&text), "250.0 ms");
        input = wide("250 ms");
        value = 0.;
        assert_eq!(
            ctrl.getParamValueByString(ID_GLIDE_TIME, input.as_mut_ptr(), &mut value),
            kResultOk
        );
        assert!((value - glide_250ms).abs() < 1e-12);

        input = wide("50%");
        value = 0.;
        assert_eq!(
            ctrl.getParamValueByString(ID_OSC1_POS, input.as_mut_ptr(), &mut value),
            kResultOk,
            "ratio percentage input remains host-compatible"
        );
        assert_eq!(value, 0.5);

        input = wide("-6.0 dB");
        value = 0.;
        assert_eq!(
            ctrl.getParamValueByString(ID_OSC1_LEVEL, input.as_mut_ptr(), &mut value),
            kResultOk,
            "oscillator level accepts decibel input at the host boundary"
        );
        assert!((value - 10f64.powf(-6. / 20.)).abs() < 1e-12);

        for (id, source) in [
            (ID_OSC1_POS, "1.000 kHz"),
            (ID_OSC1_POS, "1000 Hz"),
            (ID_FILTER1_CUTOFF, "21 kHz"),
            (ID_FILTER1_CUTOFF, "50%"),
            (ID_FILTER2_CUTOFF, "50%"),
            (ID_GLIDE_TIME, "50%"),
        ] {
            input = wide(source);
            value = 0.;
            assert_eq!(
                ctrl.getParamValueByString(id, input.as_mut_ptr(), &mut value),
                kResultFalse,
                "wrong or out-of-range unit {source} must not parse"
            );
        }
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn factory_program_parameter_and_unit_info_expose_canonical_presets() {
    unsafe {
        let c = instance();
        let ctrl = c.cast::<IEditController>().unwrap();
        let rain = presets::ALL
            .iter()
            .position(|preset| preset.name == "Rain Chain")
            .unwrap();
        let rain_normalized = normalized_program(rain);
        let mut info: ParameterInfo = zeroed();
        assert_eq!(ctrl.getParameterInfo(PROGRAM as i32, &mut info), kResultOk);
        assert_eq!(info.id, ID_PROGRAM_CHANGE);
        assert_eq!(info.stepCount, program_steps());
        assert_ne!(
            info.flags & ParameterInfo_::ParameterFlags_::kIsProgramChange,
            0
        );
        assert_ne!(info.flags & ParameterInfo_::ParameterFlags_::kIsList, 0);
        assert_eq!(
            info.flags & ParameterInfo_::ParameterFlags_::kCanAutomate,
            0,
            "factory program selection is manual/stepped but not host-automatable in Option A"
        );
        for index in (0..=6).chain([WHEEL, PRESSURE, BEND]) {
            assert_eq!(ctrl.getParameterInfo(index as i32, &mut info), kResultOk);
            assert_ne!(
                info.flags & ParameterInfo_::ParameterFlags_::kCanAutomate,
                0,
                "continuous control index {index} lost automation exposure"
            );
        }
        assert_eq!(ctrl.getParameterInfo(PROGRAM as i32, &mut info), kResultOk);
        assert_eq!(
            ctrl.normalizedParamToPlain(ID_PROGRAM_CHANGE, rain_normalized),
            rain as f64
        );
        assert_eq!(
            ctrl.plainParamToNormalized(ID_PROGRAM_CHANGE, rain as f64),
            rain_normalized
        );
        let mut text: String128 = zeroed();
        assert_eq!(
            ctrl.getParamStringByValue(ID_PROGRAM_CHANGE, rain_normalized, &mut text),
            kResultOk
        );
        assert_eq!(wide_text(&text), "Rain Chain");
        let mut input = wide("Rain Chain");
        let mut value = 0.;
        assert_eq!(
            ctrl.getParamValueByString(ID_PROGRAM_CHANGE, input.as_mut_ptr(), &mut value),
            kResultOk
        );
        assert_eq!(value, rain_normalized);

        let units = c.cast::<IUnitInfo>().unwrap();
        assert_eq!(units.getUnitCount(), 1);
        let mut unit: UnitInfo = zeroed();
        assert_eq!(units.getUnitInfo(0, &mut unit), kResultOk);
        assert_eq!(unit.id, kRootUnitId);
        assert_eq!(unit.programListId, PROGRAM_LIST_ID);
        assert_eq!(units.getProgramListCount(), 1);
        let mut list: ProgramListInfo = zeroed();
        assert_eq!(units.getProgramListInfo(0, &mut list), kResultOk);
        assert_eq!(list.id, PROGRAM_LIST_ID);
        assert_eq!(list.programCount, program_count() as i32);
        let mut name: String128 = zeroed();
        assert_eq!(
            units.getProgramName(PROGRAM_LIST_ID, rain as i32, &mut name),
            kResultOk
        );
        assert_eq!(wide_text(&name), "Rain Chain");
        let mut attribute: String128 = zeroed();
        assert_eq!(
            units.getProgramInfo(
                PROGRAM_LIST_ID,
                rain as i32,
                PresetAttributes::kInstrument,
                &mut attribute
            ),
            kResultOk
        );
        assert_eq!(wide_text(&attribute), "Synth");
        assert_eq!(
            units.hasProgramPitchNames(PROGRAM_LIST_ID, rain as i32),
            kResultFalse
        );
        assert_eq!(units.getSelectedUnit(), kRootUnitId);
        assert_eq!(units.selectUnit(kRootUnitId), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

fn wait_for_program(ctrl: &ComPtr<IEditController>, expected: f64) -> bool {
    let deadline = Instant::now() + Duration::from_millis(500);
    while Instant::now() < deadline {
        if unsafe { ctrl.getParamNormalized(ID_PROGRAM_CHANGE) }.to_bits() == expected.to_bits() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    false
}

#[test]
fn program_change_parameter_selects_factory_preset_off_audio() {
    unsafe {
        let c = instance();
        let ctrl = c.cast::<IEditController>().unwrap();
        let rain = presets::ALL
            .iter()
            .position(|preset| preset.name == "Rain Chain")
            .unwrap();
        let rain_normalized = normalized_program(rain);
        assert_eq!(
            ctrl.setParamNormalized(ID_PROGRAM_CHANGE, rain_normalized),
            kResultOk
        );
        assert_eq!(ctrl.getParamNormalized(ID_PROGRAM_CHANGE), rain_normalized);
        let stream = ComWrapper::new(Stream::new());
        let ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
        assert_eq!(c.getState(ptr), kResultOk);
        let state: serde_json::Value = serde_json::from_slice(&stream.bytes.borrow()).unwrap();
        assert_eq!(state["params"][PROGRAM], rain_normalized);
        let patch: serde_json::Value =
            serde_json::from_str(state["patch"].as_str().unwrap()).unwrap();
        assert_eq!(patch["preset"], "Rain Chain");
        assert_eq!(ctrl.setParamNormalized(ID_PROGRAM_CHANGE, 0.), kResultOk);
        stream.position.set(0);
        assert_eq!(ctrl.setComponentState(ptr), kResultOk);
        assert_eq!(ctrl.getParamNormalized(ID_PROGRAM_CHANGE), rain_normalized);

        // A host must not turn the structural program selector into continuous
        // audio automation. A queue-only value instead reserves ordering in the
        // audio lane and is prepared by the bounded control worker.
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 128);
        static ZERO: &[(i32, f64)] = &[(0, 0.)];
        static ONE: &[(i32, f64)] = &[(0, 1.)];
        let (points, queued_program) = if rain == 0 {
            (ONE, program_count() - 1)
        } else {
            (ZERO, 0)
        };
        let queued_normalized = normalized_program(queued_program);
        let automation = changes(ID_PROGRAM_CHANGE, points);
        let _ = process_with(&p, null_mut(), automation.as_ptr(), 128);
        assert!(
            wait_for_program(&ctrl, queued_normalized),
            "queue-only program change was not prepared by the control worker"
        );
        let updated = ComWrapper::new(Stream::new());
        let updated_ptr = updated.as_com_ref::<IBStream>().unwrap().as_ptr();
        assert_eq!(c.getState(updated_ptr), kResultOk);
        let state: serde_json::Value = serde_json::from_slice(&updated.bytes.borrow()).unwrap();
        let patch: serde_json::Value =
            serde_json::from_str(state["patch"].as_str().unwrap()).unwrap();
        assert_eq!(patch["preset"], presets::ALL[queued_program].name);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn queued_program_change_yields_to_newer_controller_structural_selection() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        plugin.program_worker_gate.store(false, SeqCst);
        let ctrl = plugin.to_com_ptr::<IEditController>().unwrap();
        let rain = presets::ALL
            .iter()
            .position(|preset| preset.name == "Rain Chain")
            .unwrap();
        plugin.request_program_change(normalized_program(rain));
        let newer = (rain + 7) % program_count();
        let newer_normalized = normalized_program(newer);
        assert_eq!(
            ctrl.setParamNormalized(ID_PROGRAM_CHANGE, newer_normalized),
            kResultOk
        );
        plugin.program_worker_gate.store(true, SeqCst);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(
            ctrl.getParamNormalized(ID_PROGRAM_CHANGE).to_bits(),
            newer_normalized.to_bits(),
            "stale queue-only program preparation overwrote the newer controller selection"
        );
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn duplicate_queue_only_program_selection_is_a_noop() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let ctrl = plugin.to_com_ptr::<IEditController>().unwrap();
        let rain = presets::ALL
            .iter()
            .position(|preset| preset.name == "Rain Chain")
            .unwrap();
        assert_eq!(
            ctrl.setParamNormalized(ID_PROGRAM_CHANGE, normalized_program(rain)),
            kResultOk
        );
        assert_eq!(ctrl.setParamNormalized(ID_FILTER1_CUTOFF, 0.37), kResultOk);
        let before = plugin.control.lock().unwrap().current_params.clone();
        let sequence = plugin.structural.next_sequence();
        assert!(
            !plugin
                .structural
                .select_factory_program(rain, Some(sequence)),
            "duplicate queue-only selection was treated as a new structural replacement"
        );
        let after = plugin.control.lock().unwrap().current_params.clone();
        assert!(
            Arc::ptr_eq(&before, &after),
            "duplicate queue-only program selection replaced the active generation"
        );
        assert_eq!(ctrl.getParamNormalized(ID_FILTER1_CUTOFF), 0.37);
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn genuine_forge_audio_note_on_tail_and_panic() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 512);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let (left, right) = process(&p, on.as_ptr(), 512);
        assert!(left.iter().all(|x| x.is_finite()));
        assert!(right.iter().all(|x| x.is_finite()));
        assert!(left.iter().any(|x| x.abs() > 0.001));
        assert!(right.iter().any(|x| x.abs() > 0.001));

        let off = ComWrapper::new(Events(vec![note_off(0, 60)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let (tail, _) = process(&p, off.as_ptr(), 512);
        assert!(tail.iter().any(|x| x.abs() > 0.0001));

        let panic = ComWrapper::new(Events(vec![]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let ctrl = c.cast::<IEditController>().unwrap();
        assert_eq!(ctrl.setParamNormalized(ID_PANIC, 1.), kResultOk);
        let (muted_l, muted_r) = process(&p, panic.as_ptr(), 512);
        let peak = muted_l[256..]
            .iter()
            .chain(&muted_r[256..])
            .fold(0f32, |a, b| a.max(b.abs()));
        assert!(peak < 0.0001, "post-panic peak {peak}");
        assert_eq!(ctrl.setParamNormalized(ID_PANIC, 0.), kResultOk);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

fn restore_patch_on_instance(c: &ComPtr<IComponent>, patch: &str) {
    unsafe {
        let params = patch_parameters(patch);
        let state = serde_json::json!({
            "version": 1,
            "patch": patch,
            "params": params,
        });
        let stream = ComWrapper::new(Stream::new());
        stream
            .bytes
            .borrow_mut()
            .extend_from_slice(serde_json::to_string(&state).unwrap().as_bytes());
        let ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
        let ctrl = c.cast::<IEditController>().unwrap();
        assert_eq!(ctrl.setComponentState(ptr), kResultOk);
    }
}

#[allow(clippy::too_many_arguments)]
fn direct_forge_live_with_banks(
    raw: &str,
    frames: i32,
    base: i64,
    sample_rate: u32,
    key: u8,
    velocity: f32,
    banks: &mut RecipeBanks,
    reset: bool,
) -> (Vec<f32>, Vec<f32>) {
    let patch = banks.bind(raw).unwrap();
    let map = ConstantTempoMap::new(TempoBpm::DEFAULT, sample_rate).unwrap();
    let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
    if reset {
        node.reset_live();
    }
    let positions: Vec<_> = (base..base + i64::from(frames)).collect();
    let events = [LiveEvent {
        sample: 1,
        gate: LiveGate::NoteOn {
            lane: 0,
            key,
            velocity,
        },
    }];
    let mut left = vec![0.; frames as usize];
    let mut right = vec![0.; frames as usize];
    node.render_live(&positions, &events, &mut left, &mut right, &mut ());
    (left, right)
}

fn direct_forge_live(
    raw: &str,
    frames: i32,
    base: i64,
    sample_rate: u32,
    key: u8,
    velocity: f32,
) -> (Vec<f32>, Vec<f32>) {
    let mut banks = RecipeBanks::default();
    direct_forge_live_with_banks(
        raw,
        frames,
        base,
        sample_rate,
        key,
        velocity,
        &mut banks,
        false,
    )
}

fn direct_forge_patch_at(raw: &str, frames: i32, base: i64) -> (Vec<f32>, Vec<f32>) {
    direct_forge_live(raw, frames, base, 48000, 60, 1.)
}

fn direct_forge_at(frames: i32, base: i64) -> (Vec<f32>, Vec<f32>) {
    direct_forge_patch_at(&factory_patch(), frames, base)
}

fn direct_forge(frames: i32) -> (Vec<f32>, Vec<f32>) {
    direct_forge_at(frames, 0)
}

fn direct_forge_automated_control(
    frames: i32,
    control: usize,
    initial: f64,
    points: &[(i32, f64)],
) -> (Vec<f32>, Vec<f32>) {
    direct_forge_automated_patch_control(&factory_patch(), frames, control, initial, points)
}

fn direct_forge_automated_patch_control(
    raw: &str,
    frames: i32,
    control: usize,
    initial: f64,
    points: &[(i32, f64)],
) -> (Vec<f32>, Vec<f32>) {
    let mut banks = RecipeBanks::default();
    let patch = banks.bind(raw).unwrap();
    let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
    let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
    let positions: Vec<_> = (0..i64::from(frames)).collect();
    let events = [LiveEvent {
        sample: 1,
        gate: LiveGate::NoteOn {
            lane: 0,
            key: 60,
            velocity: 1.,
        },
    }];
    let mut automation = AutomationBlock::new();
    automation.initial = patch_parameters(raw);
    automation.initial[control] = initial;
    for &(offset, value) in points {
        automation.push(control, offset, value, frames);
    }
    automation.points[control][..automation.count[control]].sort_unstable_by_key(|point| point.0);
    let mut hook = ControlHook::new(&automation);
    let mut left = vec![0.; frames as usize];
    let mut right = vec![0.; frames as usize];
    node.render_live(&positions, &events, &mut left, &mut right, &mut hook);
    (left, right)
}

#[test]
fn actual_plugin_matches_shared_forge_node_bit_exactly() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 512);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let plugin = process(&p, on.as_ptr(), 512);
        assert_eq!(stereo_bits(&plugin), stereo_bits(&direct_forge(512)));
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

fn parity_matrix_cases() -> Vec<(&'static str, u8, f32, u32)> {
    const RATES: [u32; 5] = [44100, 48000, 88200, 96000, 192000];
    presets::ALL
        .iter()
        .enumerate()
        .map(|(index, preset)| {
            let [low, high] = preset.key_range;
            let key = low + (high - low) / 2;
            let velocity = [0.25, 0.5, 0.75, 1.][index % 4];
            (preset.name, key, velocity, RATES[index % RATES.len()])
        })
        .collect()
}

fn render_matrix_batch(cases: &[(&'static str, u8, f32, u32)]) -> Vec<bool> {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        let mut banks = RecipeBanks::default();
        let mut passed = Vec::with_capacity(cases.len());
        for (case_index, &(preset, key, velocity, rate)) in cases.iter().enumerate() {
            let raw = presets::find(preset).unwrap().patch_json();
            restore_patch_on_instance(&c, &raw);
            prepare_custom(&c, &p, 256, f64::from(rate), ProcessModes_::kRealtime);
            let on = ComWrapper::new(Events(vec![note_on(1, key as i16, velocity)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let plugin = process(&p, on.as_ptr(), 256);
            // The first activation starts a fresh node. Later cases intentionally
            // reuse the instance across processing teardown/reactivation, so the
            // adapter applies its host-requested live reset before rendering;
            // model that same canonical reset in the reference node.
            let direct = direct_forge_live_with_banks(
                &raw,
                256,
                0,
                rate,
                key,
                velocity,
                &mut banks,
                case_index > 0,
            );
            passed.push(stereo_bits(&plugin) == stereo_bits(&direct));
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
        }
        assert_eq!(c.terminate(), kResultOk);
        passed
    }
}

fn historical_matrix_cases() -> [(&'static str, u8, f32, u32); 5] {
    [
        ("Wobble 1/8T", 60, 1., 48000),
        ("Floor Pillow", 36, 0.75, 44100),
        ("Copper Kite", 72, 0.5, 96000),
        ("Cloud Map", 60, 0.25, 88200),
        ("Rain Chain", 64, 0.9, 192000),
    ]
}

fn render_historical_matrix_batch(cases: &[(&'static str, u8, f32, u32)]) -> Vec<bool> {
    unsafe {
        let mut banks = RecipeBanks::default();
        let mut passed = Vec::with_capacity(cases.len());
        for &(preset, key, velocity, rate) in cases {
            let raw = presets::find(preset).unwrap().patch_json();
            let c = instance();
            restore_patch_on_instance(&c, &raw);
            let p = c.cast::<IAudioProcessor>().unwrap();
            prepare_custom(&c, &p, 256, f64::from(rate), ProcessModes_::kRealtime);
            let on = ComWrapper::new(Events(vec![note_on(1, key as i16, velocity)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let plugin = process(&p, on.as_ptr(), 256);
            let direct =
                direct_forge_live_with_banks(&raw, 256, 0, rate, key, velocity, &mut banks, false);
            passed.push(stereo_bits(&plugin) == stereo_bits(&direct));
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
        }
        passed
    }
}

#[test]
fn historical_preset_parity_controls_are_bit_exact() {
    let cases = historical_matrix_cases();
    for (&(preset, key, velocity, rate), passed) in
        cases.iter().zip(render_historical_matrix_batch(&cases))
    {
        assert!(
            passed,
            "historical {preset} key {key} velocity {velocity} rate {rate}"
        );
    }
}

fn key_velocity_matrix_cases() -> Vec<(&'static str, u8, f32, u32)> {
    let mut cases = Vec::new();
    for preset_name in ["Wobble 1/8T", "Copper Kite", "Rain Chain"] {
        let preset = presets::find(preset_name).unwrap();
        let [low, high] = preset.key_range;
        let mut keys = vec![low, low + (high - low) / 2, high];
        keys.sort_unstable();
        keys.dedup();
        for key in keys {
            for velocity in [0.1, 0.5, 1.] {
                cases.push((preset_name, key, velocity, 48000));
            }
        }
    }
    cases
}

#[test]
fn focused_key_velocity_parity_matrix_is_bit_exact() {
    let cases = key_velocity_matrix_cases();
    assert!(cases.len() >= 18);
    for (&(preset, key, velocity, rate), passed) in
        cases.iter().zip(render_historical_matrix_batch(&cases))
    {
        assert!(
            passed,
            "key/velocity {preset} key {key} velocity {velocity} rate {rate}"
        );
    }
}

#[test]
fn preset_key_velocity_and_sample_rate_parity_matrix_is_bit_exact() {
    let cases = parity_matrix_cases();
    assert_eq!(cases.len(), presets::ALL.len());
    for (&(preset, key, velocity, rate), passed) in cases.iter().zip(render_matrix_batch(&cases)) {
        assert!(passed, "{preset} key {key} velocity {velocity} rate {rate}");
    }
}

fn automation_matrix_presets() -> [&'static str; 3] {
    ["Wobble 1/8T", "Copper Kite", "Rain Chain"]
}

fn render_live_destination_automation_batch(preset: &str) -> Vec<bool> {
    unsafe {
        static POINTS: &[(i32, f64)] = &[(32, 0.2), (160, 0.8), (300, 0.35)];
        let raw = presets::find(preset).unwrap().patch_json();
        let mut passed = Vec::with_capacity(7);
        for (control, &id) in PARAM_IDS.iter().enumerate().take(7) {
            let c = instance();
            let p = c.cast::<IAudioProcessor>().unwrap();
            restore_patch_on_instance(&c, &raw);
            prepare(&c, &p, 512);
            let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let automation = changes(id, POINTS);
            let plugin = process_with(&p, on.as_ptr(), automation.as_ptr(), 512);
            let initial = patch_parameters(&raw)[control];
            let direct = direct_forge_automated_patch_control(&raw, 512, control, initial, POINTS);
            passed.push(stereo_bits(&plugin) == stereo_bits(&direct));
            if preset == "Wobble 1/8T" && control == 0 {
                assert_ne!(
                    plugin,
                    direct_forge(512),
                    "cutoff automation had no audible effect"
                );
            }
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
        }
        passed
    }
}

#[test]
fn sample_offset_live_destination_automation_matches_shared_runtime_bit_exactly() {
    for preset in automation_matrix_presets() {
        for (control, passed) in render_live_destination_automation_batch(preset)
            .into_iter()
            .enumerate()
        {
            assert!(
                passed,
                "{preset} {} automation diverged",
                DESCRIPTORS[control].key
            );
        }
    }
}

fn render_performance_automation_batch() -> Vec<bool> {
    unsafe {
        static POINTS: &[(i32, f64)] = &[(32, 0.25), (160, 0.9), (300, 0.5)];
        let mut passed = Vec::with_capacity(3);
        for control in [WHEEL, PRESSURE, BEND] {
            let c = instance();
            let p = c.cast::<IAudioProcessor>().unwrap();
            prepare(&c, &p, 512);
            let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let automation = changes(PARAM_IDS[control], POINTS);
            let plugin = process_with(&p, on.as_ptr(), automation.as_ptr(), 512);
            let initial = patch_parameters(&factory_patch())[control];
            let direct = direct_forge_automated_control(512, control, initial, POINTS);
            passed.push(stereo_bits(&plugin) == stereo_bits(&direct));
            if control == BEND {
                let center = direct_forge_automated_control(512, control, initial, &[]);
                assert_ne!(plugin, center, "bend automation had no audible effect");
            }
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
        }
        passed
    }
}

fn render_dense_cutoff_automation_comparison() -> bool {
    unsafe {
        static POINTS: &[(i32, f64)] = &[
            (0, 0.92),
            (17, 0.12),
            (31, 0.84),
            (47, 0.08),
            (64, 0.78),
            (97, 0.16),
            (128, 0.7),
            (149, 0.24),
            (191, 0.62),
            (224, 0.32),
            (256, 0.54),
            (289, 0.4),
            (320, 0.48),
            (351, 0.36),
            (384, 0.44),
            (447, 0.3),
            (511, 0.5),
        ];
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 512);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let automation = changes(ID_FILTER1_CUTOFF, POINTS);
        let plugin = process_with(&p, on.as_ptr(), automation.as_ptr(), 512);
        let initial = patch_parameters(&factory_patch())[0];
        let direct = direct_forge_automated_control(512, 0, initial, POINTS);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        stereo_bits(&plugin) == stereo_bits(&direct)
    }
}

#[test]
fn dense_sample_offset_automation_matches_shared_runtime_bit_exactly() {
    assert!(render_dense_cutoff_automation_comparison());
}

#[test]
fn sample_offset_performance_automation_matches_shared_runtime_bit_exactly() {
    for (control, passed) in [WHEEL, PRESSURE, BEND]
        .into_iter()
        .zip(render_performance_automation_batch())
    {
        assert!(passed, "performance control {control} automation diverged");
    }
}

#[test]
fn plugin_render_is_block_size_independent() {
    unsafe {
        let render = |block| {
            let c = instance();
            let p = c.cast::<IAudioProcessor>().unwrap();
            prepare(&c, &p, block);
            let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let mut left = Vec::new();
            let mut right = Vec::new();
            for chunk in 0..(1024 / block) {
                let (l, r) = process(&p, if chunk == 0 { on.as_ptr() } else { null_mut() }, block);
                left.extend(l);
                right.extend(r);
            }
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
            (left, right)
        };
        let wide = render(1024);
        for block in [32, 64, 128, 256, 512] {
            assert_eq!(
                stereo_bits(&render(block)),
                stereo_bits(&wide),
                "block {block}"
            );
        }

        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut left = Vec::new();
        let mut right = Vec::new();
        let mut done = 0;
        let mut first = true;
        while done < 1024 {
            let block = [31, 65, 1, 127, 33, 251, 7][(done / 31) % 7].min(1024 - done) as i32;
            let (l, r) = process(&p, if first { on.as_ptr() } else { null_mut() }, block);
            first = false;
            done += block as usize;
            left.extend(l);
            right.extend(r);
        }
        assert_eq!((left, right), wide, "irregular changing block sizes");
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

struct Stream {
    bytes: RefCell<Vec<u8>>,
    position: Cell<usize>,
}

impl Stream {
    fn new() -> Self {
        Self {
            bytes: RefCell::new(Vec::new()),
            position: Cell::new(0),
        }
    }
}

impl Class for Stream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for Stream {
    unsafe fn read(&self, buf: *mut c_void, n: i32, count: *mut i32) -> tresult {
        if buf.is_null() || n < 0 || count.is_null() {
            return kInvalidArgument;
        }
        let bytes = self.bytes.borrow();
        let available = bytes.len().saturating_sub(self.position.get());
        let n = (n as usize).min(available);
        unsafe {
            std::ptr::copy_nonoverlapping(bytes[self.position.get()..].as_ptr(), buf.cast(), n);
            count.write(n as i32);
        }
        self.position.set(self.position.get() + n);
        if n == 0 && available == 0 {
            kResultFalse
        } else {
            kResultOk
        }
    }

    unsafe fn write(&self, buf: *mut c_void, n: i32, count: *mut i32) -> tresult {
        if buf.is_null() || n < 0 || count.is_null() {
            return kInvalidArgument;
        }
        let pos = self.position.get();
        let n = n as usize;
        let mut bytes = self.bytes.borrow_mut();
        if bytes.len() < pos + n {
            bytes.resize(pos + n, 0);
        }
        unsafe {
            std::ptr::copy_nonoverlapping(buf.cast::<u8>(), bytes[pos..pos + n].as_mut_ptr(), n);
            count.write(n as i32);
        }
        self.position.set(pos + n);
        kResultOk
    }

    unsafe fn seek(&self, pos: i64, mode: i32, result: *mut i64) -> tresult {
        let len = self.bytes.borrow().len() as i64;
        let base = match mode {
            0 => 0,
            1 => self.position.get() as i64,
            2 => len,
            _ => return kInvalidArgument,
        };
        let next = base + pos;
        if !(0..=len).contains(&next) {
            return kResultFalse;
        }
        self.position.set(next as usize);
        if !result.is_null() {
            unsafe { result.write(next) };
        }
        kResultOk
    }

    unsafe fn tell(&self, pos: *mut i64) -> tresult {
        if pos.is_null() {
            return kInvalidArgument;
        }
        unsafe { pos.write(self.position.get() as i64) };
        kResultOk
    }
}

fn class_id_hex() -> String {
    #[cfg(not(target_os = "windows"))]
    {
        CLASS_ID
            .iter()
            .map(|byte| format!("{:02X}", *byte as u8))
            .collect()
    }
    #[cfg(target_os = "windows")]
    {
        let bytes = CLASS_ID.map(|byte| byte as u8);
        let data1 = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let data2 = u16::from_le_bytes(bytes[4..6].try_into().unwrap());
        let data3 = u16::from_le_bytes(bytes[6..8].try_into().unwrap());
        let tail = bytes[8..]
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<String>();
        format!("{data1:08X}{data2:04X}{data3:04X}{tail}")
    }
}

fn write_vstpreset_container(component_state: &[u8], controller_state: &[u8]) -> Vec<u8> {
    const HEADER_LEN: usize = 48;
    let class_id = class_id_hex();
    assert_eq!(class_id.len(), 32);
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"VST3");
    bytes.extend_from_slice(&1i32.to_le_bytes());
    bytes.extend_from_slice(class_id.as_bytes());
    bytes.extend_from_slice(&0i64.to_le_bytes());
    assert_eq!(bytes.len(), HEADER_LEN);

    let component_offset = bytes.len() as i64;
    bytes.extend_from_slice(component_state);
    let component_size = bytes.len() as i64 - component_offset;
    let controller_offset = bytes.len() as i64;
    bytes.extend_from_slice(controller_state);
    let controller_size = bytes.len() as i64 - controller_offset;

    let list_offset = bytes.len() as i64;
    bytes[40..48].copy_from_slice(&list_offset.to_le_bytes());
    bytes.extend_from_slice(b"List");
    bytes.extend_from_slice(&2i32.to_le_bytes());
    for (id, offset, size) in [
        (*b"Comp", component_offset, component_size),
        (*b"Cont", controller_offset, controller_size),
    ] {
        bytes.extend_from_slice(&id);
        bytes.extend_from_slice(&offset.to_le_bytes());
        bytes.extend_from_slice(&size.to_le_bytes());
    }
    bytes
}

fn parse_vstpreset_container(bytes: &[u8]) -> Result<(Vec<u8>, Option<Vec<u8>>), String> {
    if bytes.len() < 48 || &bytes[..4] != b"VST3" {
        return Err("missing VST3 preset header".into());
    }
    if i32::from_le_bytes(bytes[4..8].try_into().unwrap()) != 1 {
        return Err("unsupported preset container version".into());
    }
    if bytes[8..40] != *class_id_hex().as_bytes() {
        return Err("preset class ID does not match Forge".into());
    }
    let list_offset = i64::from_le_bytes(bytes[40..48].try_into().unwrap());
    if list_offset < 48 || list_offset as usize + 8 > bytes.len() {
        return Err("invalid chunk-list offset".into());
    }
    let list_offset = list_offset as usize;
    if &bytes[list_offset..list_offset + 4] != b"List" {
        return Err("missing chunk list".into());
    }
    let count = i32::from_le_bytes(bytes[list_offset + 4..list_offset + 8].try_into().unwrap());
    if !(1..=32).contains(&count) {
        return Err("invalid chunk count".into());
    }
    let entries_offset = list_offset + 8;
    let entries_len = count as usize * 20;
    if entries_offset + entries_len > bytes.len() {
        return Err("truncated chunk entries".into());
    }
    let mut component = None;
    let mut controller = None;
    for index in 0..count as usize {
        let entry = &bytes[entries_offset + index * 20..entries_offset + (index + 1) * 20];
        let offset = i64::from_le_bytes(entry[4..12].try_into().unwrap());
        let size = i64::from_le_bytes(entry[12..20].try_into().unwrap());
        let (Ok(offset), Ok(size)) = (usize::try_from(offset), usize::try_from(size)) else {
            return Err("chunk range is outside the preset".into());
        };
        let Some(end) = offset.checked_add(size) else {
            return Err("chunk range is outside the preset".into());
        };
        if end > bytes.len() {
            return Err("chunk range is outside the preset".into());
        }
        let chunk = bytes[offset..end].to_vec();
        match &entry[..4] {
            b"Comp" => component = Some(chunk),
            b"Cont" => controller = Some(chunk),
            _ => {}
        }
    }
    component
        .map(|component| (component, controller))
        .ok_or_else(|| "missing component state chunk".into())
}

fn stream_from_bytes(bytes: &[u8]) -> ComWrapper<Stream> {
    let stream = ComWrapper::new(Stream::new());
    stream.bytes.borrow_mut().extend_from_slice(bytes);
    stream
}

unsafe fn restore_vstpreset_container(
    component: &ComPtr<IComponent>,
    controller: &ComPtr<IEditController>,
    bytes: &[u8],
) -> Result<(), String> {
    let (component_state, controller_state) = parse_vstpreset_container(bytes)?;
    let component_stream = stream_from_bytes(&component_state);
    let component_ptr = component_stream.as_com_ref::<IBStream>().unwrap().as_ptr();
    if unsafe { component.setState(component_ptr) } != kResultOk {
        return Err("component state rejected".into());
    }
    component_stream.position.set(0);
    if unsafe { controller.setComponentState(component_ptr) } != kResultOk {
        return Err("controller component-state handoff rejected".into());
    }
    if let Some(controller_state) = controller_state {
        let controller_stream = stream_from_bytes(&controller_state);
        let controller_ptr = controller_stream.as_com_ref::<IBStream>().unwrap().as_ptr();
        if unsafe { controller.setState(controller_ptr) } != kResultOk {
            return Err("controller state rejected".into());
        }
    }
    Ok(())
}

#[test]
fn vst3_preset_container_round_trip_restores_fresh_instance_bit_exactly() {
    unsafe {
        let source = instance();
        let source_ctrl = source.cast::<IEditController>().unwrap();
        assert_eq!(
            source_ctrl.setParamNormalized(ID_FILTER1_CUTOFF, 0.25),
            kResultOk
        );
        assert_eq!(source_ctrl.setParamNormalized(ID_BEND, 0.75), kResultOk);

        let component_stream = ComWrapper::new(Stream::new());
        let component_ptr = component_stream.as_com_ref::<IBStream>().unwrap().as_ptr();
        assert_eq!(source.getState(component_ptr), kResultOk);
        let controller_stream = ComWrapper::new(Stream::new());
        let controller_ptr = controller_stream.as_com_ref::<IBStream>().unwrap().as_ptr();
        assert_eq!(source_ctrl.getState(controller_ptr), kResultOk);
        let component_state = component_stream.bytes.borrow().clone();
        let controller_state = controller_stream.bytes.borrow().clone();
        assert_eq!(component_state, controller_state);

        let preset = write_vstpreset_container(&component_state, &controller_state);
        assert_eq!(&preset[..4], b"VST3");
        assert_eq!(class_id_hex(), "52495A5A464F52474553594E00000001");
        assert_eq!(&preset[8..40], class_id_hex().as_bytes());
        let mut wrong_class = preset.clone();
        wrong_class[8] = b'0';
        assert!(parse_vstpreset_container(&wrong_class).is_err());
        let (parsed_component, parsed_controller) = parse_vstpreset_container(&preset).unwrap();
        assert_eq!(parsed_component, component_state);
        assert_eq!(
            parsed_controller.as_deref(),
            Some(controller_state.as_slice())
        );

        let restored = instance();
        let restored_ctrl = restored.cast::<IEditController>().unwrap();
        restore_vstpreset_container(&restored, &restored_ctrl, &preset).unwrap();
        assert_eq!(restored_ctrl.getParamNormalized(ID_FILTER1_CUTOFF), 0.25);
        assert_eq!(restored_ctrl.getParamNormalized(ID_BEND), 0.75);

        let source_processor = source.cast::<IAudioProcessor>().unwrap();
        let restored_processor = restored.cast::<IAudioProcessor>().unwrap();
        prepare(&source, &source_processor, 256);
        prepare(&restored, &restored_processor, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let expected = process(&source_processor, on.as_ptr(), 256);
        let actual = process(&restored_processor, on.as_ptr(), 256);
        assert_eq!(
            stereo_bits(&actual),
            stereo_bits(&expected),
            "VST3 preset-container restore diverged audibly"
        );

        let invalid = write_vstpreset_container(b"not json", &controller_state);
        let negative = instance();
        let negative_ctrl = negative.cast::<IEditController>().unwrap();
        assert_eq!(
            negative_ctrl.setParamNormalized(ID_FILTER1_CUTOFF, 0.8),
            kResultOk
        );
        assert!(restore_vstpreset_container(&negative, &negative_ctrl, &invalid).is_err());
        assert_eq!(negative_ctrl.getParamNormalized(ID_FILTER1_CUTOFF), 0.8);

        assert_eq!(source_processor.setProcessing(0), kResultOk);
        assert_eq!(restored_processor.setProcessing(0), kResultOk);
        assert_eq!(source.setActive(0), kResultOk);
        assert_eq!(restored.setActive(0), kResultOk);
        assert_eq!(negative.terminate(), kResultOk);
        assert_eq!(restored.terminate(), kResultOk);
        assert_eq!(source.terminate(), kResultOk);
    }
}

#[test]
fn checked_in_linux_vstpreset_fixture_restores_bit_exactly() {
    unsafe {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/preset-exchange/rain-chain-linux.vstpreset"
        );
        let preset = std::fs::read(path).unwrap();
        assert_eq!(preset.len(), 1624);
        assert_eq!(
            sha256_hex(&preset),
            "fb28b79ff4cf0a0096cceb693f9ec3f9994d1e830d59132441d6ce5bd0dea37e"
        );
        assert_eq!(&preset[..4], b"VST3");
        assert_eq!(&preset[8..40], class_id_hex().as_bytes());
        let (component_state, controller_state) = parse_vstpreset_container(&preset).unwrap();
        assert_eq!(component_state.len(), 764);
        assert_eq!(
            sha256_hex(&component_state),
            "c938c498ea7474c5873282f954a8f5af560963db787102da117b610771330ab7"
        );
        assert_eq!(
            controller_state.as_deref(),
            Some(component_state.as_slice())
        );

        let through_preset = instance();
        let preset_ctrl = through_preset.cast::<IEditController>().unwrap();
        restore_vstpreset_container(&through_preset, &preset_ctrl, &preset).unwrap();

        let direct = instance();
        let direct_ctrl = direct.cast::<IEditController>().unwrap();
        let direct_stream = stream_from_bytes(&component_state);
        let direct_ptr = direct_stream.as_com_ref::<IBStream>().unwrap().as_ptr();
        assert_eq!(direct.setState(direct_ptr), kResultOk);
        let rain = presets::ALL
            .iter()
            .position(|preset| preset.name == "Rain Chain")
            .unwrap();
        assert_eq!(
            preset_ctrl.getParamNormalized(ID_PROGRAM_CHANGE).to_bits(),
            direct_ctrl.getParamNormalized(ID_PROGRAM_CHANGE).to_bits()
        );
        assert_eq!(
            preset_ctrl.getParamNormalized(ID_PROGRAM_CHANGE).to_bits(),
            normalized_program(rain).to_bits()
        );

        let preset_processor = through_preset.cast::<IAudioProcessor>().unwrap();
        let direct_processor = direct.cast::<IAudioProcessor>().unwrap();
        prepare(&through_preset, &preset_processor, 256);
        prepare(&direct, &direct_processor, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let through_preset_audio = process(&preset_processor, on.as_ptr(), 256);
        let direct_audio = process(&direct_processor, on.as_ptr(), 256);
        assert_eq!(
            stereo_bits(&through_preset_audio),
            stereo_bits(&direct_audio),
            "checked-in Linux VST3 preset fixture diverged from direct state restore"
        );

        assert_eq!(preset_processor.setProcessing(0), kResultOk);
        assert_eq!(direct_processor.setProcessing(0), kResultOk);
        assert_eq!(through_preset.setActive(0), kResultOk);
        assert_eq!(direct.setActive(0), kResultOk);
        assert_eq!(direct.terminate(), kResultOk);
        assert_eq!(through_preset.terminate(), kResultOk);
    }
}

#[test]
fn checked_in_legacy_flood_lock_vstpreset_matches_exact_and_legacy_state_audio() {
    unsafe {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/preset-exchange/flood-lock-legacy-linux.vstpreset"
        );
        let preset = std::fs::read(path).unwrap();
        assert_eq!(preset.len(), 1238);
        assert_eq!(
            sha256_hex(&preset),
            "906d0c973c0ee0d8e75c546cb91e0b7180562d1fcf002e4efc982a7457d3246a"
        );
        assert_eq!(&preset[..4], b"VST3");
        assert_eq!(&preset[8..40], class_id_hex().as_bytes());

        let exact_state = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/portable-state/states/presets/exact/001-flood-lock.json"
        ))
        .unwrap();
        let legacy_state = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/portable-state/states/presets/legacy/001-flood-lock.json"
        ))
        .unwrap();
        let (component_state, controller_state) = parse_vstpreset_container(&preset).unwrap();
        assert_eq!(component_state.len(), 571);
        assert_eq!(
            sha256_hex(&component_state),
            "698675b6b0dc49906c73cbba6b1fe7609e8e1f7902218a47593c409a61aef799"
        );
        assert_eq!(component_state, legacy_state);
        assert_eq!(
            controller_state.as_deref(),
            Some(legacy_state.as_slice()),
            "the legacy container must carry the same legacy component/controller chunks"
        );

        let through_preset = instance();
        let preset_ctrl = through_preset.cast::<IEditController>().unwrap();
        restore_vstpreset_container(&through_preset, &preset_ctrl, &preset).unwrap();
        let exact_direct = instance();
        assert_eq!(restore_state_bytes(&exact_direct, &exact_state), kResultOk);
        let legacy_direct = instance();
        assert_eq!(
            restore_state_bytes(&legacy_direct, &legacy_state),
            kResultOk
        );

        let flood = presets::ALL
            .iter()
            .position(|preset| preset.name == "Flood Lock")
            .unwrap();
        assert_eq!(
            preset_ctrl.getParamNormalized(ID_PROGRAM_CHANGE).to_bits(),
            normalized_program(flood).to_bits()
        );

        let preset_processor = through_preset.cast::<IAudioProcessor>().unwrap();
        let exact_processor = exact_direct.cast::<IAudioProcessor>().unwrap();
        let legacy_processor = legacy_direct.cast::<IAudioProcessor>().unwrap();
        prepare(&through_preset, &preset_processor, 256);
        prepare(&exact_direct, &exact_processor, 256);
        prepare(&legacy_direct, &legacy_processor, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let preset_audio = process(&preset_processor, on.as_ptr(), 256);
        let exact_audio = process(&exact_processor, on.as_ptr(), 256);
        let legacy_audio = process(&legacy_processor, on.as_ptr(), 256);
        assert_eq!(
            stereo_bits(&preset_audio),
            stereo_bits(&exact_audio),
            "legacy Flood Lock .vstpreset diverged from exact session-state rendering"
        );
        assert_eq!(
            stereo_bits(&preset_audio),
            stereo_bits(&legacy_audio),
            "legacy Flood Lock .vstpreset diverged from legacy session-state rendering"
        );

        let mut wrong_class = preset.clone();
        wrong_class[8] = b'0';
        assert!(parse_vstpreset_container(&wrong_class).is_err());
        assert!(parse_vstpreset_container(&preset[..preset.len() - 1]).is_err());
        let mut invalid_chunk_count = preset.clone();
        let list_offset = i64::from_le_bytes(preset[40..48].try_into().unwrap()) as usize;
        invalid_chunk_count[list_offset + 4..list_offset + 8].copy_from_slice(&0i32.to_le_bytes());
        assert!(parse_vstpreset_container(&invalid_chunk_count).is_err());
        let malformed_component = write_vstpreset_container(b"not json", &legacy_state);
        let negative = instance();
        let negative_ctrl = negative.cast::<IEditController>().unwrap();
        assert_eq!(
            negative_ctrl.setParamNormalized(ID_FILTER1_CUTOFF, 0.8),
            kResultOk
        );
        assert!(
            restore_vstpreset_container(&negative, &negative_ctrl, &malformed_component).is_err()
        );
        assert_eq!(
            negative_ctrl.getParamNormalized(ID_FILTER1_CUTOFF),
            0.8,
            "malformed preset-container component JSON must not partially restore"
        );

        assert_eq!(preset_processor.setProcessing(0), kResultOk);
        assert_eq!(exact_processor.setProcessing(0), kResultOk);
        assert_eq!(legacy_processor.setProcessing(0), kResultOk);
        assert_eq!(through_preset.setActive(0), kResultOk);
        assert_eq!(exact_direct.setActive(0), kResultOk);
        assert_eq!(legacy_direct.setActive(0), kResultOk);
        assert_eq!(negative.terminate(), kResultOk);
        assert_eq!(legacy_direct.terminate(), kResultOk);
        assert_eq!(exact_direct.terminate(), kResultOk);
        assert_eq!(through_preset.terminate(), kResultOk);
    }
}

#[test]
fn factory_selection_during_active_scalar_gesture_preserves_replacement() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        assert_eq!(
            edit.setComponentHandler(recorder.to_com_ptr::<IComponentHandler>().unwrap().as_ptr()),
            kResultOk
        );
        let wobble = presets::ALL
            .iter()
            .position(|preset| preset.name == "Wobble 1/8T")
            .unwrap();
        let wobble_params = patch_parameters(&presets::ALL[wobble].patch_json());
        assert_eq!(plugin.host_select_factory_preset("Rain Chain"), kResultOk);
        recorder.0.borrow_mut().clear();

        let view = recording_editor(&plugin);
        assert_eq!(view.begin_scalar("osc1.pos"), kResultOk);
        assert_eq!(view.change_scalar(0.62), kResultOk);
        assert_eq!(plugin.host_select_factory_preset("Wobble 1/8T"), kResultOk);
        assert_eq!(
            view.change_scalar(0.8),
            kResultFalse,
            "post-replacement drag motion must not write into the new factory patch"
        );
        assert_eq!(
            view.commit_scalar(),
            kResultFalse,
            "the pre-replacement transaction is stale, but it still must close its host gesture"
        );

        let scalar_events = recorder
            .0
            .borrow()
            .iter()
            .filter(|(_, id, _)| *id == ID_OSC1_POS)
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(
            scalar_events
                .iter()
                .map(|(kind, _, _)| *kind)
                .collect::<Vec<_>>(),
            [0, 1, 2],
            "factory replacement must not strand or duplicate the active host gesture"
        );
        assert_eq!(scalar_events[1].2, 0.62);
        assert_eq!(
            scalar_events
                .iter()
                .filter(|(kind, _, _)| *kind == 2)
                .count(),
            1
        );
        assert_eq!(
            plugin.value(2).to_bits(),
            wobble_params[2].to_bits(),
            "stale pre-replacement drag state must not roll back or overwrite the selected patch"
        );
        assert_eq!(plugin.value(PROGRAM), normalized_program(wobble));
        assert_eq!(plugin.terminate(), kResultOk);
    }
}

#[test]
fn stale_gesture_host_race_matrix_keeps_one_balanced_gesture_and_authoritative_sound() {
    static SAME_BLOCK_UPDATE: [(i32, f64); 2] = [(0, 0.40), (32, 0.70)];
    static RESTART_BASELINE: [(i32, f64); 1] = [(0, 0.50)];
    unsafe {
        let rig = plugin_rig(64);
        let reference = plugin_rig(64);
        let index = param_index(ID_OSC1_POS).unwrap();
        let adapter = rig.plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.drag_osc1_position(0., -21.6, false), kResultOk);
        let drag_value = rig.plugin.value(index);
        assert!((drag_value - 0.62).abs() < 1e-6);
        assert_eq!(
            rig.plugin.host_select_factory_preset("Rain Chain"),
            kResultOk
        );
        assert_eq!(
            reference.plugin.host_select_factory_preset("Rain Chain"),
            kResultOk
        );
        assert_eq!(scalar.drag_osc1_position(0., -21.6, false), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        drop(scalar);
        assert_one_balanced_osc1_gesture(&rig.recorder, drag_value);
        let rain = presets::ALL
            .iter()
            .find(|preset| preset.name == "Rain Chain")
            .unwrap();
        let rain_params = patch_parameters(&rain.patch_json());
        assert_eq!(
            rig.plugin.value(index).to_bits(),
            rain_params[index].to_bits()
        );
        assert_eq!(
            rig.render_note_bits(),
            reference.render_note_bits(),
            "replacement during an active drag must leave only the selected patch audible"
        );
        rig.shutdown();
        reference.shutdown();

        let rig = plugin_rig(64);
        let reference = plugin_rig(64);
        let adapter = rig.plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.drag_osc1_position(0., -21.6, false), kResultOk);
        let drag_value = rig.plugin.value(index);
        let automation = changes(ID_OSC1_POS, &SAME_BLOCK_UPDATE);
        let reference_automation = changes(ID_OSC1_POS, &SAME_BLOCK_UPDATE);
        let _ = process_with(&rig.processor, null_mut(), automation.as_ptr(), 64);
        let _ = process_with(
            &reference.processor,
            null_mut(),
            reference_automation.as_ptr(),
            64,
        );
        assert_eq!(rig.plugin.value(index), 0.70);
        assert_eq!(scalar.drag_osc1_position(0., -21.6, false), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        drop(scalar);
        assert_one_balanced_osc1_gesture(&rig.recorder, drag_value);
        assert_eq!(
            rig.render_note_bits(),
            reference.render_note_bits(),
            "a same-block host update must own the audible value after the stale drag closes"
        );
        rig.shutdown();
        reference.shutdown();

        let rig = plugin_rig(64);
        let reference = plugin_rig(64);
        assert_eq!(rig.processor.setProcessing(0), kResultOk);
        assert_eq!(reference.processor.setProcessing(0), kResultOk);
        let adapter = rig.plugin.editor_scalar_adapter();
        let mut scalar = adapter.lock().unwrap();
        assert_eq!(scalar.begin("osc1.pos"), kResultOk);
        assert_eq!(scalar.drag_osc1_position(0., -21.6, false), kResultOk);
        let drag_value = rig.plugin.value(index);
        assert_eq!(rig.processor.setProcessing(1), kResultOk);
        assert_eq!(reference.processor.setProcessing(1), kResultOk);
        let automation = changes(ID_OSC1_POS, &RESTART_BASELINE);
        let reference_automation = changes(ID_OSC1_POS, &RESTART_BASELINE);
        let _ = process_with(&rig.processor, null_mut(), automation.as_ptr(), 64);
        let _ = process_with(
            &reference.processor,
            null_mut(),
            reference_automation.as_ptr(),
            64,
        );
        assert_eq!(rig.plugin.value(index), 0.50);
        assert_eq!(scalar.drag_osc1_position(0., -21.6, false), kResultFalse);
        assert_eq!(scalar.commit(), kResultFalse);
        drop(scalar);
        assert_one_balanced_osc1_gesture(&rig.recorder, drag_value);
        assert_eq!(
            rig.render_note_bits(),
            reference.render_note_bits(),
            "the first restarted host block must own the audible baseline over stopped-drag state"
        );
        rig.shutdown();
        reference.shutdown();
    }
}

#[test]
fn two_instance_session_reopen_reverse_order_partitions_match_same_history_pcm() {
    unsafe {
        let rain = presets::ALL
            .iter()
            .position(|preset| preset.name == "Rain Chain")
            .unwrap();
        let flood = presets::ALL
            .iter()
            .position(|preset| preset.name == "Flood Lock")
            .unwrap();
        let rain_params = patch_parameters(&presets::ALL[rain].patch_json());
        let flood_params = patch_parameters(&presets::ALL[flood].patch_json());
        let rig_a = plugin_rig(128);
        let rig_b = plugin_rig(128);
        assert_eq!(
            rig_a.plugin.host_select_factory_preset("Rain Chain"),
            kResultOk
        );
        assert_eq!(
            rig_b.plugin.host_select_factory_preset("Flood Lock"),
            kResultOk
        );
        let edit_b = rig_b.plugin.to_com_ptr::<IEditController>().unwrap();
        assert_eq!(
            edit_b.setParamNormalized(ID_FILTER1_CUTOFF, 0.35),
            kResultOk
        );
        assert_eq!(edit_b.setParamNormalized(ID_OSC2_LEVEL, 0.73), kResultOk);

        let saved_a = save_state_bytes(&rig_a.component);
        let saved_b = save_state_bytes(&rig_b.component);
        let partition_a = [17, 31, 64, 16];
        let partition_b = [128];
        assert_eq!(partition_a.iter().sum::<i32>(), 128);
        let expected_a = process_note_partitioned_bits(&rig_a.processor, &partition_a);
        let expected_b = process_note_partitioned_bits(&rig_b.processor, &partition_b);
        rig_a.shutdown();
        rig_b.shutdown();

        let restored_b = instance();
        let restored_a = instance();
        assert_eq!(restore_state_bytes(&restored_b, &saved_b), kResultOk);
        assert_eq!(restore_state_bytes(&restored_a, &saved_a), kResultOk);
        let restored_edit_a = restored_a.cast::<IEditController>().unwrap();
        let restored_edit_b = restored_b.cast::<IEditController>().unwrap();
        assert_eq!(
            restored_edit_a
                .getParamNormalized(ID_PROGRAM_CHANGE)
                .to_bits(),
            normalized_program(rain).to_bits()
        );
        assert_eq!(
            restored_edit_b
                .getParamNormalized(ID_PROGRAM_CHANGE)
                .to_bits(),
            normalized_program(flood).to_bits()
        );
        assert_eq!(
            restored_edit_a
                .getParamNormalized(ID_FILTER1_CUTOFF)
                .to_bits(),
            rain_params[0].to_bits(),
            "the clean instance must reopen without the other instance's edit"
        );
        assert_eq!(
            restored_edit_b
                .getParamNormalized(ID_FILTER1_CUTOFF)
                .to_bits(),
            0.35f64.to_bits()
        );
        assert_eq!(
            restored_edit_b.getParamNormalized(ID_OSC2_LEVEL).to_bits(),
            0.73f64.to_bits()
        );
        assert_ne!(
            restored_edit_a.getParamNormalized(ID_OSC1_POS),
            restored_edit_b.getParamNormalized(ID_OSC1_POS),
            "clean Rain Chain and edited Flood Lock must remain independent"
        );
        assert_eq!(
            restored_edit_a.getParamNormalized(ID_OSC1_POS),
            rain_params[2]
        );
        assert_eq!(
            restored_edit_b.getParamNormalized(ID_OSC1_POS),
            flood_params[2]
        );

        let restored_processor_a = restored_a.cast::<IAudioProcessor>().unwrap();
        let restored_processor_b = restored_b.cast::<IAudioProcessor>().unwrap();
        prepare(&restored_a, &restored_processor_a, 64);
        prepare(&restored_b, &restored_processor_b, 128);
        assert_eq!(
            process_note_partitioned_bits(&restored_processor_a, &partition_a),
            expected_a,
            "reversed-order clean-instance restore must reproduce its same-history PCM"
        );
        assert_eq!(
            process_note_partitioned_bits(&restored_processor_b, &partition_b),
            expected_b,
            "reversed-order edited-instance restore must reproduce its same-history PCM"
        );

        terminate_instance(&restored_a);
        terminate_instance(&restored_b);
    }
}

fn assert_canonical_reset_fade(actual: &(Vec<u32>, Vec<u32>), expected: &(Vec<u32>, Vec<u32>)) {
    const RESET_FRAMES: usize = 48; // 48 kHz / 1000, the canonical one-ms reset fade.
    for channel in 0..2 {
        let actual = if channel == 0 { &actual.0 } else { &actual.1 };
        let expected = if channel == 0 {
            &expected.0
        } else {
            &expected.1
        };
        assert_eq!(actual.len(), expected.len());
        assert!(actual.len() > RESET_FRAMES);
        for frame in 0..RESET_FRAMES {
            let incoming = f32::from_bits(expected[frame]);
            let predicted = if frame + 1 == RESET_FRAMES {
                incoming
            } else {
                (f64::from(incoming) * ((frame + 1) as f64 / RESET_FRAMES as f64)) as f32
            };
            assert_eq!(
                actual[frame],
                predicted.to_bits(),
                "channel {channel} frame {frame} must be the canonical zero-based reset fade"
            );
        }
        assert_eq!(
            actual[RESET_FRAMES..],
            expected[RESET_FRAMES..],
            "channel {channel} must be bit-exact after the bounded reset transition"
        );
    }
}

#[test]
fn warm_reverse_restore_after_deactivation_uses_canonical_reset_transition() {
    unsafe {
        let clean_source = plugin_rig(64);
        let clean_state = save_state_bytes(&clean_source.component);
        clean_source.shutdown();

        let edited_source = plugin_rig(64);
        let edited_edit = edited_source
            .plugin
            .to_com_ptr::<IEditController>()
            .unwrap();
        assert_eq!(
            edited_edit.setParamNormalized(ID_FILTER1_CUTOFF, 0.35),
            kResultOk
        );
        assert_eq!(edited_edit.setParamNormalized(ID_OSC1_POS, 0.72), kResultOk);
        assert_eq!(
            edited_edit.setParamNormalized(ID_OSC2_LEVEL, 0.73),
            kResultOk
        );
        let edited_state = save_state_bytes(&edited_source.component);
        edited_source.shutdown();

        let fresh_clean = instance();
        assert_eq!(restore_state_bytes(&fresh_clean, &clean_state), kResultOk);
        let fresh_clean_processor = fresh_clean.cast::<IAudioProcessor>().unwrap();
        prepare(&fresh_clean, &fresh_clean_processor, 64);
        let expected_clean = process_note_partitioned_bits(&fresh_clean_processor, &[64, 64]);
        terminate_instance(&fresh_clean);

        let fresh_edited = instance();
        assert_eq!(restore_state_bytes(&fresh_edited, &edited_state), kResultOk);
        let fresh_edited_processor = fresh_edited.cast::<IAudioProcessor>().unwrap();
        prepare(&fresh_edited, &fresh_edited_processor, 64);
        let expected_edited = process_note_partitioned_bits(&fresh_edited_processor, &[64, 64]);
        terminate_instance(&fresh_edited);

        let warm_clean = instance();
        let warm_clean_processor = warm_clean.cast::<IAudioProcessor>().unwrap();
        prepare(&warm_clean, &warm_clean_processor, 64);
        process_note_partitioned_bits(&warm_clean_processor, &[64, 64]);
        assert_eq!(warm_clean_processor.setProcessing(0), kResultOk);
        assert_eq!(warm_clean.setActive(0), kResultOk);
        assert_eq!(restore_state_bytes(&warm_clean, &edited_state), kResultOk);
        prepare(&warm_clean, &warm_clean_processor, 64);
        assert_canonical_reset_fade(
            &process_note_partitioned_bits(&warm_clean_processor, &[64, 64]),
            &expected_edited,
        );
        terminate_instance(&warm_clean);

        let warm_edited = instance();
        assert_eq!(restore_state_bytes(&warm_edited, &edited_state), kResultOk);
        let warm_edited_processor = warm_edited.cast::<IAudioProcessor>().unwrap();
        prepare(&warm_edited, &warm_edited_processor, 64);
        process_note_partitioned_bits(&warm_edited_processor, &[64, 64]);
        assert_eq!(warm_edited_processor.setProcessing(0), kResultOk);
        assert_eq!(warm_edited.setActive(0), kResultOk);
        assert_eq!(restore_state_bytes(&warm_edited, &clean_state), kResultOk);
        prepare(&warm_edited, &warm_edited_processor, 64);
        assert_canonical_reset_fade(
            &process_note_partitioned_bits(&warm_edited_processor, &[64, 64]),
            &expected_clean,
        );
        terminate_instance(&warm_edited);
    }
}

#[test]
fn two_instance_factory_modified_sessions_recall_independent_patches_and_audio() {
    unsafe {
        let rain = presets::ALL
            .iter()
            .position(|preset| preset.name == "Rain Chain")
            .unwrap();
        let flood = presets::ALL
            .iter()
            .position(|preset| preset.name == "Flood Lock")
            .unwrap();
        let wobble = presets::ALL
            .iter()
            .position(|preset| preset.name == "Wobble 1/8T")
            .unwrap();

        let plugin_a = ComWrapper::new(Plugin::new());
        let plugin_b = ComWrapper::new(Plugin::new());
        let component_a = plugin_a.to_com_ptr::<IComponent>().unwrap();
        let component_b = plugin_b.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component_a.initialize(null_mut()), kResultOk);
        assert_eq!(component_b.initialize(null_mut()), kResultOk);
        let processor_a = plugin_a.to_com_ptr::<IAudioProcessor>().unwrap();
        let processor_b = plugin_b.to_com_ptr::<IAudioProcessor>().unwrap();
        prepare(&component_a, &processor_a, 256);
        prepare(&component_b, &processor_b, 256);
        let edit_a = plugin_a.to_com_ptr::<IEditController>().unwrap();
        let edit_b = plugin_b.to_com_ptr::<IEditController>().unwrap();
        let recorder_a = ComWrapper::new(RecordingComponentHandler::default());
        let recorder_b = ComWrapper::new(RecordingComponentHandler::default());
        assert_eq!(
            edit_a.setComponentHandler(
                recorder_a
                    .to_com_ptr::<IComponentHandler>()
                    .unwrap()
                    .as_ptr()
            ),
            kResultOk
        );
        assert_eq!(
            edit_b.setComponentHandler(
                recorder_b
                    .to_com_ptr::<IComponentHandler>()
                    .unwrap()
                    .as_ptr()
            ),
            kResultOk
        );

        assert_eq!(plugin_a.host_select_factory_preset("Rain Chain"), kResultOk);
        assert_eq!(plugin_b.host_select_factory_preset("Flood Lock"), kResultOk);
        let rain_params = patch_parameters(&presets::ALL[rain].patch_json());
        let flood_params = patch_parameters(&presets::ALL[flood].patch_json());
        assert_eq!(plugin_a.value(PROGRAM), normalized_program(rain));
        assert_eq!(plugin_b.value(PROGRAM), normalized_program(flood));
        assert_eq!(plugin_a.value(2), rain_params[2]);
        assert_eq!(plugin_b.value(0), flood_params[0]);
        recorder_a.0.borrow_mut().clear();
        recorder_b.0.borrow_mut().clear();

        let view_a = recording_editor(&plugin_a);
        let view_b = recording_editor(&plugin_b);
        assert_eq!(view_a.begin_scalar("osc1.pos"), kResultOk);
        assert_eq!(view_a.change_scalar(0.62), kResultOk);
        assert_eq!(view_a.commit_scalar(), kResultOk);
        assert_eq!(view_b.begin_scalar("filter1.cutoff"), kResultOk);
        assert_eq!(view_b.change_scalar(0.35), kResultOk);
        assert_eq!(view_b.commit_scalar(), kResultOk);
        assert_eq!(
            recorder_a
                .0
                .borrow()
                .iter()
                .map(|(kind, _, _)| *kind)
                .collect::<Vec<_>>(),
            [0, 1, 2],
            "instance A scalar edit must be one balanced host gesture"
        );
        assert_eq!(
            recorder_b
                .0
                .borrow()
                .iter()
                .map(|(kind, _, _)| *kind)
                .collect::<Vec<_>>(),
            [0, 1, 2],
            "instance B scalar edit must be one balanced host gesture"
        );
        assert!(
            recorder_a
                .0
                .borrow()
                .iter()
                .all(|(_, id, _)| *id == ID_OSC1_POS)
        );
        assert!(
            recorder_b
                .0
                .borrow()
                .iter()
                .all(|(_, id, _)| *id == ID_FILTER1_CUTOFF)
        );
        assert_eq!(
            edit_b.setParamNormalized(ID_OSC2_LEVEL, 0.73),
            kResultOk,
            "host automation must be able to modify the independent factory patch"
        );

        assert_eq!(
            plugin_a.host_select_factory_preset("Wobble 1/8T"),
            kResultOk
        );
        let wobble_params = patch_parameters(&presets::ALL[wobble].patch_json());
        assert_eq!(plugin_a.value(PROGRAM), normalized_program(wobble));
        assert_eq!(
            plugin_a.value(2).to_bits(),
            wobble_params[2].to_bits(),
            "switching factory selections must replace the prior edited patch"
        );
        assert_eq!(view_a.begin_scalar("osc1.pos"), kResultOk);
        assert_eq!(view_a.change_scalar(0.66), kResultOk);
        assert_eq!(view_a.commit_scalar(), kResultOk);

        let saved_a = save_state_bytes(&component_a);
        let saved_b = save_state_bytes(&component_b);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let expected_a = stereo_bits(&process(&processor_a, on.as_ptr(), 256));
        let expected_b = stereo_bits(&process(&processor_b, on.as_ptr(), 256));

        let restored_a = instance();
        let restored_b = instance();
        assert_eq!(restore_state_bytes(&restored_a, &saved_a), kResultOk);
        assert_eq!(restore_state_bytes(&restored_b, &saved_b), kResultOk);
        let restored_edit_a = restored_a.cast::<IEditController>().unwrap();
        let restored_edit_b = restored_b.cast::<IEditController>().unwrap();
        assert_eq!(
            restored_edit_a
                .getParamNormalized(ID_PROGRAM_CHANGE)
                .to_bits(),
            normalized_program(wobble).to_bits()
        );
        assert_eq!(
            restored_edit_b
                .getParamNormalized(ID_PROGRAM_CHANGE)
                .to_bits(),
            normalized_program(flood).to_bits()
        );
        assert_eq!(restored_edit_a.getParamNormalized(ID_OSC1_POS), 0.66);
        assert_eq!(restored_edit_b.getParamNormalized(ID_FILTER1_CUTOFF), 0.35);
        assert_eq!(restored_edit_b.getParamNormalized(ID_OSC2_LEVEL), 0.73);
        assert_ne!(
            restored_edit_a.getParamNormalized(ID_OSC1_POS),
            restored_edit_b.getParamNormalized(ID_OSC1_POS),
            "independent instances must not share modified scalar state"
        );

        let restored_processor_a = restored_a.cast::<IAudioProcessor>().unwrap();
        let restored_processor_b = restored_b.cast::<IAudioProcessor>().unwrap();
        prepare(&restored_a, &restored_processor_a, 256);
        prepare(&restored_b, &restored_processor_b, 256);
        let recalled_a = stereo_bits(&process(&restored_processor_a, on.as_ptr(), 256));
        let recalled_b = stereo_bits(&process(&restored_processor_b, on.as_ptr(), 256));
        assert_eq!(recalled_a, expected_a, "instance A recalled audio diverged");
        assert_eq!(recalled_b, expected_b, "instance B recalled audio diverged");
        assert_ne!(
            recalled_a, recalled_b,
            "independent recalled patches rendered identically"
        );

        assert_eq!(processor_a.setProcessing(0), kResultOk);
        assert_eq!(processor_b.setProcessing(0), kResultOk);
        assert_eq!(restored_processor_a.setProcessing(0), kResultOk);
        assert_eq!(restored_processor_b.setProcessing(0), kResultOk);
        terminate_instance(&restored_a);
        terminate_instance(&restored_b);
        terminate_instance(&component_a);
        terminate_instance(&component_b);
    }
}

#[test]
fn factory_browser_status_survives_two_instance_session_reopen() {
    unsafe {
        let clean_source = ComWrapper::new(Plugin::new());
        let modified_source = ComWrapper::new(Plugin::new());
        let clean_component = clean_source.to_com_ptr::<IComponent>().unwrap();
        let modified_component = modified_source.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(clean_component.initialize(null_mut()), kResultOk);
        assert_eq!(modified_component.initialize(null_mut()), kResultOk);
        let clean_edit = clean_source.to_com_ptr::<IEditController>().unwrap();
        let modified_edit = modified_source.to_com_ptr::<IEditController>().unwrap();
        let handler_recorders = [clean_edit.clone(), modified_edit.clone()]
            .into_iter()
            .map(|edit| {
                let recorder = ComWrapper::new(RecordingComponentHandler::default());
                assert_eq!(
                    edit.setComponentHandler(
                        recorder.to_com_ptr::<IComponentHandler>().unwrap().as_ptr()
                    ),
                    kResultOk
                );
                recorder
            })
            .collect::<Vec<_>>();

        assert_eq!(
            clean_source.host_select_factory_preset("Rain Chain"),
            kResultOk
        );
        assert_eq!(
            modified_source.host_select_factory_preset("Flood Lock"),
            kResultOk
        );
        assert_eq!(
            modified_edit.setParamNormalized(ID_FILTER1_CUTOFF, 0.35),
            kResultOk
        );
        assert_eq!(
            modified_edit.setParamNormalized(ID_OSC2_LEVEL, 0.73),
            kResultOk
        );

        let clean_state = save_state_bytes(&clean_component);
        let modified_state = save_state_bytes(&modified_component);
        terminate_instance(&clean_component);
        terminate_instance(&modified_component);

        let clean = ComWrapper::new(Plugin::new());
        let modified = ComWrapper::new(Plugin::new());
        let clean_component = clean.to_com_ptr::<IComponent>().unwrap();
        let modified_component = modified.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(clean_component.initialize(null_mut()), kResultOk);
        assert_eq!(modified_component.initialize(null_mut()), kResultOk);
        assert_eq!(
            restore_state_bytes(&clean_component, &clean_state),
            kResultOk
        );
        assert_eq!(
            restore_state_bytes(&modified_component, &modified_state),
            kResultOk
        );
        let clean_view = recording_editor(&clean);
        let modified_view = recording_editor(&modified);
        assert_eq!(
            clean_view
                .test_factory_status()
                .map(|(_, factory, edit)| (factory, edit)),
            Some(("Factory".to_string(), "Saved patch".to_string()))
        );
        assert_eq!(
            modified_view
                .test_factory_status()
                .map(|(_, factory, edit)| (factory, edit)),
            Some(("Modified".to_string(), "Saved patch".to_string()))
        );
        terminate_instance(&clean_component);
        terminate_instance(&modified_component);
        drop(handler_recorders);
    }
}

#[test]
fn session_state_round_trip_preserves_patch_and_parameters() {
    unsafe {
        let stream = ComWrapper::new(Stream::new());
        let ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
        let c = instance();
        let ctrl = c.cast::<IEditController>().unwrap();
        assert_eq!(ctrl.setParamNormalized(ID_FILTER1_CUTOFF, 0.25), kResultOk);
        assert_eq!(ctrl.setParamNormalized(ID_BEND, 0.75), kResultOk);
        assert_eq!(c.getState(ptr), kResultOk);
        assert_eq!(ctrl.setParamNormalized(ID_FILTER1_CUTOFF, 0.8), kResultOk);
        assert_eq!(ctrl.setParamNormalized(ID_BEND, 0.5), kResultOk);
        stream.position.set(0);
        assert_eq!(ctrl.setComponentState(ptr), kResultOk);
        assert_eq!(ctrl.getParamNormalized(ID_FILTER1_CUTOFF), 0.25);
        assert_eq!(ctrl.getParamNormalized(ID_BEND), 0.75);

        stream.position.set(0);
        let other = instance();
        assert_eq!(other.setState(ptr), kResultOk);
        let other_ctrl = other.cast::<IEditController>().unwrap();
        assert_eq!(other_ctrl.getParamNormalized(ID_FILTER1_CUTOFF), 0.25);
        assert_eq!(other_ctrl.getParamNormalized(ID_BEND), 0.75);

        let pa = c.cast::<IAudioProcessor>().unwrap();
        let pb = other.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &pa, 256);
        prepare(&other, &pb, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let a = process(&pa, on.as_ptr(), 256);
        let b = process(&pb, on.as_ptr(), 256);
        assert_eq!(a, b, "restored session audio differs");
        assert_eq!(pa.setProcessing(0), kResultOk);
        assert_eq!(pb.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(other.setActive(0), kResultOk);
        assert_eq!(other.terminate(), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn session_state_is_self_contained_when_preset_reference_disappears() {
    unsafe {
        let mut json: serde_json::Value = serde_json::from_str(&factory_patch()).unwrap();
        json["preset"] = serde_json::json!("Factory reference removed or renamed");
        json["set"]["filter1.cutoff"] = serde_json::json!(0.2);
        let patch = serde_json::to_string(&json).unwrap();
        let params = patch_parameters(&patch);
        let migrated_params = params;
        let state = serde_json::json!({
            "version": 1,
            "patch": patch,
            "params": migrated_params[..PARAM_COUNT - 1],
        });
        let stream = ComWrapper::new(Stream::new());
        stream
            .bytes
            .borrow_mut()
            .extend_from_slice(serde_json::to_string(&state).unwrap().as_bytes());
        let ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();

        let c = instance();
        let ctrl = c.cast::<IEditController>().unwrap();
        assert_eq!(ctrl.setComponentState(ptr), kResultOk);
        assert_eq!(ctrl.getParamNormalized(ID_FILTER1_CUTOFF), 0.2);
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let plugin = process(&p, on.as_ptr(), 256);
        let direct = direct_forge_patch_at(&serde_json::to_string(&json).unwrap(), 256, 0);
        assert_eq!(
            stereo_bits(&plugin),
            stereo_bits(&direct),
            "self-contained restored patch diverged"
        );
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn component_state_restore_is_allowed_while_active_and_processing() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        let ctrl = c.cast::<IEditController>().unwrap();
        prepare(&c, &p, 256);

        let rain = presets::ALL
            .iter()
            .position(|preset| preset.name == "Rain Chain")
            .unwrap();
        let patch = presets::ALL[rain].patch_json();
        let mut params = patch_parameters(&patch);
        params[PROGRAM] = normalized_program(rain);
        let state = encode_session_state(&patch, params, RecipeStateClass::Exact).unwrap();
        let stream = ComWrapper::new(Stream::new());
        stream
            .bytes
            .borrow_mut()
            .extend_from_slice(state.as_bytes());
        let ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();

        assert_eq!(c.setState(ptr), kResultOk);
        assert_eq!(
            ctrl.getParamNormalized(ID_PROGRAM_CHANGE).to_bits(),
            normalized_program(rain).to_bits()
        );
        assert_eq!(
            ctrl.getParamNormalized(ID_FILTER1_CUTOFF).to_bits(),
            patch_parameters(&patch)[0].to_bits()
        );

        let reference = instance();
        let reference_processor = reference.cast::<IAudioProcessor>().unwrap();
        let reference_ctrl = reference.cast::<IEditController>().unwrap();
        assert_eq!(
            reference_ctrl.setParamNormalized(ID_PROGRAM_CHANGE, normalized_program(rain)),
            kResultOk
        );
        prepare(&reference, &reference_processor, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let restored = process(&p, on.as_ptr(), 256);
        let expected = process(&reference_processor, on.as_ptr(), 256);
        assert_eq!(
            stereo_bits(&restored),
            stereo_bits(&expected),
            "active/processing state restore diverged from direct factory recall"
        );

        stream.bytes.borrow_mut().clear();
        stream.bytes.borrow_mut().extend_from_slice(b"not json");
        stream.position.set(0);
        assert_eq!(c.setState(ptr), kResultFalse);
        assert_eq!(
            ctrl.getParamNormalized(ID_PROGRAM_CHANGE).to_bits(),
            normalized_program(rain).to_bits(),
            "invalid active/processing state replaced the current program"
        );

        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(reference_processor.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(reference.setActive(0), kResultOk);
        assert_eq!(reference.terminate(), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn invalid_session_state_is_rejected_without_replacing_current_patch() {
    unsafe {
        let c = instance();
        let ctrl = c.cast::<IEditController>().unwrap();
        assert_eq!(ctrl.setParamNormalized(ID_FILTER1_CUTOFF, 0.25), kResultOk);
        for bytes in [
            b"not json".as_slice(),
            br#"{"version":2,"patch":"{}","params":[]}"#.as_slice(),
            br#"{"version":1,"patch":"not json","params":[0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.0,0.5,0.0,0.0]}"#.as_slice(),
        ] {
            let stream = ComWrapper::new(Stream::new());
            stream.bytes.borrow_mut().extend_from_slice(bytes);
            let ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
            assert_eq!(ctrl.setComponentState(ptr), kResultFalse);
            assert_eq!(ctrl.getParamNormalized(ID_FILTER1_CUTOFF), 0.25);
        }
        let stream = ComWrapper::new(Stream::new());
        stream
            .bytes
            .borrow_mut()
            .extend_from_slice(vec![b'x'; 160_000].as_slice());
        let ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
        assert_eq!(ctrl.setComponentState(ptr), kResultFalse);
        assert_eq!(ctrl.getParamNormalized(ID_FILTER1_CUTOFF), 0.25);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn compiled_shared_object_loads_and_renders_through_host_abi() {
    let manifest = env!("CARGO_MANIFEST_DIR");
    let build = std::process::Command::new("cargo")
        .args(["build", "--locked"])
        .current_dir(manifest)
        .output()
        .expect("run cargo build");
    assert!(
        build.status.success(),
        "cargo build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let path = nested_cargo_target_dir().join("debug/libforge_vst3.so");
    unsafe {
        let library = libloading::Library::new(path).expect("load Forge shared object");
        let entry: libloading::Symbol<unsafe extern "system" fn() -> *mut IPluginFactory> =
            library.get(b"GetPluginFactory\0").expect("factory export");
        let factory = ComPtr::from_raw(entry()).expect("factory object");
        let c = instance_from_factory(factory);
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let (left, right) = process(&p, on.as_ptr(), 256);
        assert!(left.iter().chain(&right).any(|x| x.abs() > 0.001));
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

struct Queue(u32, &'static [(i32, f64)]);
impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}
impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> u32 {
        self.0
    }
    unsafe fn getPointCount(&self) -> i32 {
        self.1.len() as i32
    }
    unsafe fn getPoint(&self, i: i32, offset: *mut i32, value: *mut f64) -> tresult {
        let Some(&(frame, v)) = self.1.get(i as usize) else {
            return kResultFalse;
        };
        unsafe {
            offset.write(frame);
            value.write(v);
        }
        kResultOk
    }
    unsafe fn addPoint(&self, _: i32, _: f64, _: *mut i32) -> tresult {
        kNotImplemented
    }
}

struct Changes(Vec<ComPtr<IParamValueQueue>>);
impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}
impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> i32 {
        self.0.len() as i32
    }
    unsafe fn getParameterData(&self, i: i32) -> *mut IParamValueQueue {
        self.0
            .get(usize::try_from(i).unwrap_or(usize::MAX))
            .map_or(null_mut(), |queue| queue.as_ptr())
    }
    unsafe fn addParameterData(&self, _: *const ParamID, _: *mut i32) -> *mut IParamValueQueue {
        null_mut()
    }
}

fn changes_many(queues: &[(u32, &'static [(i32, f64)])]) -> ComPtr<IParameterChanges> {
    let queues = queues
        .iter()
        .map(|&(id, points)| ComWrapper::new(Queue(id, points)).to_com_ptr().unwrap())
        .collect();
    ComWrapper::new(Changes(queues)).to_com_ptr().unwrap()
}

fn changes(id: u32, points: &'static [(i32, f64)]) -> ComPtr<IParameterChanges> {
    changes_many(&[(id, points)])
}

unsafe fn flush_zero_frame_param(
    processor: &ComPtr<IAudioProcessor>,
    id: u32,
    points: &'static [(i32, f64)],
) {
    unsafe {
        let automation = changes(id, points);
        let mut data = ProcessData {
            numSamples: 0,
            numOutputs: 0,
            outputs: null_mut(),
            inputParameterChanges: automation.as_ptr(),
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        assert_eq!(processor.process(&mut data), kResultOk);
    }
}

fn process_with(
    p: &ComPtr<IAudioProcessor>,
    events: *mut IEventList,
    input_changes: *mut IParameterChanges,
    frames: i32,
) -> (Vec<f32>, Vec<f32>) {
    unsafe {
        let mut left = vec![0.; frames as usize];
        let mut right = vec![0.; frames as usize];
        let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut output = bus(&mut channels);
        let mut data = ProcessData {
            numSamples: frames,
            numOutputs: 1,
            outputs: &mut output,
            inputEvents: events,
            inputParameterChanges: input_changes,
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        assert_eq!(p.process(&mut data), kResultOk);
        (left, right)
    }
}

fn energy(samples: &[f32]) -> f32 {
    samples.iter().map(|x| x * x).sum::<f32>() / samples.len() as f32
}

#[test]
fn parameter_queue_drives_sample_accurate_sustain_and_panic() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        let ctrl = c.cast::<IEditController>().unwrap();
        prepare(&c, &p, 512);
        let notes = ComWrapper::new(Events(vec![note_on(1, 60, 1.), note_off(64, 60)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let sustain_on = changes(ID_SUSTAIN, &[(0, 1.)]);
        let (left, right) = process_with(&p, notes.as_ptr(), sustain_on.as_ptr(), 512);
        assert!(left.iter().chain(&right).any(|x| x.abs() > 0.001));
        assert_eq!(ctrl.getParamNormalized(ID_SUSTAIN), 1.);

        let sustained_early = energy(&left[100..150]);
        let sustained_late = energy(&left[400..500]);
        assert!(
            sustained_late > sustained_early * 0.5,
            "sustained energy fell early: {sustained_early} -> {sustained_late}"
        );

        let sustain_off = changes(ID_SUSTAIN, &[(0, 0.)]);
        let _ = process_with(&p, null_mut(), sustain_off.as_ptr(), 128);
        let panic = changes(ID_PANIC, &[(0, 0.)]);
        let (muted_l, muted_r) = process_with(&p, null_mut(), panic.as_ptr(), 512);
        let peak = muted_l[256..]
            .iter()
            .chain(&muted_r[256..])
            .fold(0f32, |a, b| a.max(b.abs()));
        assert!(peak < 0.0001, "post-panic peak {peak}");
        assert_eq!(ctrl.getParamNormalized(ID_PANIC), 0.);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn automation_flush_preserves_mid_block_control_write_without_queued_point() {
    let params = std::array::from_fn::<AtomicU64, PARAM_COUNT, _>(|_| AtomicU64::new(0));
    let index = param_index(ID_OSC1_POS).unwrap();
    params[index].store(0.2f64.to_bits(), Relaxed);
    let mut automation = AutomationBlock::new();
    automation.reset(&params);

    // Simulate the control-thread write arriving after the audio block captured
    // its initial values. Unqueued parameters have no writeback load/store pair
    // at all, so no interleaving can overwrite the gesture; it becomes the next
    // block's baseline.
    params[index].store(0.8f64.to_bits(), Relaxed);
    crate::flush_automation_params(&params, &automation, 128);
    assert_eq!(f64::from_bits(params[index].load(Relaxed)), 0.8);

    // Explicit host automation still wins for the block it describes.
    params[index].store(0.2f64.to_bits(), Relaxed);
    automation.reset(&params);
    automation.push(index, 0, 0.9, 128);
    params[index].store(0.8f64.to_bits(), Relaxed);
    crate::flush_automation_params(&params, &automation, 128);
    assert_eq!(f64::from_bits(params[index].load(Relaxed)), 0.9);
}

#[test]
fn replacement_generation_never_receives_outgoing_automation_writeback() {
    for frames in [0, 128] {
        let plugin = ComWrapper::new(Plugin::new());
        let index = param_index(ID_FILTER1_CUTOFF).unwrap();
        let outgoing = unsafe { &*plugin.exchange.generation_ptr() }.params.clone();
        let mut automation = AutomationBlock::new();
        automation.reset(&outgoing.values);
        automation.push(index, 0, 0.9375, frames);

        // Publication can happen while the outgoing render generation is in the
        // middle of a block. The controller immediately sees the replacement bank,
        // but this block's writeback remains captured with the outgoing render.
        assert!(plugin.select_factory_preset("Rain Chain"));
        let replacement = plugin.control.lock().unwrap().current_params.clone();
        assert!(!Arc::ptr_eq(&outgoing, &replacement));
        // A deliberate control edit after publication belongs to the replacement
        // generation even before audio reaches the swap boundary.
        assert_eq!(plugin.host_perform_edit(index, 0.62), kResultFalse);

        crate::flush_automation_params(&outgoing.values, &automation, frames);
        assert_eq!(f64::from_bits(outgoing.values[index].load(Relaxed)), 0.9375);
        assert_ne!(0.62, 0.9375);
        assert_eq!(
            f64::from_bits(replacement.values[index].load(Relaxed)),
            0.62,
            "outgoing frames={frames} writeback reached replacement generation"
        );
    }
}

#[test]
fn zero_frame_bufferless_process_flushes_parameter_queues() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        let ctrl = c.cast::<IEditController>().unwrap();
        prepare(&c, &p, 256);
        let automation = changes(ID_FILTER1_CUTOFF, &[(0, 0.25)]);
        let mut data = ProcessData {
            numSamples: 0,
            numOutputs: 0,
            outputs: null_mut(),
            inputParameterChanges: automation.as_ptr(),
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        assert_eq!(p.process(&mut data), kResultOk);
        assert_eq!(ctrl.getParamNormalized(ID_FILTER1_CUTOFF), 0.25);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn zero_frame_bufferless_process_queues_program_change_off_audio() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        let ctrl = c.cast::<IEditController>().unwrap();
        prepare(&c, &p, 256);
        let automation = changes(ID_PROGRAM_CHANGE, &[(0, 1.)]);
        let mut data = ProcessData {
            numSamples: 0,
            numOutputs: 0,
            outputs: null_mut(),
            inputParameterChanges: automation.as_ptr(),
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        assert_eq!(p.process(&mut data), kResultOk);
        let last = normalized_program(program_count() - 1);
        assert!(
            wait_for_program(&ctrl, last),
            "zero-frame queue-only program change was not prepared"
        );
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn zero_frame_bufferless_process_applies_zero_valued_panic() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 512);
        let notes = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let (left, _) = process(&p, notes.as_ptr(), 512);
        assert!(left.iter().any(|x| x.abs() > 0.001));

        let panic = changes(ID_PANIC, &[(0, 0.)]);
        let mut data = ProcessData {
            numSamples: 0,
            numOutputs: 0,
            outputs: null_mut(),
            inputParameterChanges: panic.as_ptr(),
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        assert_eq!(p.process(&mut data), kResultOk);
        let (muted_l, muted_r) = process(&p, null_mut(), 512);
        let peak = muted_l[256..]
            .iter()
            .chain(&muted_r[256..])
            .fold(0f32, |a, b| a.max(b.abs()));
        assert!(peak < 0.0001, "post-flush panic peak {peak}");
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn unsorted_host_events_are_ordered_without_changing_same_sample_order() {
    unsafe {
        let render = |ordered: bool| {
            let c = instance();
            let p = c.cast::<IAudioProcessor>().unwrap();
            prepare(&c, &p, 256);
            let mut events = vec![note_on(1, 60, 1.), note_off(64, 60)];
            if !ordered {
                events.reverse();
            }
            let list = ComWrapper::new(Events(events))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let rendered = process(&p, list.as_ptr(), 256);
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
            rendered
        };
        assert_eq!(stereo_bits(&render(false)), stereo_bits(&render(true)));
    }
}

#[test]
fn same_sample_host_event_order_is_preserved() {
    unsafe {
        let render = |events| {
            let c = instance();
            let p = c.cast::<IAudioProcessor>().unwrap();
            prepare(&c, &p, 256);
            let list = ComWrapper::new(Events(events))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let rendered = process(&p, list.as_ptr(), 256);
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
            rendered
        };
        let off_then_on = render(vec![note_off(1, 60), note_on(1, 60, 1.)]);
        let on_then_off = render(vec![note_on(1, 60, 1.), note_off(1, 60)]);
        assert_ne!(off_then_on, on_then_off);
        assert!(
            energy(&off_then_on.0[100..]) > energy(&on_then_off.0[100..]),
            "same-sample input order was not preserved"
        );
    }
}

#[test]
fn all_notes_off_releases_but_all_sound_off_panics() {
    unsafe {
        let render_action = |id, include_action: bool| {
            let c = instance();
            let p = c.cast::<IAudioProcessor>().unwrap();
            prepare(&c, &p, 512);
            let notes = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let _ = process(&p, notes.as_ptr(), 64);
            let rendered = if include_action {
                let action = changes(id, &[(0, 0.)]);
                process_with(&p, null_mut(), action.as_ptr(), 512)
            } else {
                process(&p, null_mut(), 512)
            };
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
            rendered
        };
        let held = render_action(ID_ALL_NOTES_OFF, false);
        let released = render_action(ID_ALL_NOTES_OFF, true);
        let panicked = render_action(ID_PANIC, true);
        assert_ne!(held, released, "all-notes-off did not release the voice");
        let released_tail = energy(&released.0[100..300]);
        let panic_tail = energy(&panicked.0[300..500]);
        assert!(
            released_tail > 0.000001,
            "missing release tail {released_tail}"
        );
        assert!(
            panic_tail < 0.000001,
            "all-sound-off tail remained {panic_tail}"
        );
    }
}

#[test]
fn distinct_note_ids_overlap_and_instances_are_independent() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 512);
        let events = ComWrapper::new(Events(vec![
            note_on_id(1, 60, 11, 1.),
            note_on_id(1, 60, 12, 0.5),
            note_off_id(96, 60, 11),
        ]))
        .to_com_ptr::<IEventList>()
        .unwrap();
        let released_overlap = process(&p, events.as_ptr(), 512);
        let (left, right) = released_overlap.clone();
        assert!(left.iter().chain(&right).any(|x| x.abs() > 0.001));
        let late = energy(&left[300..500]);
        assert!(late > 0.000001, "second note-id voice missing: {late}");
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(p.setProcessing(1), kResultOk);
        let held_events = ComWrapper::new(Events(vec![
            note_on_id(1, 60, 11, 1.),
            note_on_id(1, 60, 12, 0.5),
        ]))
        .to_com_ptr::<IEventList>()
        .unwrap();
        let held_overlap = process(&p, held_events.as_ptr(), 512);
        assert_ne!(
            released_overlap, held_overlap,
            "note-ID-specific release did not alter the overlapping voices"
        );
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);

        let a = instance();
        let b = instance();
        let pa = a.cast::<IAudioProcessor>().unwrap();
        let pb = b.cast::<IAudioProcessor>().unwrap();
        prepare(&a, &pa, 256);
        prepare(&b, &pb, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let first = process(&pa, on.as_ptr(), 256);
        let silent = process(&pb, null_mut(), 256);
        assert!(first.0.iter().any(|x| x.abs() > 0.001));
        assert!(silent.0.iter().chain(&silent.1).all(|x| *x == 0.));
        assert_eq!(pa.setProcessing(0), kResultOk);
        assert_eq!(pb.setProcessing(0), kResultOk);
        assert_eq!(a.setActive(0), kResultOk);
        assert_eq!(b.setActive(0), kResultOk);
        assert_eq!(a.terminate(), kResultOk);
        assert_eq!(b.terminate(), kResultOk);
    }
}

fn process_with_context(
    p: &ComPtr<IAudioProcessor>,
    events: *mut IEventList,
    frames: i32,
    context: &mut ProcessContext,
) -> (Vec<f32>, Vec<f32>) {
    unsafe {
        let mut left = vec![0.; frames as usize];
        let mut right = vec![0.; frames as usize];
        let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut output = bus(&mut channels);
        let mut data = ProcessData {
            numSamples: frames,
            numOutputs: 1,
            outputs: &mut output,
            inputEvents: events,
            processContext: context,
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        assert_eq!(p.process(&mut data), kResultOk);
        (left, right)
    }
}

fn render_process_mode_batch() -> Vec<bool> {
    unsafe {
        let direct = direct_forge(256);
        [
            ProcessModes_::kRealtime,
            ProcessModes_::kOffline,
            ProcessModes_::kPrefetch,
        ]
        .into_iter()
        .map(|mode| {
            let c = instance();
            let p = c.cast::<IAudioProcessor>().unwrap();
            prepare_custom(&c, &p, 256, 48000., mode);
            let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let plugin = process(&p, on.as_ptr(), 256);
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
            stereo_bits(&plugin) == stereo_bits(&direct)
        })
        .collect()
    }
}

#[test]
fn realtime_prefetch_and_offline_modes_match_shared_runtime_bit_exactly() {
    for (mode, passed) in ["realtime", "offline", "prefetch"]
        .into_iter()
        .zip(render_process_mode_batch())
    {
        assert!(passed, "{mode} mode diverged");
    }
}

#[test]
fn sample_rate_changes_and_offline_mode_render_finite_forge_audio() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        for (index, (rate, mode)) in [
            (44100., ProcessModes_::kRealtime),
            (88200., ProcessModes_::kOffline),
            (96000., ProcessModes_::kRealtime),
            (192000., ProcessModes_::kPrefetch),
        ]
        .into_iter()
        .enumerate()
        {
            if index != 0 {
                assert_eq!(p.setProcessing(0), kResultOk);
                assert_eq!(c.setActive(0), kResultOk);
            }
            prepare_custom(&c, &p, 256, rate, mode);
            let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let (left, right) = process(&p, on.as_ptr(), 256);
            assert!(
                left.iter().chain(&right).all(|x| x.is_finite()),
                "non-finite at {rate} mode {mode}"
            );
            assert!(
                left.iter().chain(&right).any(|x| x.abs() > 0.0001),
                "silent at {rate} mode {mode}"
            );
        }
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn host_tempo_changes_tempo_synced_modulation() {
    unsafe {
        let render = |tempo| {
            let c = instance();
            let p = c.cast::<IAudioProcessor>().unwrap();
            prepare(&c, &p, 512);
            let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let mut context: ProcessContext = zeroed();
            context.state = states_and_flags_to_ffi(
                ProcessContext_::StatesAndFlags_::kPlaying
                    | ProcessContext_::StatesAndFlags_::kTempoValid,
            );
            context.sampleRate = 48000.;
            context.tempo = tempo;
            let rendered = process_with_context(&p, on.as_ptr(), 512, &mut context);
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
            rendered
        };
        assert_ne!(render(120.), render(240.));
    }
}

#[test]
fn plugin_tempo_change_transport_matches_shared_runtime_bit_exactly() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 128);
        let mut first_context = continuous_transport_context(0, 0., 120.);
        let (first_left, first_right) =
            process_with_context(&p, null_mut(), 64, &mut first_context);
        let music64 = 64. * 120. / (60. * 48000.);
        let on = ComWrapper::new(Events(vec![note_on(11, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut second_context = continuous_transport_context(64, music64, 140.);
        let (second_left, second_right) =
            process_with_context(&p, on.as_ptr(), 64, &mut second_context);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        let plugin = (
            [first_left, second_left].concat(),
            [first_right, second_right].concat(),
        );

        let mut banks = RecipeBanks::default();
        let patch = banks.bind(&factory_patch()).unwrap();
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
        node.set_live_transport(120., 0, 0.);
        let positions: Vec<_> = (0..64).collect();
        let mut direct_left = vec![0.; 64];
        let mut direct_right = vec![0.; 64];
        node.render_live(
            &positions,
            &[],
            &mut direct_left,
            &mut direct_right,
            &mut (),
        );
        node.set_live_transport(140., 64, music64);
        let positions: Vec<_> = (64..128).collect();
        let events = [LiveEvent {
            sample: 11,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
        }];
        let mut next_left = vec![0.; 64];
        let mut next_right = vec![0.; 64];
        node.render_live(
            &positions,
            &events,
            &mut next_left,
            &mut next_right,
            &mut (),
        );
        direct_left.extend(next_left);
        direct_right.extend(next_right);
        assert_eq!(
            stereo_bits(&plugin),
            stereo_bits(&(direct_left, direct_right))
        );
    }
}

#[test]
fn audio_callback_performs_no_heap_allocation_or_deallocation() {
    assert!(rizz_engine::alloc_guard::is_installed());
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 256);
        let notes = ComWrapper::new(Events(vec![note_on(1, 60, 1.), note_off(128, 60)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let automation = changes(
            ID_FILTER1_CUTOFF,
            &[(0, 0.2), (64, 0.9), (128, 0.4), (192, 0.8)],
        );
        let program_automation = changes(ID_PROGRAM_CHANGE, &[(0, 0.)]);
        let mut left = vec![0.; 256];
        let mut right = vec![0.; 256];
        let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut output = bus(&mut channels);
        let mut data = ProcessData {
            numSamples: 256,
            numOutputs: 1,
            outputs: &mut output,
            inputEvents: notes.as_ptr(),
            inputParameterChanges: automation.as_ptr(),
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        rizz_engine::alloc_guard::assert_no_alloc(|| {
            assert_eq!(p.process(&mut data), kResultOk);
            data.inputEvents = null_mut();
            data.inputParameterChanges = program_automation.as_ptr();
            assert_eq!(p.process(&mut data), kResultOk);
        });
        assert!(left.iter().chain(&right).any(|x| x.abs() > 0.001));
        drop(program_automation);
        drop(automation);
        drop(notes);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn prepared_handoff_is_applied_on_callback_and_retired_off_callback() {
    unsafe {
        let plugin = Plugin::new();
        let mut setup: ProcessSetup = zeroed();
        setup.symbolicSampleSize = FLOAT;
        setup.maxSamplesPerBlock = 256;
        setup.sampleRate = 48000.;
        assert_eq!(plugin.setupProcessing(&mut setup), kResultOk);
        assert!(plugin.exchange.has_published());
        assert_eq!(plugin.setActive(1), kResultOk);
        assert_eq!(plugin.setProcessing(1), kResultOk);
        let events = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut left = vec![0.; 256];
        let mut right = vec![0.; 256];
        let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut output = bus(&mut channels);
        let mut data = ProcessData {
            numSamples: 256,
            numOutputs: 1,
            outputs: &mut output,
            inputEvents: events.as_ptr(),
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        rizz_engine::alloc_guard::assert_no_alloc(|| {
            assert_eq!(plugin.process(&mut data), kResultOk);
        });
        assert!(!plugin.exchange.has_published());
        assert_eq!(
            plugin.exchange.retired_count(),
            1,
            "exactly one outgoing generation awaited retirement"
        );
        assert_eq!(plugin.setProcessing(0), kResultOk);
        assert_eq!(plugin.setActive(0), kResultOk);
        assert_eq!(plugin.terminate(), kResultOk);
        assert_eq!(plugin.exchange.retired_count(), 0);
    }
}

#[test]
fn processing_teardown_retires_held_notes_before_restart() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 256);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let (left, _) = process(&p, on.as_ptr(), 256);
        assert!(left.iter().any(|x| x.abs() > 0.001));
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(p.setProcessing(1), kResultOk);
        let (silent_l, silent_r) = process(&p, null_mut(), 256);
        assert!(
            silent_l[64..]
                .iter()
                .chain(&silent_r[64..])
                .all(|x| x.abs() < 0.0001),
            "held note survived processing reset"
        );
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn velocity_pitch_bend_work_and_voice_stealing_is_exercised() {
    unsafe {
        let render_note = |velocity, bend: Option<&'static [(i32, f64)]>| {
            let c = instance();
            let p = c.cast::<IAudioProcessor>().unwrap();
            prepare(&c, &p, 512);
            let on = ComWrapper::new(Events(vec![note_on(1, 60, velocity)]))
                .to_com_ptr::<IEventList>()
                .unwrap();
            let rendered = if let Some(points) = bend {
                let bend = changes(ID_BEND, points);
                process_with(&p, on.as_ptr(), bend.as_ptr(), 512)
            } else {
                process(&p, on.as_ptr(), 512)
            };
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
            rendered
        };
        let soft = render_note(0.25, None);
        let hard = render_note(1., None);
        assert_ne!(soft, hard, "velocity did not affect canonical voice gain");
        let center = render_note(1., Some(&[(0, 0.5)]));
        let up = render_note(1., Some(&[(0, 1.)]));
        assert_ne!(center, up, "pitch bend did not affect shared voice pitch");

        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 512);
        let many: Vec<_> = (0..40)
            .map(|key| note_on_id(1, 36 + key, i32::from(key) + 1, 0.8))
            .collect();
        let events = ComWrapper::new(Events(many))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let (left, right) = process(&p, events.as_ptr(), 512);
        assert!(left.iter().chain(&right).all(|x| x.is_finite()));
        assert!(left.iter().chain(&right).any(|x| x.abs() > 0.001));
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

fn current_target_dir() -> std::path::PathBuf {
    let exe = std::env::current_exe().unwrap();
    let profile = exe
        .ancestors()
        .find(|path| {
            matches!(
                path.file_name().and_then(|x| x.to_str()),
                Some("debug" | "release")
            )
        })
        .unwrap();
    profile.parent().unwrap().to_path_buf()
}

#[cfg(target_os = "linux")]
fn nested_cargo_target_dir() -> std::path::PathBuf {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        let dir = std::path::PathBuf::from(dir);
        if dir.is_absolute() {
            dir
        } else {
            manifest.join(dir)
        }
    } else {
        current_target_dir()
    }
}

fn build_profile() -> &'static str {
    if cfg!(debug_assertions) {
        "debug"
    } else {
        "release"
    }
}

fn parity_report_file_name_for_profile(profile: &str) -> &'static str {
    if profile == "release" {
        "forge-parity-report.json"
    } else {
        "forge-parity-report-debug.json"
    }
}

#[test]
fn parity_report_paths_are_profile_scoped() {
    assert_eq!(
        parity_report_file_name_for_profile("release"),
        "forge-parity-report.json"
    );
    assert_eq!(
        parity_report_file_name_for_profile("debug"),
        "forge-parity-report-debug.json"
    );
}

#[cfg(target_os = "linux")]
fn linux_module_source(
    target: &std::path::Path,
    profile: &str,
    override_module: Option<&std::ffi::OsStr>,
) -> std::path::PathBuf {
    override_module
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| target.join(profile).join("libforge_vst3.so"))
}

#[cfg(target_os = "linux")]
fn linux_module_is_cargo_output(source: &std::path::Path, cargo_output: &std::path::Path) -> bool {
    if source == cargo_output {
        return true;
    }
    match (
        std::fs::canonicalize(source),
        std::fs::canonicalize(cargo_output),
    ) {
        (Ok(source), Ok(cargo_output)) => source == cargo_output,
        _ => false,
    }
}

#[cfg(target_os = "linux")]
fn linux_module_build_required(override_module: Option<&std::ffi::OsStr>) -> bool {
    override_module.is_none()
}

#[cfg(target_os = "linux")]
#[test]
fn linux_module_source_preserves_default_and_explicit_override() {
    let target = std::path::Path::new("/target");
    assert_eq!(
        linux_module_source(target, "release", None),
        target.join("release/libforge_vst3.so")
    );
    assert_eq!(
        linux_module_source(
            target,
            "release",
            Some(std::ffi::OsStr::new("/exact/reproducible/libforge_vst3.so")),
        ),
        std::path::PathBuf::from("/exact/reproducible/libforge_vst3.so")
    );
    assert!(linux_module_build_required(None));
    assert!(!linux_module_build_required(Some(std::ffi::OsStr::new(
        "/exact/reproducible/libforge_vst3.so"
    ))));
    let cargo_output = target.join("release/libforge_vst3.so");
    assert!(linux_module_is_cargo_output(&cargo_output, &cargo_output));
    assert!(!linux_module_is_cargo_output(
        std::path::Path::new("/exact/reproducible/libforge_vst3.so"),
        &cargo_output,
    ));
}

#[cfg(target_os = "linux")]
fn stage_linux_bundle() -> std::path::PathBuf {
    let manifest = env!("CARGO_MANIFEST_DIR");
    let profile = build_profile();
    let override_module = std::env::var_os("FORGE_VST3_LINUX_MODULE");
    if linux_module_build_required(override_module.as_deref()) {
        let mut args = vec!["build", "--locked"];
        if profile == "release" {
            args.push("--release");
        }
        let build = std::process::Command::new("cargo")
            .args(args)
            .current_dir(manifest)
            .output()
            .expect("run cargo build");
        assert!(
            build.status.success(),
            "cargo build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
    }
    let target = nested_cargo_target_dir();
    let binary = target.join("Forge.vst3/Contents/x86_64-linux/Forge.so");
    std::fs::create_dir_all(binary.parent().unwrap()).unwrap();
    static COPY_INDEX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let temporary = binary.with_file_name(format!(
        "Forge.so.tmp.{}.{}",
        std::process::id(),
        COPY_INDEX.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let source = linux_module_source(&target, profile, override_module.as_deref());
    assert!(
        source.is_file(),
        "Linux module input does not exist: {}",
        source.display()
    );
    if override_module.is_some() {
        let cargo_output = target.join(profile).join("libforge_vst3.so");
        assert!(
            !linux_module_is_cargo_output(&source, &cargo_output),
            "FORGE_VST3_LINUX_MODULE must not be Cargo's replaceable build output: {}",
            source.display()
        );
    }
    std::fs::copy(&source, &temporary).unwrap();
    std::fs::rename(&temporary, &binary).unwrap();
    binary
}

#[cfg(target_os = "linux")]
#[test]
fn rizzdaw_native_host_renders_actual_bundle() {
    let binary = stage_linux_bundle();
    let frames = rizz_plugin_clap::render_instrument(
        std::path::Path::new(&binary),
        "vst3:52495a5a464f52474553594e00000001",
        &[(0, 240, 60, 100)],
        480,
        120.,
        48000,
    )
    .expect("RizzDAW native VST3 host render");
    assert!(!frames.is_empty());
    assert!(frames.iter().all(|f| f.iter().all(|x| x.is_finite())));
    assert!(
        frames.iter().flatten().any(|x| x.abs() > 0.001),
        "native host render was silent"
    );
}

#[cfg(target_os = "linux")]
fn byte_fingerprint(bytes: &[u8]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[cfg(target_os = "linux")]
fn run_pluginval_validation() -> (serde_json::Value, bool, String) {
    let Some(exe) = std::env::var_os("FORGE_PLUGINVAL") else {
        return (
            serde_json::json!({
                "status": "not_run",
                "classification": "filtered/not_run",
                "reason": "FORGE_PLUGINVAL is not set"
            }),
            false,
            "FORGE_PLUGINVAL is not set".into(),
        );
    };
    let binary = stage_linux_bundle();
    let binary_bytes = std::fs::read(&binary).expect("read staged Forge.so");
    let bundle = binary
        .ancestors()
        .find(|path| path.extension().is_some_and(|x| x == "vst3"))
        .unwrap()
        .to_path_buf();
    let output_dir = nested_cargo_target_dir().join("pluginval");
    std::fs::create_dir_all(&output_dir).unwrap();
    let output_file = output_dir.join("forge-pluginval.log");
    let output = std::process::Command::new(&exe)
        .args(["--strictness-level", "5", "--output-dir"])
        .arg(&output_dir)
        .args(["--output-filename", "forge-pluginval.log", "--validate"])
        .arg(&bundle)
        .output()
        .expect("run pluginval");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let success_marker = stdout.contains("SUCCESS");
    let editor_marker = stdout.contains("Starting tests in: pluginval / Editor");
    let open_editor_marker =
        stdout.contains("Starting tests in: pluginval / Open editor whilst processing");
    let editor_automation_marker =
        stdout.contains("Starting tests in: pluginval / Editor Automation");
    let passed = output.status.success()
        && success_marker
        && editor_marker
        && open_editor_marker
        && editor_automation_marker;
    let evidence = serde_json::json!({
        "status": if passed { "passed" } else { "failed" },
        "classification": if passed {
            "independently_observed_pass"
        } else {
            "independently_observed_failure"
        },
        "executable": exe.to_string_lossy(),
        "strictness_level": 5,
        "skip_gui_tests": false,
        "exit_code": output.status.code(),
        "success_marker": success_marker,
        "editor_marker": editor_marker,
        "open_editor_marker": open_editor_marker,
        "editor_automation_marker": editor_automation_marker,
        "validated_bundle": bundle.to_string_lossy(),
        "validated_binary": binary.to_string_lossy(),
        "validated_binary_len": binary_bytes.len(),
        "validated_binary_fnv1a64": byte_fingerprint(&binary_bytes),
        "log_file": output_file.to_string_lossy()
    });
    (
        evidence,
        passed,
        format!("stdout:\n{stdout}\nstderr:\n{stderr}"),
    )
}

#[cfg(target_os = "linux")]
fn run_steinberg_validator_validation() -> (serde_json::Value, bool, String) {
    let Some(exe) = std::env::var_os("FORGE_VST3_VALIDATOR") else {
        return (
            serde_json::json!({
                "status": "not_run",
                "classification": "filtered/not_run",
                "reason": "FORGE_VST3_VALIDATOR is not set"
            }),
            false,
            "FORGE_VST3_VALIDATOR is not set".into(),
        );
    };
    let binary = stage_linux_bundle();
    let binary_bytes = std::fs::read(&binary).expect("read staged Forge.so");
    let bundle = binary
        .ancestors()
        .find(|path| path.extension().is_some_and(|x| x == "vst3"))
        .unwrap()
        .to_path_buf();
    let output_dir = nested_cargo_target_dir().join("steinberg-validator");
    std::fs::create_dir_all(&output_dir).unwrap();
    let output_file = output_dir.join("forge-validator.log");
    let output = std::process::Command::new(&exe)
        .arg(&bundle)
        .output()
        .expect("run Steinberg VST3 validator");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    std::fs::write(&output_file, format!("{stdout}\n{stderr}")).unwrap();
    let zero_failures = stdout.contains("0 tests failed");
    let passed = output.status.success() && zero_failures;
    let evidence = serde_json::json!({
        "status": if passed { "passed" } else { "failed" },
        "classification": if passed {
            "independently_observed_pass"
        } else {
            "independently_observed_failure"
        },
        "executable": exe.to_string_lossy(),
        "exit_code": output.status.code(),
        "zero_failures_marker": zero_failures,
        "validated_bundle": bundle.to_string_lossy(),
        "validated_binary": binary.to_string_lossy(),
        "validated_binary_len": binary_bytes.len(),
        "validated_binary_fnv1a64": byte_fingerprint(&binary_bytes),
        "log_file": output_file.to_string_lossy()
    });
    (
        evidence,
        passed,
        format!("stdout:\n{stdout}\nstderr:\n{stderr}"),
    )
}

#[cfg(target_os = "linux")]
fn steinberg_validator_validation() -> &'static (serde_json::Value, bool, String) {
    static EVIDENCE: std::sync::OnceLock<(serde_json::Value, bool, String)> =
        std::sync::OnceLock::new();
    EVIDENCE.get_or_init(run_steinberg_validator_validation)
}

#[cfg(target_os = "linux")]
fn carla_bundle() -> (std::path::PathBuf, std::path::PathBuf, Vec<u8>) {
    let binary = stage_linux_bundle();
    let binary_bytes = std::fs::read(&binary).expect("read staged Forge.so");
    let bundle = binary
        .ancestors()
        .find(|path| path.extension().is_some_and(|x| x == "vst3"))
        .unwrap()
        .to_path_buf();
    (bundle, binary, binary_bytes)
}

#[cfg(target_os = "linux")]
fn run_carla_discovery_validation() -> (serde_json::Value, bool, String) {
    let Some(exe) = std::env::var_os("FORGE_CARLA_DISCOVERY") else {
        return (
            serde_json::json!({
                "status": "not_run",
                "classification": "filtered/not_run",
                "reason": "FORGE_CARLA_DISCOVERY is not set"
            }),
            false,
            "FORGE_CARLA_DISCOVERY is not set".into(),
        );
    };
    let (bundle, binary, binary_bytes) = carla_bundle();
    let output_dir = nested_cargo_target_dir().join("carla");
    std::fs::create_dir_all(&output_dir).unwrap();
    let output_file = output_dir.join("forge-carla-discovery.log");
    let xvfb = PrivateXvfb::start();
    let xvfb_display = xvfb.as_ref().map(|server| server.display.clone());
    let mut command = std::process::Command::new(&exe);
    command.args(["vst3"]).arg(&bundle);
    if let Some(server) = &xvfb {
        command
            .env("DISPLAY", &server.display)
            .env("XAUTHORITY", &server.auth_file);
    }
    let output = command.output().expect("run Carla discovery");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    std::fs::write(&output_file, format!("{stdout}\n{stderr}")).unwrap();
    let expected = [
        "carla-discovery::category::synth",
        "carla-discovery::name::Forge",
        "carla-discovery::maker::RizzDAW",
        "carla-discovery::audio.ins::0",
        "carla-discovery::audio.outs::2",
        "carla-discovery::midi.ins::1",
        "carla-discovery::parameters.ins::14",
    ];
    let missing = expected
        .iter()
        .filter(|marker| !stdout.contains(**marker))
        .copied()
        .collect::<Vec<_>>();
    let passed = output.status.success() && missing.is_empty();
    let evidence = serde_json::json!({
        "status": if passed { "passed" } else { "failed" },
        "classification": if passed {
            "independently_observed_pass"
        } else {
            "independently_observed_failure"
        },
        "executable": exe.to_string_lossy(),
        "exit_code": output.status.code(),
        "missing_markers": missing,
        "validated_bundle": bundle.to_string_lossy(),
        "validated_binary": binary.to_string_lossy(),
        "validated_binary_len": binary_bytes.len(),
        "validated_binary_fnv1a64": byte_fingerprint(&binary_bytes),
        "private_xvfb_display": xvfb_display,
        "log_file": output_file.to_string_lossy()
    });
    (
        evidence,
        passed,
        format!("stdout:\n{stdout}\nstderr:\n{stderr}"),
    )
}

#[cfg(target_os = "linux")]
fn carla_discovery_validation() -> &'static (serde_json::Value, bool, String) {
    static EVIDENCE: std::sync::OnceLock<(serde_json::Value, bool, String)> =
        std::sync::OnceLock::new();
    EVIDENCE.get_or_init(run_carla_discovery_validation)
}

#[cfg(target_os = "linux")]
fn run_carla_single_smoke() -> (serde_json::Value, bool, String) {
    let Some(exe) = std::env::var_os("FORGE_CARLA_SINGLE") else {
        return (
            serde_json::json!({
                "status": "not_run",
                "classification": "filtered/not_run",
                "reason": "FORGE_CARLA_SINGLE is not set"
            }),
            false,
            "FORGE_CARLA_SINGLE is not set".into(),
        );
    };
    let (bundle, binary, binary_bytes) = carla_bundle();
    let output_dir = nested_cargo_target_dir().join("carla");
    std::fs::create_dir_all(&output_dir).unwrap();
    let output_file = output_dir.join("forge-carla-single-smoke.log");
    let client_name = format!("forge-smoke-{}", std::process::id());
    let xvfb = PrivateXvfb::start();
    let xvfb_display = xvfb.as_ref().map(|server| server.display.clone());
    let mut command = std::process::Command::new(&exe);
    command
        .args(["vst3"])
        .arg(&bundle)
        .env("CARLA_BRIDGE_DUMMY", "1")
        .env("CARLA_CLIENT_NAME", &client_name)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if let Some(server) = &xvfb {
        command
            .env("DISPLAY", &server.display)
            .env("XAUTHORITY", &server.auth_file);
    }
    let mut child = command.spawn().expect("spawn Carla single-plugin host");
    std::thread::sleep(Duration::from_secs(5));
    let terminated_after_smoke = match child.try_wait() {
        Ok(None) => {
            let status = std::process::Command::new("kill")
                .arg("-TERM")
                .arg(child.id().to_string())
                .status()
                .expect("terminate Carla single-plugin host");
            assert!(status.success());
            true
        }
        Ok(Some(_)) => false,
        Err(error) => panic!("poll Carla single-plugin host: {error}"),
    };
    let output = child
        .wait_with_output()
        .expect("collect Carla single-plugin host output");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    std::fs::write(&output_file, format!("{stdout}\n{stderr}")).unwrap();
    let combined = format!("{stdout}\n{stderr}");
    let engine_started = combined.contains("CarlaEngineDummy audio thread started");
    let plugin_action_done = combined.contains("ScopedPluginAction(0) - blocking DONE");
    let fatal_engine_failure = combined.contains("Failed to init engine")
        || combined.contains("Plugin bridge error")
        || combined.contains("Failed to load plugin");
    let passed =
        terminated_after_smoke && engine_started && plugin_action_done && !fatal_engine_failure;
    let evidence = serde_json::json!({
        "status": if passed { "passed" } else { "failed" },
        "classification": if passed {
            "independently_observed_pass"
        } else {
            "independently_observed_failure"
        },
        "executable": exe.to_string_lossy(),
        "exit_code": output.status.code(),
        "terminated_after_smoke": terminated_after_smoke,
        "engine_started_marker": engine_started,
        "plugin_action_done_marker": plugin_action_done,
        "fatal_engine_failure_marker": fatal_engine_failure,
        "validated_bundle": bundle.to_string_lossy(),
        "validated_binary": binary.to_string_lossy(),
        "validated_binary_len": binary_bytes.len(),
        "validated_binary_fnv1a64": byte_fingerprint(&binary_bytes),
        "private_xvfb_display": xvfb_display,
        "log_file": output_file.to_string_lossy()
    });
    (
        evidence,
        passed,
        format!("stdout:\n{stdout}\nstderr:\n{stderr}"),
    )
}

#[cfg(target_os = "linux")]
fn carla_single_smoke() -> &'static (serde_json::Value, bool, String) {
    static EVIDENCE: std::sync::OnceLock<(serde_json::Value, bool, String)> =
        std::sync::OnceLock::new();
    EVIDENCE.get_or_init(run_carla_single_smoke)
}

#[cfg(target_os = "linux")]
fn validate_carla_host_saved_component_state(
    evidence: &serde_json::Value,
) -> (serde_json::Value, bool) {
    let Some(path) = evidence
        .pointer("/artifacts/after_two_wheel_up_icomponent_state_bytes")
        .and_then(serde_json::Value::as_str)
    else {
        return (
            serde_json::json!({
                "status": "failed",
                "failure": "Carla report has no after_two_wheel_up IComponent state artifact"
            }),
            false,
        );
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            return (
                serde_json::json!({
                    "status": "failed",
                    "artifact": path,
                    "failure": format!("could not read host-saved IComponent state: {error}")
                }),
                false,
            );
        }
    };
    let parsed: serde_json::Value = match serde_json::from_slice(&bytes) {
        Ok(parsed) => parsed,
        Err(error) => {
            return (
                serde_json::json!({
                    "status": "failed",
                    "artifact": path,
                    "artifact_len": bytes.len(),
                    "artifact_sha256": sha256_hex(&bytes),
                    "failure": format!("host-saved IComponent state is not valid JSON: {error}")
                }),
                false,
            );
        }
    };
    let expected_osc1_pos = parsed
        .pointer("/params/2")
        .and_then(serde_json::Value::as_f64);
    let (restore_result, observed_osc1_pos, save_result, resaved, terminate_result) = unsafe {
        let input = ComWrapper::new(Stream::new());
        input.bytes.borrow_mut().extend_from_slice(&bytes);
        let input_ptr = input.as_com_ref::<IBStream>().unwrap().as_ptr();
        let component = instance();
        let restore_result = component.setState(input_ptr);
        let controller = component.cast::<IEditController>().unwrap();
        let observed_osc1_pos = controller.getParamNormalized(ID_OSC1_POS);
        let output = ComWrapper::new(Stream::new());
        let output_ptr = output.as_com_ref::<IBStream>().unwrap().as_ptr();
        let save_result = component.getState(output_ptr);
        let resaved = output.bytes.borrow().clone();
        let terminate_result = component.terminate();
        (
            restore_result,
            observed_osc1_pos,
            save_result,
            resaved,
            terminate_result,
        )
    };
    let artifact_sha256 = sha256_hex(&bytes);
    let reported_sha256 = evidence
        .pointer("/states/after_two_wheel_up_icomponent_state_sha256")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let osc1_pos_exact =
        expected_osc1_pos.is_some_and(|expected| expected.to_bits() == observed_osc1_pos.to_bits());
    let resaved_byte_exact = resaved == bytes;
    let passed = restore_result == kResultOk
        && save_result == kResultOk
        && terminate_result == kResultOk
        && osc1_pos_exact
        && resaved_byte_exact
        && reported_sha256 == artifact_sha256;
    (
        serde_json::json!({
            "status": if passed { "passed" } else { "failed" },
            "classification": "actual_host_saved_state_restored_through_compiled_vst3_abi",
            "artifact": path,
            "artifact_len": bytes.len(),
            "artifact_sha256": artifact_sha256,
            "reported_sha256": reported_sha256,
            "restore_result": restore_result,
            "save_result": save_result,
            "terminate_result": terminate_result,
            "osc1_pos_expected": expected_osc1_pos,
            "osc1_pos_observed": observed_osc1_pos,
            "osc1_pos_exact": osc1_pos_exact,
            "resaved_len": resaved.len(),
            "resaved_sha256": sha256_hex(&resaved),
            "resaved_byte_exact": resaved_byte_exact,
            "interpretation": "the exact IComponent bytes Carla/JUCE saved after host-mediated wheel input restore through a fresh compiled VST3 instance and resave byte-exactly; this validates host-container state portability, not cross-platform or legacy-version migration"
        }),
        passed,
    )
}

#[cfg(target_os = "linux")]
fn run_carla_editor_input_validation() -> (serde_json::Value, bool, String) {
    let Some(exe) = std::env::var_os("FORGE_CARLA_SINGLE") else {
        return (
            serde_json::json!({
                "status": "not_run",
                "classification": "filtered/not_run",
                "reason": "FORGE_CARLA_SINGLE is not set"
            }),
            false,
            "FORGE_CARLA_SINGLE is not set".into(),
        );
    };
    if std::env::var_os("FORGE_CARLA_EDITOR_INPUT").is_none() {
        return (
            serde_json::json!({
                "status": "not_run",
                "classification": "filtered/not_run",
                "reason": "FORGE_CARLA_EDITOR_INPUT is not set"
            }),
            false,
            "FORGE_CARLA_EDITOR_INPUT is not set".into(),
        );
    }
    let (bundle, _binary, binary_bytes) = carla_bundle();
    let output_dir = nested_cargo_target_dir().join("carla");
    std::fs::create_dir_all(&output_dir).unwrap();
    let output_file = output_dir.join("forge-carla-editor-input.json");
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("carla-editor-input.py");
    let xvfb = PrivateXvfb::start();
    let xvfb_display = xvfb.as_ref().map(|server| server.display.clone());
    let mut command = std::process::Command::new("python3");
    command
        .arg(script)
        .arg("--carla")
        .arg(&exe)
        .arg("--bundle")
        .arg(&bundle)
        .arg("--output")
        .arg(&output_file);
    if let Some(server) = &xvfb {
        command
            .env("DISPLAY", &server.display)
            .env("XAUTHORITY", &server.auth_file);
    }
    let output = command
        .output()
        .expect("run Carla interactive editor-input harness");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report_bytes = std::fs::read(&output_file).unwrap_or_default();
    let report_text = String::from_utf8_lossy(&report_bytes).into_owned();
    let mut evidence: serde_json::Value =
        serde_json::from_slice(&report_bytes).unwrap_or_else(|_| {
            serde_json::json!({
                "status": "failed",
                "classification": "independently_observed_failure",
                "failure": "Carla editor-input harness did not produce valid JSON"
            })
        });
    let expected_sha256 = sha256_hex(&binary_bytes);
    let reported_sha256 = evidence
        .get("validated_binary_sha256")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    let reported_len = evidence
        .get("validated_binary_len")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let exact_binary_bound =
        reported_sha256 == expected_sha256 && reported_len == binary_bytes.len() as u64;
    let host_passed = output.status.success()
        && evidence.get("status").and_then(serde_json::Value::as_str) == Some("passed")
        && exact_binary_bound;
    let (host_state_restore, host_state_passed) = if host_passed {
        validate_carla_host_saved_component_state(&evidence)
    } else {
        (
            serde_json::json!({
                "status": "not_run",
                "reason": "Carla host-mediated input or exact binary binding did not pass"
            }),
            false,
        )
    };
    if let Some(object) = evidence.as_object_mut() {
        object.insert(
            "cargo_selected_binary_sha256".into(),
            serde_json::Value::String(expected_sha256),
        );
        object.insert(
            "cargo_selected_binary_fnv1a64".into(),
            serde_json::Value::String(byte_fingerprint(&binary_bytes)),
        );
        object.insert(
            "exact_binary_bound".into(),
            serde_json::Value::Bool(exact_binary_bound),
        );
        object.insert(
            "report_file".into(),
            serde_json::Value::String(output_file.to_string_lossy().into_owned()),
        );
        object.insert("host_saved_state_restore".into(), host_state_restore);
        object.insert(
            "private_xvfb_display".into(),
            xvfb_display
                .map(serde_json::Value::String)
                .unwrap_or(serde_json::Value::Null),
        );
    }
    if let Ok(serialized) = serde_json::to_vec_pretty(&evidence) {
        let _ = std::fs::write(&output_file, serialized);
    }
    let passed = output.status.success()
        && evidence.get("status").and_then(serde_json::Value::as_str) == Some("passed")
        && exact_binary_bound
        && host_state_passed;
    (
        evidence,
        passed,
        format!(
            "stdout:
{stdout}
stderr:
{stderr}
report:
{report_text}"
        ),
    )
}

#[cfg(target_os = "linux")]
fn carla_editor_input_validation() -> &'static (serde_json::Value, bool, String) {
    static EVIDENCE: std::sync::OnceLock<(serde_json::Value, bool, String)> =
        std::sync::OnceLock::new();
    EVIDENCE.get_or_init(run_carla_editor_input_validation)
}

#[cfg(target_os = "linux")]
fn run_reaper_daw_smoke() -> (serde_json::Value, bool, String) {
    let Some(exe) = std::env::var_os("FORGE_REAPER") else {
        return (
            serde_json::json!({
                "status": "not_run",
                "classification": "filtered/not_run",
                "reason": "FORGE_REAPER is not set"
            }),
            false,
            "FORGE_REAPER is not set".into(),
        );
    };
    let (bundle, binary, binary_bytes) = carla_bundle();
    let output_dir = nested_cargo_target_dir().join("reaper");
    std::fs::create_dir_all(&output_dir).unwrap();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join("reaper-smoke.sh");
    let output = std::process::Command::new(&script)
        .arg(&exe)
        .arg(&bundle)
        .arg(&output_dir)
        .output()
        .expect("run REAPER DAW smoke");
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    let report_file = output_dir.join("reaper-smoke.json");
    let report = std::fs::read_to_string(&report_file)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let report_passed = report
        .as_ref()
        .and_then(|value| value.get("status"))
        .is_some_and(|status| status == "passed");
    let passed = output.status.success() && report_passed;
    let evidence = serde_json::json!({
        "status": if passed { "passed" } else { "failed" },
        "classification": if passed {
            "independently_observed_pass"
        } else {
            "independently_observed_failure"
        },
        "executable": exe.to_string_lossy(),
        "script": script.to_string_lossy(),
        "exit_code": output.status.code(),
        "report_file": report_file.to_string_lossy(),
        "report_passed": report_passed,
        "validated_bundle": bundle.to_string_lossy(),
        "validated_binary": binary.to_string_lossy(),
        "validated_binary_len": binary_bytes.len(),
        "validated_binary_fnv1a64": byte_fingerprint(&binary_bytes),
        "report": report.unwrap_or(serde_json::Value::Null)
    });
    (
        evidence,
        passed,
        format!("stdout:\n{stdout}\nstderr:\n{stderr}"),
    )
}

#[cfg(target_os = "linux")]
fn reaper_daw_smoke() -> &'static (serde_json::Value, bool, String) {
    static EVIDENCE: std::sync::OnceLock<(serde_json::Value, bool, String)> =
        std::sync::OnceLock::new();
    EVIDENCE.get_or_init(run_reaper_daw_smoke)
}

#[cfg(target_os = "linux")]
fn pluginval_validation() -> &'static (serde_json::Value, bool, String) {
    static EVIDENCE: std::sync::OnceLock<(serde_json::Value, bool, String)> =
        std::sync::OnceLock::new();
    EVIDENCE.get_or_init(run_pluginval_validation)
}

#[cfg(target_os = "linux")]
#[test]
fn external_steinberg_validator_when_configured() {
    let _native_window_serial = native_window_test_guard();
    let (evidence, passed, output) = steinberg_validator_validation();
    if evidence["status"] == "not_run" {
        eprintln!("skipping Steinberg validator: FORGE_VST3_VALIDATOR is not set");
        return;
    }
    assert!(
        passed,
        "Steinberg VST3 validator failed
evidence:
{evidence:#}
{output}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn external_carla_discovery_when_configured() {
    let _native_window_serial = native_window_test_guard();
    let (evidence, passed, output) = carla_discovery_validation();
    if evidence["status"] == "not_run" {
        eprintln!("skipping Carla discovery: FORGE_CARLA_DISCOVERY is not set");
        return;
    }
    assert!(
        passed,
        "Carla discovery failed
evidence:
{evidence:#}
{output}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn external_carla_single_smoke_when_configured() {
    let _native_window_serial = native_window_test_guard();
    let (evidence, passed, output) = carla_single_smoke();
    if evidence["status"] == "not_run" {
        eprintln!("skipping Carla single smoke: FORGE_CARLA_SINGLE is not set");
        return;
    }
    assert!(
        passed,
        "Carla single-plugin smoke failed
evidence:
{evidence:#}
{output}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn external_carla_editor_input_when_configured() {
    let _native_window_serial = native_window_test_guard();
    let (evidence, passed, output) = carla_editor_input_validation();
    if evidence["status"] == "not_run" {
        eprintln!(
            "skipping Carla editor input: FORGE_CARLA_SINGLE or FORGE_CARLA_EDITOR_INPUT is not set"
        );
        return;
    }
    assert!(
        passed,
        "Carla interactive editor-input validation failed
evidence:
{evidence:#}
{output}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn external_reaper_daw_smoke_when_configured() {
    let _native_window_serial = native_window_test_guard();
    let (evidence, passed, output) = reaper_daw_smoke();
    if evidence["status"] == "not_run" {
        eprintln!("skipping REAPER DAW smoke: FORGE_REAPER is not set");
        return;
    }
    assert!(
        passed,
        "REAPER DAW smoke failed\nevidence:\n{evidence:#}\n{output}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn external_pluginval_validation_when_configured() {
    let _native_window_serial = native_window_test_guard();
    let (evidence, passed, output) = pluginval_validation();
    if evidence["status"] == "not_run" {
        eprintln!("skipping pluginval: FORGE_PLUGINVAL is not set");
        return;
    }
    assert!(
        passed,
        "pluginval failed\nevidence:\n{evidence:#}\n{output}"
    );
}

fn continuous_transport_context(sample: i64, music: f64, tempo: f64) -> ProcessContext {
    let mut context: ProcessContext = unsafe { zeroed() };
    context.state = states_and_flags_to_ffi(
        ProcessContext_::StatesAndFlags_::kPlaying
            | ProcessContext_::StatesAndFlags_::kTempoValid
            | ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid,
    );
    context.sampleRate = 48000.;
    context.projectTimeSamples = sample;
    context.projectTimeMusic = music;
    context.tempo = tempo;
    context
}

fn transport_loop_cases() -> [(&'static str, u8, f32); 3] {
    [
        ("Wobble 1/8T", 60, 1.),
        ("Copper Kite", 72, 0.5),
        ("Rain Chain", 64, 0.9),
    ]
}

fn render_transport_loop_comparison(preset: &str, key: u8, velocity: f32) -> bool {
    unsafe {
        let raw = presets::find(preset).unwrap().patch_json();
        let c = instance();
        restore_patch_on_instance(&c, &raw);
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 64);
        let on = ComWrapper::new(Events(vec![note_on(1, key as i16, velocity)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let music64 = 64. * 120. / (60. * 48000.);
        let mut first_context = continuous_transport_context(0, 0., 120.);
        let mut second_context = continuous_transport_context(64, music64, 120.);
        let mut loop_context = continuous_transport_context(0, 0., 120.);
        let (first_l, first_r) = process_with_context(&p, on.as_ptr(), 64, &mut first_context);
        let (second_l, second_r) = process_with_context(&p, null_mut(), 64, &mut second_context);
        let (loop_l, loop_r) = process_with_context(&p, null_mut(), 64, &mut loop_context);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        let plugin = (
            [first_l, second_l, loop_l].concat(),
            [first_r, second_r, loop_r].concat(),
        );

        let mut banks = RecipeBanks::default();
        let patch = banks.bind(&raw).unwrap();
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
        let events = [LiveEvent {
            sample: 1,
            gate: LiveGate::NoteOn {
                lane: 0,
                key,
                velocity,
            },
        }];
        let mut direct_l = Vec::new();
        let mut direct_r = Vec::new();
        for (base, music, with_note) in [(0, 0., true), (64, music64, false), (0, 0., false)] {
            node.set_live_transport(120., base, music);
            let positions: Vec<_> = (base..base + 64).collect();
            let mut left = vec![0.; 64];
            let mut right = vec![0.; 64];
            node.render_live(
                &positions,
                if with_note { &events } else { &[] },
                &mut left,
                &mut right,
                &mut (),
            );
            direct_l.extend(left);
            direct_r.extend(right);
        }
        stereo_bits(&plugin) == stereo_bits(&(direct_l, direct_r))
    }
}

#[test]
fn host_transport_loop_matches_shared_runtime_bit_exactly() {
    for (preset, key, velocity) in transport_loop_cases() {
        assert!(
            render_transport_loop_comparison(preset, key, velocity),
            "{preset} key {key} velocity {velocity}"
        );
    }
}

#[test]
fn plugin_half_tick_seed_survives_continuous_reanchor_blocks() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 128);

        let wide_on = ComWrapper::new(Events(vec![note_on(75, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut wide_context = continuous_transport_context(0, 0., 140.);
        let wide = process_with_context(&p, wide_on.as_ptr(), 128, &mut wide_context);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);

        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 128);
        let mut first_context = continuous_transport_context(0, 0., 140.);
        let (first_left, first_right) =
            process_with_context(&p, null_mut(), 64, &mut first_context);
        let second_on = ComWrapper::new(Events(vec![note_on(11, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let music64 = 64. * 140. / (60. * 48000.);
        let mut second_context = continuous_transport_context(64, music64, 140.);
        let (second_left, second_right) =
            process_with_context(&p, second_on.as_ptr(), 64, &mut second_context);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);

        let split = (
            [first_left, second_left].concat(),
            [first_right, second_right].concat(),
        );
        assert_eq!(stereo_bits(&split), stereo_bits(&wide));
    }
}

#[test]
fn editor_gesture_drives_rendered_osc1_pos_bit_exactly() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&component, &processor, 512);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.host_perform_edit(index, 0.62), kResultOk);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let rendered = process(&processor, on.as_ptr(), 512);
        let direct = direct_forge_automated_control(512, index, 0.62, &[]);
        assert_eq!(stereo_bits(&rendered), stereo_bits(&direct));
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(component.terminate(), kResultOk);
    }
}

#[test]
fn editor_host_queue_overrides_gesture_from_queued_point() {
    unsafe {
        static POINTS: &[(i32, f64)] = &[(0, 0.9)];
        let plugin = ComWrapper::new(Plugin::new());
        let component = plugin.to_com_ptr::<IComponent>().unwrap();
        assert_eq!(component.initialize(null_mut()), kResultOk);
        let processor = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        prepare(&component, &processor, 512);
        let index = param_index(ID_OSC1_POS).unwrap();
        assert_eq!(plugin.host_perform_edit(index, 0.2), kResultFalse);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let automation = changes(ID_OSC1_POS, POINTS);
        let rendered = process_with(&processor, on.as_ptr(), automation.as_ptr(), 512);
        let direct = direct_forge_automated_control(512, index, 0.2, POINTS);
        assert_eq!(stereo_bits(&rendered), stereo_bits(&direct));
        assert_eq!(plugin.value(index), 0.9);
        assert_eq!(processor.setProcessing(0), kResultOk);
        assert_eq!(component.setActive(0), kResultOk);
        assert_eq!(component.terminate(), kResultOk);
    }
}

#[test]
fn editor_preset_selection_uses_canonical_patch_and_prepared_handoff() {
    unsafe {
        let plugin = ComWrapper::new(Plugin::new());
        let c = plugin.to_com_ptr::<IComponent>().unwrap();
        let p = plugin.to_com_ptr::<IAudioProcessor>().unwrap();
        let edit = plugin.to_com_ptr::<IEditController>().unwrap();
        let recorder = ComWrapper::new(RecordingComponentHandler::default());
        let handler = recorder.to_com_ptr::<IComponentHandler>().unwrap();
        assert_eq!(edit.setComponentHandler(handler.as_ptr()), kResultOk);
        prepare(&c, &p, 256);
        assert_eq!(
            plugin.host_select_factory_preset("not a factory preset"),
            kInvalidArgument
        );
        assert_eq!(plugin.host_select_factory_preset("Rain Chain"), kResultOk);
        assert_eq!(
            recorder.0.borrow().as_slice(),
            &[(3, 0, RestartFlags_::kParamValuesChanged as f64)]
        );
        let patch = plugin.control.lock().unwrap().patch_json.clone();
        let json: serde_json::Value = serde_json::from_str(&patch).unwrap();
        assert_eq!(json["preset"], "Rain Chain");
        let rain = presets::ALL
            .iter()
            .position(|preset| preset.name == "Rain Chain")
            .unwrap();
        assert_eq!(plugin.value(PROGRAM), normalized_program(rain));
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let rendered = process(&p, on.as_ptr(), 256);
        assert_eq!(
            stereo_bits(&rendered),
            stereo_bits(&direct_forge_patch_at(&patch, 256, 0))
        );
        assert_eq!(edit.setComponentHandler(null_mut()), kResultOk);
        recorder.0.borrow_mut().clear();
        assert_eq!(
            plugin.host_select_factory_preset("Wobble 1/8T"),
            kResultFalse
        );
        assert!(recorder.0.borrow().is_empty());
        let wobble = presets::ALL
            .iter()
            .position(|preset| preset.name == "Wobble 1/8T")
            .unwrap();
        assert_eq!(plugin.value(PROGRAM), normalized_program(wobble));
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn host_project_position_matches_shared_transport_bit_exactly() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 512);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut context: ProcessContext = zeroed();
        context.state = states_and_flags_to_ffi(ProcessContext_::StatesAndFlags_::kPlaying);
        context.sampleRate = 48000.;
        context.projectTimeSamples = 1000;
        let plugin = process_with_context(&p, on.as_ptr(), 512, &mut context);
        assert_eq!(
            stereo_bits(&plugin),
            stereo_bits(&direct_forge_at(512, 1000))
        );
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

#[test]
fn host_musical_position_anchors_tempo_synced_modulation() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 512);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut context: ProcessContext = zeroed();
        context.state = states_and_flags_to_ffi(
            ProcessContext_::StatesAndFlags_::kPlaying
                | ProcessContext_::StatesAndFlags_::kTempoValid
                | ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid,
        );
        context.sampleRate = 48000.;
        context.projectTimeSamples = 48000;
        context.projectTimeMusic = 1.;
        context.tempo = 240.;
        let plugin = process_with_context(&p, on.as_ptr(), 512, &mut context);

        let mut banks = RecipeBanks::default();
        let patch = banks.bind(&factory_patch()).unwrap();
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
        node.set_live_transport(240., 48000, 1.);
        let positions: Vec<_> = (48000..48512).collect();
        let events = [LiveEvent {
            sample: 1,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
        }];
        let mut left = vec![0.; 512];
        let mut right = vec![0.; 512];
        node.render_live(&positions, &events, &mut left, &mut right, &mut ());
        assert_eq!(stereo_bits(&plugin), stereo_bits(&(left, right)));
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

fn fingerprint(parts: impl IntoIterator<Item = String>) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for part in parts {
        for byte in part.as_bytes().iter().copied().chain([0xff]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

fn git_text(args: &[&str]) -> String {
    std::process::Command::new("git")
        .args(args)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

fn timed_plugin_render(frames: i32) -> Duration {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, frames);
        let events = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut left = vec![0.; frames as usize];
        let mut right = vec![0.; frames as usize];
        let start = Instant::now();
        process_into(&p, events.as_ptr(), frames, &mut left, &mut right);
        let elapsed = start.elapsed();
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        elapsed
    }
}

fn performance_benchmark_presets() -> Vec<(usize, &'static str)> {
    let last = presets::ALL.len() - 1;
    let mut indices = [0, 21, 42, 64, 85, 96, 112, last]
        .into_iter()
        .map(|index| index.min(last))
        .collect::<Vec<_>>();
    indices.sort_unstable();
    indices.dedup();
    indices
        .into_iter()
        .map(|index| (index, presets::ALL[index].name))
        .collect()
}

fn measure_plugin_polyphony_block(preset_index: usize, voices: usize, frames: i32) -> Duration {
    assert!((1..=32).contains(&voices));
    unsafe {
        let c = instance();
        let ctrl = c.cast::<IEditController>().unwrap();
        assert_eq!(
            ctrl.setParamNormalized(ID_PROGRAM_CHANGE, normalized_program(preset_index)),
            kResultOk
        );
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, frames);
        let preset = &presets::ALL[preset_index];
        let [low, high] = preset.key_range;
        let center = low + (high - low) / 2;
        let chord = (0..voices)
            .map(|voice| {
                let pitch = center as i16 + (voice % 25) as i16 - 12;
                let mut event = note_on_id(1, pitch, 100 + voice as i32, 0.8);
                event.__field0.noteOn.channel = (voice / 25) as i16;
                event
            })
            .collect();
        let on = ComWrapper::new(Events(chord))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let warmup_frames = 64;
        let mut warm_left = vec![0.; warmup_frames as usize];
        let mut warm_right = vec![0.; warmup_frames as usize];
        process_into(
            &p,
            on.as_ptr(),
            warmup_frames,
            &mut warm_left,
            &mut warm_right,
        );
        let mut left = vec![0.; frames as usize];
        let mut right = vec![0.; frames as usize];
        let start = Instant::now();
        process_into(&p, null_mut(), frames, &mut left, &mut right);
        let elapsed = start.elapsed();
        assert!(left.iter().chain(&right).all(|x| x.is_finite()));
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        elapsed
    }
}

fn factory_preset_polyphony_measurements() -> Vec<serde_json::Value> {
    if build_profile() != "release" {
        return Vec::new();
    }
    let frames = 1024;
    let mut rows = Vec::new();
    for (preset_index, preset_name) in performance_benchmark_presets() {
        for voices in [1, 8, 16, 32] {
            let best = (0..3)
                .map(|_| measure_plugin_polyphony_block(preset_index, voices, frames))
                .min()
                .unwrap();
            let ns_per_sample = best.as_nanos() as f64 / f64::from(frames);
            let realtime_cpu_percent = ns_per_sample * 48000. / 1_000_000_000. * 100.;
            rows.push(serde_json::json!({
                "name": format!("factory_preset_polyphony_{preset_index:03}_{voices}v"),
                "preset_index": preset_index,
                "preset": preset_name,
                "voice_count": voices,
                "sample_rate": 48000,
                "warmup_frames": 64,
                "frames": frames,
                "build_profile": "release test harness",
                "repetitions": 3,
                "min_process_ns": best.as_nanos(),
                "ns_per_sample": ns_per_sample,
                "realtime_cpu_percent": realtime_cpu_percent,
                "realtime_cpu_percent_per_voice": realtime_cpu_percent / voices as f64,
                "interpretation": "local lower-bound release measurement through the actual VST3 ABI; useful baseline evidence but not an authoritative target-machine real-time guarantee"
            }));
        }
    }
    rows
}

fn measure_repeated_offline_export(preset_index: usize, preset_name: &str) -> serde_json::Value {
    const VOICES: usize = 8;
    const BLOCK_FRAMES: i32 = 1024;
    const EXPORT_FRAMES: i32 = 48000;
    const REPETITIONS: usize = 4;
    unsafe {
        let c = instance();
        let ctrl = c.cast::<IEditController>().unwrap();
        assert_eq!(
            ctrl.setParamNormalized(ID_PROGRAM_CHANGE, normalized_program(preset_index)),
            kResultOk
        );
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare_custom(&c, &p, BLOCK_FRAMES, 48000., ProcessModes_::kOffline);
        let preset = &presets::ALL[preset_index];
        let [low, high] = preset.key_range;
        let center = low + (high - low) / 2;
        let chord: Vec<_> = (0..VOICES)
            .map(|voice| {
                let pitch = center as i16 + (voice % 25) as i16 - 12;
                note_on_id(1, pitch, 100 + voice as i32, 0.8)
            })
            .collect();
        let on = ComWrapper::new(Events(chord))
            .to_com_ptr::<IEventList>()
            .unwrap();
        // Let preset-selection parameter smoothing settle before measuring an
        // export of the already-loaded patch. This warmup is intentionally
        // outside the export timing.
        let mut warm_left = vec![0.; BLOCK_FRAMES as usize];
        let mut warm_right = vec![0.; BLOCK_FRAMES as usize];
        process_into(
            &p,
            null_mut(),
            BLOCK_FRAMES,
            &mut warm_left,
            &mut warm_right,
        );
        let mut export_ns = Vec::new();
        let mut fingerprints = Vec::new();
        let mut left = vec![0.; EXPORT_FRAMES as usize];
        let mut right = vec![0.; EXPORT_FRAMES as usize];
        let mut cold_left = None;
        let mut cold_right = None;
        let mut cold_warm_first_difference_sample = None;
        let mut cold_warm_different_sample_count = 0usize;
        let mut cold_warm_different_samples_after_64 = 0usize;
        for repetition in 0..REPETITIONS {
            left.fill(0.);
            right.fill(0.);
            let start = Instant::now();
            let mut frame = 0usize;
            while frame < EXPORT_FRAMES as usize {
                let len = (EXPORT_FRAMES as usize - frame).min(BLOCK_FRAMES as usize);
                let mut context =
                    continuous_transport_context(frame as i64, frame as f64 / 24000., 120.);
                process_into_context(
                    &p,
                    if frame == 0 { on.as_ptr() } else { null_mut() },
                    len as i32,
                    &mut left[frame..frame + len],
                    &mut right[frame..frame + len],
                    &mut context,
                );
                frame += len;
            }
            export_ns.push(start.elapsed().as_nanos() as u64);
            fingerprints.push(stereo_fingerprint(&left, &right));
            if repetition == 0 {
                cold_left = Some(left.clone());
                cold_right = Some(right.clone());
            } else if repetition == 1
                && let (Some(cold_left), Some(cold_right)) = (&cold_left, &cold_right)
            {
                for sample in 0..EXPORT_FRAMES as usize {
                    if left[sample].to_bits() != cold_left[sample].to_bits()
                        || right[sample].to_bits() != cold_right[sample].to_bits()
                    {
                        if cold_warm_first_difference_sample.is_none() {
                            cold_warm_first_difference_sample = Some(sample);
                        }
                        cold_warm_different_sample_count += 1;
                        if sample >= 64 {
                            cold_warm_different_samples_after_64 += 1;
                        }
                    }
                }
            }
            assert_eq!(
                p.setProcessing(0),
                kResultOk,
                "repeat {repetition} reset stop"
            );
            assert_eq!(
                p.setProcessing(1),
                kResultOk,
                "repeat {repetition} reset start"
            );
        }
        let all_outputs_identical = fingerprints
            .iter()
            .all(|fingerprint| fingerprint == &fingerprints[0]);
        let warm_outputs_identical = fingerprints[1..]
            .iter()
            .all(|fingerprint| fingerprint == &fingerprints[1]);
        let warm: Vec<_> = export_ns.iter().skip(1).copied().collect();
        let warm_min_ns = warm.iter().copied().min().unwrap();
        let audio_seconds = f64::from(EXPORT_FRAMES) / 48000.;
        let x_realtime = |ns: u64| audio_seconds / (ns as f64 / 1_000_000_000.);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        serde_json::json!({
            "name": format!("factory_preset_repeated_offline_export_{preset_index:03}"),
            "preset_index": preset_index,
            "preset": preset_name,
            "voice_count": VOICES,
            "sample_rate": 48000,
            "process_mode": "offline",
            "block_frames": BLOCK_FRAMES,
            "export_frames": EXPORT_FRAMES,
            "export_seconds": audio_seconds,
            "warmup_frames_before_first_export": BLOCK_FRAMES,
            "build_profile": "release test harness",
            "repetitions": REPETITIONS,
            "export_ns": export_ns,
            "cold_first_export_ns": export_ns[0],
            "warm_repeat_export_ns": warm,
            "warm_min_export_ns": warm_min_ns,
            "cold_first_x_realtime": x_realtime(export_ns[0]),
            "warm_min_x_realtime": x_realtime(warm_min_ns),
            "output_fingerprints_fnv1a64": fingerprints,
            "all_outputs_identical": all_outputs_identical,
            "warm_repeat_outputs_identical": warm_outputs_identical,
            "cold_warm_first_difference_sample": cold_warm_first_difference_sample,
            "cold_warm_different_sample_count": cold_warm_different_sample_count,
            "cold_warm_different_samples_after_64": cold_warm_different_samples_after_64,
            "interpretation": "local lower-bound wall-time measurement of repeated one-second offline renders through the actual VST3 ABI using one instance with processing-state reset between repeats; file writing, host project management and target-machine real-time guarantees are outside this measurement. Fingerprints and cold/warm difference counters expose the canonical bounded reset transition rather than hiding it, but are evidence rows rather than a replacement for bitwise parity tests"
        })
    }
}

fn factory_preset_repeated_offline_export_measurements() -> Vec<serde_json::Value> {
    if build_profile() != "release" {
        return Vec::new();
    }
    performance_benchmark_presets()
        .into_iter()
        .map(|(preset_index, preset_name)| {
            measure_repeated_offline_export(preset_index, preset_name)
        })
        .collect()
}

fn measure_release_tail(
    preset_index: usize,
    preset_name: &str,
    force_max_release: bool,
) -> serde_json::Value {
    const BLOCK_FRAMES: i32 = 1024;
    const SCAN_SECONDS: usize = 32;
    const SAMPLE_RATE: usize = 48000;
    unsafe {
        let c = instance();
        let ctrl = c.cast::<IEditController>().unwrap();
        assert_eq!(
            ctrl.setParamNormalized(ID_PROGRAM_CHANGE, normalized_program(preset_index)),
            kResultOk
        );
        if force_max_release {
            let mut patch: serde_json::Value =
                serde_json::from_str(&presets::ALL[preset_index].patch_json()).unwrap();
            patch["set"]["env1.release"] = serde_json::json!(1.0);
            let patch = patch.to_string();
            let params = patch_parameters(&patch);
            let state = encode_session_state(&patch, params, RecipeStateClass::Exact).unwrap();
            let stream = ComWrapper::new(Stream::new());
            stream
                .bytes
                .borrow_mut()
                .extend_from_slice(state.as_bytes());
            let ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
            assert_eq!(c.setState(ptr), kResultOk);
        }
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, BLOCK_FRAMES);
        let reported_tail_samples = p.getTailSamples();
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let off = ComWrapper::new(Events(vec![note_off(0, 60)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut left = vec![0.; BLOCK_FRAMES as usize];
        let mut right = vec![0.; BLOCK_FRAMES as usize];
        // Hold the note for 47 complete blocks (slightly over one second at
        // 48 kHz) so envelope, filter and effect state are meaningfully excited
        // before the release-tail scan starts at a block boundary.
        let note_off_frame = BLOCK_FRAMES as usize * 47;
        let total_frames = note_off_frame + SCAN_SECONDS * SAMPLE_RATE;
        let mut last_nonzero_frame = None;
        let mut nonzero_channel_samples = 0usize;
        let mut nonzero_channel_samples_after_reported_tail = 0usize;
        let mut nonzero_channel_samples_after_30_seconds = 0usize;
        let mut max_abs = 0f32;
        let mut max_abs_after_reported_tail = 0f32;
        let mut max_abs_after_30_seconds = 0f32;
        let mut nonfinite = false;
        let reported_tail_end = note_off_frame + reported_tail_samples as usize;
        let thirty_second_end = note_off_frame + 30 * SAMPLE_RATE;
        let mut frame = 0usize;
        while frame < total_frames {
            let events = if frame == 0 {
                on.as_ptr()
            } else if frame == note_off_frame {
                off.as_ptr()
            } else {
                null_mut()
            };
            process_into(&p, events, BLOCK_FRAMES, &mut left, &mut right);
            for channel in [&left, &right] {
                for (offset, sample) in channel.iter().enumerate() {
                    let sample_frame = frame + offset;
                    nonfinite |= !sample.is_finite();
                    if *sample != 0. {
                        last_nonzero_frame = Some(sample_frame);
                        nonzero_channel_samples += 1;
                        max_abs = max_abs.max(sample.abs());
                        if sample_frame >= reported_tail_end {
                            nonzero_channel_samples_after_reported_tail += 1;
                            max_abs_after_reported_tail =
                                max_abs_after_reported_tail.max(sample.abs());
                        }
                        if sample_frame >= thirty_second_end {
                            nonzero_channel_samples_after_30_seconds += 1;
                            max_abs_after_30_seconds = max_abs_after_30_seconds.max(sample.abs());
                        }
                    }
                }
            }
            frame += BLOCK_FRAMES as usize;
        }
        let scan_capped = last_nonzero_frame == Some(total_frames - 1);
        assert!(!nonfinite, "{preset_name} produced non-finite tail samples");
        assert_eq!(
            nonzero_channel_samples_after_reported_tail, 0,
            "{preset_name} produced output beyond the declared host tail"
        );
        assert!(!scan_capped, "{preset_name} tail reached the scan boundary");
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        let tail_seconds = last_nonzero_frame.map_or(0., |last| {
            if last < note_off_frame {
                0.
            } else {
                (last - note_off_frame + 1) as f64 / SAMPLE_RATE as f64
            }
        });
        serde_json::json!({
            "name": if force_max_release {
                format!("canonical_max_release_tail_{preset_index:03}")
            } else {
                format!("factory_preset_release_tail_{preset_index:03}")
            },
            "preset_index": preset_index,
            "preset": preset_name,
            "patch_variant": if force_max_release { "env1.release_maximum" } else { "factory" },
            "sample_rate": SAMPLE_RATE,
            "block_frames": BLOCK_FRAMES,
            "scan_seconds": SCAN_SECONDS,
            "note_off_frame": note_off_frame,
            "reported_tail_samples": reported_tail_samples,
            "reported_tail_seconds": reported_tail_samples as f64 / SAMPLE_RATE as f64,
            "last_nonzero_frame": last_nonzero_frame,
            "measured_nonzero_tail_seconds": tail_seconds,
            "scan_capped": scan_capped,
            "nonzero_channel_samples": nonzero_channel_samples,
            "nonzero_channel_samples_after_reported_tail": nonzero_channel_samples_after_reported_tail,
            "nonzero_channel_samples_after_30_seconds": nonzero_channel_samples_after_30_seconds,
            "max_abs_whole_scan": max_abs,
            "max_abs_after_reported_tail": max_abs_after_reported_tail,
            "max_abs_after_30_seconds": max_abs_after_30_seconds,
            "interpretation": "exact-zero scan of actual VST3 output after a one-second note is released through the release-mode ABI; it characterizes the current fixed host tail report for these presets but is not a psychoacoustic audibility threshold or a canonical maximum-tail proof"
        })
    }
}

fn release_tail_measurements() -> Vec<serde_json::Value> {
    if build_profile() != "release" {
        return Vec::new();
    }
    let mut rows: Vec<_> = performance_benchmark_presets()
        .into_iter()
        .map(|(preset_index, preset_name)| measure_release_tail(preset_index, preset_name, false))
        .collect();
    rows.push(measure_release_tail(0, presets::ALL[0].name, true));
    rows
}

fn measure_factory_program_selection_pass(
    ctrl: &ComPtr<IEditController>,
    order: &[usize],
) -> (Vec<u64>, u64) {
    let total_start = Instant::now();
    let per_program_ns = order
        .iter()
        .map(|&program| {
            let start = Instant::now();
            unsafe {
                assert_eq!(
                    ctrl.setParamNormalized(ID_PROGRAM_CHANGE, normalized_program(program)),
                    kResultOk
                );
            }
            start.elapsed().as_nanos() as u64
        })
        .collect::<Vec<_>>();
    (per_program_ns, total_start.elapsed().as_nanos() as u64)
}

fn factory_program_preparation_pass_json(
    name: &str,
    order_name: &str,
    per_program_ns: Vec<u64>,
    total_ns: u64,
    rss_before: Option<u64>,
    rss_after: Option<u64>,
) -> serde_json::Value {
    let min_ns = per_program_ns.iter().copied().min().unwrap();
    let max_ns = per_program_ns.iter().copied().max().unwrap();
    serde_json::json!({
        "name": name,
        "program_count": per_program_ns.len(),
        "order": order_name,
        "sample_rate": 48000,
        "max_frames": 256,
        "build_profile": "release test harness",
        "per_program_ns": per_program_ns,
        "total_ns": total_ns,
        "min_program_ns": min_ns,
        "max_program_ns": max_ns,
        "mean_program_ns": total_ns as f64 / program_count() as f64,
        "vm_rss_before_bytes": rss_before,
        "vm_rss_after_bytes": rss_after,
        "vm_rss_delta_bytes": rss_before
            .zip(rss_after)
            .map(|(before, after)| after as i64 - before as i64),
        "interpretation": "control-thread wall-time and gross process RSS evidence for synchronous factory-program selection through the actual VST3 controller path; audio rendering, host project management and target-machine latency guarantees are outside the measurement. Recipe banks are independent per instance in the current adapter"
    })
}

fn factory_program_preparation_measurements() -> Vec<serde_json::Value> {
    if build_profile() != "release" {
        return Vec::new();
    }
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        let ctrl = c.cast::<IEditController>().unwrap();
        prepare(&c, &p, 256);
        let forward = (0..program_count()).collect::<Vec<_>>();
        let reverse = (0..program_count()).rev().collect::<Vec<_>>();

        let cold_rss_before = vm_rss_bytes();
        let (cold_per_program, cold_total) =
            measure_factory_program_selection_pass(&ctrl, &forward);
        let cold_rss_after = vm_rss_bytes();
        let warm_rss_before = vm_rss_bytes();
        let (warm_per_program, warm_total) =
            measure_factory_program_selection_pass(&ctrl, &reverse);
        let warm_rss_after = vm_rss_bytes();

        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        vec![
            factory_program_preparation_pass_json(
                "factory_program_cold_catalog_preparation",
                "forward",
                cold_per_program,
                cold_total,
                cold_rss_before,
                cold_rss_after,
            ),
            factory_program_preparation_pass_json(
                "factory_program_warm_catalog_preparation",
                "reverse",
                warm_per_program,
                warm_total,
                warm_rss_before,
                warm_rss_after,
            ),
        ]
    }
}

#[cfg(target_os = "linux")]
fn vm_rss_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
    let kb = line.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    Some(kb * 1024)
}

#[cfg(not(target_os = "linux"))]
fn vm_rss_bytes() -> Option<u64> {
    None
}

fn instance_startup_measurements() -> Vec<serde_json::Value> {
    let mut held = Vec::new();
    let mut rows = Vec::new();
    for ordinal in 0..4usize {
        let instance_ordinal = ordinal + 1;
        let rss_before = vm_rss_bytes();
        let create_start = Instant::now();
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        let create_ns = create_start.elapsed().as_nanos();
        let setup_start = Instant::now();
        prepare(&c, &p, 256);
        let setup_ns = setup_start.elapsed().as_nanos();
        let rss_after = vm_rss_bytes();
        rows.push(serde_json::json!({
            "name": format!("plugin_instance_startup_{instance_ordinal}"),
            "instance_ordinal": instance_ordinal,
            "sample_rate": 48000,
            "max_frames": 256,
            "build_profile": format!("{} test harness", build_profile()),
            "create_ns": create_ns,
            "setup_processing_activate_ns": setup_ns,
            "total_create_setup_ns": create_ns + setup_ns,
            "vm_rss_before_bytes": rss_before,
            "vm_rss_after_bytes": rss_after,
            "vm_rss_delta_bytes": rss_before
                .zip(rss_after)
                .map(|(before, after)| after as i64 - before as i64),
            "interpretation": "gross process RSS/wall-time measurement around actual VST3 instance creation and realtime setup; it includes allocator, worker-thread and test-process noise. The current adapter uses independent per-instance recipe banks and has no process-shared factory artifact catalog, so additional-instance rows are not warm shared-catalog evidence"
        }));
        held.push((c, p));
    }
    unsafe {
        for (c, p) in &held {
            assert_eq!(p.setProcessing(0), kResultOk);
            assert_eq!(c.setActive(0), kResultOk);
            assert_eq!(c.terminate(), kResultOk);
        }
    }
    rows
}

fn measure_callback_allocations(
    name: &str,
    frames: i32,
    events: Option<Vec<Event>>,
    automation: Option<ComPtr<IParameterChanges>>,
) -> serde_json::Value {
    assert!(rizz_engine::alloc_guard::is_installed());
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, frames.max(1));
        let events = events.map(|events| {
            ComWrapper::new(Events(events))
                .to_com_ptr::<IEventList>()
                .unwrap()
        });
        let mut left = vec![0.; frames.max(0) as usize];
        let mut right = vec![0.; frames.max(0) as usize];
        let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut output = bus(&mut channels);
        let mut data = ProcessData {
            numSamples: frames,
            numOutputs: if frames == 0 { 0 } else { 1 },
            outputs: if frames == 0 { null_mut() } else { &mut output },
            inputEvents: events.as_ref().map_or(null_mut(), |events| events.as_ptr()),
            inputParameterChanges: automation
                .as_ref()
                .map_or(null_mut(), |automation| automation.as_ptr()),
            symbolicSampleSize: FLOAT,
            ..zeroed()
        };
        let (result, allocation_count) =
            rizz_engine::alloc_guard::count_allocations(|| p.process(&mut data));
        assert_eq!(result, kResultOk);
        assert_eq!(
            allocation_count, 0,
            "{name} allocated in the audio callback"
        );
        assert!(left.iter().chain(&right).all(|x| x.is_finite()));
        drop(automation);
        drop(events);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        serde_json::json!({
            "name": name,
            "frames": frames,
            "sample_rate": 48000,
            "build_profile": format!("{} test harness", build_profile()),
            "allocator_calls": allocation_count,
            "passed": allocation_count == 0,
            "interpretation": "same-thread allocator-call count around one actual VST3 process callback after setup and input construction; setup, host object creation, event construction and teardown are outside the measured callback"
        })
    }
}

fn callback_allocation_measurements() -> Vec<serde_json::Value> {
    vec![
        measure_callback_allocations(
            "note_traffic_scalar_automation",
            256,
            Some(vec![note_on(1, 60, 1.), note_off(128, 60)]),
            Some(changes(
                ID_FILTER1_CUTOFF,
                &[(0, 0.2), (64, 0.9), (128, 0.4), (192, 0.8)],
            )),
        ),
        measure_callback_allocations(
            "factory_program_compatibility_queue",
            256,
            Some(vec![note_on(1, 60, 1.)]),
            Some(changes(ID_PROGRAM_CHANGE, &[(0, 80. / 127.)])),
        ),
        measure_callback_allocations(
            "sustain_and_panic_action_parameters",
            256,
            Some(vec![note_on(1, 60, 1.), note_off(192, 60)]),
            Some(changes_many(&[
                (ID_SUSTAIN, &[(1, 1.), (128, 0.)]),
                (ID_PANIC, &[(192, 1.)]),
            ])),
        ),
        measure_callback_allocations(
            "zero_frame_parameter_flush",
            0,
            None,
            Some(changes(ID_FILTER1_CUTOFF, &[(0, 0.65)])),
        ),
        measure_callback_allocations("large_block_render", 4096, None, None),
    ]
}

fn timed_direct_render(frames: i32) -> Duration {
    let mut banks = RecipeBanks::default();
    let patch = banks.bind(&factory_patch()).unwrap();
    let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
    let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
    let positions: Vec<_> = (0..i64::from(frames)).collect();
    let events = [LiveEvent {
        sample: 1,
        gate: LiveGate::NoteOn {
            lane: 0,
            key: 60,
            velocity: 1.,
        },
    }];
    let mut left = vec![0.; frames as usize];
    let mut right = vec![0.; frames as usize];
    let start = Instant::now();
    node.render_live(&positions, &events, &mut left, &mut right, &mut ());
    start.elapsed()
}

#[test]
fn machine_readable_parity_report_covers_registry_presets_and_audio() {
    let startup_measurements = instance_startup_measurements();
    let callback_allocation_measurements = callback_allocation_measurements();
    let factory_program_preparation_measurements = factory_program_preparation_measurements();
    let release_tail_measurements = release_tail_measurements();
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 512);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let plugin = process(&p, on.as_ptr(), 512);
        let direct = direct_forge(512);
        assert_eq!(
            stereo_bits(&plugin),
            stereo_bits(&direct),
            "report input parity render diverged"
        );
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }

    let source_commit = git_text(&["rev-parse", "HEAD"]);
    let dirty = git_text(&["status", "--porcelain"]) != "unknown"
        && !git_text(&["status", "--porcelain"]).is_empty();
    let registry_fingerprint = fingerprint(DESCRIPTORS.iter().map(|d| format!("{d:?}")));
    let preset_fingerprint = fingerprint(
        presets::ALL
            .iter()
            .map(|preset| format!("{}\n{}", preset.name, preset.patch_json())),
    );
    let runtime_fingerprint = fingerprint([
        source_commit.clone(),
        registry_fingerprint.clone(),
        preset_fingerprint.clone(),
        "forge-live-runtime-v1".into(),
    ]);

    let frames = 2048;
    let mut plugin_ns = Vec::new();
    let mut direct_ns = Vec::new();
    let mut deltas = Vec::new();
    for _ in 0..5 {
        let plugin = timed_plugin_render(frames).as_nanos() as f64;
        let direct = timed_direct_render(frames).as_nanos() as f64;
        plugin_ns.push(plugin);
        direct_ns.push(direct);
        deltas.push((plugin - direct) / f64::from(frames));
    }
    deltas.sort_by(f64::total_cmp);
    let adapter_delta = deltas[deltas.len() / 2];
    let plugin_min = plugin_ns.iter().copied().fold(f64::INFINITY, f64::min);
    let direct_min = direct_ns.iter().copied().fold(f64::INFINITY, f64::min);

    let mut audio_comparisons = vec![serde_json::json!({
        "name": "factory_wobble_live_note_48k",
        "preset": "Wobble 1/8T",
        "key": 60,
        "velocity": 1.0,
        "sample_rate": 48000,
        "frames": 512,
        "comparison": "bitwise stereo f32",
        "passed": true,
        "max_abs_difference": 0.0
    })];
    let historical_cases = historical_matrix_cases();
    let historical_results = render_historical_matrix_batch(&historical_cases);
    for (&(preset, key, velocity, rate), passed) in historical_cases.iter().zip(historical_results)
    {
        assert!(passed, "report historical matrix case failed: {preset}");
        audio_comparisons.push(serde_json::json!({
            "name": format!("historical_matrix_{preset}_{key}_{rate}"),
            "preset": preset,
            "key": key,
            "velocity": velocity,
            "sample_rate": rate,
            "frames": 256,
            "reference_state": "fresh_activation",
            "comparison": "bitwise stereo f32",
            "passed": passed,
            "max_abs_difference": 0.0
        }));
    }

    let matrix_cases = parity_matrix_cases();
    let matrix_results = render_matrix_batch(&matrix_cases);
    for (case_index, (&(preset, key, velocity, rate), passed)) in
        matrix_cases.iter().zip(matrix_results).enumerate()
    {
        assert!(passed, "report matrix case failed: {preset}");
        audio_comparisons.push(serde_json::json!({
            "name": format!("matrix_{preset}_{key}_{rate}"),
            "preset": preset,
            "key": key,
            "velocity": velocity,
            "sample_rate": rate,
            "frames": 256,
            "reference_state": if case_index == 0 { "fresh_activation" } else { "host_requested_live_reset_after_reactivation" },
            "comparison": "bitwise stereo f32",
            "passed": passed,
            "max_abs_difference": 0.0
        }));
    }

    let key_velocity_cases = key_velocity_matrix_cases();
    let key_velocity_results = render_historical_matrix_batch(&key_velocity_cases);
    for (&(preset, key, velocity, rate), passed) in
        key_velocity_cases.iter().zip(key_velocity_results)
    {
        assert!(passed, "report key/velocity case failed: {preset}");
        audio_comparisons.push(serde_json::json!({
            "name": format!("key_velocity_matrix_{preset}_{key}_{velocity:.1}"),
            "preset": preset,
            "key": key,
            "velocity": velocity,
            "sample_rate": rate,
            "frames": 256,
            "reference_state": "fresh_activation",
            "comparison": "bitwise stereo f32",
            "passed": passed,
            "max_abs_difference": 0.0
        }));
    }

    for (preset_index, preset) in automation_matrix_presets().into_iter().enumerate() {
        let automation_results = render_live_destination_automation_batch(preset);
        for (control, passed) in automation_results.into_iter().enumerate() {
            assert!(
                passed,
                "report automation case failed: {preset} {}",
                DESCRIPTORS[control].key
            );
            let name = if preset_index == 0 {
                format!("automation_{}", DESCRIPTORS[control].key)
            } else {
                format!(
                    "automation_{}_preset{preset_index}",
                    DESCRIPTORS[control].key
                )
            };
            audio_comparisons.push(serde_json::json!({
                "name": name,
                "preset": preset,
                "key": 60,
                "velocity": 1.0,
                "sample_rate": 48000,
                "frames": 512,
                "parameter": DESCRIPTORS[control].key,
                "parameter_host_id": format!("0x{:08x}", PARAM_IDS[control]),
                "points": [[32, 0.2], [160, 0.8], [300, 0.35]],
                "comparison": "bitwise stereo f32",
                "passed": passed,
                "max_abs_difference": 0.0
            }));
        }
    }

    let dense_cutoff_passed = render_dense_cutoff_automation_comparison();
    assert!(
        dense_cutoff_passed,
        "report dense cutoff automation case failed"
    );
    audio_comparisons.push(serde_json::json!({
        "name": "dense_cutoff_automation_17_points",
        "control": "filter1.cutoff",
        "frames": 512,
        "sample_rate": 48000,
        "automation_points": 17,
        "comparison": "bitwise stereo f32",
        "passed": dense_cutoff_passed,
        "max_abs_difference": 0.0
    }));

    let irregular_automation_passed = render_irregular_block_automation_comparison();
    assert!(
        irregular_automation_passed,
        "report irregular-block automation case failed"
    );
    audio_comparisons.push(serde_json::json!({
        "name": "irregular_block_cutoff_automation_64_32_128_32",
        "control": "filter1.cutoff",
        "frames": 256,
        "sample_rate": 48000,
        "block_frames": [64, 32, 128, 32],
        "unqueued_block": 1,
        "comparison": "bitwise stereo f32 against ForgeNode ControlHook across block boundaries",
        "passed": irregular_automation_passed,
        "max_abs_difference": 0.0
    }));

    let performance_results = render_performance_automation_batch();
    for (control, passed) in [WHEEL, PRESSURE, BEND].into_iter().zip(performance_results) {
        let key = [
            "performance.wheel",
            "performance.pressure",
            "performance.bend",
        ][match control {
            WHEEL => 0,
            PRESSURE => 1,
            _ => 2,
        }];
        assert!(passed, "report performance automation case failed: {key}");
        audio_comparisons.push(serde_json::json!({
            "name": format!("automation_{key}"),
            "preset": "Wobble 1/8T",
            "key": 60,
            "velocity": 1.0,
            "sample_rate": 48000,
            "frames": 512,
            "parameter": key,
            "parameter_host_id": format!("0x{:08x}", PARAM_IDS[control]),
            "points": [[32, 0.25], [160, 0.9], [300, 0.5]],
            "comparison": "bitwise stereo f32",
            "passed": passed,
            "max_abs_difference": 0.0
        }));
    }

    for (case_index, (preset, key, velocity)) in transport_loop_cases().into_iter().enumerate() {
        let transport_loop_passed = render_transport_loop_comparison(preset, key, velocity);
        assert!(
            transport_loop_passed,
            "report transport loop case failed: {preset}"
        );
        audio_comparisons.push(serde_json::json!({
            "name": format!("transport_loopback_{case_index}_3x64_48k"),
            "preset": preset,
            "key": key,
            "velocity": velocity,
            "sample_rate": 48000,
            "frames": 192,
            "transport": "continuous block then jump back to sample 0 / musical 0 at 120 BPM",
            "comparison": "bitwise stereo f32",
            "passed": transport_loop_passed,
            "max_abs_difference": 0.0
        }));
    }

    for (name, label, action_id, action_gate) in [
        (
            "all_notes_off_release",
            "performance.all_notes_off",
            ID_ALL_NOTES_OFF,
            LiveGate::NoteOff { lane: 0 },
        ),
        (
            "all_sound_off_panic",
            "performance.all_sound_off",
            ID_PANIC,
            LiveGate::Panic,
        ),
    ] {
        let passed = render_action_comparison(action_id, action_gate);
        assert!(passed, "report live action case failed: {name}");
        audio_comparisons.push(serde_json::json!({
            "name": format!("live_action_{name}"),
            "preset": "Wobble 1/8T",
            "key": 60,
            "velocity": 1.0,
            "sample_rate": 48000,
            "frames": 256,
            "parameter": label,
            "parameter_host_id": format!("0x{:08x}", action_id),
            "action_sample": 32,
            "comparison": "bitwise stereo f32 against canonical lane gates",
            "passed": passed,
            "max_abs_difference": 0.0
        }));
    }

    let sustain_passed = render_sustain_retrigger_comparison();
    assert!(sustain_passed, "report sustain retrigger case failed");
    audio_comparisons.push(serde_json::json!({
        "name": "live_sustain_retrigger_release_2x256_48k",
        "preset": "Wobble 1/8T",
        "key": 60,
        "sample_rate": 48000,
        "frames": 512,
        "note_ids": [1, 2],
        "sustain_release_sample": 32,
        "comparison": "bitwise stereo f32 against canonical lane gates",
        "passed": sustain_passed,
        "max_abs_difference": 0.0
    }));

    let process_mode_results = render_process_mode_batch();
    for (mode, passed) in ["realtime", "offline", "prefetch"]
        .into_iter()
        .zip(process_mode_results)
    {
        assert!(passed, "report process mode case failed: {mode}");
        audio_comparisons.push(serde_json::json!({
            "name": format!("process_mode_{mode}"),
            "preset": "Wobble 1/8T",
            "key": 60,
            "velocity": 1.0,
            "sample_rate": 48000,
            "frames": 256,
            "process_mode": mode,
            "comparison": "bitwise stereo f32",
            "passed": passed,
            "max_abs_difference": 0.0
        }));
    }

    let supported_canonical: Vec<_> = DESCRIPTORS[..7]
        .iter()
        .enumerate()
        .map(|(index, d)| {
            serde_json::json!({
                "host_id": format!("0x{:08x}", PARAM_IDS[index]),
                "key": d.key,
                "unit": d.unit,
                "status": "active",
                "binding": "canonical live matrix destination"
            })
        })
        .collect();
    let adapter_controls = [
        (ID_WHEEL, "performance.wheel", "mod wheel performance input"),
        (
            ID_PRESSURE,
            "performance.pressure",
            "channel pressure performance input",
        ),
        (ID_BEND, "performance.bend", "pitch bend performance input"),
        (ID_SUSTAIN, "performance.sustain", "sustain pedal"),
        (
            ID_ALL_NOTES_OFF,
            "performance.all_notes_off",
            "momentary all-notes-off release action",
        ),
        (
            ID_PANIC,
            "performance.all_sound_off",
            "momentary all-sound-off/panic action",
        ),
        (
            ID_PROGRAM_CHANGE,
            "programs.factory",
            "factory preset selector using control-thread prepared patch replacement",
        ),
    ];
    let supported_adapter: Vec<_> = adapter_controls
        .iter()
        .map(|(id, key, binding)| {
            serde_json::json!({
                "host_id": format!("0x{id:08x}"),
                "key": key,
                "status": "active",
                "binding": binding
            })
        })
        .collect();
    assert!(supported_adapter.iter().any(|entry| {
        entry["host_id"] == format!("0x{ID_ALL_NOTES_OFF:08x}")
            && entry["key"] == "performance.all_notes_off"
    }));
    assert!(supported_adapter.iter().any(|entry| {
        entry["host_id"] == format!("0x{ID_PANIC:08x}")
            && entry["key"] == "performance.all_sound_off"
    }));
    let unsupported: Vec<_> = DESCRIPTORS[7..]
        .iter()
        .map(|d| {
            serde_json::json!({
                "key": d.key,
                "status": "unsupported",
                "classification": "structural or patch control requiring reviewed off-thread preparation",
                "reason": "not a live matrix destination in Forge v1; exposing it as continuous host automation today would be silent"
            })
        })
        .collect();

    #[cfg(target_os = "linux")]
    let pluginval = pluginval_validation().0.clone();
    #[cfg(not(target_os = "linux"))]
    let pluginval = serde_json::json!({
        "status": "not_run",
        "classification": "filtered/not_run",
        "reason": "external pluginval harness is currently implemented for Linux only"
    });
    #[cfg(target_os = "linux")]
    let steinberg_validator = steinberg_validator_validation().0.clone();
    #[cfg(target_os = "linux")]
    let carla_discovery = carla_discovery_validation().0.clone();
    #[cfg(target_os = "linux")]
    let carla_single = carla_single_smoke().0.clone();
    #[cfg(target_os = "linux")]
    let carla_editor_input = carla_editor_input_validation().0.clone();
    #[cfg(target_os = "linux")]
    let reaper_daw = reaper_daw_smoke().0.clone();
    #[cfg(not(target_os = "linux"))]
    let steinberg_validator = serde_json::json!({
        "status": "not_run",
        "classification": "filtered/not_run",
        "reason": "external Steinberg validator harness is currently implemented for Linux only"
    });
    #[cfg(not(target_os = "linux"))]
    let carla_discovery = serde_json::json!({
        "status": "not_run",
        "classification": "filtered/not_run",
        "reason": "external Carla harness is currently implemented for Linux only"
    });
    #[cfg(not(target_os = "linux"))]
    let carla_single = serde_json::json!({
        "status": "not_run",
        "classification": "filtered/not_run",
        "reason": "external Carla harness is currently implemented for Linux only"
    });
    #[cfg(not(target_os = "linux"))]
    let carla_editor_input = serde_json::json!({
        "status": "not_run",
        "classification": "filtered/not_run",
        "reason": "interactive Carla X11 harness is currently implemented for Linux only"
    });
    #[cfg(not(target_os = "linux"))]
    let reaper_daw = serde_json::json!({
        "status": "not_run",
        "classification": "filtered/not_run",
        "reason": "external REAPER DAW harness is currently implemented for Linux only"
    });
    #[cfg(target_os = "linux")]
    let linux_compiled_coverage = serde_json::json!({
        "status": "compiled_coverage_present",
        "classification": "compiled_coverage",
        "note": "pass/fail is the enclosing cargo test result; this report does not infer execution from compilation"
    });
    #[cfg(not(target_os = "linux"))]
    let linux_compiled_coverage = serde_json::json!({
        "status": "not_run",
        "classification": "filtered/not_run",
        "reason": "Linux-only dynamic bundle/native-host harness is not compiled on this target"
    });
    let mut performance_measurements = vec![serde_json::json!({
        "name": "adapter_minus_shared_estimate",
        "sample_rate": 48000,
        "frames": frames,
        "build_profile": format!("{} test harness", build_profile()),
        "shared_forge_min_ns": direct_min,
        "plugin_min_ns": plugin_min,
        "median_adapter_minus_shared_ns_per_sample": adapter_delta,
        "interpretation": if build_profile() == "release" {
            "local release-mode measurement; useful evidence but not an authoritative target-machine release benchmark"
        } else {
            "informational only; not release performance evidence"
        }
    })];
    performance_measurements.extend(factory_preset_polyphony_measurements());
    performance_measurements.extend(factory_preset_repeated_offline_export_measurements());
    let linux_module_override = std::env::var_os("FORGE_VST3_LINUX_MODULE").is_some();
    let report = serde_json::json!({
        "schema_version": 1,
        "status": "initial_m1_evidence_incomplete_m3",
        "source_commit": source_commit,
        "working_tree_dirty": dirty,
        "plugin_version": env!("CARGO_PKG_VERSION"),
        "linux_host_module_input": {
            "override_environment_variable": "FORGE_VST3_LINUX_MODULE",
            "override_configured": linux_module_override,
            "source": if linux_module_override { "caller_supplied" } else { "cargo_build_artifact" }
        },
        "forge_runtime": {
            "implementation": "canonical rizz-dsp/rizz-engine path dependencies; no copied DSP",
            "revision": git_text(&["rev-parse", "HEAD"]),
            "fingerprint": runtime_fingerprint
        },
        "registry": {
            "count": DESCRIPTORS.len(),
            "fingerprint": registry_fingerprint,
            "supported_count": 7,
            "unsupported_count": unsupported.len()
        },
        "presets": {
            "count": presets::ALL.len(),
            "fingerprint": preset_fingerprint,
            "factory_default": "Wobble 1/8T",
            "program_list": {
                "interface": "IUnitInfo",
                "immutable": true,
                "parameter_host_id": format!("0x{ID_PROGRAM_CHANGE:08x}"),
                "selection_model": "control-thread prepared patch replacement; kCanAutomate withdrawn; queue-only processor requests are compatibility-tolerant input prepared by the bounded control worker"
            }
        },
        "parity_matrix": {
            "factory_preset_coverage": format!("{}/{}", matrix_cases.len(), presets::ALL.len()),
            "case_count": matrix_cases.len(),
            "historical_control_count": historical_cases.len(),
            "sample_rates": [44100, 48000, 88200, 96000, 192000],
            "key_selection": "deterministic midpoint of each canonical preset key_range",
            "velocity_cycle": [0.25, 0.5, 0.75, 1.0],
            "reference_model": "first activation fresh; subsequent reused-instance reactivations model the host-requested live reset",
            "focused_key_velocity": {
                "preset_count": 3,
                "keys_per_preset": "inclusive low/mid/high without duplicates",
                "velocities": [0.1, 0.5, 1.0],
                "sample_rate": 48000,
                "comparison": "bitwise stereo f32"
            },
            "live_destination_automation": {
                "count": 7,
                "preset_count": automation_matrix_presets().len(),
                "case_count": 7 * automation_matrix_presets().len(),
                "presets": automation_matrix_presets(),
                "points": [[32, 0.2], [160, 0.8], [300, 0.35]],
                "comparison": "bitwise stereo f32 against ForgeNode ControlHook"
            },
            "live_voice_actions": {
                "cases": ["all_notes_off_release", "all_sound_off_panic", "sustain_retrigger_release"],
                "comparison": "bitwise stereo f32 against canonical shared lane gates"
            },
            "performance_automation": {
                "controls": ["performance.wheel", "performance.pressure", "performance.bend"],
                "points": [[32, 0.25], [160, 0.9], [300, 0.5]],
                "comparison": "bitwise stereo f32 against ForgeNode ControlHook"
            },
            "dense_automation": {
                "control": "filter1.cutoff",
                "points": 17,
                "comparison": "bitwise stereo f32 with irregular sample offsets including block endpoints"
            },
            "irregular_block_automation": {
                "control": "filter1.cutoff",
                "block_frames": [64, 32, 128, 32],
                "comparison": "bitwise stereo f32 against ForgeNode ControlHook across block boundaries, including one unqueued block"
            },
            "transport_loop": {
                "case_count": 3,
                "presets": ["Wobble 1/8T", "Copper Kite", "Rain Chain"],
                "blocks": 3,
                "block_frames": 64,
                "comparison": "bitwise stereo f32 across continuous transport followed by loopback"
            },
            "process_modes": {
                "modes": ["realtime", "offline", "prefetch"],
                "comparison": "bitwise stereo f32 against the same fresh ForgeNode reference"
            }
        },
        "supported_parameters": {
            "canonical": supported_canonical,
            "adapter": supported_adapter
        },
        "unsupported_parameters": unsupported,
        "audio_comparisons": audio_comparisons,
        "compatibility_results": {
            "embedded_vst3_host_harness": {
                "status": "compiled_coverage_present",
                "classification": "compiled_coverage",
                "note": "pass/fail is the enclosing cargo test result; this report does not infer execution from compilation"
            },
            "actual_dynamic_shared_object": linux_compiled_coverage.clone(),
            "rizzdaw_native_vst3_host": linux_compiled_coverage,
            "independent_external_host": pluginval.clone(),
            "pluginval": pluginval,
            "steinberg_vst3_validator": steinberg_validator,
            "carla_discovery": carla_discovery,
            "carla_single_smoke": carla_single,
            "carla_editor_input": carla_editor_input,
            "reaper_daw_smoke": reaper_daw
        },
        "performance_measurements": performance_measurements,
        "startup_memory_measurements": startup_measurements,
        "callback_allocation_measurements": callback_allocation_measurements,
        "factory_program_preparation_measurements": factory_program_preparation_measurements,
        "release_tail_measurements": release_tail_measurements,
        "performance_polyphony_matrix": {
            "status": if build_profile() == "release" { "measured" } else { "not_run_in_debug" },
            "preset_selection": "deterministic catalog spread including first/middle/last entries",
            "voice_counts": [1, 8, 16, 32],
            "sample_rate": 48000,
            "warmup_frames": 64,
            "measurement_frames": 1024,
            "repetitions": 3,
            "basis": "minimum process-call wall time through the actual compiled VST3 ABI after note-on warmup"
        }
    });
    let path = current_target_dir()
        .join(parity_report_file_name_for_profile(build_profile()))
        .to_string_lossy()
        .into_owned();
    std::fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).unwrap();
    eprintln!("wrote {path}");
}

#[cfg(target_os = "linux")]
fn dynstr_add(strings: &mut Vec<u8>, value: &str) -> u32 {
    let offset = u32::try_from(strings.len()).unwrap();
    strings.extend_from_slice(value.as_bytes());
    strings.push(0);
    offset
}

#[cfg(target_os = "linux")]
fn patch_u16(data: &mut [u8], offset: usize, value: u16) {
    data[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

#[cfg(target_os = "linux")]
fn patch_u32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

#[cfg(target_os = "linux")]
fn patch_u64(data: &mut [u8], offset: usize, value: u64) {
    data[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

#[cfg(target_os = "linux")]
fn align_vec(data: &mut Vec<u8>, alignment: usize) {
    while !data.len().is_multiple_of(alignment) {
        data.push(0);
    }
}

#[cfg(target_os = "linux")]
#[allow(clippy::too_many_arguments)]
fn elf_section(
    name: u32,
    kind: u32,
    offset: usize,
    size: usize,
    link: u32,
    align: u64,
    entry_size: u64,
) -> [u8; 64] {
    let mut section = [0u8; 64];
    patch_u32(&mut section, 0, name);
    patch_u32(&mut section, 4, kind);
    patch_u64(&mut section, 24, offset as u64);
    patch_u64(&mut section, 32, size as u64);
    patch_u32(&mut section, 40, link);
    patch_u64(&mut section, 48, align);
    patch_u64(&mut section, 56, entry_size);
    section
}

#[cfg(target_os = "linux")]
fn fake_linux_module(extra_export: Option<&str>, extra_needed: Option<&str>) -> Vec<u8> {
    let mut exports = vec!["GetPluginFactory", "ModuleEntry", "ModuleExit"];
    if let Some(extra) = extra_export {
        exports.push(extra);
    }
    let mut needed = vec![
        "libc.so.6",
        "libm.so.6",
        "libgcc_s.so.1",
        "ld-linux-x86-64.so.2",
    ];
    if let Some(extra) = extra_needed {
        needed.push(extra);
    }

    let mut dynstr = vec![0];
    let export_offsets = exports
        .iter()
        .map(|name| dynstr_add(&mut dynstr, name))
        .collect::<Vec<_>>();
    let needed_offsets = needed
        .iter()
        .map(|name| dynstr_add(&mut dynstr, name))
        .collect::<Vec<_>>();

    let mut shstrtab = vec![0];
    let dynsym_name = dynstr_add(&mut shstrtab, ".dynsym");
    let dynstr_name = dynstr_add(&mut shstrtab, ".dynstr");
    let dynamic_name = dynstr_add(&mut shstrtab, ".dynamic");
    let shstrtab_name = dynstr_add(&mut shstrtab, ".shstrtab");

    let mut module = vec![0u8; 64];
    let dynsym_offset = module.len();
    module.extend_from_slice(&[0; 24]);
    for name_offset in export_offsets {
        let start = module.len();
        module.extend_from_slice(&[0; 24]);
        patch_u32(&mut module[start..], 0, name_offset);
        module[start + 4] = 0x12;
        patch_u16(&mut module[start..], 6, 1);
        patch_u64(&mut module[start..], 8, 0x1000);
    }
    let dynsym_size = module.len() - dynsym_offset;

    let dynstr_offset = module.len();
    module.extend_from_slice(&dynstr);
    let dynstr_size = dynstr.len();
    align_vec(&mut module, 8);

    let dynamic_offset = module.len();
    for name_offset in needed_offsets {
        let start = module.len();
        module.extend_from_slice(&[0; 16]);
        patch_u64(&mut module[start..], 0, 1);
        patch_u64(&mut module[start..], 8, u64::from(name_offset));
    }
    module.extend_from_slice(&[0; 16]);
    let dynamic_size = module.len() - dynamic_offset;

    let shstrtab_offset = module.len();
    module.extend_from_slice(&shstrtab);
    let shstrtab_size = shstrtab.len();
    align_vec(&mut module, 8);

    let section_offset = module.len();
    module.extend_from_slice(&[0; 64]);
    module.extend_from_slice(&elf_section(
        dynsym_name,
        11,
        dynsym_offset,
        dynsym_size,
        2,
        8,
        24,
    ));
    module.extend_from_slice(&elf_section(
        dynstr_name,
        3,
        dynstr_offset,
        dynstr_size,
        0,
        1,
        0,
    ));
    module.extend_from_slice(&elf_section(
        dynamic_name,
        6,
        dynamic_offset,
        dynamic_size,
        2,
        8,
        16,
    ));
    module.extend_from_slice(&elf_section(
        shstrtab_name,
        3,
        shstrtab_offset,
        shstrtab_size,
        0,
        1,
        0,
    ));

    module[..4].copy_from_slice(b"\x7fELF");
    module[4] = 2;
    module[5] = 1;
    module[6] = 1;
    patch_u16(&mut module, 16, 3);
    patch_u16(&mut module, 18, 0x3e);
    patch_u32(&mut module, 20, 1);
    patch_u64(&mut module, 0x28, section_offset as u64);
    patch_u16(&mut module, 0x34, 64);
    patch_u16(&mut module, 0x3a, 64);
    patch_u16(&mut module, 0x3c, 5);
    patch_u16(&mut module, 0x3e, 4);
    module
}

#[cfg(target_os = "linux")]
#[test]
fn package_output_uses_filesystem_symlink_parent_semantics() {
    let unique = format!(
        "forge-package-paths-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = std::env::temp_dir().join(unique);
    let inside = root.join("inside");
    let outside = root.join("outside");
    let target = outside.join("target");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&target).unwrap();
    std::os::unix::fs::symlink(&target, inside.join("link")).unwrap();

    let module = fake_linux_module(None, None);
    let module_path = inside.join("fake.so");
    std::fs::write(&module_path, module).unwrap();
    let report_path = inside.join("report.json");
    std::fs::write(&report_path, "{}").unwrap();
    let notices_path = inside.join("notices.md");
    std::fs::write(&notices_path, "blake3 1\nrustfft 6\nserde_json 1\nvst3 0\n").unwrap();

    let package = concat!(env!("CARGO_MANIFEST_DIR"), "/package.py");
    let output = std::process::Command::new("python3")
        .arg(package)
        .arg("--linux")
        .arg(&module_path)
        .arg("--parity-report")
        .arg(&report_path)
        .arg("--third-party-notices")
        .arg(&notices_path)
        .arg("--output")
        .arg(inside.join("link").join("..").join("out"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "package failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(outside.join("out/staging/manifest.json").is_file());
    assert!(!inside.join("out").exists());
    assert!(!target.join("out").exists());

    let victim = root.join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::write(victim.join("important"), "keep").unwrap();
    let leaf = root.join("leaf-output");
    std::os::unix::fs::symlink(&victim, &leaf).unwrap();
    let refused = std::process::Command::new("python3")
        .arg(package)
        .arg("--linux")
        .arg(&module_path)
        .arg("--parity-report")
        .arg(&report_path)
        .arg("--third-party-notices")
        .arg(&notices_path)
        .arg("--output")
        .arg(&leaf)
        .arg("--force")
        .output()
        .unwrap();
    assert!(!refused.status.success());
    assert_eq!(
        std::fs::read_to_string(victim.join("important")).unwrap(),
        "keep"
    );
    assert!(
        std::fs::symlink_metadata(&leaf)
            .unwrap()
            .file_type()
            .is_symlink()
    );

    let _ = std::fs::remove_dir_all(root);
}

#[cfg(target_os = "linux")]
#[test]
fn package_output_is_repeatable_and_uses_logical_provenance() {
    let unique = format!(
        "forge-package-repeat-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = std::env::temp_dir().join(unique);
    let input = root.join("input");
    std::fs::create_dir_all(&input).unwrap();
    let module = fake_linux_module(None, None);
    let module_path = input.join("fake.so");
    std::fs::write(&module_path, module).unwrap();
    let report_path = input.join("report.json");
    std::fs::write(&report_path, "{}").unwrap();
    let notices_path = input.join("notices.md");
    std::fs::write(&notices_path, "blake3 1\nrustfft 6\nserde_json 1\nvst3 0\n").unwrap();

    let package = concat!(env!("CARGO_MANIFEST_DIR"), "/package.py");
    let mut first = None;
    for (index, name) in ["one", "two"].into_iter().enumerate() {
        use std::os::unix::fs::PermissionsExt;
        let mut permissions = std::fs::metadata(&module_path).unwrap().permissions();
        permissions.set_mode(if index == 0 { 0o755 } else { 0o644 });
        std::fs::set_permissions(&module_path, permissions).unwrap();

        let output_root = root.join(name);
        let output = std::process::Command::new("python3")
            .arg(package)
            .arg("--linux")
            .arg(&module_path)
            .arg("--parity-report")
            .arg(&report_path)
            .arg("--third-party-notices")
            .arg(&notices_path)
            .arg("--output")
            .arg(&output_root)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "package failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let artifacts = [
            std::fs::read(output_root.join("Forge-vst3.zip")).unwrap(),
            std::fs::read(output_root.join("Forge-vst3.tar.gz")).unwrap(),
            std::fs::read(output_root.join("staging/manifest.json")).unwrap(),
            std::fs::read(
                output_root.join("staging/Forge.vst3/Contents/Resources/moduleinfo.json"),
            )
            .unwrap(),
        ];
        assert!(output_root.join("validation-evidence.json").is_file());
        if let Some(previous) = &first {
            assert_eq!(*previous, artifacts, "repeated package output differs");
        } else {
            first = Some(artifacts);
        }
    }

    let first = first.unwrap();
    let moduleinfo: serde_json::Value = serde_json::from_slice(&first[3]).unwrap();
    assert_eq!(moduleinfo["Name"], "Forge");
    assert_eq!(moduleinfo["Version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(moduleinfo["Factory Info"]["Vendor"], "RizzDAW");
    assert_eq!(moduleinfo["Factory Info"]["Flags"]["Unicode"], true);
    assert_eq!(
        moduleinfo["Classes"][0]["CID"],
        "52495A5A464F52474553594E00000001"
    );
    assert_eq!(
        moduleinfo["Classes"][0]["Version"],
        env!("CARGO_PKG_VERSION")
    );
    assert_eq!(moduleinfo["Classes"][0]["SDKVersion"], "VST 3.8.0");
    assert_eq!(
        moduleinfo["Classes"][0]["Sub Categories"],
        serde_json::json!(["Instrument", "Synth"])
    );
    assert_eq!(moduleinfo["Classes"][0]["Cardinality"], i32::MAX);
    let manifest = String::from_utf8(first[2].clone()).unwrap();
    assert!(manifest.contains("\"format_version\": 2"));
    assert!(manifest.contains("\"module_info\""));
    assert!(!manifest.contains("report_sha256"));
    assert!(!manifest.contains(root.to_string_lossy().as_ref()));
    assert!(!manifest.contains("/home/"));
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(target_os = "linux")]
#[test]
fn package_rejects_inexact_linux_dynamic_abi() {
    let unique = format!(
        "forge-package-abi-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let root = std::env::temp_dir().join(unique);
    std::fs::create_dir_all(&root).unwrap();
    let report_path = root.join("report.json");
    std::fs::write(&report_path, "{}").unwrap();
    let notices_path = root.join("notices.md");
    std::fs::write(&notices_path, "blake3 1\nrustfft 6\nserde_json 1\nvst3 0\n").unwrap();
    let package = concat!(env!("CARGO_MANIFEST_DIR"), "/package.py");

    for (name, module, expected) in [
        (
            "extra-export",
            fake_linux_module(Some("UnexpectedExport"), None),
            "dynamic exports",
        ),
        (
            "x11-dependency",
            fake_linux_module(None, Some("libX11.so.6")),
            "dynamic dependencies",
        ),
    ] {
        let input = root.join(format!("{name}.so"));
        std::fs::write(&input, module).unwrap();
        let output = std::process::Command::new("python3")
            .arg(package)
            .arg("--linux")
            .arg(&input)
            .arg("--parity-report")
            .arg(&report_path)
            .arg("--third-party-notices")
            .arg(&notices_path)
            .arg("--output")
            .arg(root.join(format!("{name}-out")))
            .output()
            .unwrap();
        assert!(!output.status.success(), "{name} unexpectedly packaged");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected), "{name} error was {stderr}");
    }

    let _ = std::fs::remove_dir_all(root);
}

fn restore_state_bytes(c: &ComPtr<IComponent>, bytes: &[u8]) -> tresult {
    unsafe {
        let ctrl = c.cast::<IEditController>().unwrap();
        let stream = ComWrapper::new(Stream::new());
        stream.bytes.borrow_mut().extend_from_slice(bytes);
        ctrl.setComponentState(stream.as_com_ref::<IBStream>().unwrap().as_ptr())
    }
}

fn save_state_bytes(c: &ComPtr<IComponent>) -> Vec<u8> {
    unsafe {
        let ctrl = c.cast::<IEditController>().unwrap();
        let stream = ComWrapper::new(Stream::new());
        assert_eq!(
            ctrl.getState(stream.as_com_ref::<IBStream>().unwrap().as_ptr()),
            kResultOk
        );
        stream.bytes.borrow().clone()
    }
}

fn terminate_instance(c: &ComPtr<IComponent>) {
    unsafe {
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
    }
}

const PORTABLE_FIXTURE_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures/portable-state");

#[derive(Clone)]
struct PositiveStateFixture {
    id: String,
    file: String,
    kind: &'static str,
    class: RecipeStateClass,
    subject_index: usize,
    subject_name: String,
    bytes: Vec<u8>,
    patch_sha256: String,
    params_sha256: String,
    references: [String; 2],
}

struct NegativeStateFixture {
    id: String,
    file: String,
    base: String,
    mutation: &'static str,
    bytes: Vec<u8>,
}

struct PortableStateCorpus {
    positive: Vec<PositiveStateFixture>,
    negative: Vec<NegativeStateFixture>,
    matrix: String,
}

fn sha256_hex(bytes: impl AsRef<[u8]>) -> String {
    let digest = Sha256::digest(bytes.as_ref());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

fn fixture_slug(name: &str) -> String {
    let mut slug = String::new();
    let mut dash = false;
    for ch in name.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch);
            dash = false;
        } else if !dash {
            slug.push('-');
            dash = true;
        }
    }
    slug.trim_matches('-').to_owned()
}

fn state_class_name(class: RecipeStateClass) -> &'static str {
    match class {
        RecipeStateClass::Exact => "exact",
        RecipeStateClass::Legacy => "legacy",
    }
}

fn positive_pair(
    kind: &'static str,
    index: usize,
    name: &str,
    patch: String,
) -> [PositiveStateFixture; 2] {
    let params = patch_parameters(&patch);
    let patch_sha256 = sha256_hex(patch.as_bytes());
    let params_sha256 = sha256_hex(serde_json::to_string(&params).unwrap());
    let references = table_references(&patch).unwrap();
    let slug = fixture_slug(name);
    [RecipeStateClass::Exact, RecipeStateClass::Legacy].map(|class| {
        let class_name = state_class_name(class);
        let id = format!("{kind}-{index:03}-{class_name}-{slug}");
        PositiveStateFixture {
            file: format!("states/{kind}s/{class_name}/{index:03}-{slug}.json"),
            bytes: encode_session_state(&patch, params, class)
                .unwrap()
                .into_bytes(),
            id,
            kind,
            class,
            subject_index: index,
            subject_name: name.to_owned(),
            patch_sha256: patch_sha256.clone(),
            params_sha256: params_sha256.clone(),
            references: references.clone(),
        }
    })
}

fn mutated_state(bytes: &[u8], mutate: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    let mut state: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    mutate(&mut state);
    serde_json::to_string(&state).unwrap().into_bytes()
}

fn push_negative(
    negative: &mut Vec<NegativeStateFixture>,
    base_id: &str,
    mutation: &'static str,
    bytes: Vec<u8>,
) {
    let sequence = negative.len();
    negative.push(NegativeStateFixture {
        id: format!("negative-{sequence:02}-{mutation}"),
        file: format!("states/negative/{sequence:02}-{mutation}.json"),
        base: base_id.to_owned(),
        mutation,
        bytes,
    });
}

fn portable_state_corpus() -> PortableStateCorpus {
    let mut positive = Vec::new();
    for (index, preset) in presets::ALL.iter().enumerate() {
        positive.extend(positive_pair(
            "preset",
            index,
            preset.name,
            preset.patch_json(),
        ));
    }
    for (index, recipe) in recipes::ALL.iter().enumerate() {
        let patch = serde_json::json!({
            "version": 1,
            "set": {
                "osc1.table": recipe.name,
                "osc1.pos": 0.5,
                "osc1.level": 0.45,
                "filter1.cutoff": 0.625,
                "filter1.resonance": 0.2,
            }
        })
        .to_string();
        positive.extend(positive_pair("recipe", index, recipe.name, patch));
    }

    let base = positive[0].clone();
    let base_id = base.id.clone();
    let mut negative = Vec::new();
    push_negative(
        &mut negative,
        &base_id,
        "wrong-recipes-type",
        mutated_state(&base.bytes, |state| {
            state["recipes"] = serde_json::json!(0);
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "missing-osc2-identity",
        mutated_state(&base.bytes, |state| {
            state
                .get_mut("recipes")
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove("osc2");
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "partial-identity-entry",
        mutated_state(&base.bytes, |state| {
            state["recipes"]["osc1"]
                .as_object_mut()
                .unwrap()
                .remove("revision");
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "zero-revision",
        mutated_state(&base.bytes, |state| {
            state["recipes"]["osc1"]["revision"] = serde_json::json!(0);
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "changed-revision",
        mutated_state(&base.bytes, |state| {
            state["recipes"]["osc1"]["revision"] = serde_json::json!(2);
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "catalog-version-mismatch",
        mutated_state(&base.bytes, |state| {
            state["recipes"]["osc1"]["catalog_version"] = serde_json::json!(2);
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "unknown-recipe",
        mutated_state(&base.bytes, |state| {
            state["recipes"]["osc1"]["name"] = serde_json::json!("No Such Table");
        }),
    );
    let mismatched = recipes::ALL
        .iter()
        .map(|recipe| recipe.name)
        .find(|name| *name != base.references[0])
        .unwrap();
    push_negative(
        &mut negative,
        &base_id,
        "patch-reference-mismatch",
        mutated_state(&base.bytes, |state| {
            state["recipes"]["osc1"]["name"] = serde_json::json!(mismatched);
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "invalid-patch-table",
        mutated_state(&base.bytes, |state| {
            state["patch"] =
                serde_json::json!(r#"{"version":1,"set":{"osc1.table":"No Such Table"}}"#);
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "duplicate-patch-control",
        mutated_state(&base.bytes, |state| {
            state["patch"] = serde_json::json!(
                r#"{"version":1,"set":{"osc1.table":"Basic","osc1.table":"Basic"}}"#
            );
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "out-of-range-param",
        mutated_state(&base.bytes, |state| {
            state["params"][0] = serde_json::json!(1.5);
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "oversized-params",
        mutated_state(&base.bytes, |state| {
            state["params"] = serde_json::json!(vec![0.5; PARAM_COUNT + 1]);
        }),
    );
    push_negative(
        &mut negative,
        &base_id,
        "missing-params",
        mutated_state(&base.bytes, |state| {
            state.as_object_mut().unwrap().remove("params");
        }),
    );
    let duplicate_revision = String::from_utf8(base.bytes.clone())
        .unwrap()
        .replacen("\"revision\":1", "\"revision\":0,\"revision\":1", 1)
        .into_bytes();
    push_negative(
        &mut negative,
        &base_id,
        "duplicate-revision-key",
        duplicate_revision,
    );
    push_negative(
        &mut negative,
        &base_id,
        "malformed-json",
        b"{not valid json".to_vec(),
    );

    let recipe_catalog: Vec<_> = recipes::ALL
        .iter()
        .enumerate()
        .map(|(index, recipe)| {
            serde_json::json!({
                "index": index,
                "name": recipe.name,
                "family": format!("{:?}", recipe.family),
                "revision": recipe.revision,
                "catalog_version": recipe.identity().catalog_version,
            })
        })
        .collect();
    let preset_catalog: Vec<_> = presets::ALL
        .iter()
        .enumerate()
        .map(|(index, preset)| {
            let patch = preset.patch_json();
            serde_json::json!({
                "index": index,
                "name": preset.name,
                "bank": preset.bank,
                "genre": preset.genre,
                "character": preset.character,
                "key_range": preset.key_range,
                "patch_sha256": sha256_hex(patch.as_bytes()),
            })
        })
        .collect();
    let positive_cases: Vec<_> = positive
        .iter()
        .map(|case| {
            serde_json::json!({
                "id": case.id,
                "file": case.file,
                "kind": case.kind,
                "state_class": state_class_name(case.class),
                "subject_index": case.subject_index,
                "subject_name": case.subject_name,
                "expected": "accept",
                "bytes": case.bytes.len(),
                "sha256": sha256_hex(&case.bytes),
                "patch_sha256": case.patch_sha256,
                "params_sha256": case.params_sha256,
                "recipe_references": case.references,
            })
        })
        .collect();
    let negative_cases: Vec<_> = negative
        .iter()
        .map(|case| {
            serde_json::json!({
                "id": case.id,
                "file": case.file,
                "kind": "negative",
                "base": case.base,
                "mutation": case.mutation,
                "expected": "reject_without_state_or_generation_mutation",
                "bytes": case.bytes.len(),
                "sha256": sha256_hex(&case.bytes),
            })
        })
        .collect();
    let cross_version_pairs: Vec<_> = positive
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let exact = &pair[0];
            let legacy = &pair[1];
            assert_eq!(exact.class, RecipeStateClass::Exact);
            assert_eq!(legacy.class, RecipeStateClass::Legacy);
            assert_eq!(exact.patch_sha256, legacy.patch_sha256);
            assert_eq!(exact.params_sha256, legacy.params_sha256);
            serde_json::json!({
                "kind": exact.kind,
                "subject_index": exact.subject_index,
                "subject_name": exact.subject_name,
                "exact": exact.id,
                "legacy": legacy.id,
                "shared_patch_sha256": exact.patch_sha256,
                "shared_params_sha256": exact.params_sha256,
            })
        })
        .collect();
    let matrix_value = serde_json::json!({
        "schema": "forge-portable-state-matrix/v1",
        "session_version": 1,
        "recipe_catalog_version": recipes::CATALOG_VERSION,
        "parameter_count": PARAM_COUNT,
        "state_contract": {
            "exact": "recipes.osc1 and recipes.osc2 must be complete immutable name/revision/catalog_version identities matching both the patch references and this catalog",
            "legacy": "the complete recipes field is absent for pre-identity compatibility; it may load but must not be rewritten as exact implicitly",
            "rejected": "malformed JSON, duplicate object keys, partial identities, unknown recipes, revision/catalog mismatches, patch-reference mismatches, invalid patches and malformed parameter representations reject before patch or generation mutation",
        },
        "counts": {
            "recipe_identities": recipes::ALL.len(),
            "presets": presets::ALL.len(),
            "positive_cases": positive.len(),
            "negative_cases": negative.len(),
            "cross_version_pairs": cross_version_pairs.len(),
        },
        "recipe_identities": recipe_catalog,
        "preset_references": preset_catalog,
        "positive_cases": positive_cases,
        "negative_cases": negative_cases,
        "cross_version_pairs": cross_version_pairs,
    });
    let mut matrix = serde_json::to_string_pretty(&matrix_value).unwrap();
    matrix.push('\n');
    PortableStateCorpus {
        positive,
        negative,
        matrix,
    }
}

fn write_or_verify_portable_state_corpus(corpus: &PortableStateCorpus) {
    let root = std::path::Path::new(PORTABLE_FIXTURE_ROOT);
    if std::env::var_os("FORGE_WRITE_PORTABLE_STATE_FIXTURES").is_some() {
        let states = root.join("states");
        if states.exists() {
            std::fs::remove_dir_all(&states).unwrap();
        }
        for case in &corpus.positive {
            let path = root.join(&case.file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, &case.bytes).unwrap();
        }
        for case in &corpus.negative {
            let path = root.join(&case.file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, &case.bytes).unwrap();
        }
        std::fs::write(root.join("matrix.json"), &corpus.matrix).unwrap();
    }

    for case in &corpus.positive {
        assert_eq!(
            std::fs::read(root.join(&case.file)).unwrap(),
            case.bytes,
            "portable state fixture bytes drifted: {}",
            case.id
        );
    }
    for case in &corpus.negative {
        assert_eq!(
            std::fs::read(root.join(&case.file)).unwrap(),
            case.bytes,
            "negative state fixture bytes drifted: {}",
            case.id
        );
    }
    assert_eq!(
        std::fs::read_to_string(root.join("matrix.json")).unwrap(),
        corpus.matrix,
        "portable-state matrix drifted; regenerate with FORGE_WRITE_PORTABLE_STATE_FIXTURES=1"
    );
}

fn existing_studio_patch_with_routes_and_pattern() -> serde_json::Value {
    let style: serde_json::Value =
        serde_json::from_str(include_str!("../../../examples/styles/dubstep/style.json")).unwrap();
    let patch = style["tracks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|track| track["role"] == "bass")
        .unwrap()["source"]["forge"]
        .clone();
    assert_eq!(patch["version"], 1);
    assert!(patch["set"]["lfo1.pattern"].is_object());
    assert_eq!(patch["route"].as_array().unwrap().len(), 3);
    patch
}

#[test]
fn studio_patch_json_round_trips_with_routes_patterns_and_stable_program() {
    let patch_value = existing_studio_patch_with_routes_and_pattern();
    let patch = patch_value.to_string();
    let program = presets::ALL
        .iter()
        .position(|preset| preset.name == "Rain Chain")
        .unwrap();
    let mut params = patch_parameters(&patch);
    params[PROGRAM] = normalized_program(program);
    let exact_state = encode_session_state(&patch, params, RecipeStateClass::Exact)
        .unwrap()
        .into_bytes();

    let c = instance();
    let edit = c.cast::<IEditController>().unwrap();
    assert_eq!(restore_state_bytes(&c, &exact_state), kResultOk);
    assert_eq!(
        unsafe { edit.getParamNormalized(ID_PROGRAM_CHANGE) },
        normalized_program(program),
        "custom Studio patch restore changed the stable program parameter"
    );
    assert_eq!(save_state_bytes(&c), exact_state);

    let decoded = decode_session_state(&save_state_bytes(&c)).unwrap();
    let decoded_patch: serde_json::Value = serde_json::from_str(&decoded.patch_json).unwrap();
    assert_eq!(decoded_patch, patch_value);
    assert_eq!(decoded.params[PROGRAM], normalized_program(program));
    let bound = RecipeBanks::default().bind(&decoded.patch_json).unwrap();
    assert!(
        bound.patterns[0].is_some(),
        "Studio rate pattern did not survive semantic binding"
    );
    assert!(
        bound.routes[..3].iter().all(Option::is_some),
        "Studio modulation routes did not survive semantic binding"
    );

    let before = save_state_bytes(&c);
    for (label, mutate) in [
        (
            "invalid rate pattern",
            Box::new(|patch: &mut serde_json::Value| {
                patch["set"]["lfo1.pattern"] = serde_json::json!(false);
            }) as Box<dyn Fn(&mut serde_json::Value)>,
        ),
        (
            "invalid modulation route",
            Box::new(|patch: &mut serde_json::Value| {
                patch["route"][1]["depth"] = serde_json::json!(-1.1);
            }),
        ),
    ] {
        let mut invalid_patch = patch_value.clone();
        mutate(&mut invalid_patch);
        let invalid_patch = invalid_patch.to_string();
        let invalid_state = serde_json::json!({
            "version":1,
            "patch":invalid_patch,
            "params":params
        })
        .to_string()
        .into_bytes();
        assert_eq!(
            restore_state_bytes(&c, &invalid_state),
            kResultFalse,
            "{label} was accepted"
        );
        assert_eq!(save_state_bytes(&c), before, "{label} mutated state");
        assert_eq!(
            unsafe { edit.getParamNormalized(ID_PROGRAM_CHANGE) },
            normalized_program(program),
            "{label} changed the stable program parameter"
        );
    }
    terminate_instance(&c);
}

#[test]
fn portable_state_fixture_matrix_matches_live_behavior() {
    let corpus = portable_state_corpus();
    write_or_verify_portable_state_corpus(&corpus);
    assert_eq!(
        corpus.positive.len(),
        2 * (presets::ALL.len() + recipes::ALL.len())
    );
    assert_eq!(presets::ALL.len(), 128);
    assert_eq!(recipes::ALL.len(), 48);
    assert_eq!(corpus.negative.len(), 15);

    for case in &corpus.positive {
        let decoded = decode_session_state(&case.bytes).unwrap_or_else(|_| panic!("{}", case.id));
        assert_eq!(decoded.recipe_state, case.class, "{}", case.id);
        assert_eq!(
            sha256_hex(decoded.patch_json.as_bytes()),
            case.patch_sha256,
            "{}",
            case.id
        );
        assert_eq!(
            sha256_hex(serde_json::to_string(&decoded.params).unwrap()),
            case.params_sha256,
            "{}",
            case.id
        );
        assert_eq!(
            table_references(&decoded.patch_json).unwrap(),
            case.references,
            "{}",
            case.id
        );
    }

    let c = instance();
    for case in &corpus.positive {
        assert_eq!(
            restore_state_bytes(&c, &case.bytes),
            kResultOk,
            "positive fixture rejected: {}",
            case.id
        );
        assert_eq!(
            save_state_bytes(&c),
            case.bytes,
            "positive fixture did not round-trip byte-exactly: {}",
            case.id
        );
    }
    terminate_instance(&c);

    let tested = instance();
    let reference = instance();
    let tested_processor = tested.cast::<IAudioProcessor>().unwrap();
    let reference_processor = reference.cast::<IAudioProcessor>().unwrap();
    for component in [&tested, &reference] {
        assert_eq!(
            restore_state_bytes(component, &corpus.positive[0].bytes),
            kResultOk
        );
    }
    prepare(&tested, &tested_processor, 256);
    prepare(&reference, &reference_processor, 256);
    let before = save_state_bytes(&tested);
    for case in &corpus.negative {
        assert_eq!(
            restore_state_bytes(&tested, &case.bytes),
            kResultFalse,
            "negative fixture accepted: {}",
            case.id
        );
        assert_eq!(
            save_state_bytes(&tested),
            before,
            "negative fixture mutated serialized state: {}",
            case.id
        );
    }

    let tested_events = ComWrapper::new(Events(vec![note_on(1, 60, 0.8)]))
        .to_com_ptr::<IEventList>()
        .unwrap();
    let reference_events = ComWrapper::new(Events(vec![note_on(1, 60, 0.8)]))
        .to_com_ptr::<IEventList>()
        .unwrap();
    let tested_audio = process(&tested_processor, tested_events.as_ptr(), 256);
    let reference_audio = process(&reference_processor, reference_events.as_ptr(), 256);
    assert_eq!(
        stereo_bits(&tested_audio),
        stereo_bits(&reference_audio),
        "negative fixtures changed the active render generation"
    );
    drop(tested_events);
    drop(reference_events);
    terminate_instance(&tested);
    terminate_instance(&reference);
}

#[test]
fn state_envelope_classification_is_explicit() {
    let patch = factory_patch();
    let cases: Vec<(&str, serde_json::Value, tresult)> = vec![
        (
            "whole params field absent is invalid",
            serde_json::json!({"version": 1, "patch": patch}),
            kResultFalse,
        ),
        (
            "params wrong type is malformed",
            serde_json::json!({"version": 1, "patch": patch, "params": 0.5}),
            kResultFalse,
        ),
        (
            "short params array is legacy partial state",
            serde_json::json!({"version": 1, "patch": patch, "params": [0.25]}),
            kResultOk,
        ),
        (
            "nonnumeric params member is malformed",
            serde_json::json!({"version": 1, "patch": patch, "params": ["0.25"]}),
            kResultFalse,
        ),
        (
            "out-of-range params member is malformed",
            serde_json::json!({"version": 1, "patch": patch, "params": [1.5]}),
            kResultFalse,
        ),
        (
            "oversized params array is malformed",
            serde_json::json!({
                "version": 1,
                "patch": patch,
                "params": vec![0.5; PARAM_COUNT + 1],
            }),
            kResultFalse,
        ),
        (
            "whole patch field absent is invalid",
            serde_json::json!({"version": 1, "params": [0.5]}),
            kResultFalse,
        ),
    ];
    for (label, state, expected) in cases {
        let c = instance();
        let bytes = serde_json::to_vec(&state).unwrap();
        assert_eq!(restore_state_bytes(&c, &bytes), expected, "{label}");
        terminate_instance(&c);
    }
}

#[test]
fn recipe_identity_state_round_trip_and_legacy_preservation_are_explicit() {
    let c = instance();
    let saved = save_state_bytes(&c);
    let state: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    let recipes = state.get("recipes").and_then(|v| v.as_object()).unwrap();
    let references = table_references(&factory_patch()).unwrap();
    assert_eq!(recipes.len(), 2);
    for (slot, expected_name) in [("osc1", &references[0]), ("osc2", &references[1])] {
        let entry = recipes.get(slot).and_then(|v| v.as_object()).unwrap();
        let identity = recipes::identity(expected_name).unwrap();
        assert_eq!(
            entry.get("name").and_then(|v| v.as_str()),
            Some(identity.name)
        );
        assert_eq!(
            entry.get("revision").and_then(|v| v.as_u64()),
            Some(u64::from(identity.revision))
        );
        assert_eq!(
            entry.get("catalog_version").and_then(|v| v.as_u64()),
            Some(u64::from(identity.catalog_version))
        );
    }
    assert_eq!(restore_state_bytes(&c, &saved), kResultOk);

    // Whole recipe-field absence is legacy state. It loads, but saving must
    // not silently rewrite it into exact revision identity.
    let legacy = serde_json::to_vec(&serde_json::json!({
        "version": 1,
        "patch": factory_patch(),
        "params": [0.5],
    }))
    .unwrap();
    assert_eq!(restore_state_bytes(&c, &legacy), kResultOk);
    let rewritten: serde_json::Value = serde_json::from_slice(&save_state_bytes(&c)).unwrap();
    assert!(rewritten.get("recipes").is_none());
    terminate_instance(&c);
}

#[test]
fn recipe_identity_malformed_unknown_and_mismatch_restore_rejects_without_mutation() {
    let c = instance();
    let before = save_state_bytes(&c);
    let exact: serde_json::Value = serde_json::from_slice(&before).unwrap();
    let patch = exact.get("patch").and_then(|v| v.as_str()).unwrap();
    let recipes = exact.get("recipes").unwrap().clone();
    let valid_entry = recipes.get("osc1").unwrap().clone();
    let wrong_revision = {
        let mut entry = valid_entry.clone();
        entry["revision"] = serde_json::json!(2);
        entry
    };
    let zero_revision = {
        let mut entry = valid_entry.clone();
        entry["revision"] = serde_json::json!(0);
        entry
    };
    let wrong_catalog = {
        let mut entry = valid_entry.clone();
        entry["catalog_version"] = serde_json::json!(2);
        entry
    };
    let unknown_recipe = {
        let mut entry = valid_entry.clone();
        entry["name"] = serde_json::json!("No Such Table");
        entry
    };
    let mismatched_name = {
        let mut entry = valid_entry.clone();
        let other = recipes::ALL
            .iter()
            .find(|recipe| Some(recipe.name) != entry.get("name").and_then(|v| v.as_str()))
            .unwrap();
        entry["name"] = serde_json::json!(other.name);
        entry
    };
    let partial_entry = {
        let mut entry = valid_entry.clone();
        entry.as_object_mut().unwrap().remove("revision");
        entry
    };
    let cases: Vec<(&str, serde_json::Value)> = vec![
        (
            "wrong recipes type",
            serde_json::json!({"version":1,"patch":patch,"params":[0.5],"recipes":0}),
        ),
        (
            "missing osc2 identity",
            serde_json::json!({"version":1,"patch":patch,"params":[0.5],"recipes":{"osc1":valid_entry}}),
        ),
        (
            "partial identity entry",
            serde_json::json!({"version":1,"patch":patch,"params":[0.5],"recipes":{"osc1":partial_entry,"osc2":recipes["osc2"]}}),
        ),
        (
            "zero revision",
            serde_json::json!({"version":1,"patch":patch,"params":[0.5],"recipes":{"osc1":zero_revision,"osc2":recipes["osc2"]}}),
        ),
        (
            "changed revision",
            serde_json::json!({"version":1,"patch":patch,"params":[0.5],"recipes":{"osc1":wrong_revision,"osc2":recipes["osc2"]}}),
        ),
        (
            "catalog version mismatch",
            serde_json::json!({"version":1,"patch":patch,"params":[0.5],"recipes":{"osc1":wrong_catalog,"osc2":recipes["osc2"]}}),
        ),
        (
            "unknown recipe",
            serde_json::json!({"version":1,"patch":patch,"params":[0.5],"recipes":{"osc1":unknown_recipe,"osc2":recipes["osc2"]}}),
        ),
        (
            "name mismatches patch reference",
            serde_json::json!({"version":1,"patch":patch,"params":[0.5],"recipes":{"osc1":mismatched_name,"osc2":recipes["osc2"]}}),
        ),
    ];
    for (label, state) in cases {
        assert_eq!(
            restore_state_bytes(&c, &serde_json::to_vec(&state).unwrap()),
            kResultFalse,
            "{label}"
        );
        assert_eq!(save_state_bytes(&c), before, "{label} mutated state");
    }

    // Duplicate object keys are ambiguous even when serde_json's lossy map
    // representation would keep the last, apparently valid revision.
    let duplicate_revision = String::from_utf8(before.clone()).unwrap().replacen(
        "\"revision\":1",
        "\"revision\":0,\"revision\":1",
        1,
    );
    assert_ne!(duplicate_revision.as_bytes(), before);
    assert_eq!(
        restore_state_bytes(&c, duplicate_revision.as_bytes()),
        kResultFalse,
        "conflicting duplicate revision keys"
    );
    assert_eq!(
        save_state_bytes(&c),
        before,
        "duplicate-key rejection mutated state"
    );
    terminate_instance(&c);
}

#[test]
fn invalid_patch_restore_preserves_state_and_rendered_audio_bit_exactly() {
    unsafe {
        let tested = instance();
        let reference = instance();
        let tested_processor = tested.cast::<IAudioProcessor>().unwrap();
        let reference_processor = reference.cast::<IAudioProcessor>().unwrap();
        for c in [&tested, &reference] {
            let ctrl = c.cast::<IEditController>().unwrap();
            assert_eq!(ctrl.setParamNormalized(ID_FILTER1_CUTOFF, 0.25), kResultOk);
        }
        prepare(&tested, &tested_processor, 256);
        prepare(&reference, &reference_processor, 256);
        let before = save_state_bytes(&tested);

        let invalid_patch = r#"{"version":1,"set":{"osc1.table":"No Such Table"}}"#;
        let invalid = serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "patch": invalid_patch,
            "params": [0.25],
        }))
        .unwrap();
        assert_eq!(restore_state_bytes(&tested, &invalid), kResultFalse);
        assert_eq!(
            save_state_bytes(&tested),
            before,
            "rejected patch mutated controller/session state"
        );

        let tested_events = ComWrapper::new(Events(vec![note_on(1, 60, 0.8)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let reference_events = ComWrapper::new(Events(vec![note_on(1, 60, 0.8)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let tested_audio = process(&tested_processor, tested_events.as_ptr(), 256);
        let reference_audio = process(&reference_processor, reference_events.as_ptr(), 256);
        assert_eq!(
            stereo_bits(&tested_audio),
            stereo_bits(&reference_audio),
            "rejected patch changed the active render generation"
        );
        drop(tested_events);
        drop(reference_events);
        terminate_instance(&tested);
        terminate_instance(&reference);
    }
}

#[test]
fn omitted_default_tables_and_both_oscillators_restore_bit_exactly() {
    let mut omitted: serde_json::Value = serde_json::from_str(&factory_patch()).unwrap();
    let set = omitted.get_mut("set").unwrap().as_object_mut().unwrap();
    set.remove("osc1.table");
    set.remove("osc2.table");
    set.insert("osc1.level".into(), serde_json::json!(0.8));
    set.insert("osc2.level".into(), serde_json::json!(0.5));
    set.insert("osc1.pos".into(), serde_json::json!(0.25));
    set.insert("osc2.pos".into(), serde_json::json!(0.75));

    let mut explicit = omitted.clone();
    let set = explicit.get_mut("set").unwrap().as_object_mut().unwrap();
    set.insert("osc1.table".into(), serde_json::json!("Basic"));
    set.insert("osc2.table".into(), serde_json::json!("Basic"));

    let omitted_instance = instance();
    let explicit_instance = instance();
    let omitted_processor = omitted_instance.cast::<IAudioProcessor>().unwrap();
    let explicit_processor = explicit_instance.cast::<IAudioProcessor>().unwrap();
    restore_patch_on_instance(&omitted_instance, &omitted.to_string());
    restore_patch_on_instance(&explicit_instance, &explicit.to_string());
    prepare(&omitted_instance, &omitted_processor, 256);
    prepare(&explicit_instance, &explicit_processor, 256);
    let omitted_events = ComWrapper::new(Events(vec![note_on(1, 64, 0.7)]))
        .to_com_ptr::<IEventList>()
        .unwrap();
    let explicit_events = ComWrapper::new(Events(vec![note_on(1, 64, 0.7)]))
        .to_com_ptr::<IEventList>()
        .unwrap();
    let omitted_audio = process(&omitted_processor, omitted_events.as_ptr(), 256);
    let explicit_audio = process(&explicit_processor, explicit_events.as_ptr(), 256);
    assert_eq!(
        stereo_bits(&omitted_audio),
        stereo_bits(&explicit_audio),
        "implicit Basic oscillator defaults differed from explicit Basic"
    );
    assert!(
        omitted_audio
            .0
            .iter()
            .chain(&omitted_audio.1)
            .any(|x| x.abs() > 0.001),
        "both-oscillator patch rendered silence"
    );
    drop(omitted_events);
    drop(explicit_events);
    terminate_instance(&omitted_instance);
    terminate_instance(&explicit_instance);
}

#[test]
fn factory_expanded_references_cover_both_oscillators_and_resolve() {
    use std::collections::BTreeSet;
    let mut osc1 = BTreeSet::new();
    let mut osc2 = BTreeSet::new();
    let mut implicit_basic = 0;
    for preset in presets::ALL {
        let patch: serde_json::Value = serde_json::from_str(&preset.patch_json()).unwrap();
        let set = patch.get("set").and_then(|v| v.as_object()).unwrap();
        for (key, names) in [("osc1.table", &mut osc1), ("osc2.table", &mut osc2)] {
            if let Some(name) = set.get(key).and_then(|v| v.as_str()) {
                assert!(
                    rizz_dsp::forge::recipes::find(name).is_some(),
                    "{} references unknown table {name}",
                    preset.name
                );
                names.insert(name.to_owned());
            } else {
                implicit_basic += 1;
            }
        }
    }
    assert_eq!(presets::ALL.len(), 128);
    assert!(!osc1.is_empty());
    assert!(
        !osc2.is_empty(),
        "factory expansion never exercises osc2.table"
    );
    assert!(
        implicit_basic > 0,
        "factory expansion never exercises omitted implicit Basic"
    );
}

fn adapter_on(sample: u32, pitch: u8, note_id: i32, velocity: f32) -> AdapterEvent {
    AdapterEvent::NoteOn {
        sample,
        channel: 0,
        pitch,
        note_id,
        velocity,
    }
}

fn adapter_on_channel(
    sample: u32,
    channel: u8,
    pitch: u8,
    note_id: i32,
    velocity: f32,
) -> AdapterEvent {
    AdapterEvent::NoteOn {
        sample,
        channel,
        pitch,
        note_id,
        velocity,
    }
}

fn adapter_off(sample: u32, pitch: u8, note_id: i32) -> AdapterEvent {
    AdapterEvent::NoteOff {
        sample,
        channel: 0,
        pitch,
        note_id,
    }
}

fn adapter_off_channel(sample: u32, channel: u8, pitch: u8, note_id: i32) -> AdapterEvent {
    AdapterEvent::NoteOff {
        sample,
        channel,
        pitch,
        note_id,
    }
}

fn lane_trace(events: Vec<AdapterEvent>) -> (Vec<LiveEvent>, RenderState) {
    let mut render = RenderState::new();
    render.adapter_events = events;
    render.merge_and_convert(512);
    (render.live_events.clone(), render)
}

#[test]
fn golden_lane_trace_overlaps_positive_ids_without_unknown_fallback() {
    let (trace, _) = lane_trace(vec![
        adapter_on(1, 60, 10, 0.5),
        adapter_on(2, 60, 11, 0.7),
        adapter_off(3, 60, 99),
        adapter_off(4, 60, 10),
        adapter_on(5, 60, -1, 0.9),
        adapter_off(6, 60, -1),
        adapter_off(7, 60, 11),
    ]);
    assert_eq!(
        trace,
        vec![
            LiveEvent {
                sample: 1,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 0.5,
                },
            },
            LiveEvent {
                sample: 2,
                gate: LiveGate::NoteOn {
                    lane: 1,
                    key: 60,
                    velocity: 0.7,
                },
            },
            LiveEvent {
                sample: 4,
                gate: LiveGate::NoteOff { lane: 0 },
            },
            LiveEvent {
                sample: 5,
                gate: LiveGate::NoteOff { lane: 1 },
            },
            LiveEvent {
                sample: 5,
                gate: LiveGate::NoteOn {
                    lane: 1,
                    key: 60,
                    velocity: 0.9,
                },
            },
            LiveEvent {
                sample: 6,
                gate: LiveGate::NoteOff { lane: 1 },
            },
        ],
        "positive unknown note IDs must be ignored; negative IDs use the current same-key lane"
    );
}

#[test]
fn golden_lane_trace_wildcard_note_id_uses_current_same_key_lane() {
    let (trace, _) = lane_trace(vec![adapter_on(1, 61, -1, 0.6), adapter_off(2, 61, -1)]);
    assert_eq!(
        trace,
        vec![
            LiveEvent {
                sample: 1,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 61,
                    velocity: 0.6,
                },
            },
            LiveEvent {
                sample: 2,
                gate: LiveGate::NoteOff { lane: 0 },
            },
        ]
    );
}

#[test]
fn golden_lane_trace_choke_retires_oldest_lane_once() {
    let mut events = Vec::new();
    for lane in 0..32u8 {
        events.push(adapter_on(0, 32 + lane, i32::from(lane) + 1, 0.5));
    }
    events.push(adapter_on(1, 64, 100, 0.9));
    let (trace, render) = lane_trace(events);
    assert_eq!(trace.len(), 34);
    let retirements = trace
        .iter()
        .filter(|event| matches!(event.gate, LiveGate::NoteOff { .. }))
        .count();
    assert_eq!(retirements, 1, "choke must emit exactly one retirement");
    assert_eq!(
        trace[32..],
        [
            LiveEvent {
                sample: 1,
                gate: LiveGate::NoteOff { lane: 0 },
            },
            LiveEvent {
                sample: 1,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 64,
                    velocity: 0.9,
                },
            },
        ]
    );
    assert_eq!(render.lanes.lane_key[0], 64);
}

#[test]
fn golden_lane_trace_released_note_id_reuse_preserves_pedal_tail() {
    for (old, new) in [(3, 4), (-1, -1), (3, 3)] {
        let (trace, _) = lane_trace(vec![
            AdapterEvent::Sustain {
                sample: 1,
                on: true,
            },
            adapter_on(2, 60, old, 0.6),
            adapter_off(3, 60, old),
            adapter_on(4, 60, new, 0.8),
            AdapterEvent::Sustain {
                sample: 20,
                on: false,
            },
            adapter_off(24, 60, new),
        ]);
        assert_eq!(
            trace,
            vec![
                LiveEvent {
                    sample: 2,
                    gate: LiveGate::NoteOn {
                        lane: 0,
                        key: 60,
                        velocity: 0.6,
                    },
                },
                LiveEvent {
                    sample: 4,
                    gate: LiveGate::NoteOn {
                        lane: 1,
                        key: 60,
                        velocity: 0.8,
                    },
                },
                LiveEvent {
                    sample: 20,
                    gate: LiveGate::NoteOff { lane: 0 },
                },
                LiveEvent {
                    sample: 24,
                    gate: LiveGate::NoteOff { lane: 1 },
                },
            ],
            "released explicit ID reuse must not steal the pedal tail for IDs {old}/{new}"
        );
    }
}

#[test]
fn golden_lane_trace_released_id_reuse_keeps_channel_overlap_and_held_id_distinct() {
    let (trace, _) = lane_trace(vec![
        AdapterEvent::Sustain {
            sample: 1,
            on: true,
        },
        adapter_on_channel(2, 0, 60, 3, 0.6),
        adapter_off_channel(3, 0, 60, 3),
        adapter_on_channel(4, 0, 60, 3, 0.8),
        adapter_on_channel(6, 1, 60, 4, 0.7),
        AdapterEvent::Sustain {
            sample: 20,
            on: false,
        },
        adapter_off_channel(24, 0, 60, 3),
        adapter_off_channel(26, 1, 60, 4),
        adapter_off_channel(29, 0, 60, 4),
    ]);
    assert_eq!(
        trace,
        vec![
            LiveEvent {
                sample: 2,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 0.6,
                },
            },
            LiveEvent {
                sample: 4,
                gate: LiveGate::NoteOn {
                    lane: 1,
                    key: 60,
                    velocity: 0.8,
                },
            },
            LiveEvent {
                sample: 6,
                gate: LiveGate::NoteOn {
                    lane: 2,
                    key: 60,
                    velocity: 0.7,
                },
            },
            LiveEvent {
                sample: 20,
                gate: LiveGate::NoteOff { lane: 0 },
            },
            LiveEvent {
                sample: 24,
                gate: LiveGate::NoteOff { lane: 1 },
            },
            LiveEvent {
                sample: 26,
                gate: LiveGate::NoteOff { lane: 2 },
            },
        ],
        "channel overlap must remain independent and a mismatched-channel note-off must be ignored"
    );

    let (held, _) = lane_trace(vec![
        adapter_on(1, 60, 7, 0.6),
        adapter_on(2, 60, 7, 0.8),
        adapter_off(3, 60, 7),
    ]);
    assert_eq!(
        held,
        vec![
            LiveEvent {
                sample: 1,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 0.6,
                },
            },
            LiveEvent {
                sample: 2,
                gate: LiveGate::NoteOff { lane: 0 },
            },
            LiveEvent {
                sample: 2,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 0.8,
                },
            },
            LiveEvent {
                sample: 3,
                gate: LiveGate::NoteOff { lane: 0 },
            },
        ],
        "retriggering a still-held explicit ID must keep the pre-existing same-lane behavior"
    );
}

#[test]
fn golden_lane_trace_sustain_release_is_deferred_and_retrigger_uses_new_lane() {
    let (trace, _) = lane_trace(vec![
        AdapterEvent::Sustain {
            sample: 1,
            on: true,
        },
        adapter_on(2, 60, 1, 0.6),
        adapter_off(3, 60, 1),
        adapter_on(4, 60, 2, 0.8),
        AdapterEvent::Sustain {
            sample: 5,
            on: false,
        },
        adapter_off(6, 60, 2),
    ]);
    assert_eq!(
        trace,
        vec![
            LiveEvent {
                sample: 2,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 0.6,
                },
            },
            LiveEvent {
                sample: 4,
                gate: LiveGate::NoteOn {
                    lane: 1,
                    key: 60,
                    velocity: 0.8,
                },
            },
            LiveEvent {
                sample: 5,
                gate: LiveGate::NoteOff { lane: 0 },
            },
            LiveEvent {
                sample: 6,
                gate: LiveGate::NoteOff { lane: 1 },
            },
        ]
    );
}

#[test]
fn golden_same_offset_control_events_precede_host_events() {
    let mut render = RenderState::new();
    render.automation.initial[SUSTAIN] = 1.0;
    render.adapter_events = vec![adapter_on(2, 60, 1, 0.6), adapter_off(3, 60, 1)];
    render.merge_and_convert(512);
    assert_eq!(
        render.live_events,
        vec![LiveEvent {
            sample: 2,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 0.6,
            },
        }]
    );

    render.adapter_events.clear();
    render.adapter_events.push(adapter_on(4, 60, 2, 0.8));
    render.automation = AutomationBlock::new();
    render.automation.initial[SUSTAIN] = 1.0;
    render.automation.push(SUSTAIN, 4, 0.0, 512);
    render.merge_and_convert(512);
    assert_eq!(
        render.live_events,
        vec![
            LiveEvent {
                sample: 4,
                gate: LiveGate::NoteOff { lane: 0 },
            },
            LiveEvent {
                sample: 4,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 0.8,
                },
            },
        ],
        "same-offset sustain release retires the lane before the host note-on allocates"
    );
}

#[test]
fn golden_same_offset_parameter_points_use_queue_order_and_piecewise_linear_segments() {
    let mut automation = AutomationBlock::new();
    automation.initial[0] = 0.2;
    automation.push(0, 10, 0.8, 512);
    automation.push(0, 10, 0.4, 512);
    automation.push(0, 20, 1.0, 512);

    assert!((automation.value_at(0, 9) - (0.2 + 0.6 * 10. / 11.)).abs() < 1e-12);
    assert_eq!(automation.value_at(0, 10), 0.4);
    assert!((automation.value_at(0, 15) - 0.7).abs() < 1e-12);
    assert_eq!(automation.value_at(0, 20), 1.0);
    assert_eq!(automation.value_at(0, 21), 1.0);
}

#[test]
fn transport_flags_are_block_scoped_and_apply_only_when_valid() {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 64);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();

        let mut first_context = continuous_transport_context(0, 0., 120.);
        first_context.state = states_and_flags_to_ffi(ProcessContext_::StatesAndFlags_::kPlaying);
        let first = process_with_context(&p, on.as_ptr(), 64, &mut first_context);

        let music64 = 64. * 120. / (60. * 48000.);
        let mut second_context = continuous_transport_context(64, music64, 140.);
        second_context.state = states_and_flags_to_ffi(
            ProcessContext_::StatesAndFlags_::kPlaying
                | ProcessContext_::StatesAndFlags_::kTempoValid,
        );
        let second = process_with_context(&p, null_mut(), 64, &mut second_context);

        let music128 = music64 + 64. * 140. / (60. * 48000.);
        let mut third_context = continuous_transport_context(128, music128, 140.);
        let third = process_with_context(&p, null_mut(), 64, &mut third_context);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        let plugin = (
            [first.0, second.0, third.0].concat(),
            [first.1, second.1, third.1].concat(),
        );

        let mut banks = RecipeBanks::default();
        let patch = banks.bind(&factory_patch()).unwrap();
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
        let events = [LiveEvent {
            sample: 1,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
        }];
        let mut direct_left = Vec::new();
        let mut direct_right = Vec::new();
        for (start, transport) in [
            (0, None),
            (64, Some((140., None))),
            (128, Some((140., Some(music128)))),
        ] {
            if let Some((tempo, music)) = transport {
                if let Some(music) = music {
                    node.set_live_transport(tempo, start, music);
                } else {
                    node.set_live_tempo(tempo);
                }
            }
            let positions: Vec<_> = (start..start + 64).collect();
            let mut left = vec![0.; 64];
            let mut right = vec![0.; 64];
            let events: &[LiveEvent] = if start == 0 { &events } else { &[] };
            node.render_live(&positions, events, &mut left, &mut right, &mut ());
            direct_left.extend(left);
            direct_right.extend(right);
        }
        assert_eq!(
            stereo_bits(&plugin),
            stereo_bits(&(direct_left, direct_right)),
            "VST3 transport flags are block-scoped; absent music/tempo validity must not be inferred"
        );
    }
}

fn clock_probe_patch() -> String {
    let mut json: serde_json::Value = serde_json::from_str(&factory_patch()).unwrap();
    let set = json["set"].as_object_mut().unwrap();
    set.insert("lfo1.global".into(), serde_json::json!(false));
    set.insert("lfo1.origin".into(), serde_json::json!("note"));
    set.insert("lfo1.shape".into(), serde_json::json!("square"));
    set.insert("lfo1.sync".into(), serde_json::json!("1/4"));
    serde_json::to_string(&json).unwrap()
}

#[derive(Clone, Copy)]
struct ClockStep {
    sample: i64,
    music: Option<f64>,
    playing: bool,
}

fn clock_music(sample: i64, tempo: f64) -> f64 {
    sample as f64 * tempo / (60. * 48000.)
}

fn clock_step(sample: i64, music: Option<f64>, playing: bool) -> ClockStep {
    ClockStep {
        sample,
        music,
        playing,
    }
}

fn assert_historical_clock_fingerprint(actual: &str, expected_linux: &str, label: &str) {
    // The historical hash is a Linux floating-point pin. Other platform math
    // runtimes may differ in final mantissa bits even when adapter/direct
    // transport ordering and onset are exactly correct.
    #[cfg(all(unix, not(target_os = "macos")))]
    assert_eq!(actual, expected_linux, "{label}");
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    let _ = (actual, expected_linux, label);
}

fn render_clock_steps(steps: &[ClockStep], frames: i32) -> (Vec<f32>, Vec<f32>) {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        restore_patch_on_instance(&c, &clock_probe_patch());
        prepare(&c, &p, frames);
        let on = ComWrapper::new(Events(vec![note_on(17, 60, 0.8)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut plugin_left = Vec::new();
        let mut plugin_right = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            let mut context: ProcessContext = zeroed();
            context.state = states_and_flags_to_ffi(ProcessContext_::StatesAndFlags_::kTempoValid);
            if step.playing {
                context.state |=
                    states_and_flags_to_ffi(ProcessContext_::StatesAndFlags_::kPlaying);
            }
            if step.music.is_some() {
                context.state |= states_and_flags_to_ffi(
                    ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid,
                );
            }
            context.sampleRate = 48000.;
            context.projectTimeSamples = step.sample;
            context.projectTimeMusic = step.music.unwrap_or(0.);
            context.tempo = 120.;
            let events = if index == 0 { on.as_ptr() } else { null_mut() };
            let (left, right) = process_with_context(&p, events, frames, &mut context);
            plugin_left.extend(left);
            plugin_right.extend(right);
        }
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        let plugin = (plugin_left, plugin_right);

        let mut banks = RecipeBanks::default();
        let patch = banks.bind(&clock_probe_patch()).unwrap();
        let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
        let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
        let note = [LiveEvent {
            sample: 17,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 0.8,
            },
        }];
        let mut direct_left = Vec::new();
        let mut direct_right = Vec::new();
        let mut render_frame = 0;
        for (index, step) in steps.iter().enumerate() {
            let base = if step.playing {
                step.sample
            } else {
                render_frame
            };
            if step.playing {
                if let Some(music) = step.music {
                    node.set_live_transport(120., base, music);
                } else {
                    node.set_live_tempo(120.);
                }
            } else {
                node.set_live_tempo(120.);
            }
            let positions: Vec<_> = (base..base + i64::from(frames)).collect();
            let mut left = vec![0.; frames as usize];
            let mut right = vec![0.; frames as usize];
            let events: &[LiveEvent] = if index == 0 { &note } else { &[] };
            node.render_live(&positions, events, &mut left, &mut right, &mut ());
            direct_left.extend(left);
            direct_right.extend(right);
            render_frame = base + i64::from(frames);
        }
        assert_eq!(
            stereo_bits(&plugin),
            stereo_bits(&(direct_left, direct_right)),
            "VST3 clock validity sequence must map exactly onto shared live transport semantics"
        );
        plugin
    }
}

fn first_nonzero_stereo_sample(stereo: &(Vec<f32>, Vec<f32>)) -> Option<usize> {
    stereo
        .0
        .iter()
        .zip(&stereo.1)
        .position(|(left, right)| *left != 0. || *right != 0.)
}

fn render_square_clock_probe(
    start: i64,
    music: f64,
    frames: i32,
    note_offset: i32,
    sample_rate: f64,
) -> (Vec<f32>, Vec<f32>) {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        restore_patch_on_instance(&c, &clock_probe_patch());
        prepare_custom(&c, &p, frames, sample_rate, ProcessModes_::kRealtime);
        let on = ComWrapper::new(Events(vec![note_on(note_offset, 60, 0.8)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let mut context: ProcessContext = zeroed();
        context.state = states_and_flags_to_ffi(
            ProcessContext_::StatesAndFlags_::kPlaying
                | ProcessContext_::StatesAndFlags_::kTempoValid
                | ProcessContext_::StatesAndFlags_::kProjectTimeMusicValid,
        );
        context.sampleRate = sample_rate;
        context.projectTimeSamples = start;
        context.projectTimeMusic = music;
        context.tempo = 120.;
        let output = process_with_context(&p, on.as_ptr(), frames, &mut context);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        output
    }
}

fn direct_square_clock_probe(
    start: i64,
    music: f64,
    frames: usize,
    note_offset: i32,
    sample_rate: u32,
) -> (Vec<f32>, Vec<f32>) {
    let mut banks = RecipeBanks::default();
    let patch = banks.bind(&clock_probe_patch()).unwrap();
    let map = ConstantTempoMap::new(TempoBpm::new(120.).unwrap(), sample_rate).unwrap();
    let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
    node.set_live_transport(120., start, music);
    let positions: Vec<i64> = (0..frames).map(|index| start + index as i64).collect();
    let note = [LiveEvent {
        sample: note_offset as u32,
        gate: LiveGate::NoteOn {
            lane: 0,
            key: 60,
            velocity: 0.8,
        },
    }];
    let mut left = vec![0.; frames];
    let mut right = vec![0.; frames];
    node.render_live(&positions, &note, &mut left, &mut right, &mut ());
    (left, right)
}

fn direct_square_cutoff_onset(anchor_sample: i64, anchor_music: f64, sample_rate: u32) -> i64 {
    let mut banks = RecipeBanks::default();
    let patch = banks.bind(&clock_probe_patch()).unwrap();
    let base_cutoff = patch.filters[0].cutoff_hz;
    let map = ConstantTempoMap::new(TempoBpm::new(120.).unwrap(), sample_rate).unwrap();
    let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
    node.set_live_transport(120., anchor_sample, anchor_music);
    let note = [LiveEvent {
        sample: 0,
        gate: LiveGate::NoteOn {
            lane: 0,
            key: 60,
            velocity: 0.8,
        },
    }];
    for offset in 0..200 {
        let at = 367 + offset;
        let mut left = [0.];
        let mut right = [0.];
        let events: &[LiveEvent] = if offset == 0 { &note } else { &[] };
        node.render_live(&[at], events, &mut left, &mut right, &mut ());
        if (node.cutoff_hz(0) - base_cutoff).abs() > 0.01 {
            return at;
        }
    }
    panic!("square note-synced cutoff never opened")
}

#[test]
fn equivalent_44100_transport_grids_preserve_historical_cutoff_onset() {
    let rate = 44100.;
    let origin = render_square_clock_probe(0, 0., 512, 367, rate);
    let anchor95_music = 95. * 120. / (60. * rate);
    let anchor95 = render_square_clock_probe(95, anchor95_music, 417, 272, rate);
    assert_eq!(
        stereo_bits(&origin),
        stereo_bits(&direct_square_clock_probe(0, 0., 512, 367, 44100)),
        "VST3 origin-zero output diverged from the shared Forge runtime"
    );
    assert_eq!(
        stereo_bits(&anchor95),
        stereo_bits(&direct_square_clock_probe(
            95,
            anchor95_music,
            417,
            272,
            44100
        )),
        "VST3 sample-95 PPQ output diverged from the shared Forge runtime"
    );
    let origin_overlap = (origin.0[95..].to_vec(), origin.1[95..].to_vec());
    assert_eq!(
        stereo_bits(&origin_overlap),
        stereo_bits(&anchor95),
        "origin-zero and equivalent sample-95 PPQ grids must be bit-identical"
    );
    assert_eq!(direct_square_cutoff_onset(0, 0., 44100), 368);
    assert_eq!(direct_square_cutoff_onset(95, anchor95_music, 44100), 368);
    assert_eq!(first_nonzero_stereo_sample(&origin), Some(367));
    assert_eq!(first_nonzero_stereo_sample(&anchor95), Some(272));
    assert_historical_clock_fingerprint(
        &stereo_fingerprint(&origin.0, &origin.1),
        "0e24ef702b05d225",
        "historical origin-zero output hash changed",
    );
    assert_historical_clock_fingerprint(
        &stereo_fingerprint(&anchor95.0, &anchor95.1),
        "4ca60d2daa9c6465",
        "historical sample-95 PPQ output hash changed",
    );
}

#[test]
fn missing_and_recovered_ppq_preserve_clock_and_pin_output_history() {
    let frames = 64;
    let continuous_steps = [
        clock_step(0, Some(0.), true),
        clock_step(64, None, true),
        clock_step(128, None, true),
        clock_step(192, None, true),
        clock_step(256, Some(clock_music(256, 120.)), true),
    ];
    let continuous = render_clock_steps(&continuous_steps, frames);
    let all_valid_steps = continuous_steps
        .map(|step| clock_step(step.sample, Some(clock_music(step.sample, 120.)), true));
    let all_valid = render_clock_steps(&all_valid_steps, frames);
    assert_eq!(
        stereo_bits(&continuous),
        stereo_bits(&all_valid),
        "several missing-PPQ playing blocks must not perturb the recovered clock"
    );
    assert_eq!(first_nonzero_stereo_sample(&continuous), Some(17));
    assert_historical_clock_fingerprint(
        &stereo_fingerprint(&continuous.0, &continuous.1),
        "c0bb2db72299d9c5",
        "historical continuous missing/recovered-PPQ output hash changed",
    );
}

#[test]
fn stopped_restart_and_seek_clock_sequences_pin_output_history() {
    let frames = 64;
    let restart_steps = [
        clock_step(0, Some(0.), true),
        clock_step(64, Some(clock_music(64, 120.)), true),
        clock_step(128, None, false),
        clock_step(192, None, false),
        clock_step(256, Some(clock_music(128, 120.)), true),
        clock_step(320, Some(clock_music(192, 120.)), true),
    ];
    let restart = render_clock_steps(&restart_steps, frames);
    assert_eq!(first_nonzero_stereo_sample(&restart), Some(17));
    assert_historical_clock_fingerprint(
        &stereo_fingerprint(&restart.0, &restart.1),
        "ee10f4a5719eaba5",
        "historical stopped/restart output hash changed",
    );

    let seek_music = 2.0;
    let seek_steps = [
        clock_step(0, Some(0.), true),
        clock_step(64, Some(clock_music(64, 120.)), true),
        clock_step(1024, Some(seek_music), true),
        clock_step(1088, Some(seek_music + clock_music(64, 120.)), true),
    ];
    let seek = render_clock_steps(&seek_steps, frames);
    assert_eq!(first_nonzero_stereo_sample(&seek), Some(17));
    assert_historical_clock_fingerprint(
        &stereo_fingerprint(&seek.0, &seek.1),
        "d2d2dff9d4ea5b81",
        "historical seek output hash changed",
    );
}

fn direct_live_blocks(blocks: &[(i64, &[LiveEvent])], frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut banks = RecipeBanks::default();
    let patch = banks.bind(&factory_patch()).unwrap();
    let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
    let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
    let mut direct_left = Vec::new();
    let mut direct_right = Vec::new();
    for &(base, events) in blocks {
        let positions: Vec<_> = (base..base + frames as i64).collect();
        let mut left = vec![0.; frames];
        let mut right = vec![0.; frames];
        node.render_live(&positions, events, &mut left, &mut right, &mut ());
        direct_left.extend(left);
        direct_right.extend(right);
    }
    (direct_left, direct_right)
}

fn render_action_comparison(action_id: u32, action_gate: LiveGate) -> bool {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 256);
        let notes = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let action = changes(action_id, &[(32, 0.)]);
        let plugin = process_with(&p, notes.as_ptr(), action.as_ptr(), 256);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);

        let events = [
            LiveEvent {
                sample: 1,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 1.,
                },
            },
            LiveEvent {
                sample: 32,
                gate: action_gate,
            },
        ];
        let direct = direct_live_blocks(&[(0, &events)], 256);
        stereo_bits(&plugin) == stereo_bits(&direct)
    }
}

#[test]
fn panic_and_all_notes_off_match_shared_runtime_bit_exactly() {
    for (name, action_id, action_gate) in [
        (
            "all-notes-off normal release",
            ID_ALL_NOTES_OFF,
            LiveGate::NoteOff { lane: 0 },
        ),
        ("all-sound-off panic", ID_PANIC, LiveGate::Panic),
    ] {
        assert!(
            render_action_comparison(action_id, action_gate),
            "{name} diverged from shared lane-gate rendering"
        );
    }
}

fn render_sustain_retrigger_comparison() -> bool {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 256);
        let notes = ComWrapper::new(Events(vec![
            note_on_id(1, 60, 1, 1.),
            note_off_id(64, 60, 1),
            note_on_id(96, 60, 2, 0.8),
        ]))
        .to_com_ptr::<IEventList>()
        .unwrap();
        let sustain_on = changes(ID_SUSTAIN, &[(0, 1.)]);
        let first = process_with(&p, notes.as_ptr(), sustain_on.as_ptr(), 256);
        let sustain_off = changes(ID_SUSTAIN, &[(32, 0.)]);
        let second = process_with(&p, null_mut(), sustain_off.as_ptr(), 256);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);
        let plugin = ([first.0, second.0].concat(), [first.1, second.1].concat());

        let first_events = [
            LiveEvent {
                sample: 1,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 1.,
                },
            },
            LiveEvent {
                sample: 96,
                gate: LiveGate::NoteOn {
                    lane: 1,
                    key: 60,
                    velocity: 0.8,
                },
            },
        ];
        let second_events = [LiveEvent {
            sample: 32,
            gate: LiveGate::NoteOff { lane: 0 },
        }];
        let direct = direct_live_blocks(&[(0, &first_events), (256, &second_events)], 256);
        stereo_bits(&plugin) == stereo_bits(&direct)
    }
}

fn sustain_reused_note_id_channel_overlap_comparison() -> bool {
    unsafe {
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 64);
        let notes = ComWrapper::new(Events(vec![
            note_on_id_channel(1, 60, 3, 1., 0),
            note_off_id_channel(3, 60, 3, 0),
            note_on_id_channel(4, 60, 3, 0.8, 0),
            note_on_id_channel(6, 60, 4, 0.7, 1),
            note_off_id_channel(24, 60, 3, 0),
            note_off_id_channel(26, 60, 4, 1),
            note_off_id_channel(29, 60, 4, 0),
        ]))
        .to_com_ptr::<IEventList>()
        .unwrap();
        static SUSTAIN_POINTS: [(i32, f64); 2] = [(0, 1.), (20, 0.)];
        let sustain = changes(ID_SUSTAIN, &SUSTAIN_POINTS);
        let plugin = process_with(&p, notes.as_ptr(), sustain.as_ptr(), 64);
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);

        let events = [
            LiveEvent {
                sample: 1,
                gate: LiveGate::NoteOn {
                    lane: 0,
                    key: 60,
                    velocity: 1.,
                },
            },
            LiveEvent {
                sample: 4,
                gate: LiveGate::NoteOn {
                    lane: 1,
                    key: 60,
                    velocity: 0.8,
                },
            },
            LiveEvent {
                sample: 6,
                gate: LiveGate::NoteOn {
                    lane: 2,
                    key: 60,
                    velocity: 0.7,
                },
            },
            LiveEvent {
                sample: 20,
                gate: LiveGate::NoteOff { lane: 0 },
            },
            LiveEvent {
                sample: 24,
                gate: LiveGate::NoteOff { lane: 1 },
            },
            LiveEvent {
                sample: 26,
                gate: LiveGate::NoteOff { lane: 2 },
            },
        ];
        let direct = direct_live_blocks(&[(0, &events)], 64);
        stereo_bits(&plugin) == stereo_bits(&direct)
    }
}

#[test]
fn vst3_reused_note_id_sustain_channel_overlap_matches_shared_runtime_bit_exactly() {
    assert!(
        sustain_reused_note_id_channel_overlap_comparison(),
        "reusing a released explicit VST3 note ID must preserve the sustained tail, channel overlap and held-note lifecycle"
    );
}

#[test]
fn sustain_retrigger_release_matches_shared_runtime_bit_exactly() {
    assert!(
        render_sustain_retrigger_comparison(),
        "sustain retrigger/release diverged from shared lane-gate rendering"
    );
}

type AutomationBlockSpec<'a> = (i64, usize, &'a [(i32, f64)]);

fn direct_automation_blocks(
    control: usize,
    blocks: &[AutomationBlockSpec<'_>],
) -> (Vec<f32>, Vec<f32>) {
    let mut banks = RecipeBanks::default();
    let raw = factory_patch();
    let patch = banks.bind(&raw).unwrap();
    let map = ConstantTempoMap::new(TempoBpm::DEFAULT, 48000).unwrap();
    let mut node = ForgeNode::prepare(map, patch, &[]).unwrap();
    let mut current = patch_parameters(&raw)[control];
    let mut direct_left = Vec::new();
    let mut direct_right = Vec::new();
    for &(base, frames, points) in blocks {
        let mut automation = AutomationBlock::new();
        automation.initial = patch_parameters(&raw);
        automation.initial[control] = current;
        for &(offset, value) in points {
            automation.push(control, offset, value, frames as i32);
        }
        automation.points[control][..automation.count[control]]
            .sort_unstable_by_key(|point| point.0);
        let positions: Vec<_> = (base..base + frames as i64).collect();
        let events = [LiveEvent {
            sample: 1,
            gate: LiveGate::NoteOn {
                lane: 0,
                key: 60,
                velocity: 1.,
            },
        }];
        let events: &[LiveEvent] = if base == 0 { &events } else { &[] };
        let mut left = vec![0.; frames];
        let mut right = vec![0.; frames];
        let mut hook = ControlHook::new(&automation);
        node.render_live(&positions, events, &mut left, &mut right, &mut hook);
        current = automation.final_value(control, frames as i32);
        direct_left.extend(left);
        direct_right.extend(right);
    }
    (direct_left, direct_right)
}

fn render_irregular_block_automation_comparison() -> bool {
    unsafe {
        static BLOCK0: &[(i32, f64)] = &[(0, 0.2), (32, 0.8), (63, 0.4)];
        static BLOCK2: &[(i32, f64)] = &[(0, 0.4), (64, 0.1), (127, 0.6)];
        static BLOCK3: &[(i32, f64)] = &[(0, 0.6), (31, 0.5)];
        let c = instance();
        let p = c.cast::<IAudioProcessor>().unwrap();
        prepare(&c, &p, 128);
        let on = ComWrapper::new(Events(vec![note_on(1, 60, 1.)]))
            .to_com_ptr::<IEventList>()
            .unwrap();
        let automation0 = changes(ID_FILTER1_CUTOFF, BLOCK0);
        let automation2 = changes(ID_FILTER1_CUTOFF, BLOCK2);
        let automation3 = changes(ID_FILTER1_CUTOFF, BLOCK3);
        let no_changes: *mut IParameterChanges = null_mut();
        let schedule = [
            (64usize, automation0.as_ptr(), true),
            (32usize, no_changes, false),
            (128usize, automation2.as_ptr(), false),
            (32usize, automation3.as_ptr(), false),
        ];
        let mut plugin_left = Vec::new();
        let mut plugin_right = Vec::new();
        for (frames, automation, first) in schedule {
            let (left, right) = process_with(
                &p,
                if first { on.as_ptr() } else { null_mut() },
                automation,
                frames as i32,
            );
            plugin_left.extend(left);
            plugin_right.extend(right);
        }
        assert_eq!(p.setProcessing(0), kResultOk);
        assert_eq!(c.setActive(0), kResultOk);
        assert_eq!(c.terminate(), kResultOk);

        let direct = direct_automation_blocks(
            0,
            &[
                (0, 64, BLOCK0),
                (64, 32, &[]),
                (96, 128, BLOCK2),
                (224, 32, BLOCK3),
            ],
        );
        stereo_bits(&(plugin_left, plugin_right)) == stereo_bits(&direct)
    }
}

#[test]
fn irregular_block_automation_matches_shared_runtime_bit_exactly() {
    assert!(
        render_irregular_block_automation_comparison(),
        "irregular-block automation diverged from the shared control hook"
    );
}
