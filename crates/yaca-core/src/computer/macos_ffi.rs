//! Native macOS C-ABI FFI bindings for CoreFoundation, CoreGraphics,
//! ApplicationServices (Accessibility / AXUIElement), and minimal Objective-C
//! `NSRunningApplication` / `NSWorkspace` helpers.
//!
//! Uses direct framework linking instead of spawning `osascript` / `System Events`,
//! eliminating extra Automation (AppleEvents) TCC prompts and subprocess latency.

#![allow(non_upper_case_globals, dead_code)]

use std::ffi::{c_char, c_void, CStr};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use super::Rect;

pub type CFTypeRef = *const c_void;
pub type CFAllocatorRef = *const c_void;
pub type CFStringRef = *const c_void;
pub type CFArrayRef = *const c_void;
pub type CFDictionaryRef = *const c_void;
pub type CFNumberRef = *const c_void;
pub type CFBooleanRef = *const c_void;
pub type CFIndex = isize;
pub type CFTypeID = usize;
pub type CFStringEncoding = u32;
pub type CFNumberType = isize;

pub const kCFStringEncodingUTF8: CFStringEncoding = 0x0800_0100;
pub const kCFNumberSInt32Type: CFNumberType = 3;
pub const kCFNumberSInt64Type: CFNumberType = 4;
pub const kCFNumberFloat64Type: CFNumberType = 6;

pub type CGFloat = f64;
pub type CGDirectDisplayID = u32;
pub type CGDisplayModeRef = *const c_void;
pub type CGError = i32;
pub type CGWindowID = u32;
pub type CGWindowListOption = u32;
pub type CGEventRef = *mut c_void;
pub type CGEventSourceRef = *mut c_void;
pub type CGEventSourceStateID = i32;
pub type CGEventType = u32;
pub type CGMouseButton = u32;
pub type CGEventTapLocation = u32;
pub type CGEventFlags = u64;
pub type CGEventField = u32;
pub type CGScrollEventUnit = u32;
pub type CGKeyCode = u16;
pub type UniChar = u16;
pub type UniCharCount = usize;

pub const kCGErrorSuccess: CGError = 0;
pub const kCGNullWindowID: CGWindowID = 0;

pub const kCGWindowListOptionAll: CGWindowListOption = 0;
pub const kCGWindowListOptionOnScreenOnly: CGWindowListOption = 1 << 0;
pub const kCGWindowListOptionIncludingWindow: CGWindowListOption = 1 << 3;
pub const kCGWindowListExcludeDesktopElements: CGWindowListOption = 1 << 4;

pub const kCGEventSourceStateHIDSystemState: CGEventSourceStateID = 1;
pub const kCGEventSourceStatePrivate: CGEventSourceStateID = -1;

pub const kCGEventLeftMouseDown: CGEventType = 1;
pub const kCGEventLeftMouseUp: CGEventType = 2;
pub const kCGEventRightMouseDown: CGEventType = 3;
pub const kCGEventRightMouseUp: CGEventType = 4;
pub const kCGEventMouseMoved: CGEventType = 5;
pub const kCGEventLeftMouseDragged: CGEventType = 6;
pub const kCGEventRightMouseDragged: CGEventType = 7;
pub const kCGEventKeyDown: CGEventType = 10;
pub const kCGEventKeyUp: CGEventType = 11;
pub const kCGEventOtherMouseDown: CGEventType = 25;
pub const kCGEventOtherMouseUp: CGEventType = 26;
pub const kCGEventOtherMouseDragged: CGEventType = 27;

pub const kCGMouseButtonLeft: CGMouseButton = 0;
pub const kCGMouseButtonRight: CGMouseButton = 1;
pub const kCGMouseButtonCenter: CGMouseButton = 2;

pub const kCGHIDEventTap: CGEventTapLocation = 0;

pub const kCGMouseEventClickState: CGEventField = 1;
pub const kCGEventSourceUserData: CGEventField = 42;

pub const kCGScrollEventUnitLine: CGScrollEventUnit = 1;

pub type AXUIElementRef = *const c_void;
pub type AXValueRef = *const c_void;
pub type AXError = i32;
pub type AXValueType = u32;

pub const kAXErrorSuccess: AXError = 0;
pub const kAXValueTypeCGPoint: AXValueType = 1;
pub const kAXValueTypeCGSize: AXValueType = 2;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGPoint {
    pub x: CGFloat,
    pub y: CGFloat,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGSize {
    pub width: CGFloat,
    pub height: CGFloat,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct CGRect {
    pub origin: CGPoint,
    pub size: CGSize,
}

impl CGRect {
    pub fn to_rect(self) -> Rect {
        Rect {
            x: self.origin.x.round() as i32,
            y: self.origin.y.round() as i32,
            width: self.size.width.round().max(0.0) as u32,
            height: self.size.height.round().max(0.0) as u32,
        }
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    pub static kCFBooleanTrue: CFBooleanRef;
    pub static kCFBooleanFalse: CFBooleanRef;

    pub fn CFRelease(cf: CFTypeRef);
    pub fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
    pub fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
    pub fn CFStringGetTypeID() -> CFTypeID;
    pub fn CFArrayGetTypeID() -> CFTypeID;
    pub fn CFBooleanGetTypeID() -> CFTypeID;
    pub fn CFNumberGetTypeID() -> CFTypeID;
    pub fn CFDictionaryGetTypeID() -> CFTypeID;

    pub fn CFStringCreateWithBytes(
        alloc: CFAllocatorRef,
        bytes: *const u8,
        num_bytes: CFIndex,
        encoding: CFStringEncoding,
        is_external_representation: u8,
    ) -> CFStringRef;
    pub fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
    pub fn CFStringGetMaximumSizeForEncoding(
        length: CFIndex,
        encoding: CFStringEncoding,
    ) -> CFIndex;
    pub fn CFStringGetCString(
        the_string: CFStringRef,
        buffer: *mut c_char,
        buffer_size: CFIndex,
        encoding: CFStringEncoding,
    ) -> u8;

    pub fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
    pub fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> *const c_void;
    pub fn CFDictionaryGetValue(the_dict: CFDictionaryRef, key: *const c_void) -> *const c_void;
    pub fn CFBooleanGetValue(boolean: CFBooleanRef) -> u8;
    pub fn CFNumberGetValue(
        number: CFNumberRef,
        the_type: CFNumberType,
        value_ptr: *mut c_void,
    ) -> u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    pub static kCGWindowNumber: CFStringRef;
    pub static kCGWindowLayer: CFStringRef;
    pub static kCGWindowBounds: CFStringRef;
    pub static kCGWindowOwnerPID: CFStringRef;
    pub static kCGWindowOwnerName: CFStringRef;
    pub static kCGWindowName: CFStringRef;
    pub static kCGWindowIsOnscreen: CFStringRef;
    pub static kCGWindowAlpha: CFStringRef;

    pub fn CGPreflightScreenCaptureAccess() -> bool;

    pub fn CGGetActiveDisplayList(
        max_displays: u32,
        active_displays: *mut CGDirectDisplayID,
        display_count: *mut u32,
    ) -> CGError;
    pub fn CGMainDisplayID() -> CGDirectDisplayID;
    pub fn CGDisplayBounds(display: CGDirectDisplayID) -> CGRect;
    pub fn CGDisplayIsBuiltin(display: CGDirectDisplayID) -> u32;
    pub fn CGDisplayCopyDisplayMode(display: CGDirectDisplayID) -> CGDisplayModeRef;
    pub fn CGDisplayModeGetWidth(mode: CGDisplayModeRef) -> usize;
    pub fn CGDisplayModeGetPixelWidth(mode: CGDisplayModeRef) -> usize;
    pub fn CGDisplayModeRelease(mode: CGDisplayModeRef);

    pub fn CGWindowListCopyWindowInfo(
        option: CGWindowListOption,
        relative_to_window: CGWindowID,
    ) -> CFArrayRef;
    pub fn CGRectMakeWithDictionaryRepresentation(
        dict: CFDictionaryRef,
        rect: *mut CGRect,
    ) -> bool;

    pub fn CGEventSourceCreate(state_id: CGEventSourceStateID) -> CGEventSourceRef;
    pub fn CGEventSourceSetUserData(source: CGEventSourceRef, user_data: i64);
    pub fn CGEventCreate(source: CGEventSourceRef) -> CGEventRef;
    pub fn CGEventGetLocation(event: CGEventRef) -> CGPoint;
    pub fn CGEventCreateMouseEvent(
        source: CGEventSourceRef,
        mouse_type: CGEventType,
        mouse_cursor_position: CGPoint,
        mouse_button: CGMouseButton,
    ) -> CGEventRef;
    pub fn CGEventCreateKeyboardEvent(
        source: CGEventSourceRef,
        virtual_key: CGKeyCode,
        key_down: bool,
    ) -> CGEventRef;
    pub fn CGEventKeyboardSetUnicodeString(
        event: CGEventRef,
        string_length: UniCharCount,
        unicode_string: *const UniChar,
    );
    // Non-variadic CoreGraphics scroll helper (macOS 10.13+): safe on arm64 and x86_64.
    pub fn CGEventCreateScrollWheelEvent2(
        source: CGEventSourceRef,
        units: CGScrollEventUnit,
        wheel_count: u32,
        wheel1: i32,
        wheel2: i32,
        wheel3: i32,
    ) -> CGEventRef;
    pub fn CGEventSetFlags(event: CGEventRef, flags: CGEventFlags);
    pub fn CGEventSetIntegerValueField(event: CGEventRef, field: CGEventField, value: i64);
    pub fn CGEventPost(tap: CGEventTapLocation, event: CGEventRef);
    pub fn CGEventSourceKeyState(state_id: CGEventSourceStateID, key: CGKeyCode) -> bool;
    pub fn CGEventSourceButtonState(
        state_id: CGEventSourceStateID,
        button: CGMouseButton,
    ) -> bool;
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    // Returns CoreFoundation `Boolean` (u8); non-zero means trusted.
    pub fn AXIsProcessTrusted() -> u8;
    pub fn AXUIElementCreateSystemWide() -> AXUIElementRef;
    pub fn AXUIElementCreateApplication(pid: libc::pid_t) -> AXUIElementRef;
    pub fn AXUIElementCopyAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> AXError;
    pub fn AXUIElementSetAttributeValue(
        element: AXUIElementRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> AXError;
    pub fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
    pub fn AXUIElementGetPid(element: AXUIElementRef, pid: *mut libc::pid_t) -> AXError;
    pub fn AXUIElementSetMessagingTimeout(
        element: AXUIElementRef,
        timeout_in_seconds: f32,
    ) -> AXError;
    pub fn AXValueCreate(the_type: AXValueType, value_ptr: *const c_void) -> AXValueRef;
    pub fn AXValueGetValue(
        value: AXValueRef,
        the_type: AXValueType,
        value_ptr: *mut c_void,
    ) -> u8;
    pub fn AXUIElementGetTypeID() -> CFTypeID;
    pub fn AXValueGetTypeID() -> CFTypeID;
}

#[link(name = "AppKit", kind = "framework")]
#[link(name = "objc", kind = "dylib")]
extern "C" {
    fn objc_getClass(name: *const c_char) -> *mut c_void;
    fn sel_registerName(name: *const c_char) -> *const c_void;
    fn objc_msgSend();
    fn objc_autoreleasePoolPush() -> *mut c_void;
    fn objc_autoreleasePoolPop(pool: *mut c_void);
}

/// Owned CoreFoundation / AXUIElement / CGEvent handle that releases itself on drop.
pub struct CfRef(CFTypeRef);

impl CfRef {
    /// Takes ownership of a `+1` retained CoreFoundation reference.
    pub unsafe fn from_owned(ptr: CFTypeRef) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(CfRef(ptr))
        }
    }

    /// Retains a borrowed CoreFoundation reference and returns an owned handle.
    pub unsafe fn from_borrowed(ptr: CFTypeRef) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            CFRetain(ptr);
            Some(CfRef(ptr))
        }
    }

    pub fn as_ptr(&self) -> CFTypeRef {
        self.0
    }

    pub fn as_mut_ptr(&self) -> *mut c_void {
        self.0 as *mut c_void
    }
}

impl Drop for CfRef {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CFRelease(self.0);
            }
        }
    }
}

/// Creates an owned `CFStringRef` from a Rust `&str`.
pub fn cf_string(s: &str) -> Option<CfRef> {
    unsafe {
        let ptr = CFStringCreateWithBytes(
            null(),
            s.as_ptr(),
            s.len() as CFIndex,
            kCFStringEncodingUTF8,
            0,
        );
        CfRef::from_owned(ptr)
    }
}

/// Converts a borrowed `CFStringRef` into a Rust `String`.
pub unsafe fn cf_string_to_rust(cf: CFTypeRef) -> Option<String> {
    if cf.is_null() || CFGetTypeID(cf) != CFStringGetTypeID() {
        return None;
    }
    let len = CFStringGetLength(cf);
    if len <= 0 {
        return Some(String::new());
    }
    let max_size = CFStringGetMaximumSizeForEncoding(len, kCFStringEncodingUTF8) + 1;
    if max_size <= 0 {
        return Some(String::new());
    }
    let mut buf = vec![0u8; max_size as usize];
    let ok = CFStringGetCString(
        cf,
        buf.as_mut_ptr() as *mut c_char,
        max_size,
        kCFStringEncodingUTF8,
    );
    if ok == 0 {
        return None;
    }
    let cstr = CStr::from_ptr(buf.as_ptr() as *const c_char);
    Some(cstr.to_string_lossy().into_owned())
}

pub unsafe fn cf_number_i64(cf: CFTypeRef) -> Option<i64> {
    if cf.is_null() || CFGetTypeID(cf) != CFNumberGetTypeID() {
        return None;
    }
    let mut out = 0i64;
    if CFNumberGetValue(cf, kCFNumberSInt64Type, &mut out as *mut i64 as *mut c_void) != 0 {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn cf_number_f64(cf: CFTypeRef) -> Option<f64> {
    if cf.is_null() || CFGetTypeID(cf) != CFNumberGetTypeID() {
        return None;
    }
    let mut out = 0f64;
    if CFNumberGetValue(cf, kCFNumberFloat64Type, &mut out as *mut f64 as *mut c_void) != 0 {
        Some(out)
    } else {
        None
    }
}

pub unsafe fn cf_bool(cf: CFTypeRef) -> Option<bool> {
    if cf.is_null() || CFGetTypeID(cf) != CFBooleanGetTypeID() {
        return None;
    }
    Some(CFBooleanGetValue(cf) != 0)
}

/// Resolves `_AXUIElementGetWindow` dynamically via `dlsym` so there is no
/// link-time dependency on private AppKit/ApplicationServices symbols.
pub fn ax_element_window_id(elem: AXUIElementRef) -> Option<CGWindowID> {
    type FnType = unsafe extern "C" fn(AXUIElementRef, *mut CGWindowID) -> AXError;
    static FN: OnceLock<Option<FnType>> = OnceLock::new();
    let func = (*FN.get_or_init(|| unsafe {
        let sym = libc::dlsym(libc::RTLD_DEFAULT, c"_AXUIElementGetWindow".as_ptr());
        if sym.is_null() {
            None
        } else {
            Some(std::mem::transmute::<*mut c_void, FnType>(sym))
        }
    }))?;
    let mut wid: CGWindowID = 0;
    let err = unsafe { func(elem, &mut wid) };
    if err == kAXErrorSuccess && wid != 0 {
        Some(wid)
    } else {
        None
    }
}

/// Reads the frontmost application's PID via `NSWorkspace.sharedWorkspace.frontmostApplication`.
///
/// Wrapped in an Objective-C autorelease pool so it is safe to call from worker threads.
pub fn workspace_frontmost_pid() -> Option<u32> {
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let res = (|| {
            let cls = objc_getClass(c"NSWorkspace".as_ptr());
            if cls.is_null() {
                return None;
            }
            let msg0 = std::mem::transmute::<
                *const c_void,
                unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void,
            >(objc_msgSend as *const c_void);
            let shared = msg0(cls, sel_registerName(c"sharedWorkspace".as_ptr()));
            if shared.is_null() {
                return None;
            }
            let front = msg0(shared, sel_registerName(c"frontmostApplication".as_ptr()));
            if front.is_null() {
                return None;
            }
            let msg_pid = std::mem::transmute::<
                *const c_void,
                unsafe extern "C" fn(*mut c_void, *const c_void) -> libc::pid_t,
            >(objc_msgSend as *const c_void);
            let pid = msg_pid(front, sel_registerName(c"processIdentifier".as_ptr()));
            (pid > 0).then_some(pid as u32)
        })();
        objc_autoreleasePoolPop(pool);
        res
    }
}

/// Activates an application process via `NSRunningApplication.activateWithOptions:`.
///
/// Complements `AXFrontmost` + `AXRaise` so macOS reliably brings the target
/// process forward even if its accessibility server is momentarily busy.
pub fn activate_running_application(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let ok = (|| {
            let cls = objc_getClass(c"NSRunningApplication".as_ptr());
            if cls.is_null() {
                return false;
            }
            let sel_running = sel_registerName(c"runningApplicationWithProcessIdentifier:".as_ptr());
            let msg_running = std::mem::transmute::<
                *const c_void,
                unsafe extern "C" fn(*mut c_void, *const c_void, libc::pid_t) -> *mut c_void,
            >(objc_msgSend as *const c_void);
            let app = msg_running(cls, sel_running, pid as libc::pid_t);
            if app.is_null() {
                return false;
            }
            // NSApplicationActivateIgnoringOtherApps = 1 << 1
            let sel_activate = sel_registerName(c"activateWithOptions:".as_ptr());
            let msg_activate = std::mem::transmute::<
                *const c_void,
                unsafe extern "C" fn(*mut c_void, *const c_void, usize) -> u8,
            >(objc_msgSend as *const c_void);
            msg_activate(app, sel_activate, 1usize << 1) != 0
        })();
        objc_autoreleasePoolPop(pool);
        ok
    }
}

/// Creates a private `CGEventSource` tagged with `user_data` so observers/hooks
/// can identify synthetic events emitted by Yaca and physical modifier state
/// never leaks into synthetic input.
pub fn create_tagged_event_source(user_data: i64) -> Option<CfRef> {
    unsafe {
        let src = CGEventSourceCreate(kCGEventSourceStatePrivate);
        if src.is_null() {
            return None;
        }
        CGEventSourceSetUserData(src, user_data);
        CfRef::from_owned(src as CFTypeRef)
    }
}

/// Helper to read a string value from a `CFDictionaryRef`.
pub unsafe fn dict_string(dict: CFDictionaryRef, key: CFStringRef) -> Option<String> {
    let val = CFDictionaryGetValue(dict, key);
    cf_string_to_rust(val)
}

/// Helper to read an `i64` from a `CFDictionaryRef`.
pub unsafe fn dict_i64(dict: CFDictionaryRef, key: CFStringRef) -> Option<i64> {
    let val = CFDictionaryGetValue(dict, key);
    cf_number_i64(val)
}

/// Helper to read an `f64` from a `CFDictionaryRef`.
pub unsafe fn dict_f64(dict: CFDictionaryRef, key: CFStringRef) -> Option<f64> {
    let val = CFDictionaryGetValue(dict, key);
    cf_number_f64(val)
}

/// Helper to read a `bool` from a `CFDictionaryRef`.
pub unsafe fn dict_bool(dict: CFDictionaryRef, key: CFStringRef) -> Option<bool> {
    let val = CFDictionaryGetValue(dict, key);
    cf_bool(val)
}

/// Helper to read a `CGRect` from a `CFDictionaryRef` entry.
pub unsafe fn dict_rect(dict: CFDictionaryRef, key: CFStringRef) -> Option<Rect> {
    let val = CFDictionaryGetValue(dict, key);
    if val.is_null() || CFGetTypeID(val) != CFDictionaryGetTypeID() {
        return None;
    }
    let mut cg = CGRect::default();
    if CGRectMakeWithDictionaryRepresentation(val as CFDictionaryRef, &mut cg) {
        Some(cg.to_rect())
    } else {
        None
    }
}

pub fn new_null_ref() -> CFTypeRef {
    null_mut()
}
