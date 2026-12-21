//! Minimal native editor shell used to validate VST3 attachment and lifetime.
//! The shared visual editor remains Interface-owned; this shell is only a
//! native child surface with minimal platform-specific placeholder identification.

/// Platform-native paint primitives in physical pixels. Logical-to-physical
/// conversion and visual semantics remain above this backend; these commands
/// only map shared geometry onto native windowing primitives.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PaintCommand {
    FillRect {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        color: u32,
    },
    PushClip {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    PopClip,
    Line {
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        width: u32,
        color: u32,
    },
    FillArc {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        start: i32,
        extent: i32,
        color: u32,
    },
    Text {
        x: i32,
        y: i32,
        text: String,
        font_size: u32,
        color: u32,
    },
}

/// Native pointer, keyboard and exposure events. X11 input is polled through
/// the host-provided VST3 run loop; Windows input arrives through the child
/// window subclass. Non-browser keyboard input remains host-mediated through
/// `IPlugView`.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)]
pub(crate) enum NativeInputEvent {
    Expose,
    ButtonPress {
        x: i32,
        y: i32,
        button: u32,
        state: u32,
    },
    ButtonRelease {
        x: i32,
        y: i32,
        button: u32,
        state: u32,
    },
    Motion {
        x: i32,
        y: i32,
        state: u32,
    },
    KeyPress {
        keysym: u32,
        text: u8,
        state: u32,
    },
    Wheel {
        x: i32,
        y: i32,
        delta: f32,
        state: u32,
    },
    CaptureLost,
    #[cfg(windows)]
    Timer,
}

#[cfg(target_os = "macos")]
pub(crate) use macos::NativeWindow;
#[cfg(windows)]
pub(crate) use windows::NativeWindow;
#[cfg(all(test, windows))]
pub(crate) use windows::set_test_key_modifier_state;
#[cfg(all(unix, not(target_os = "macos")))]
pub(crate) use x11::NativeWindow;

#[cfg(windows)]
mod windows {
    #[cfg(test)]
    use std::cell::Cell;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;
    use windows_sys::Win32::Foundation::{COLORREF, HWND, POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap,
        CreateCompatibleDC, CreateFontW, CreatePen, CreateRectRgn, CreateSolidBrush,
        DEFAULT_CHARSET, DeleteDC, DeleteObject, Ellipse, EndPaint, FW_NORMAL, FillRect,
        GetStockObject, InvalidateRect, LineTo, MoveToEx, NULL_PEN, OUT_DEFAULT_PRECIS,
        PAINTSTRUCT, PS_SOLID, SRCCOPY, ScreenToClient, SelectClipRgn, SelectObject, SetBkMode,
        SetTextAlign, SetTextColor, TA_BASELINE, TRANSPARENT, TextOutW, UpdateWindow,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, GetCapture, GetFocus, GetKeyState, ReleaseCapture, SetCapture, SetFocus,
        VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LCONTROL, VK_LEFT,
        VK_LMENU, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RWIN, VK_SHIFT,
        VK_TAB, VK_UP,
    };
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetClientRect, GetParent, HTCLIENT, IsWindow, KillTimer,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SendMessageW, SetTimer, SetWindowPos,
        WHEEL_DELTA, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CHAR, WM_ERASEBKGND, WM_KEYDOWN,
        WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_NCDESTROY,
        WM_NCHITTEST, WM_PAINT, WM_SYSCHAR, WM_SYSKEYDOWN, WM_TIMER, WS_CHILD, WS_CLIPCHILDREN,
        WS_CLIPSIBLINGS, WS_VISIBLE,
    };
    #[cfg(test)]
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, WS_OVERLAPPEDWINDOW};

    const SS_CENTER: u32 = 1;
    const SS_NOTIFY: u32 = 256;
    const SS_CENTERIMAGE: u32 = 512;
    const SUBCLASS_ID: usize = 0x464f_5247;
    const TIMER_ID: usize = 1;
    const TIMER_MS: u32 = 33;

    thread_local! {
        static WINDOW_STATES: RefCell<HashMap<usize, Rc<RefCell<WindowState>>>> =
            RefCell::new(HashMap::new());
    }

    #[cfg(test)]
    thread_local! {
        static TEST_KEY_MODIFIER_STATE: Cell<Option<u32>> = const { Cell::new(None) };
    }

    #[cfg(test)]
    pub(crate) fn set_test_key_modifier_state(state: Option<u32>) {
        TEST_KEY_MODIFIER_STATE.with(|current| current.set(state));
    }

    struct WindowState {
        commands: Vec<super::PaintCommand>,
        event_handler: Option<Rc<dyn Fn(super::NativeInputEvent)>>,
    }

    impl WindowState {
        fn new() -> Self {
            Self {
                commands: Vec::new(),
                event_handler: None,
            }
        }
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn window_state(hwnd: HWND) -> Option<Rc<RefCell<WindowState>>> {
        WINDOW_STATES.with(|states| states.borrow().get(&(hwnd as usize)).cloned())
    }

    fn remove_window_state(hwnd: HWND) {
        WINDOW_STATES.with(|states| {
            states.borrow_mut().remove(&(hwnd as usize));
        });
    }

    fn colorref(color: u32) -> COLORREF {
        let red = (color >> 16) & 0xff;
        let green = (color >> 8) & 0xff;
        let blue = color & 0xff;
        red | (green << 8) | (blue << 16)
    }

    unsafe fn delete_object(object: *mut std::ffi::c_void) {
        if !object.is_null() {
            unsafe {
                DeleteObject(object);
            }
        }
    }

    unsafe fn draw_commands(hdc: *mut std::ffi::c_void, commands: &[super::PaintCommand]) {
        for command in commands {
            match command {
                super::PaintCommand::FillRect {
                    x,
                    y,
                    width,
                    height,
                    color,
                } => {
                    let brush = unsafe { CreateSolidBrush(colorref(*color)) };
                    if !brush.is_null() {
                        let rect = RECT {
                            left: *x,
                            top: *y,
                            right: x.saturating_add(i32::try_from(*width).unwrap_or(0)),
                            bottom: y.saturating_add(i32::try_from(*height).unwrap_or(0)),
                        };
                        unsafe {
                            FillRect(hdc, &rect, brush);
                        }
                    }
                    unsafe { delete_object(brush) };
                }
                super::PaintCommand::PushClip {
                    x,
                    y,
                    width,
                    height,
                } => {
                    let region = unsafe {
                        CreateRectRgn(
                            *x,
                            *y,
                            x.saturating_add(i32::try_from(*width).unwrap_or(0)),
                            y.saturating_add(i32::try_from(*height).unwrap_or(0)),
                        )
                    };
                    if !region.is_null() {
                        unsafe {
                            SelectClipRgn(hdc, region);
                        }
                        unsafe { delete_object(region) };
                    }
                }
                super::PaintCommand::PopClip => unsafe {
                    SelectClipRgn(hdc, std::ptr::null_mut());
                },
                super::PaintCommand::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    width,
                    color,
                } => {
                    let pen = unsafe {
                        CreatePen(
                            PS_SOLID,
                            i32::try_from((*width).max(1)).unwrap_or(1),
                            colorref(*color),
                        )
                    };
                    if !pen.is_null() {
                        unsafe {
                            let old = SelectObject(hdc, pen);
                            MoveToEx(hdc, *x1, *y1, std::ptr::null_mut());
                            LineTo(hdc, *x2, *y2);
                            SelectObject(hdc, old);
                        }
                    }
                    unsafe { delete_object(pen) };
                }
                super::PaintCommand::FillArc {
                    x,
                    y,
                    width,
                    height,
                    color,
                    ..
                } => {
                    let brush = unsafe { CreateSolidBrush(colorref(*color)) };
                    if !brush.is_null() {
                        unsafe {
                            let null_pen = GetStockObject(NULL_PEN);
                            let old_brush = SelectObject(hdc, brush);
                            let old_pen = SelectObject(hdc, null_pen);
                            Ellipse(
                                hdc,
                                *x,
                                *y,
                                x.saturating_add(i32::try_from(*width).unwrap_or(0)),
                                y.saturating_add(i32::try_from(*height).unwrap_or(0)),
                            );
                            SelectObject(hdc, old_pen);
                            SelectObject(hdc, old_brush);
                        }
                    }
                    unsafe { delete_object(brush) };
                }
                super::PaintCommand::Text {
                    x,
                    y,
                    text,
                    font_size,
                    color,
                } => {
                    let utf16 = text.encode_utf16().collect::<Vec<_>>();
                    if utf16.len() <= i32::MAX as usize {
                        unsafe {
                            let face = "Segoe UI\0".encode_utf16().collect::<Vec<_>>();
                            let font = CreateFontW(
                                -i32::try_from((*font_size).max(1)).unwrap_or(12),
                                0,
                                0,
                                0,
                                FW_NORMAL as i32,
                                0,
                                0,
                                0,
                                u32::from(DEFAULT_CHARSET),
                                u32::from(OUT_DEFAULT_PRECIS),
                                u32::from(CLIP_DEFAULT_PRECIS),
                                u32::from(CLEARTYPE_QUALITY),
                                0,
                                face.as_ptr(),
                            );
                            let old_font = if font.is_null() {
                                std::ptr::null_mut()
                            } else {
                                SelectObject(hdc, font)
                            };
                            SetBkMode(hdc, TRANSPARENT as i32);
                            SetTextColor(hdc, colorref(*color));
                            TextOutW(hdc, *x, *y, utf16.as_ptr(), utf16.len() as i32);
                            if !font.is_null() {
                                SelectObject(hdc, old_font);
                                DeleteObject(font);
                            }
                        }
                    }
                }
            }
        }
    }

    unsafe fn paint_window(hwnd: HWND) {
        let commands = window_state(hwnd).map(|state| state.borrow().commands.clone());
        let mut paint: PAINTSTRUCT = unsafe { std::mem::zeroed() };
        let hdc = unsafe { BeginPaint(hwnd, &mut paint) };
        if hdc.is_null() {
            return;
        }
        let mut client = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        unsafe {
            GetClientRect(hwnd, &mut client);
        }
        let width = client.right - client.left;
        let height = client.bottom - client.top;
        if width <= 0 || height <= 0 {
            unsafe {
                EndPaint(hwnd, &paint);
            }
            return;
        }
        let memory = unsafe { CreateCompatibleDC(hdc) };
        if memory.is_null() {
            unsafe {
                EndPaint(hwnd, &paint);
            }
            return;
        }
        let bitmap = unsafe { CreateCompatibleBitmap(hdc, width, height) };
        if bitmap.is_null() {
            unsafe {
                DeleteDC(memory);
                EndPaint(hwnd, &paint);
            }
            return;
        }
        unsafe {
            let old_bitmap = SelectObject(memory, bitmap);
            // PaintCommand text coordinates are logical baselines, matching
            // XDrawString. GDI defaults to top-left alignment unless told.
            SetTextAlign(memory, TA_BASELINE);
            if let Some(commands) = commands.as_deref() {
                draw_commands(memory, commands);
            }
            BitBlt(hdc, 0, 0, width, height, memory, 0, 0, SRCCOPY);
            SelectObject(memory, old_bitmap);
            DeleteObject(bitmap);
            DeleteDC(memory);
            EndPaint(hwnd, &paint);
        }
    }

    fn modifiers() -> u32 {
        let mut state = 0;
        unsafe {
            if GetKeyState(VK_SHIFT as i32) < 0 {
                state |= 1;
            }
            if GetKeyState(VK_CONTROL as i32) < 0 {
                state |= 4;
            }
            if GetKeyState(VK_MENU as i32) < 0 {
                state |= 8;
            }
            if GetKeyState(VK_LWIN as i32) < 0 || GetKeyState(VK_RWIN as i32) < 0 {
                state |= 64;
            }
        }
        state
    }

    const WPARAM_MK_SHIFT: usize = 4;
    const WPARAM_MK_CONTROL: usize = 8;

    fn pointer_modifiers(wparam: usize) -> u32 {
        // Mouse and wheel messages carry synchronized Shift/Control state in
        // WPARAM. Use those message bits rather than thread-local key state;
        // Alt/Win have no mouse-message bits and remain host-reserved noise
        // read asynchronously for hit-time classification only.
        let down = |key: u16| unsafe { GetAsyncKeyState(i32::from(key)) < 0 };
        let mut state = 0;
        if wparam & WPARAM_MK_SHIFT != 0 {
            state |= 1;
        }
        if wparam & WPARAM_MK_CONTROL != 0 {
            state |= 4;
        }
        if down(VK_MENU) {
            state |= 8;
        }
        if down(VK_LWIN) || down(VK_RWIN) {
            state |= 64;
        }
        state
    }

    fn signed_x(lparam: isize) -> i32 {
        i32::from((lparam & 0xffff) as u16 as i16)
    }

    fn signed_y(lparam: isize) -> i32 {
        i32::from(((lparam >> 16) & 0xffff) as u16 as i16)
    }

    fn dispatch(hwnd: HWND, event: super::NativeInputEvent) {
        let handler =
            window_state(hwnd).and_then(|state| state.borrow().event_handler.as_ref().cloned());
        if let Some(handler) = handler {
            handler(event);
        }
    }

    fn alt_gr_active() -> bool {
        unsafe { GetKeyState(i32::from(VK_CONTROL)) < 0 && GetKeyState(i32::from(VK_RMENU)) < 0 }
    }

    fn effective_key_modifier_state(state: u32, alt_gr: bool) -> u32 {
        if alt_gr {
            // AltGr is a typing modifier even though Windows reports it as
            // Control+RightAlt. Do not mistake that pair for a host shortcut.
            state & !(4 | 8)
        } else {
            state
        }
    }

    fn key_modifier_state() -> u32 {
        #[cfg(test)]
        if let Some(state) = TEST_KEY_MODIFIER_STATE.with(Cell::get) {
            return state;
        }
        effective_key_modifier_state(modifiers(), alt_gr_active())
    }

    fn is_modifier_virtual_key(key: u16) -> bool {
        matches!(
            key,
            VK_CONTROL
                | VK_LCONTROL
                | VK_RCONTROL
                | VK_MENU
                | VK_LMENU
                | VK_RMENU
                | VK_LWIN
                | VK_RWIN
        )
    }

    fn special_key_keysym(key: u16) -> Option<u32> {
        match key {
            VK_BACK => Some(0xff08),
            VK_TAB => Some(0xff09),
            VK_RETURN => Some(0xff0d),
            VK_ESCAPE => Some(0xff1b),
            VK_DELETE => Some(0xffff),
            VK_HOME => Some(0xff50),
            VK_LEFT => Some(0xff51),
            VK_UP => Some(0xff52),
            VK_RIGHT => Some(0xff53),
            VK_DOWN => Some(0xff54),
            VK_END => Some(0xff57),
            VK_CONTROL | VK_LCONTROL => Some(0xffe3),
            VK_RCONTROL => Some(0xffe4),
            VK_MENU | VK_LMENU => Some(0xffe9),
            VK_RMENU => Some(0xffea),
            VK_LWIN => Some(0xffeb),
            VK_RWIN => Some(0xffec),
            _ => None,
        }
    }

    fn forward_key_to_parent(hwnd: HWND, message: u32, wparam: usize, lparam: isize) -> isize {
        let parent = unsafe { GetParent(hwnd) };
        if parent.is_null() {
            unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
        } else {
            unsafe { SendMessageW(parent, message, wparam, lparam) }
        }
    }

    fn wheel_point(hwnd: HWND, lparam: isize) -> (i32, i32) {
        let mut point = POINT {
            x: signed_x(lparam),
            y: signed_y(lparam),
        };
        unsafe {
            ScreenToClient(hwnd, &mut point);
        }
        (point.x, point.y)
    }

    unsafe extern "system" fn forge_subclass_proc(
        hwnd: HWND,
        message: u32,
        wparam: usize,
        lparam: isize,
        _uid: usize,
        _data: usize,
    ) -> isize {
        match message {
            WM_PAINT => {
                unsafe { paint_window(hwnd) };
                0
            }
            WM_ERASEBKGND => 1,
            WM_NCHITTEST => HTCLIENT as isize,
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                dispatch(
                    hwnd,
                    super::NativeInputEvent::ButtonPress {
                        x: signed_x(lparam),
                        y: signed_y(lparam),
                        button: 1,
                        state: pointer_modifiers(wparam),
                    },
                );
                0
            }
            WM_LBUTTONUP => {
                dispatch(
                    hwnd,
                    super::NativeInputEvent::ButtonRelease {
                        x: signed_x(lparam),
                        y: signed_y(lparam),
                        button: 1,
                        state: pointer_modifiers(wparam),
                    },
                );
                0
            }
            WM_MOUSEMOVE => {
                dispatch(
                    hwnd,
                    super::NativeInputEvent::Motion {
                        x: signed_x(lparam),
                        y: signed_y(lparam),
                        state: pointer_modifiers(wparam),
                    },
                );
                0
            }
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let key = wparam.min(usize::from(u16::MAX)) as u16;
                let state = key_modifier_state();
                let special = special_key_keysym(key);
                let reserved = state & (4 | 8 | 64) != 0;
                let modifier = is_modifier_virtual_key(key);
                // Pure modifier presses cannot be classified reliably on
                // Windows: AltGr arrives as synthetic Control+RightAlt. Keep
                // search focused until an actual key chord or character
                // arrives; reserved chords are forwarded below after releasing
                // browser capture.
                if !modifier && (special.is_some() || reserved) {
                    dispatch(
                        hwnd,
                        super::NativeInputEvent::KeyPress {
                            keysym: special.unwrap_or(u32::from(key)),
                            text: 0,
                            state,
                        },
                    );
                }
                if reserved && !modifier {
                    return forward_key_to_parent(hwnd, message, wparam, lparam);
                }
                0
            }
            WM_CHAR | WM_SYSCHAR => {
                let state = key_modifier_state();
                if state & (4 | 8 | 64) != 0 {
                    return forward_key_to_parent(hwnd, message, wparam, lparam);
                }
                if let Ok(text) = u8::try_from(wparam)
                    && (0x20..=0xff).contains(&text)
                    && text != 0x7f
                {
                    dispatch(
                        hwnd,
                        super::NativeInputEvent::KeyPress {
                            keysym: u32::from(text),
                            text,
                            state,
                        },
                    );
                }
                0
            }
            WM_MOUSEWHEEL => {
                if pointer_modifiers(wparam) & (4 | 8 | 64) != 0 {
                    let parent = unsafe { GetParent(hwnd) };
                    return if parent.is_null() {
                        unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
                    } else {
                        unsafe { SendMessageW(parent, message, wparam, lparam) }
                    };
                }
                let (x, y) = wheel_point(hwnd, lparam);
                let delta = ((wparam >> 16) & 0xffff) as u16 as i16;
                dispatch(
                    hwnd,
                    super::NativeInputEvent::Wheel {
                        x,
                        y,
                        delta: f32::from(delta) / WHEEL_DELTA as f32,
                        state: pointer_modifiers(wparam),
                    },
                );
                0
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                dispatch(hwnd, super::NativeInputEvent::CaptureLost);
                0
            }
            WM_TIMER if wparam == TIMER_ID => {
                dispatch(hwnd, super::NativeInputEvent::Timer);
                0
            }
            WM_NCDESTROY => {
                if let Some(state) = window_state(hwnd) {
                    state.borrow_mut().event_handler = None;
                }
                remove_window_state(hwnd);
                unsafe {
                    KillTimer(hwnd, TIMER_ID);
                    DefSubclassProc(hwnd, message, wparam, lparam)
                }
            }
            _ => unsafe { DefSubclassProc(hwnd, message, wparam, lparam) },
        }
    }

    pub(crate) struct NativeWindow {
        hwnd: HWND,
        state: Rc<RefCell<WindowState>>,
    }

    impl NativeWindow {
        fn create(parent: HWND, width: u32, height: u32, style: u32) -> Option<Self> {
            // Use the system STATIC class rather than registering a custom class
            // whose window procedure would become invalid if the plugin module
            // were unloaded while the class remained registered. Input and paint
            // are supplied by a window subclass removed before destruction.
            let static_class = wide("STATIC");
            let text = wide("Forge");
            let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
            let hwnd = unsafe {
                CreateWindowExW(
                    0,
                    static_class.as_ptr(),
                    text.as_ptr(),
                    style,
                    0,
                    0,
                    i32::try_from(width).ok()?,
                    i32::try_from(height).ok()?,
                    parent,
                    std::ptr::null_mut(),
                    instance,
                    std::ptr::null(),
                )
            };
            if hwnd.is_null() {
                return None;
            }
            let state = Rc::new(RefCell::new(WindowState::new()));
            let subclassed =
                unsafe { SetWindowSubclass(hwnd, Some(forge_subclass_proc), SUBCLASS_ID, 0) != 0 };
            if !subclassed {
                unsafe {
                    DestroyWindow(hwnd);
                }
                return None;
            }
            WINDOW_STATES.with(|states| {
                states.borrow_mut().insert(hwnd as usize, Rc::clone(&state));
            });
            if unsafe { SetTimer(hwnd, TIMER_ID, TIMER_MS, None) } == 0 {
                remove_window_state(hwnd);
                unsafe {
                    RemoveWindowSubclass(hwnd, Some(forge_subclass_proc), SUBCLASS_ID);
                    DestroyWindow(hwnd);
                }
                return None;
            }
            Some(Self { hwnd, state })
        }

        pub(crate) fn runtime_available() -> bool {
            true
        }

        pub(crate) fn create_child(
            parent: *mut std::ffi::c_void,
            width: u32,
            height: u32,
        ) -> Option<Self> {
            if parent.is_null() || width == 0 || height == 0 {
                return None;
            }
            Self::create(
                parent as HWND,
                width,
                height,
                WS_CHILD
                    | WS_VISIBLE
                    | WS_CLIPSIBLINGS
                    | WS_CLIPCHILDREN
                    | SS_CENTER
                    | SS_CENTERIMAGE
                    | SS_NOTIFY,
            )
        }

        pub(crate) fn set_event_handler(&self, handler: Rc<dyn Fn(super::NativeInputEvent)>) {
            self.state.borrow_mut().event_handler = Some(handler);
        }

        #[cfg(test)]
        pub(crate) fn create_test_parent(width: u32, height: u32) -> Option<Self> {
            Self::create(
                std::ptr::null_mut(),
                width,
                height,
                WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_CLIPCHILDREN,
            )
        }

        #[cfg(test)]
        pub(crate) fn handle(&self) -> usize {
            self.hwnd as usize
        }

        #[cfg(test)]
        pub(crate) fn child_size(&self, child: usize) -> Option<(u32, u32)> {
            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            unsafe {
                (GetWindowRect(child as HWND, &mut rect) != 0).then_some((
                    u32::try_from(rect.right - rect.left).ok()?,
                    u32::try_from(rect.bottom - rect.top).ok()?,
                ))
            }
        }

        #[cfg(test)]
        pub(crate) fn has_child(&self, child: usize) -> bool {
            unsafe { IsWindow(child as HWND) != 0 && GetParent(child as HWND) == self.hwnd }
        }

        pub(crate) fn paint(&self, commands: &[super::PaintCommand]) {
            self.state.borrow_mut().commands = commands.to_vec();
            unsafe {
                if IsWindow(self.hwnd) != 0 {
                    InvalidateRect(self.hwnd, std::ptr::null(), 0);
                    UpdateWindow(self.hwnd);
                }
            }
        }

        #[cfg(test)]
        #[allow(dead_code)]
        pub(crate) fn last_paint_commands(&self) -> Vec<super::PaintCommand> {
            self.state.borrow().commands.clone()
        }

        pub(crate) fn focus_keyboard(&self) {
            unsafe {
                if IsWindow(self.hwnd) != 0 {
                    SetFocus(self.hwnd);
                }
            }
        }

        pub(crate) fn unfocus_keyboard(&self) {
            unsafe {
                if IsWindow(self.hwnd) != 0 {
                    let parent = GetParent(self.hwnd);
                    if !parent.is_null() {
                        SetFocus(parent);
                    }
                    if GetFocus() == self.hwnd {
                        // Some hosts parent the editor across a window that cannot
                        // accept focus directly. Clearing focus is still safer than
                        // trapping every subsequent host shortcut in the child.
                        SetFocus(std::ptr::null_mut());
                    }
                }
            }
        }

        pub(crate) fn grab_pointer(&self) -> bool {
            unsafe {
                if IsWindow(self.hwnd) == 0 {
                    return false;
                }
                SetCapture(self.hwnd);
                GetCapture() == self.hwnd
            }
        }

        pub(crate) fn ungrab_pointer(&self) {
            unsafe {
                if GetCapture() == self.hwnd {
                    ReleaseCapture();
                }
            }
        }

        pub(crate) fn poll_events(&self) -> Vec<super::NativeInputEvent> {
            Vec::new()
        }

        pub(crate) fn event_fd(&self) -> Option<i32> {
            None
        }

        pub(crate) fn resize(&self, width: u32, height: u32) {
            let Ok(width) = i32::try_from(width) else {
                return;
            };
            let Ok(height) = i32::try_from(height) else {
                return;
            };
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    std::ptr::null_mut(),
                    0,
                    0,
                    width,
                    height,
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
        }
    }

    impl Drop for NativeWindow {
        fn drop(&mut self) {
            self.state.borrow_mut().event_handler = None;
            unsafe {
                if IsWindow(self.hwnd) != 0 {
                    KillTimer(self.hwnd, TIMER_ID);
                    RemoveWindowSubclass(self.hwnd, Some(forge_subclass_proc), SUBCLASS_ID);
                    DestroyWindow(self.hwnd);
                }
            }
            remove_window_state(self.hwnd);
        }
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn alt_gr_clears_only_control_and_alt_from_search_modifiers() {
            assert_eq!(
                super::effective_key_modifier_state(1 | 4 | 8 | 64, true),
                1 | 64
            );
            assert_eq!(
                super::effective_key_modifier_state(1 | 4 | 8 | 64, false),
                1 | 4 | 8 | 64
            );
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
#[allow(unsafe_code)]
mod x11 {
    use libloading::Library;
    use std::borrow::Cow;
    #[cfg(test)]
    use std::cell::RefCell;
    use std::ffi::{c_char, c_int, c_short, c_uint, c_ulong, c_ushort, c_void};
    use std::sync::{Mutex, MutexGuard, OnceLock};

    type Display = *mut c_void;
    type Xid = c_ulong;
    type XOpenDisplay = unsafe extern "C" fn(*const c_char) -> Display;
    type XCloseDisplay = unsafe extern "C" fn(Display) -> c_int;
    type XDefaultRootWindow = unsafe extern "C" fn(Display) -> Xid;
    type XCreateSimpleWindow =
        unsafe extern "C" fn(Display, Xid, c_int, c_int, u32, u32, u32, c_ulong, c_ulong) -> Xid;
    type XMapWindow = unsafe extern "C" fn(Display, Xid) -> c_int;
    type XResizeWindow = unsafe extern "C" fn(Display, Xid, u32, u32) -> c_int;
    type XSync = unsafe extern "C" fn(Display, c_int) -> c_int;
    type XFlush = unsafe extern "C" fn(Display) -> c_int;
    type XInternAtom = unsafe extern "C" fn(Display, *const c_char, c_int) -> Xid;
    type XConnectionNumber = unsafe extern "C" fn(Display) -> c_int;
    type XSelectInput = unsafe extern "C" fn(Display, Xid, isize) -> c_int;
    type XSetInputFocus = unsafe extern "C" fn(Display, Xid, c_int, c_ulong) -> c_int;
    #[cfg(test)]
    type XGetInputFocus = unsafe extern "C" fn(Display, *mut Xid, *mut c_int) -> c_int;
    type XLookupString = unsafe extern "C" fn(
        *mut XKeyEvent,
        *mut c_char,
        c_int,
        *mut c_ulong,
        *mut c_void,
    ) -> c_int;
    type XPending = unsafe extern "C" fn(Display) -> c_int;
    type XNextEvent = unsafe extern "C" fn(Display, *mut XEvent) -> c_int;
    type XGrabPointer =
        unsafe extern "C" fn(Display, Xid, c_int, c_uint, c_int, c_int, Xid, Xid, c_ulong) -> c_int;
    type XUngrabPointer = unsafe extern "C" fn(Display, c_ulong) -> c_int;
    type GC = *mut c_void;
    type XCreateGC = unsafe extern "C" fn(Display, Xid, c_ulong, *mut c_void) -> GC;
    type XFreeGC = unsafe extern "C" fn(Display, GC) -> c_int;
    type XSetForeground = unsafe extern "C" fn(Display, GC, c_ulong) -> c_int;
    type XSetLineAttributes =
        unsafe extern "C" fn(Display, GC, c_uint, c_int, c_int, c_int) -> c_int;
    type XSetClipRectangles =
        unsafe extern "C" fn(Display, GC, c_int, c_int, *mut XRectangle, c_int, c_int) -> c_int;
    type XSetClipMask = unsafe extern "C" fn(Display, GC, c_ulong) -> c_int;
    #[repr(C)]
    struct XRectangle {
        x: c_short,
        y: c_short,
        width: c_ushort,
        height: c_ushort,
    }
    type XFillRectangle =
        unsafe extern "C" fn(Display, Xid, GC, c_int, c_int, c_uint, c_uint) -> c_int;
    type XDrawLine = unsafe extern "C" fn(Display, Xid, GC, c_int, c_int, c_int, c_int) -> c_int;
    type XFillArc =
        unsafe extern "C" fn(Display, Xid, GC, c_int, c_int, c_uint, c_uint, c_int, c_int) -> c_int;
    type XDrawString =
        unsafe extern "C" fn(Display, Xid, GC, c_int, c_int, *const c_char, c_int) -> c_int;
    type XChangeProperty =
        unsafe extern "C" fn(Display, Xid, Xid, Xid, c_int, c_int, *const u8, c_int) -> c_int;
    #[cfg(test)]
    type XGetWindowProperty = unsafe extern "C" fn(
        Display,
        Xid,
        Xid,
        isize,
        isize,
        c_int,
        Xid,
        *mut Xid,
        *mut c_int,
        *mut c_ulong,
        *mut c_ulong,
        *mut *mut u8,
    ) -> c_int;
    #[cfg(test)]
    type XQueryTree =
        unsafe extern "C" fn(Display, Xid, *mut Xid, *mut Xid, *mut *mut Xid, *mut u32) -> c_int;
    #[cfg(test)]
    type XErrorHandler = unsafe extern "C" fn(Display, *mut c_void) -> c_int;
    #[cfg(test)]
    type XSetErrorHandler = unsafe extern "C" fn(Option<XErrorHandler>) -> Option<XErrorHandler>;
    #[cfg(test)]
    type XFree = unsafe extern "C" fn(*mut c_void) -> c_int;
    #[cfg(test)]
    type XGetGeometry = unsafe extern "C" fn(
        Display,
        Xid,
        *mut Xid,
        *mut c_int,
        *mut c_int,
        *mut u32,
        *mut u32,
        *mut u32,
        *mut u32,
    ) -> c_int;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XButtonEvent {
        type_: c_int,
        serial: c_ulong,
        send_event: c_int,
        display: Display,
        window: Xid,
        root: Xid,
        subwindow: Xid,
        time: c_ulong,
        x: c_int,
        y: c_int,
        x_root: c_int,
        y_root: c_int,
        state: c_uint,
        button: c_uint,
        same_screen: c_int,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XMotionEvent {
        type_: c_int,
        serial: c_ulong,
        send_event: c_int,
        display: Display,
        window: Xid,
        root: Xid,
        subwindow: Xid,
        time: c_ulong,
        x: c_int,
        y: c_int,
        x_root: c_int,
        y_root: c_int,
        state: c_uint,
        is_hint: c_char,
        same_screen: c_int,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct XKeyEvent {
        type_: c_int,
        serial: c_ulong,
        send_event: c_int,
        display: Display,
        window: Xid,
        root: Xid,
        subwindow: Xid,
        time: c_ulong,
        x: c_int,
        y: c_int,
        x_root: c_int,
        y_root: c_int,
        state: c_uint,
        keycode: c_uint,
        same_screen: c_int,
    }

    #[repr(C)]
    union XEvent {
        type_: c_int,
        button: XButtonEvent,
        motion: XMotionEvent,
        key: XKeyEvent,
        pad: [c_ulong; 24],
    }

    const KEY_PRESS: c_int = 2;
    const BUTTON_PRESS: c_int = 4;
    const BUTTON_RELEASE: c_int = 5;
    const MOTION_NOTIFY: c_int = 6;
    const EXPOSE: c_int = 12;
    const EXPOSURE_MASK: isize = 1 << 15;
    const KEY_PRESS_MASK: isize = 1;
    const BUTTON_PRESS_MASK: isize = 1 << 2;
    const BUTTON_RELEASE_MASK: isize = 1 << 3;
    const POINTER_MOTION_MASK: isize = 1 << 6;
    const BUTTON_MOTION_MASK: isize = 1 << 8;
    const LINE_SOLID: c_int = 0;
    const CAP_ROUND: c_int = 2;
    const JOIN_ROUND: c_int = 0;
    const GRAB_MODE_ASYNC: c_int = 1;
    const GRAB_SUCCESS: c_int = 0;
    const GRAB_NOT_VIEWABLE: c_int = 3;
    const CURRENT_TIME: c_ulong = 0;

    struct Xlib {
        // Keep the library loaded for the process lifetime; the copied symbols
        // remain owned by this handle.
        _library: Library,
        #[cfg(test)]
        query_tree: XQueryTree,
        #[cfg(test)]
        set_error_handler: XSetErrorHandler,
        #[cfg(test)]
        free: XFree,
        #[cfg(test)]
        get_geometry: XGetGeometry,
        open_display: XOpenDisplay,
        close_display: XCloseDisplay,
        #[allow(dead_code)]
        // Test-parent creation uses this; production embedding receives a parent.
        default_root_window: XDefaultRootWindow,
        create_simple_window: XCreateSimpleWindow,
        map_window: XMapWindow,
        resize_window: XResizeWindow,
        sync: XSync,
        flush: XFlush,
        intern_atom: XInternAtom,
        connection_number: XConnectionNumber,
        select_input: XSelectInput,
        set_input_focus: XSetInputFocus,
        #[cfg(test)]
        get_input_focus: XGetInputFocus,
        lookup_string: XLookupString,
        pending: XPending,
        next_event: XNextEvent,
        grab_pointer: XGrabPointer,
        ungrab_pointer: XUngrabPointer,
        create_gc: XCreateGC,
        free_gc: XFreeGC,
        set_foreground: XSetForeground,
        set_line_attributes: XSetLineAttributes,
        set_clip_rectangles: XSetClipRectangles,
        set_clip_mask: XSetClipMask,
        fill_rectangle: XFillRectangle,
        draw_line: XDrawLine,
        fill_arc: XFillArc,
        draw_string: XDrawString,
        change_property: XChangeProperty,
        #[cfg(test)]
        get_window_property: XGetWindowProperty,
    }

    unsafe fn load_xlib() -> Option<Xlib> {
        let library = unsafe { Library::new("libX11.so.6") }
            .or_else(|_| unsafe { Library::new("libX11.so") })
            .ok()?;
        unsafe {
            Some(Xlib {
                open_display: *library.get::<XOpenDisplay>(b"XOpenDisplay\0").ok()?,
                close_display: *library.get::<XCloseDisplay>(b"XCloseDisplay\0").ok()?,
                default_root_window: *library
                    .get::<XDefaultRootWindow>(b"XDefaultRootWindow\0")
                    .ok()?,
                create_simple_window: *library
                    .get::<XCreateSimpleWindow>(b"XCreateSimpleWindow\0")
                    .ok()?,
                map_window: *library.get::<XMapWindow>(b"XMapWindow\0").ok()?,
                resize_window: *library.get::<XResizeWindow>(b"XResizeWindow\0").ok()?,
                sync: *library.get::<XSync>(b"XSync\0").ok()?,
                flush: *library.get::<XFlush>(b"XFlush\0").ok()?,
                intern_atom: *library.get::<XInternAtom>(b"XInternAtom\0").ok()?,
                connection_number: *library
                    .get::<XConnectionNumber>(b"XConnectionNumber\0")
                    .ok()?,
                select_input: *library.get::<XSelectInput>(b"XSelectInput\0").ok()?,
                set_input_focus: *library.get::<XSetInputFocus>(b"XSetInputFocus\0").ok()?,
                #[cfg(test)]
                get_input_focus: *library.get::<XGetInputFocus>(b"XGetInputFocus\0").ok()?,
                lookup_string: *library.get::<XLookupString>(b"XLookupString\0").ok()?,
                pending: *library.get::<XPending>(b"XPending\0").ok()?,
                next_event: *library.get::<XNextEvent>(b"XNextEvent\0").ok()?,
                grab_pointer: *library.get::<XGrabPointer>(b"XGrabPointer\0").ok()?,
                ungrab_pointer: *library.get::<XUngrabPointer>(b"XUngrabPointer\0").ok()?,
                create_gc: *library.get::<XCreateGC>(b"XCreateGC\0").ok()?,
                free_gc: *library.get::<XFreeGC>(b"XFreeGC\0").ok()?,
                set_foreground: *library.get::<XSetForeground>(b"XSetForeground\0").ok()?,
                set_line_attributes: *library
                    .get::<XSetLineAttributes>(b"XSetLineAttributes\0")
                    .ok()?,
                set_clip_rectangles: *library
                    .get::<XSetClipRectangles>(b"XSetClipRectangles\0")
                    .ok()?,
                set_clip_mask: *library.get::<XSetClipMask>(b"XSetClipMask\0").ok()?,
                fill_rectangle: *library.get::<XFillRectangle>(b"XFillRectangle\0").ok()?,
                draw_line: *library.get::<XDrawLine>(b"XDrawLine\0").ok()?,
                fill_arc: *library.get::<XFillArc>(b"XFillArc\0").ok()?,
                draw_string: *library.get::<XDrawString>(b"XDrawString\0").ok()?,
                change_property: *library.get::<XChangeProperty>(b"XChangeProperty\0").ok()?,
                #[cfg(test)]
                get_window_property: *library
                    .get::<XGetWindowProperty>(b"XGetWindowProperty\0")
                    .ok()?,
                #[cfg(test)]
                query_tree: *library.get::<XQueryTree>(b"XQueryTree\0").ok()?,
                #[cfg(test)]
                set_error_handler: *library
                    .get::<XSetErrorHandler>(b"XSetErrorHandler\0")
                    .ok()?,
                #[cfg(test)]
                free: *library.get::<XFree>(b"XFree\0").ok()?,
                #[cfg(test)]
                get_geometry: *library.get::<XGetGeometry>(b"XGetGeometry\0").ok()?,
                _library: library,
            })
        }
    }

    fn xlib() -> Option<&'static Xlib> {
        static XLIB: OnceLock<Option<Xlib>> = OnceLock::new();
        XLIB.get_or_init(|| unsafe { load_xlib() }).as_ref()
    }

    fn x11_serial() -> MutexGuard<'static, ()> {
        static X11_SERIAL: Mutex<()> = Mutex::new(());
        X11_SERIAL.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn valid_size(width: u32, height: u32) -> bool {
        [width, height]
            .into_iter()
            .all(|value| (1..=65535).contains(&value))
    }

    // XDrawString consumes bytes in the core font encoding, not UTF-8. The
    // stock core fonts encountered in hosts use ISO-8859-1 for these bytes;
    // preserve that repertoire and use explicit ASCII replacements outside it.
    fn x11_text_bytes(text: &str) -> Cow<'_, [u8]> {
        if text.is_ascii() {
            return Cow::Borrowed(text.as_bytes());
        }
        let mut bytes = Vec::with_capacity(text.len());
        for character in text.chars() {
            match character {
                '→' => bytes.extend_from_slice(b"->"),
                '←' => bytes.extend_from_slice(b"<-"),
                '↔' => bytes.extend_from_slice(b"<->"),
                '–' | '—' | '−' => bytes.push(b'-'),
                '…' => bytes.extend_from_slice(b"..."),
                '∞' => bytes.extend_from_slice(b"inf"),
                '≈' => bytes.push(b'~'),
                '♭' => bytes.push(b'b'),
                '♯' => bytes.push(b'#'),
                character if u32::from(character) <= 0xff => bytes.push(character as u8),
                _ => bytes.push(b'?'),
            }
        }
        Cow::Owned(bytes)
    }

    #[cfg(test)]
    unsafe extern "C" fn ignore_x_error(_: Display, _: *mut c_void) -> c_int {
        0
    }

    pub(crate) struct NativeWindow {
        display: Display,
        window: Xid,
        parent: Xid,
        gc: GC,
        #[cfg(test)]
        last_paint: RefCell<Vec<super::PaintCommand>>,
    }

    impl NativeWindow {
        fn create(parent: Xid, width: u32, height: u32) -> Option<Self> {
            if parent == 0 || !valid_size(width, height) {
                return None;
            }
            let x = xlib()?;
            let _serial = x11_serial();
            unsafe {
                let display = (x.open_display)(std::ptr::null());
                if display.is_null() {
                    return None;
                }
                let window = (x.create_simple_window)(
                    display,
                    parent,
                    0,
                    0,
                    width,
                    height,
                    0,
                    0,
                    0x0018_2028,
                );
                if window == 0 {
                    (x.close_display)(display);
                    return None;
                }
                let gc = (x.create_gc)(display, window, 0, std::ptr::null_mut());
                if gc.is_null() {
                    (x.close_display)(display);
                    return None;
                }
                // Pointer motion/buttons are native editor input. Key presses
                // are selected too, but only reach this child while the
                // browser search explicitly holds native keyboard focus.
                let _ = (x.select_input)(
                    display,
                    window,
                    EXPOSURE_MASK
                        | KEY_PRESS_MASK
                        | BUTTON_PRESS_MASK
                        | BUTTON_RELEASE_MASK
                        | POINTER_MOTION_MASK
                        | BUTTON_MOTION_MASK,
                );
                let xembed_info = (x.intern_atom)(display, c"_XEMBED_INFO".as_ptr(), 0);
                if xembed_info == 0 {
                    (x.close_display)(display);
                    return None;
                }
                let set_xembed_info = |flags: c_ulong| {
                    let xembed_data = [0 as c_ulong, flags];
                    (x.change_property)(
                        display,
                        window,
                        xembed_info,
                        xembed_info,
                        32,
                        0,
                        xembed_data.as_ptr().cast(),
                        2,
                    ) != 0
                };
                // XEmbed protocol version 0 starts unmapped; publish the
                // mapped flag only after the child is actually mapped.
                if !set_xembed_info(0)
                    || (x.map_window)(display, window) == 0
                    || !set_xembed_info(1)
                {
                    (x.close_display)(display);
                    return None;
                }
                (x.sync)(display, 0);
                Some(Self {
                    display,
                    window,
                    parent,
                    gc,
                    #[cfg(test)]
                    last_paint: RefCell::new(Vec::new()),
                })
            }
        }

        pub(crate) fn runtime_available() -> bool {
            xlib().is_some()
        }

        pub(crate) fn create_child(parent: *mut c_void, width: u32, height: u32) -> Option<Self> {
            Self::create(parent as Xid, width, height)
        }

        #[cfg(test)]
        pub(crate) fn create_test_parent(width: u32, height: u32) -> Option<Self> {
            if std::env::var_os("DISPLAY").is_none() || !valid_size(width, height) {
                return None;
            }
            let x = xlib()?;
            let _serial = x11_serial();
            unsafe {
                let display = (x.open_display)(std::ptr::null());
                if display.is_null() {
                    return None;
                }
                let parent = (x.create_simple_window)(
                    display,
                    (x.default_root_window)(display),
                    16,
                    16,
                    width,
                    height,
                    0,
                    0,
                    0x0000_0000,
                );
                if parent == 0 {
                    (x.close_display)(display);
                    return None;
                }
                if (x.map_window)(display, parent) == 0 {
                    (x.close_display)(display);
                    return None;
                }
                (x.sync)(display, 0);
                Some(Self {
                    display,
                    window: parent,
                    parent,
                    gc: std::ptr::null_mut(),
                    #[cfg(test)]
                    last_paint: RefCell::new(Vec::new()),
                })
            }
        }

        #[cfg(test)]
        pub(crate) fn handle(&self) -> usize {
            self.window as usize
        }

        #[cfg(test)]
        pub(crate) fn child_size(&self, child: usize) -> Option<(u32, u32)> {
            let x = xlib()?;
            let _serial = x11_serial();
            unsafe {
                let mut root = 0;
                let mut x_position = 0;
                let mut y_position = 0;
                let mut width = 0;
                let mut height = 0;
                let mut border = 0;
                let mut depth = 0;
                ((x.get_geometry)(
                    self.display,
                    child as Xid,
                    &mut root,
                    &mut x_position,
                    &mut y_position,
                    &mut width,
                    &mut height,
                    &mut border,
                    &mut depth,
                ) != 0)
                    .then_some((width, height))
            }
        }

        #[cfg(test)]
        pub(crate) fn has_child(&self, child: usize) -> bool {
            let Some(x) = xlib() else { return false };
            let _serial = x11_serial();
            unsafe {
                let mut root = 0;
                let mut parent = 0;
                let mut children = std::ptr::null_mut();
                let mut count = 0;
                // Xlib reports protocol errors through a process-global hook
                // whose default action exits the host process. Keep this
                // test-only lifetime probe non-fatal; production embedding
                // never issues XQueryTree.
                let previous_handler = (x.set_error_handler)(Some(ignore_x_error));
                let status = (x.query_tree)(
                    self.display,
                    self.window,
                    &mut root,
                    &mut parent,
                    &mut children,
                    &mut count,
                );
                let _ = (x.set_error_handler)(previous_handler);
                if status == 0 {
                    return false;
                }
                let found = !children.is_null()
                    && std::slice::from_raw_parts(children, count as usize)
                        .contains(&(child as Xid));
                if !children.is_null() {
                    (x.free)(children.cast());
                }
                found
            }
        }

        #[cfg(test)]
        pub(crate) fn child_xembed_info(&self, child: usize) -> Option<(u32, u32)> {
            let x = xlib()?;
            let _serial = x11_serial();
            unsafe {
                let atom = (x.intern_atom)(self.display, c"_XEMBED_INFO".as_ptr(), 1);
                if atom == 0 {
                    return None;
                }
                let mut actual_type = 0;
                let mut actual_format = 0;
                let mut item_count = 0;
                let mut bytes_after = 0;
                let mut property = std::ptr::null_mut();
                if (x.get_window_property)(
                    self.display,
                    child as Xid,
                    atom,
                    0,
                    2,
                    0,
                    atom,
                    &mut actual_type,
                    &mut actual_format,
                    &mut item_count,
                    &mut bytes_after,
                    &mut property,
                ) != 0
                {
                    return None;
                }
                if property.is_null() {
                    return None;
                }
                let values = std::slice::from_raw_parts(property.cast::<c_ulong>(), 2);
                let result = (actual_type == atom
                    && actual_format == 32
                    && item_count == 2
                    && bytes_after == 0
                    && values[0] <= c_ulong::from(u32::MAX)
                    && values[1] <= c_ulong::from(u32::MAX))
                .then(|| (values[0] as u32, values[1] as u32));
                (x.free)(property.cast());
                result
            }
        }

        pub(crate) fn focus_keyboard(&self) {
            const REVERT_TO_PARENT: c_int = 2;
            let Some(x) = xlib() else { return };
            let _serial = x11_serial();
            unsafe {
                let _ =
                    (x.set_input_focus)(self.display, self.window, REVERT_TO_PARENT, CURRENT_TIME);
                let _ = (x.flush)(self.display);
            }
        }

        pub(crate) fn unfocus_keyboard(&self) {
            const REVERT_TO_PARENT: c_int = 2;
            let Some(x) = xlib() else { return };
            let _serial = x11_serial();
            unsafe {
                let target = if self.parent != 0 {
                    self.parent
                } else {
                    self.window
                };
                let _ = (x.set_input_focus)(self.display, target, REVERT_TO_PARENT, CURRENT_TIME);
                let _ = (x.flush)(self.display);
            }
        }

        #[cfg(test)]
        pub(crate) fn keyboard_focus_target(&self) -> Option<usize> {
            let x = xlib()?;
            let _serial = x11_serial();
            unsafe {
                let _ = (x.sync)(self.display, 0);
                let mut focus = 0;
                let mut revert_to = 0;
                let _ = (x.get_input_focus)(self.display, &mut focus, &mut revert_to);
                (focus != 0).then_some(focus as usize)
            }
        }

        pub(crate) fn grab_pointer(&self) -> bool {
            let Some(x) = xlib() else { return false };
            let mask = (BUTTON_RELEASE_MASK | POINTER_MOTION_MASK | BUTTON_MOTION_MASK) as c_uint;
            let grab = || {
                let _serial = x11_serial();
                unsafe {
                    (x.grab_pointer)(
                        self.display,
                        self.window,
                        0,
                        mask,
                        GRAB_MODE_ASYNC,
                        GRAB_MODE_ASYNC,
                        0,
                        0,
                        CURRENT_TIME,
                    )
                }
            };
            let result = grab();
            if result == GRAB_SUCCESS {
                return true;
            }
            if result != GRAB_NOT_VIEWABLE {
                return false;
            }
            // A host can deliver the first click before the window manager
            // has finished making a newly attached child viewable. Keep the
            // retry bounded and preserve the existing cancellation behavior
            // for genuinely unviewable or already-grabbed windows.
            std::thread::sleep(std::time::Duration::from_millis(10));
            grab() == GRAB_SUCCESS
        }

        pub(crate) fn ungrab_pointer(&self) {
            let Some(x) = xlib() else { return };
            let _serial = x11_serial();
            unsafe {
                let _ = (x.ungrab_pointer)(self.display, CURRENT_TIME);
                let _ = (x.flush)(self.display);
            }
        }

        pub(crate) fn paint(&self, commands: &[super::PaintCommand]) {
            if self.gc.is_null() {
                return;
            }
            let Some(x) = xlib() else { return };
            #[cfg(test)]
            self.last_paint.replace(commands.to_vec());
            let _serial = x11_serial();
            unsafe {
                (x.set_clip_mask)(self.display, self.gc, 0);
                for command in commands {
                    match command {
                        super::PaintCommand::FillRect {
                            x: x_position,
                            y,
                            width,
                            height,
                            color,
                        } => {
                            (x.set_foreground)(self.display, self.gc, c_ulong::from(*color));
                            (x.fill_rectangle)(
                                self.display,
                                self.window,
                                self.gc,
                                *x_position,
                                *y,
                                (*width).min(u32::from(u16::MAX)),
                                (*height).min(u32::from(u16::MAX)),
                            );
                        }
                        super::PaintCommand::PushClip {
                            x: x_position,
                            y,
                            width,
                            height,
                        } => {
                            let mut rectangle = XRectangle {
                                x: 0,
                                y: 0,
                                width: (*width).min(u32::from(u16::MAX)) as u16,
                                height: (*height).min(u32::from(u16::MAX)) as u16,
                            };
                            (x.set_clip_rectangles)(
                                self.display,
                                self.gc,
                                *x_position,
                                *y,
                                &mut rectangle,
                                1,
                                0,
                            );
                        }
                        super::PaintCommand::PopClip => {
                            (x.set_clip_mask)(self.display, self.gc, 0);
                        }
                        super::PaintCommand::Line {
                            x1,
                            y1,
                            x2,
                            y2,
                            width,
                            color,
                        } => {
                            (x.set_foreground)(self.display, self.gc, c_ulong::from(*color));
                            (x.set_line_attributes)(
                                self.display,
                                self.gc,
                                (*width).max(1),
                                LINE_SOLID,
                                CAP_ROUND,
                                JOIN_ROUND,
                            );
                            (x.draw_line)(self.display, self.window, self.gc, *x1, *y1, *x2, *y2);
                        }
                        super::PaintCommand::FillArc {
                            x: x_position,
                            y,
                            width,
                            height,
                            start,
                            extent,
                            color,
                        } => {
                            (x.set_foreground)(self.display, self.gc, c_ulong::from(*color));
                            (x.fill_arc)(
                                self.display,
                                self.window,
                                self.gc,
                                *x_position,
                                *y,
                                (*width).min(u32::from(u16::MAX)),
                                (*height).min(u32::from(u16::MAX)),
                                *start,
                                *extent,
                            );
                        }
                        super::PaintCommand::Text {
                            x: x_position,
                            y,
                            text,
                            color,
                            ..
                        } => {
                            (x.set_foreground)(self.display, self.gc, c_ulong::from(*color));
                            let bytes = x11_text_bytes(text);
                            let len = bytes.len().min(i32::MAX as usize) as c_int;
                            (x.draw_string)(
                                self.display,
                                self.window,
                                self.gc,
                                *x_position,
                                *y,
                                bytes.as_ptr().cast(),
                                len,
                            );
                        }
                    }
                }
                // Painting is asynchronous in X11. Complete it before returning
                // so a host that incorrectly destroys the parent immediately
                // after a UI-thread callback cannot reorder child destruction
                // ahead of already-emitted draw requests on this connection.
                (x.sync)(self.display, 0);
            }
        }

        #[cfg(test)]
        pub(crate) fn last_paint_commands(&self) -> Vec<super::PaintCommand> {
            self.last_paint.borrow().clone()
        }

        pub(crate) fn poll_events(&self) -> Vec<super::NativeInputEvent> {
            let Some(x) = xlib() else { return Vec::new() };
            let _serial = x11_serial();
            let mut events = Vec::new();
            unsafe {
                while (x.pending)(self.display) > 0 {
                    let mut event = XEvent { pad: [0; 24] };
                    let _ = (x.next_event)(self.display, &mut event);
                    match event.type_ {
                        EXPOSE => events.push(super::NativeInputEvent::Expose),
                        KEY_PRESS => {
                            let mut key = event.key;
                            let mut text = [0 as c_char; 16];
                            let mut keysym = 0 as c_ulong;
                            let len = (x.lookup_string)(
                                &mut key,
                                text.as_mut_ptr(),
                                text.len() as c_int,
                                &mut keysym,
                                std::ptr::null_mut(),
                            );
                            events.push(super::NativeInputEvent::KeyPress {
                                keysym: keysym.min(c_ulong::from(u32::MAX)) as u32,
                                text: if len > 0 { text[0] as u8 } else { 0 },
                                state: key.state,
                            });
                        }
                        BUTTON_PRESS => {
                            let button = event.button;
                            events.push(super::NativeInputEvent::ButtonPress {
                                x: button.x,
                                y: button.y,
                                button: button.button,
                                state: button.state,
                            });
                        }
                        BUTTON_RELEASE => {
                            let button = event.button;
                            events.push(super::NativeInputEvent::ButtonRelease {
                                x: button.x,
                                y: button.y,
                                button: button.button,
                                state: button.state,
                            });
                        }
                        MOTION_NOTIFY => {
                            let motion = event.motion;
                            events.push(super::NativeInputEvent::Motion {
                                x: motion.x,
                                y: motion.y,
                                state: motion.state,
                            });
                        }
                        _ => {}
                    }
                }
            }
            events
        }

        pub(crate) fn event_fd(&self) -> Option<i32> {
            xlib().map(|x| unsafe { (x.connection_number)(self.display) })
        }

        pub(crate) fn resize(&self, width: u32, height: u32) {
            let Some(x) = xlib() else { return };
            let _serial = x11_serial();
            if valid_size(width, height) {
                unsafe {
                    (x.resize_window)(self.display, self.window, width, height);
                    (x.sync)(self.display, 0);
                }
            }
        }
    }

    impl Drop for NativeWindow {
        fn drop(&mut self) {
            let Some(x) = xlib() else { return };
            let _serial = x11_serial();
            unsafe {
                // Closing the display makes the server destroy windows owned by
                // this connection. Do not issue XDestroyWindow explicitly: if a
                // host incorrectly destroys the parent first, the child may
                // already be gone and Xlib's default BadWindow handler exits the
                // whole host process.
                if !self.gc.is_null() {
                    (x.free_gc)(self.display, self.gc);
                }
                (x.close_display)(self.display);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::x11_text_bytes;

        #[test]
        fn x11_text_bytes_use_legacy_encoding_not_utf8_mojibake() {
            assert_eq!(x11_text_bytes("plain ASCII").as_ref(), b"plain ASCII");
            assert_eq!(
                x11_text_bytes("A · B ±36 × 2 → — Résonance Ø — … −∞ ≈ ♭ ♯").as_ref(),
                b"A \xB7 B \xB136 \xD7 2 -> - R\xE9sonance \xD8 - ... -inf ~ b #"
            );
        }
    }
}

#[cfg(target_os = "macos")]
mod macos {
    pub(crate) struct NativeWindow;

    impl NativeWindow {
        pub(crate) fn runtime_available() -> bool {
            false
        }

        pub(crate) fn create_child(_: *mut std::ffi::c_void, _: u32, _: u32) -> Option<Self> {
            None
        }

        #[cfg(test)]
        pub(crate) fn create_test_parent(_: u32, _: u32) -> Option<Self> {
            None
        }

        #[cfg(test)]
        pub(crate) fn handle(&self) -> usize {
            0
        }

        #[cfg(test)]
        pub(crate) fn child_size(&self, _: usize) -> Option<(u32, u32)> {
            None
        }

        #[cfg(test)]
        pub(crate) fn has_child(&self, _: usize) -> bool {
            false
        }

        pub(crate) fn resize(&self, _: u32, _: u32) {}
    }
}
