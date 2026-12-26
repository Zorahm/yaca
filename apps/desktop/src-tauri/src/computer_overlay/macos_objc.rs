//! Minimal C-ABI Objective-C runtime and AppKit/Foundation FFI helpers for
//! macOS Computer Use window management, focus preservation, and non-activating
//! floating panels.
//!
//! All `objc_msgSend` invocations cast to an exact non-variadic function pointer
//! signature (valid on both `aarch64` and `x86_64` macOS), and struct returns
//! larger than 16 bytes (`CGRect`) dispatch through `objc_msgSend_stret` on
//! `x86_64`.

use std::ffi::{c_char, c_void, CString};
use std::mem::transmute;
use std::ptr;
use std::sync::mpsc;
use std::time::Duration;

use tauri::AppHandle;

use super::macos_model::MacRect;

pub type Id = *mut c_void;
pub type Class = *mut c_void;
pub type Sel = *const c_void;
pub type ObjcBool = i8;

pub const NIL: Id = ptr::null_mut();
pub const YES: ObjcBool = 1;
pub const NO: ObjcBool = 0;

// AppKit constants verified against macOS SDK headers.
pub const NS_WINDOW_STYLE_MASK_BORDERLESS: usize = 0;
pub const NS_WINDOW_STYLE_MASK_NONACTIVATING_PANEL: usize = 1 << 7;
pub const NS_BACKING_STORE_BUFFERED: usize = 2;
pub const NS_FLOATING_WINDOW_LEVEL: isize = 3;
pub const NS_WINDOW_COLLECTION_CAN_JOIN_ALL_SPACES: usize = 1 << 0;
pub const NS_WINDOW_COLLECTION_STATIONARY: usize = 1 << 4;
pub const NS_WINDOW_COLLECTION_IGNORES_CYCLE: usize = 1 << 6;
pub const NS_WINDOW_COLLECTION_FULL_SCREEN_AUXILIARY: usize = 1 << 8;
pub const NS_WINDOW_SHARING_NONE: usize = 0;
pub const NS_WINDOW_SHARING_READ_ONLY: usize = 1;
pub const NS_APPLICATION_ACTIVATE_IGNORING_OTHER_APPS: usize = 1 << 1;
pub const NS_UTF8_STRING_ENCODING: usize = 4;
pub const NS_LINE_BREAK_BY_WORD_WRAPPING: usize = 0;
pub const NS_LINE_BREAK_BY_TRUNCATING_TAIL: usize = 4;
pub const NS_BUTTON_TYPE_MOMENTARY_CHANGE: usize = 5;
pub const NS_FOCUS_RING_TYPE_NONE: usize = 1;

pub const NS_FONT_WEIGHT_REGULAR: f64 = 0.0;
pub const NS_FONT_WEIGHT_MEDIUM: f64 = 0.23;
pub const NS_FONT_WEIGHT_SEMIBOLD: f64 = 0.3;

pub const NS_TEXT_ALIGNMENT_LEFT: isize = 0;
// `NSTextAlignment` matches iOS values on Apple Silicon (`TARGET_ABI_USES_IOS_VALUES`)
// and traditional AppKit values on Intel (`x86_64`).
#[cfg(target_arch = "aarch64")]
pub const NS_TEXT_ALIGNMENT_CENTER: isize = 1;
#[cfg(not(target_arch = "aarch64"))]
pub const NS_TEXT_ALIGNMENT_CENTER: isize = 2;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGPoint {
    pub x: f64,
    pub y: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGSize {
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

impl From<MacRect> for CGRect {
    fn from(r: MacRect) -> Self {
        CGRect {
            origin: CGPoint { x: r.x, y: r.y },
            size: CGSize {
                width: r.width,
                height: r.height,
            },
        }
    }
}

impl From<CGRect> for MacRect {
    fn from(r: CGRect) -> Self {
        MacRect {
            x: r.origin.x,
            y: r.origin.y,
            width: r.size.width,
            height: r.size.height,
        }
    }
}

#[link(name = "objc")]
extern "C" {
    pub fn objc_getClass(name: *const c_char) -> Class;
    pub fn sel_registerName(name: *const c_char) -> Sel;
    fn objc_msgSend();
    #[cfg(target_arch = "x86_64")]
    fn objc_msgSend_stret();
    pub fn objc_allocateClassPair(superclass: Class, name: *const c_char, extra_bytes: usize) -> Class;
    pub fn class_addMethod(
        cls: Class,
        name: Sel,
        imp: *const c_void,
        types: *const c_char,
    ) -> ObjcBool;
    pub fn objc_registerClassPair(cls: Class);
    pub fn objc_release(obj: Id);
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

#[link(name = "AppKit", kind = "framework")]
extern "C" {}
#[link(name = "Foundation", kind = "framework")]
extern "C" {}
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {}
#[link(name = "QuartzCore", kind = "framework")]
extern "C" {}

/// Scoped Objective-C autorelease pool for safe main-thread AppKit calls.
pub struct AutoreleasePool(*mut c_void);

impl AutoreleasePool {
    pub fn with<T>(f: impl FnOnce() -> T) -> T {
        let pool = AutoreleasePool(unsafe { objc_autoreleasePoolPush() });
        let result = f();
        drop(pool);
        result
    }
}

impl Drop for AutoreleasePool {
    fn drop(&mut self) {
        unsafe { objc_autoreleasePoolPop(self.0) };
    }
}

pub unsafe fn class(name: &str) -> Class {
    let c = CString::new(name).unwrap_or_else(|_| CString::new("").unwrap());
    objc_getClass(c.as_ptr())
}

pub unsafe fn sel(name: &str) -> Sel {
    let c = CString::new(name).unwrap_or_else(|_| CString::new("").unwrap());
    sel_registerName(c.as_ptr())
}

pub unsafe fn msg_id_0(obj: Id, s: Sel) -> Id {
    if obj.is_null() {
        return NIL;
    }
    let f: unsafe extern "C" fn(Id, Sel) -> Id = transmute(objc_msgSend as *const ());
    f(obj, s)
}

pub unsafe fn msg_id_1_i32(obj: Id, s: Sel, a: i32) -> Id {
    if obj.is_null() {
        return NIL;
    }
    let f: unsafe extern "C" fn(Id, Sel, i32) -> Id = transmute(objc_msgSend as *const ());
    f(obj, s, a)
}

pub unsafe fn msg_id_1_usize(obj: Id, s: Sel, a: usize) -> Id {
    if obj.is_null() {
        return NIL;
    }
    let f: unsafe extern "C" fn(Id, Sel, usize) -> Id = transmute(objc_msgSend as *const ());
    f(obj, s, a)
}

pub unsafe fn msg_id_1_rect(obj: Id, s: Sel, r: CGRect) -> Id {
    if obj.is_null() {
        return NIL;
    }
    let f: unsafe extern "C" fn(Id, Sel, CGRect) -> Id = transmute(objc_msgSend as *const ());
    f(obj, s, r)
}

pub unsafe fn msg_id_2_f64(obj: Id, s: Sel, a: f64, b: f64) -> Id {
    if obj.is_null() {
        return NIL;
    }
    let f: unsafe extern "C" fn(Id, Sel, f64, f64) -> Id = transmute(objc_msgSend as *const ());
    f(obj, s, a, b)
}

pub unsafe fn msg_id_4_f64(obj: Id, s: Sel, a: f64, b: f64, c: f64, d: f64) -> Id {
    if obj.is_null() {
        return NIL;
    }
    let f: unsafe extern "C" fn(Id, Sel, f64, f64, f64, f64) -> Id =
        transmute(objc_msgSend as *const ());
    f(obj, s, a, b, c, d)
}

pub unsafe fn msg_id_init_bytes(
    obj: Id,
    s: Sel,
    bytes: *const c_void,
    len: usize,
    encoding: usize,
) -> Id {
    if obj.is_null() {
        return NIL;
    }
    let f: unsafe extern "C" fn(Id, Sel, *const c_void, usize, usize) -> Id =
        transmute(objc_msgSend as *const ());
    f(obj, s, bytes, len, encoding)
}

pub unsafe fn msg_id_init_panel(
    obj: Id,
    s: Sel,
    rect: CGRect,
    style: usize,
    backing: usize,
    defer: ObjcBool,
) -> Id {
    if obj.is_null() {
        return NIL;
    }
    let f: unsafe extern "C" fn(Id, Sel, CGRect, usize, usize, ObjcBool) -> Id =
        transmute(objc_msgSend as *const ());
    f(obj, s, rect, style, backing, defer)
}

pub unsafe fn msg_void_0(obj: Id, s: Sel) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "C" fn(Id, Sel) = transmute(objc_msgSend as *const ());
    f(obj, s);
}

pub unsafe fn msg_void_1_id(obj: Id, s: Sel, a: Id) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "C" fn(Id, Sel, Id) = transmute(objc_msgSend as *const ());
    f(obj, s, a);
}

pub unsafe fn msg_void_1_ptr(obj: Id, s: Sel, a: *const c_void) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "C" fn(Id, Sel, *const c_void) = transmute(objc_msgSend as *const ());
    f(obj, s, a);
}

pub unsafe fn msg_void_1_sel(obj: Id, s: Sel, a: Sel) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "C" fn(Id, Sel, Sel) = transmute(objc_msgSend as *const ());
    f(obj, s, a);
}

pub unsafe fn msg_void_1_bool(obj: Id, s: Sel, a: ObjcBool) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "C" fn(Id, Sel, ObjcBool) = transmute(objc_msgSend as *const ());
    f(obj, s, a);
}

pub unsafe fn msg_void_1_usize(obj: Id, s: Sel, a: usize) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "C" fn(Id, Sel, usize) = transmute(objc_msgSend as *const ());
    f(obj, s, a);
}

pub unsafe fn msg_void_1_isize(obj: Id, s: Sel, a: isize) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "C" fn(Id, Sel, isize) = transmute(objc_msgSend as *const ());
    f(obj, s, a);
}

pub unsafe fn msg_void_1_f64(obj: Id, s: Sel, a: f64) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "C" fn(Id, Sel, f64) = transmute(objc_msgSend as *const ());
    f(obj, s, a);
}

pub unsafe fn msg_void_rect_bool(obj: Id, s: Sel, r: CGRect, display: ObjcBool) {
    if obj.is_null() {
        return;
    }
    let f: unsafe extern "C" fn(Id, Sel, CGRect, ObjcBool) =
        transmute(objc_msgSend as *const ());
    f(obj, s, r, display);
}

pub unsafe fn msg_bool_0(obj: Id, s: Sel) -> bool {
    if obj.is_null() {
        return false;
    }
    let f: unsafe extern "C" fn(Id, Sel) -> ObjcBool = transmute(objc_msgSend as *const ());
    f(obj, s) != NO
}

pub unsafe fn msg_bool_1_sel(obj: Id, s: Sel, a: Sel) -> bool {
    if obj.is_null() {
        return false;
    }
    let f: unsafe extern "C" fn(Id, Sel, Sel) -> ObjcBool =
        transmute(objc_msgSend as *const ());
    f(obj, s, a) != NO
}

pub unsafe fn msg_bool_1_usize(obj: Id, s: Sel, a: usize) -> bool {
    if obj.is_null() {
        return false;
    }
    let f: unsafe extern "C" fn(Id, Sel, usize) -> ObjcBool =
        transmute(objc_msgSend as *const ());
    f(obj, s, a) != NO
}

pub unsafe fn msg_isize_0(obj: Id, s: Sel) -> isize {
    if obj.is_null() {
        return 0;
    }
    let f: unsafe extern "C" fn(Id, Sel) -> isize = transmute(objc_msgSend as *const ());
    f(obj, s)
}

pub unsafe fn msg_usize_0(obj: Id, s: Sel) -> usize {
    if obj.is_null() {
        return 0;
    }
    let f: unsafe extern "C" fn(Id, Sel) -> usize = transmute(objc_msgSend as *const ());
    f(obj, s)
}

pub unsafe fn msg_i32_0(obj: Id, s: Sel) -> i32 {
    if obj.is_null() {
        return 0;
    }
    let f: unsafe extern "C" fn(Id, Sel) -> i32 = transmute(objc_msgSend as *const ());
    f(obj, s)
}

pub unsafe fn msg_ptr_0(obj: Id, s: Sel) -> *const c_void {
    if obj.is_null() {
        return ptr::null();
    }
    let f: unsafe extern "C" fn(Id, Sel) -> *const c_void =
        transmute(objc_msgSend as *const ());
    f(obj, s)
}

#[cfg(target_arch = "x86_64")]
pub unsafe fn msg_rect_0(obj: Id, s: Sel) -> CGRect {
    if obj.is_null() {
        return CGRect::default();
    }
    let mut out = CGRect::default();
    let f: unsafe extern "C" fn(*mut CGRect, Id, Sel) =
        transmute(objc_msgSend_stret as *const ());
    f(&mut out, obj, s);
    out
}

#[cfg(not(target_arch = "x86_64"))]
pub unsafe fn msg_rect_0(obj: Id, s: Sel) -> CGRect {
    if obj.is_null() {
        return CGRect::default();
    }
    let f: unsafe extern "C" fn(Id, Sel) -> CGRect = transmute(objc_msgSend as *const ());
    f(obj, s)
}

/// Allocates an autoreleased `NSString` from any UTF-8 Rust slice.
/// Must be called inside an active [`AutoreleasePool`].
pub unsafe fn ns_string(text: &str) -> Id {
    let cls = class("NSString");
    let alloc = msg_id_0(cls, sel("alloc"));
    let obj = msg_id_init_bytes(
        alloc,
        sel("initWithBytes:length:encoding:"),
        text.as_ptr() as *const c_void,
        text.len(),
        NS_UTF8_STRING_ENCODING,
    );
    if obj.is_null() {
        return NIL;
    }
    msg_id_0(obj, sel("autorelease"))
}

/// Creates an autoreleased sRGB `NSColor`. Must be called inside an
/// [`AutoreleasePool`].
pub unsafe fn ns_color(r: f64, g: f64, b: f64, a: f64) -> Id {
    msg_id_4_f64(
        class("NSColor"),
        sel("colorWithSRGBRed:green:blue:alpha:"),
        r,
        g,
        b,
        a,
    )
}

pub fn is_main_thread() -> bool {
    unsafe { msg_bool_0(class("NSThread"), sel("isMainThread")) }
}

/// Executes `f` synchronously on the macOS main thread inside an
/// [`AutoreleasePool`]. Runs inline when already on the main thread to prevent
/// deadlocks, and bounds cross-thread waits so shutdown never stalls.
pub fn run_on_main_sync<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    if is_main_thread() {
        return Some(AutoreleasePool::with(f));
    }
    let (tx, rx) = mpsc::sync_channel(1);
    if app
        .run_on_main_thread(move || {
            let value = AutoreleasePool::with(f);
            let _ = tx.send(value);
        })
        .is_err()
    {
        return None;
    }
    rx.recv_timeout(Duration::from_millis(250)).ok()
}

/// Schedules `f` asynchronously on the macOS main thread inside an
/// [`AutoreleasePool`].
pub fn run_on_main_async(app: &AppHandle, f: impl FnOnce() + Send + 'static) {
    let _ = app.run_on_main_thread(move || {
        AutoreleasePool::with(f);
    });
}
