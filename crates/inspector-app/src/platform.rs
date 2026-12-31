use gpui::{
    App, Bounds, TitlebarOptions, Window, WindowBackgroundAppearance, WindowBounds, WindowOptions,
    point, px, size,
};
use inspector_protocol::WindowKind;

pub const DEFAULT_MAIN_WIDTH: f32 = 1380.0;
pub const DEFAULT_MAIN_HEIGHT: f32 = 860.0;
pub const MIN_MAIN_WIDTH: f32 = 960.0;
pub const MIN_MAIN_HEIGHT: f32 = 640.0;

pub const DEFAULT_NET_WIDTH: f32 = 980.0;
pub const DEFAULT_NET_HEIGHT: f32 = 700.0;
pub const MIN_NET_WIDTH: f32 = 640.0;
pub const MIN_NET_HEIGHT: f32 = 440.0;

pub const DEFAULT_ADB_WIDTH: f32 = 1060.0;
pub const DEFAULT_ADB_HEIGHT: f32 = 720.0;
pub const MIN_ADB_WIDTH: f32 = 720.0;
pub const MIN_ADB_HEIGHT: f32 = 480.0;

/// Unified window creation template shared across Main, Network, and ADB windows.
pub fn build_window_options(
    title: &'static str,
    width: f32,
    height: f32,
    min_width: f32,
    min_height: f32,
    cx: &mut App,
) -> WindowOptions {
    let bounds = Bounds::centered(None, size(px(width), px(height)), cx);
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(min_width), px(min_height))),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: cfg!(target_os = "macos").then(|| point(px(14.0), px(15.0))),
        }),
        window_background: if cfg!(target_os = "macos") {
            WindowBackgroundAppearance::Blurred
        } else {
            WindowBackgroundAppearance::Opaque
        },
        focus: true,
        show: true,
        ..Default::default()
    }
}

pub fn main_window_options(cx: &mut App) -> WindowOptions {
    build_window_options(
        "Android UI Inspector",
        DEFAULT_MAIN_WIDTH,
        DEFAULT_MAIN_HEIGHT,
        MIN_MAIN_WIDTH,
        MIN_MAIN_HEIGHT,
        cx,
    )
}

pub fn network_window_options(cx: &mut App) -> WindowOptions {
    build_window_options(
        "网络请求 · Android UI Inspector",
        DEFAULT_NET_WIDTH,
        DEFAULT_NET_HEIGHT,
        MIN_NET_WIDTH,
        MIN_NET_HEIGHT,
        cx,
    )
}

pub fn adb_window_options(cx: &mut App) -> WindowOptions {
    build_window_options(
        "ADB 命令中心 · Android UI Inspector",
        DEFAULT_ADB_WIDTH,
        DEFAULT_ADB_HEIGHT,
        MIN_ADB_WIDTH,
        MIN_ADB_HEIGHT,
        cx,
    )
}

/// Left padding required on macOS when `appears_transparent: true` to clear native traffic lights.
pub const fn macos_traffic_light_gutter() -> f32 {
    if cfg!(target_os = "macos") {
        80.0
    } else {
        14.0
    }
}

/// Platform-aware modifier prefix (`⌘` on macOS, `Ctrl+` elsewhere).
pub const fn primary_shortcut_prefix() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl+"
    }
}

/// Domain-level display label for Android window categories (shared by `state` and `views`).
pub fn window_kind_label(kind: WindowKind) -> &'static str {
    match kind {
        WindowKind::Activity => "Activity",
        WindowKind::Dialog => "Dialog",
        WindowKind::PopupWindow => "PopupWindow",
        WindowKind::Toast => "Toast",
        WindowKind::Other => "Window",
    }
}

#[cfg(target_os = "macos")]
unsafe fn ns_window_for(window: &Window) -> Option<*mut objc2::runtime::AnyObject> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let raw = HasWindowHandle::window_handle(window).ok()?.as_raw();
    let RawWindowHandle::AppKit(appkit) = raw else {
        return None;
    };
    let ns_view = appkit.ns_view.as_ptr().cast::<objc2::runtime::AnyObject>();
    if ns_view.is_null() {
        return None;
    }
    let ns_window: *mut objc2::runtime::AnyObject = unsafe { objc2::msg_send![ns_view, window] };
    (!ns_window.is_null()).then_some(ns_window)
}

/// Hides a standalone window without destroying its GPUI entity, Metal layer, or scroll caches
/// so subsequent re-opening completes in `< 5 ms`. On macOS, `orderOut:` also removes the window
/// from `AXWindows`, preserving native close/reopen semantics.
#[cfg(target_os = "macos")]
pub fn hide_window(window: &Window) -> bool {
    // SAFETY: `ns_window_for` returns a valid live NSWindow pointer belonging to `window` on the
    // main thread; `orderOut:nil` is a standard AppKit method with no ownership transfer.
    unsafe {
        if let Some(ns_window) = ns_window_for(window) {
            let _: () = objc2::msg_send![
                ns_window,
                orderOut: std::ptr::null::<objc2::runtime::AnyObject>()
            ];
            return true;
        }
    }
    false
}

#[cfg(not(target_os = "macos"))]
pub fn hide_window(_window: &Window) -> bool {
    false
}

/// Brings a previously hidden standalone window back to the front and activates it in `< 5 ms`.
#[cfg(target_os = "macos")]
pub fn show_and_focus_window(window: &Window) {
    // SAFETY: `ns_window_for` returns a live NSWindow pointer on the main thread.
    unsafe {
        if let Some(ns_window) = ns_window_for(window) {
            let content_view: *mut objc2::runtime::AnyObject =
                objc2::msg_send![ns_window, contentView];
            if !content_view.is_null() {
                let _: () = objc2::msg_send![content_view, setNeedsDisplay: true];
            }
            let _: () = objc2::msg_send![
                ns_window,
                makeKeyAndOrderFront: std::ptr::null::<objc2::runtime::AnyObject>()
            ];
            return;
        }
    }
    window.activate_window();
}

#[cfg(not(target_os = "macos"))]
pub fn show_and_focus_window(window: &Window) {
    window.activate_window();
}

/// Queries whether the native window is currently visible on screen (not `orderOut:` hidden).
#[cfg(target_os = "macos")]
pub fn is_window_visible(window: &Window) -> bool {
    // SAFETY: `ns_window_for` returns a live NSWindow pointer on the main thread.
    unsafe {
        if let Some(ns_window) = ns_window_for(window) {
            let visible: bool = objc2::msg_send![ns_window, isVisible];
            return visible;
        }
    }
    true
}

#[cfg(not(target_os = "macos"))]
pub fn is_window_visible(_window: &Window) -> bool {
    true
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Copy, Clone)]
struct MacPoint {
    x: f64,
    y: f64,
}

#[cfg(target_os = "macos")]
unsafe impl objc2::Encode for MacPoint {
    const ENCODING: objc2::Encoding =
        objc2::Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
}

#[cfg(target_os = "macos")]
unsafe extern "C" fn window_accessibility_hit_test(
    this: &objc2::runtime::AnyObject,
    _cmd: objc2::runtime::Sel,
    point: MacPoint,
) -> *mut objc2::runtime::AnyObject {
    // SAFETY: `this` is a valid NSWindow instance; forwarding `accessibilityHitTest:` to its
    // AccessKit-subclassed `contentView` makes macOS `AXUIElementCopyElementAtPosition` resolve
    // individual controls instead of stopping at `AXWindow`.
    unsafe {
        let content_view: *mut objc2::runtime::AnyObject = objc2::msg_send![this, contentView];
        if content_view.is_null() {
            std::ptr::null_mut()
        } else {
            objc2::msg_send![content_view, accessibilityHitTest: point]
        }
    }
}

/// Installs an Objective-C `accessibilityHitTest:` forwarder on the window's `NSWindow` subclass
/// so macOS accessibility hit-testing delegates into GPUI's AccessKit-subclassed `contentView`.
#[cfg(target_os = "macos")]
pub fn install_accessibility_hit_test_forwarder(window: &Window) {
    use objc2::runtime::{AnyObject, Imp, Sel};
    use objc2::{ffi, sel};

    // SAFETY: `ns_window_for` returns a live NSWindow pointer on the main thread; `class_addMethod`
    // is idempotent once added and matches Objective-C encoding `@@:{CGPoint=dd}`.
    unsafe {
        let Some(ns_window) = ns_window_for(window) else {
            return;
        };
        let cls = ffi::object_getClass(ns_window.cast_const()).cast_mut();
        if cls.is_null() {
            return;
        }
        let imp: Imp = std::mem::transmute::<
            unsafe extern "C" fn(&AnyObject, Sel, MacPoint) -> *mut AnyObject,
            Imp,
        >(window_accessibility_hit_test);
        let _ = ffi::class_addMethod(
            cls,
            sel!(accessibilityHitTest:),
            imp,
            c"@@:{CGPoint=dd}".as_ptr(),
        );
    }
}

#[cfg(not(target_os = "macos"))]
pub fn install_accessibility_hit_test_forwarder(_window: &Window) {}
