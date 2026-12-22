//! UI-thread smoke host for a trusted, locally built Forge bundle. The small
//! AppKit test companion owns both windows, the CFBundle and the main loop.
//! Keep the VST calls type checked even on Linux; the exercise needs macOS.
use libloading::Library;
use std::ffi::{CString, c_char, c_void};
use std::ptr::null_mut;
use vst3::Steinberg::Vst::{IEditController, IEditControllerTrait, ViewType};
use vst3::Steinberg::{
    IPlugView, IPlugViewTrait, IPluginBaseTrait, IPluginFactory, IPluginFactoryTrait, PClassInfo,
    ViewRect, kPlatformTypeNSView, kResultOk,
};
use vst3::{ComPtr, Interface, uid};

type Handle = *mut c_void;
type Check = unsafe extern "C" fn(Handle, i32) -> bool;
type Exercise = unsafe extern "C" fn(Handle, Handle, Handle, Check) -> bool;
type Run = unsafe extern "C" fn(*const c_char, Exercise) -> bool;

fn main() {
    if !cfg!(target_os = "macos") {
        eprintln!("macOS GUI session required");
        std::process::exit(2);
    }
    let mut args = std::env::args_os().skip(1);
    let shim = args.next().expect("AppKit test companion dylib");
    let root = std::path::PathBuf::from(args.next().expect("Forge.vst3"))
        .canonicalize()
        .unwrap();
    let path = CString::new(root.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: trusted local artifacts; the shim invokes exercise synchronously
    // on this thread. No view, controller or callback may survive the call.
    unsafe {
        let companion = Library::new(shim).unwrap();
        let run = companion.get::<Run>(b"forge_test_run\0").unwrap();
        let module = Library::new(root.join("Contents/MacOS/Forge")).unwrap();
        MODULE.with(|m| m.set(&module));
        assert!(run(path.as_ptr(), exercise), "editor smoke failed");
        MODULE.with(|m| m.set(std::ptr::null()));
        module.close().unwrap();
    }
    println!(
        "PASS: exported factory, two simultaneous views, resize, 16 detach/attach cycles, exit"
    );
}

thread_local! {
    static MODULE: std::cell::Cell<*const Library> = const { std::cell::Cell::new(std::ptr::null()) };
}

unsafe extern "C" fn exercise(bundle: Handle, first: Handle, second: Handle, check: Check) -> bool {
    // SAFETY: ABI matches the local module. The exported entry borrows a real
    // CFBundleRef. All interface references drop before bundleExit, including
    // on a failed assertion, and Rust unwinding never crosses the C boundary.
    std::panic::catch_unwind(|| unsafe {
        let module = MODULE.with(|m| m.get().as_ref()).unwrap();
        let enter = module
            .get::<unsafe extern "C" fn(Handle) -> bool>(b"bundleEntry\0")
            .unwrap();
        let exit = module
            .get::<unsafe extern "C" fn() -> bool>(b"bundleExit\0")
            .unwrap();
        let get = module
            .get::<unsafe extern "system" fn() -> *mut IPluginFactory>(b"GetPluginFactory\0")
            .unwrap();
        assert!(enter(bundle));
        let ok = std::panic::catch_unwind(|| {
            let factory = ComPtr::from_raw(get()).unwrap();
            assert_eq!(factory.countClasses(), 1);
            let mut info: PClassInfo = std::mem::zeroed();
            assert_eq!(factory.getClassInfo(0, &mut info), kResultOk);
            assert_eq!(info.cid, uid(0x52495A5A, 0x464F5247, 0x4553594E, 1));
            let create = || {
                let mut raw = null_mut();
                assert_eq!(
                    factory.createInstance(
                        info.cid.as_ptr(),
                        IEditController::IID.as_ptr().cast(),
                        &mut raw
                    ),
                    kResultOk
                );
                let ctrl = ComPtr::<IEditController>::from_raw(raw.cast()).unwrap();
                assert_eq!(ctrl.initialize(null_mut()), kResultOk);
                let view =
                    ComPtr::<IPlugView>::from_raw(ctrl.createView(ViewType::kEditor)).unwrap();
                assert_eq!(view.isPlatformTypeSupported(kPlatformTypeNSView), kResultOk);
                (ctrl, view)
            };
            let (a, va) = create();
            let (b, vb) = create();
            assert_eq!(vb.attached(second, kPlatformTypeNSView), kResultOk);
            for i in 0..16 {
                assert_eq!(va.attached(first, kPlatformTypeNSView), kResultOk);
                assert_ne!(va.attached(first, kPlatformTypeNSView), kResultOk);
                let mut rect = ViewRect {
                    left: 0,
                    top: 0,
                    right: 820 + i,
                    bottom: 610 + i,
                };
                assert_eq!(va.checkSizeConstraint(&mut rect), kResultOk);
                assert_eq!(va.onSize(&mut rect), kResultOk);
                let mut got = std::mem::zeroed();
                assert_eq!(va.getSize(&mut got), kResultOk);
                assert_eq!((got.right, got.bottom), (rect.right, rect.bottom));
                assert!(check(first, 1) && check(second, 1));
                va.onFocus(1);
                va.onKeyDown(0, 0, 0);
                va.onKeyUp(0, 0, 0);
                va.onFocus(0);
                assert_eq!(va.removed(), kResultOk);
                assert_ne!(va.removed(), kResultOk);
                assert!(check(first, 0) && check(second, 1));
            }
            // Exercise the final-release fallback on main, with the second
            // instance still processing AppKit timer and window events.
            assert_eq!(va.attached(first, kPlatformTypeNSView), kResultOk);
            assert!(check(first, 1));
            drop(va);
            assert!(check(first, 0) && check(second, 1));
            assert_eq!(a.terminate(), kResultOk);
            drop(a);
            assert!(check(second, 1));
            assert_eq!(vb.removed(), kResultOk);
            drop(vb);
            assert_eq!(b.terminate(), kResultOk);
            assert!(check(second, 0));
        })
        .is_ok();
        exit() && ok
    })
    .unwrap_or(false)
}
