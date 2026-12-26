//! macOS native text input & Dictation integration.
//!
//! Why this exists:
//! 1. Updating the Help menu from the frontend by rebuilding `Menu::default()` and calling
//!    `setAsAppMenu()` replaces `NSApp.mainMenu` *after* `NSApplication.finishLaunching`,
//!    which wipes out the `Start Dictation…` (`startDictation:`) and `Emoji & Symbols`
//!    (`orderFrontCharacterPalette:`) items that AppKit injects once at launch. Instead,
//!    [`set_macos_help_menu`] mutates the existing Help submenu in place.
//! 2. `muda` sets `autoenablesItems = NO` on every submenu it builds, including `Edit`,
//!    which suppresses AppKit responder-chain validation (`validateMenuItem:`) for standard
//!    edit and dictation selectors against `WKWebView`. We restore `autoenablesItems = YES`
//!    on the `Edit` submenu and ensure `startDictation:` and `orderFrontCharacterPalette:`
//!    are present with `target = nil` (first-responder dispatch) if AppKit did not inject them.
//! 3. `tao` sets `NSWindow.initialFirstResponder` to `TaoView` before `wry` replaces
//!    `contentView` with `WryWebViewParent` + `WryWebView`. Pointing `initialFirstResponder`
//!    at `WKWebView` and reclaiming focus when the window is focused with a stale responder
//!    ensures macOS recognizes the webview's active `<textarea>` as a text input target.

use tauri::{AppHandle, Emitter};

/// Menu item IDs shared with `apps/desktop/src/core/menu.ts`.
pub const HELP_CHECK_UPDATES_ID: &str = "check-updates";
pub const HELP_ABOUT_ID: &str = "about";

/// A single item passed from the frontend when localizing the macOS Help menu.
#[derive(Debug, Clone, serde::Deserialize)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub struct HelpMenuItem {
    pub id: String,
    pub text: String,
}

/// Routes macOS native Help menu clicks back to the frontend's About section.
pub fn on_menu_event(app: &AppHandle, id: &str) {
    if matches!(id, HELP_CHECK_UPDATES_ID | HELP_ABOUT_ID) {
        crate::notify::raise(app);
        let _ = app.emit("yaca://open-settings", "about");
    }
}

/// Updates the macOS Help submenu items in place without replacing `NSApp.mainMenu`.
///
/// No-op on non-macOS targets (Linux uses the JS menu path; Windows draws its own title bar).
#[tauri::command]
pub fn set_macos_help_menu(
    app: AppHandle,
    title: String,
    items: Vec<HelpMenuItem>,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        macos::update_help_menu_in_place(&app, &title, &items)?;
        macos::ensure_edit_menu_dictation(&app);
        Ok(())
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (app, title, items);
        Ok(())
    }
}

/// Enables AppKit menu auto-validation on the `Edit` submenu before `finishLaunching` runs.
#[cfg(target_os = "macos")]
pub fn prepare_edit_menu(app: &AppHandle) {
    macos::prepare_edit_menu(app);
}

/// Ensures the `Edit` submenu has `autoenablesItems = YES` and exposes `Start Dictation…`
/// and `Emoji & Symbols` after `finishLaunching` completes.
#[cfg(target_os = "macos")]
pub fn ensure_edit_menu_dictation(app: &AppHandle) {
    macos::ensure_edit_menu_dictation(app);
}

/// Keeps `NSWindow.initialFirstResponder` and `firstResponder` aligned with `WKWebView`
/// when the window is created or regains focus.
#[cfg(target_os = "macos")]
pub fn ensure_webview_first_responder(window: &tauri::WebviewWindow) {
    macos::ensure_webview_first_responder(window);
}

/// Pure decision helper: whether `current` first responder is missing or stuck on the
/// window / wrapper view instead of the webview (or one of its internal descendants).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn should_reclaim_first_responder(
    current_is_null: bool,
    is_window: bool,
    is_content_view: bool,
    is_unrelated_nsview: bool,
) -> bool {
    current_is_null || is_window || is_content_view || is_unrelated_nsview
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::{c_char, c_void, CStr};
    use std::ptr;

    use tauri::menu::{Menu, MenuItem, MenuItemKind, Submenu, HELP_SUBMENU_ID};
    use tauri::{AppHandle, WebviewWindow};

    use super::{should_reclaim_first_responder, HelpMenuItem};

    const NS_UTF8_STRING_ENCODING: usize = 4;
    /// `NSEventModifierFlagControl | NSEventModifierFlagCommand` (`⌃⌘Space`).
    const EMOJI_MODIFIER_MASK: usize = (1usize << 18) | (1usize << 20);
    const YES: i8 = 1;

    #[link(name = "objc", kind = "dylib")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *const c_void;
        fn objc_msgSend();
    }

    #[inline]
    unsafe fn cls(name: &CStr) -> *mut c_void {
        objc_getClass(name.as_ptr())
    }

    #[inline]
    unsafe fn sel(name: &CStr) -> *mut c_void {
        sel_registerName(name.as_ptr()) as *mut c_void
    }

    #[inline]
    unsafe fn msg_ptr(obj: *mut c_void, s: *mut c_void) -> *mut c_void {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s)
    }

    #[inline]
    unsafe fn msg_cstr(obj: *mut c_void, s: *mut c_void) -> *const c_char {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char;
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s)
    }

    #[inline]
    unsafe fn msg_isize(obj: *mut c_void, s: *mut c_void) -> isize {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize;
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s)
    }

    #[inline]
    unsafe fn msg_bool(obj: *mut c_void, s: *mut c_void) -> bool {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i8;
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s) != 0
    }

    #[inline]
    unsafe fn msg_bool_ptr(obj: *mut c_void, s: *mut c_void, arg: *mut c_void) -> bool {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void) -> i8;
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s, arg) != 0
    }

    #[inline]
    unsafe fn msg_ptr_isize(obj: *mut c_void, s: *mut c_void, arg: isize) -> *mut c_void {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void, isize) -> *mut c_void;
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s, arg)
    }

    #[inline]
    unsafe fn msg_void(obj: *mut c_void, s: *mut c_void) {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void);
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s);
    }

    #[inline]
    unsafe fn msg_void_bool(obj: *mut c_void, s: *mut c_void, arg: i8) {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void, i8);
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s, arg);
    }

    #[inline]
    unsafe fn msg_void_ptr(obj: *mut c_void, s: *mut c_void, arg: *mut c_void) {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void);
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s, arg);
    }

    #[inline]
    unsafe fn msg_void_usize(obj: *mut c_void, s: *mut c_void, arg: usize) {
        type Fn = unsafe extern "C" fn(*mut c_void, *mut c_void, usize);
        let f = std::mem::transmute::<*const (), Fn>(objc_msgSend as *const ());
        f(obj, s, arg);
    }

    /// Allocates an owned (`+1`) `NSString` from a UTF-8 slice; caller must `release` it.
    unsafe fn new_ns_string(text: &str) -> *mut c_void {
        type InitFn =
            unsafe extern "C" fn(*mut c_void, *mut c_void, *const u8, usize, usize) -> *mut c_void;
        let ns_string_cls = cls(c"NSString");
        if ns_string_cls.is_null() {
            return ptr::null_mut();
        }
        let alloc = msg_ptr(ns_string_cls, sel(c"alloc"));
        if alloc.is_null() {
            return ptr::null_mut();
        }
        let init = std::mem::transmute::<*const (), InitFn>(objc_msgSend as *const ());
        init(
            alloc,
            sel(c"initWithBytes:length:encoding:"),
            text.as_ptr(),
            text.len(),
            NS_UTF8_STRING_ENCODING,
        )
    }

    /// Creates an owned (`+1`) `NSMenuItem` targeting the first responder (`target = nil`).
    unsafe fn new_responder_menu_item(
        title: &str,
        action: *mut c_void,
        key_equivalent: &str,
        modifier_mask: Option<usize>,
    ) -> *mut c_void {
        type InitFn = unsafe extern "C" fn(
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut c_void,
        ) -> *mut c_void;
        let item_cls = cls(c"NSMenuItem");
        if item_cls.is_null() {
            return ptr::null_mut();
        }
        let ns_title = new_ns_string(title);
        let ns_key = new_ns_string(key_equivalent);
        if ns_title.is_null() || ns_key.is_null() {
            if !ns_title.is_null() {
                msg_void(ns_title, sel(c"release"));
            }
            if !ns_key.is_null() {
                msg_void(ns_key, sel(c"release"));
            }
            return ptr::null_mut();
        }

        let alloc = msg_ptr(item_cls, sel(c"alloc"));
        let item = if alloc.is_null() {
            ptr::null_mut()
        } else {
            let init = std::mem::transmute::<*const (), InitFn>(objc_msgSend as *const ());
            init(
                alloc,
                sel(c"initWithTitle:action:keyEquivalent:"),
                ns_title,
                action,
                ns_key,
            )
        };

        msg_void(ns_title, sel(c"release"));
        msg_void(ns_key, sel(c"release"));

        if !item.is_null() {
            msg_void_ptr(item, sel(c"setTarget:"), ptr::null_mut());
            if let Some(mask) = modifier_mask {
                msg_void_usize(item, sel(c"setKeyEquivalentModifierMask:"), mask);
            }
        }
        item
    }

    /// Finds the `Edit` submenu inside `NSApp.mainMenu` by standard edit selectors or title.
    unsafe fn find_edit_menu() -> *mut c_void {
        let app_cls = cls(c"NSApplication");
        if app_cls.is_null() {
            return ptr::null_mut();
        }
        let app = msg_ptr(app_cls, sel(c"sharedApplication"));
        if app.is_null() {
            return ptr::null_mut();
        }
        let main_menu = msg_ptr(app, sel(c"mainMenu"));
        if main_menu.is_null() {
            return ptr::null_mut();
        }

        let sel_number_of_items = sel(c"numberOfItems");
        let sel_item_at_index = sel(c"itemAtIndex:");
        let sel_submenu = sel(c"submenu");
        let sel_action = sel(c"action");
        let sel_title = sel(c"title");
        let sel_utf8 = sel(c"UTF8String");
        let sel_copy = sel(c"copy:");
        let sel_paste = sel(c"paste:");
        let sel_select_all = sel(c"selectAll:");

        let top_count = msg_isize(main_menu, sel_number_of_items);
        let mut by_title: *mut c_void = ptr::null_mut();

        for i in 0..top_count {
            let item = msg_ptr_isize(main_menu, sel_item_at_index, i);
            if item.is_null() {
                continue;
            }
            let submenu = msg_ptr(item, sel_submenu);
            if submenu.is_null() {
                continue;
            }

            let sub_count = msg_isize(submenu, sel_number_of_items);
            for j in 0..sub_count {
                let sub_item = msg_ptr_isize(submenu, sel_item_at_index, j);
                if sub_item.is_null() {
                    continue;
                }
                let action = msg_ptr(sub_item, sel_action);
                if action == sel_copy || action == sel_paste || action == sel_select_all {
                    return submenu;
                }
            }

            if by_title.is_null() {
                let title = msg_ptr(submenu, sel_title);
                if !title.is_null() {
                    let utf8 = msg_cstr(title, sel_utf8);
                    if !utf8.is_null() && CStr::from_ptr(utf8).to_bytes() == b"Edit" {
                        by_title = submenu;
                    }
                }
            }
        }

        by_title
    }

    unsafe fn menu_has_action(menu: *mut c_void, target_action: *mut c_void) -> bool {
        let sel_number_of_items = sel(c"numberOfItems");
        let sel_item_at_index = sel(c"itemAtIndex:");
        let sel_action = sel(c"action");
        let count = msg_isize(menu, sel_number_of_items);
        for i in 0..count {
            let item = msg_ptr_isize(menu, sel_item_at_index, i);
            if !item.is_null() && msg_ptr(item, sel_action) == target_action {
                return true;
            }
        }
        false
    }

    unsafe fn menu_ends_with_separator(menu: *mut c_void) -> bool {
        let count = msg_isize(menu, sel(c"numberOfItems"));
        if count <= 0 {
            return true;
        }
        let last = msg_ptr_isize(menu, sel(c"itemAtIndex:"), count - 1);
        !last.is_null() && msg_bool(last, sel(c"isSeparatorItem"))
    }

    pub fn prepare_edit_menu(app: &AppHandle) {
        let _ = app.run_on_main_thread(|| {
            // SAFETY: Running on the AppKit main thread with live `NSApplication` and `NSMenu`.
            unsafe {
                let edit_menu = find_edit_menu();
                if !edit_menu.is_null() {
                    msg_void_bool(edit_menu, sel(c"setAutoenablesItems:"), YES);
                }
            }
        });
    }

    pub fn ensure_edit_menu_dictation(app: &AppHandle) {
        let _ = app.run_on_main_thread(|| {
            // SAFETY: Running on the AppKit main thread; all pointers are null-checked and
            // every owned (`+1`) Foundation/AppKit object is released after `addItem:` retains it.
            unsafe {
                let edit_menu = find_edit_menu();
                if edit_menu.is_null() {
                    return;
                }
                msg_void_bool(edit_menu, sel(c"setAutoenablesItems:"), YES);

                let sel_dictation = sel(c"startDictation:");
                let sel_emoji = sel(c"orderFrontCharacterPalette:");
                let has_dictation = menu_has_action(edit_menu, sel_dictation);
                let has_emoji = menu_has_action(edit_menu, sel_emoji);
                if has_dictation && has_emoji {
                    return;
                }

                let sel_add_item = sel(c"addItem:");
                if !menu_ends_with_separator(edit_menu) {
                    let item_cls = cls(c"NSMenuItem");
                    if !item_cls.is_null() {
                        let sep = msg_ptr(item_cls, sel(c"separatorItem"));
                        if !sep.is_null() {
                            msg_void_ptr(edit_menu, sel_add_item, sep);
                        }
                    }
                }

                if !has_dictation {
                    let item =
                        new_responder_menu_item("Start Dictation\u{2026}", sel_dictation, "", None);
                    if !item.is_null() {
                        msg_void_ptr(edit_menu, sel_add_item, item);
                        msg_void(item, sel(c"release"));
                    }
                }

                if !has_emoji {
                    let item = new_responder_menu_item(
                        "Emoji & Symbols",
                        sel_emoji,
                        " ",
                        Some(EMOJI_MODIFIER_MASK),
                    );
                    if !item.is_null() {
                        msg_void_ptr(edit_menu, sel_add_item, item);
                        msg_void(item, sel(c"release"));
                    }
                }
            }
        });
    }

    pub fn ensure_webview_first_responder(window: &WebviewWindow) {
        let _ = window.with_webview(|platform_webview| {
            // SAFETY: `with_webview` runs on the AppKit main thread and provides the live
            // `WKWebView` and `NSWindow` pointers for this window.
            unsafe {
                let wk_webview = platform_webview.inner();
                let ns_window = platform_webview.ns_window();
                if wk_webview.is_null() || ns_window.is_null() {
                    return;
                }

                msg_void_ptr(ns_window, sel(c"setInitialFirstResponder:"), wk_webview);

                let current = msg_ptr(ns_window, sel(c"firstResponder"));
                let content_view = msg_ptr(ns_window, sel(c"contentView"));
                let is_unrelated_nsview = if current.is_null() {
                    false
                } else {
                    let ns_view_cls = cls(c"NSView");
                    !ns_view_cls.is_null()
                        && msg_bool_ptr(current, sel(c"isKindOfClass:"), ns_view_cls)
                        && !msg_bool_ptr(current, sel(c"isDescendantOf:"), wk_webview)
                };

                if should_reclaim_first_responder(
                    current.is_null(),
                    current == ns_window,
                    !content_view.is_null() && current == content_view,
                    is_unrelated_nsview,
                ) {
                    let _ = msg_bool_ptr(ns_window, sel(c"makeFirstResponder:"), wk_webview);
                }
            }
        });
    }

    pub fn update_help_menu_in_place(
        app: &AppHandle,
        title: &str,
        items: &[HelpMenuItem],
    ) -> Result<(), String> {
        let menu = match app.menu() {
            Some(existing) => existing,
            None => {
                let created = Menu::default(app).map_err(|e| e.to_string())?;
                app.set_menu(created.clone()).map_err(|e| e.to_string())?;
                created
            }
        };

        let help_submenu = match menu
            .get(HELP_SUBMENU_ID)
            .and_then(|kind| kind.as_submenu().cloned())
        {
            Some(submenu) => submenu,
            None => {
                let fallback = Submenu::with_id(app, HELP_SUBMENU_ID, title, true)
                    .map_err(|e| e.to_string())?;
                menu.append(&fallback).map_err(|e| e.to_string())?;
                let _ = fallback.set_as_help_menu_for_nsapp();
                fallback
            }
        };

        if !title.is_empty() {
            let _ = help_submenu.set_text(title);
        }

        for entry in items {
            if let Some(MenuItemKind::MenuItem(existing)) = help_submenu.get(entry.id.as_str()) {
                existing
                    .set_text(&entry.text)
                    .map_err(|e| e.to_string())?;
            } else {
                let created = MenuItem::with_id(app, &entry.id, &entry.text, true, None::<&str>)
                    .map_err(|e| e.to_string())?;
                help_submenu.append(&created).map_err(|e| e.to_string())?;
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::should_reclaim_first_responder;

    #[test]
    fn reclaims_first_responder_only_when_missing_or_outside_webview() {
        assert!(should_reclaim_first_responder(true, false, false, false));
        assert!(should_reclaim_first_responder(false, true, false, false));
        assert!(should_reclaim_first_responder(false, false, true, false));
        assert!(should_reclaim_first_responder(false, false, false, true));
        assert!(!should_reclaim_first_responder(false, false, false, false));
    }
}
