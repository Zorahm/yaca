//! Suppresses Windows' invisible system menu loop on `Alt` / `F10` in the WebView2 host window.
//!
//! On Windows, pressing `Alt` or switching keyboard layout with `Alt + Shift` forwards
//! `WM_SYSCOMMAND` (`SC_KEYMENU`) to the parent `HWND`'s `DefWindowProcW`, which enters an
//! invisible menu loop and pulls focus out of WebView2 (the Composer caret blinks or jumps).
//! The next letter then arrives as `WM_MENUCHAR` / `WM_SYSCHAR` with no matching menu item,
//! triggering the system Default Beep before returning focus.
//!
//! Subclassing the host `HWND` swallows only those messages while preserving `Alt + Space`,
//! `Alt + Shift`, `Alt + F4`, `Alt + Tab`, and `AltGr`.

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    MNC_CLOSE, SC_KEYMENU, WM_MENUCHAR, WM_NCDESTROY, WM_SYSCHAR, WM_SYSCOMMAND,
};

/// Unique `comctl32` subclass ID for Yaca's host window.
///
/// `wry` uses `WM_USER + 0x64` and `WM_USER + 0x66`, and `tauri-runtime-wry` uses `WM_USER + 1`;
/// this value does not collide with any of them.
const SUBCLASS_ID: usize = 0x0400 + 0x59;

/// `lparam` sent with `SC_KEYMENU` for `Alt + Space` (the system window menu, which stays active).
const SPACE_KEY: isize = 0x20;

/// Attaches the Win32 subclass to `window`'s host `HWND`.
///
/// `SetWindowSubclass` is idempotent for the same `(hwnd, subclass_proc, SUBCLASS_ID)` tuple.
pub fn install(window: &tauri::WebviewWindow) -> Result<(), String> {
    let raw = window
        .hwnd()
        .map_err(|e| format!("could not read window handle: {e}"))?;
    if raw.0.is_null() {
        return Err("window handle is null".to_string());
    }
    let hwnd = HWND(raw.0);
    // SAFETY: `hwnd` is a live window on the UI thread, `subclass_proc` has the exact
    // `SUBCLASSPROC` ABI, and `dwrefdata` is 0 (no owned allocation).
    let attached = unsafe { SetWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID, 0) };
    if !attached.as_bool() {
        return Err("SetWindowSubclass failed".to_string());
    }
    Ok(())
}

fn handle_message(msg: u32, wparam: usize, lparam: isize) -> Option<isize> {
    match msg {
        WM_SYSCOMMAND if (wparam & 0xFFF0) == SC_KEYMENU as usize && lparam != SPACE_KEY => {
            Some(0)
        }
        WM_MENUCHAR => Some((MNC_CLOSE as isize) << 16),
        WM_SYSCHAR => Some(0),
        _ => None,
    }
}

unsafe extern "system" fn subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _uid_subclass: usize,
    _ref_data: usize,
) -> LRESULT {
    if msg == WM_NCDESTROY {
        // Remove this subclass before the window is destroyed to avoid leaks.
        let _ = RemoveWindowSubclass(hwnd, Some(subclass_proc), SUBCLASS_ID);
        return DefSubclassProc(hwnd, msg, wparam, lparam);
    }
    if let Some(result) = handle_message(msg, wparam.0, lparam.0) {
        return LRESULT(result);
    }
    DefSubclassProc(hwnd, msg, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{SC_CLOSE, WM_KEYDOWN};

    #[test]
    fn swallows_alt_keymenu_but_keeps_alt_space_and_alt_f4() {
        assert_eq!(handle_message(WM_SYSCOMMAND, SC_KEYMENU as usize, 0), Some(0));
        assert_eq!(
            handle_message(WM_SYSCOMMAND, (SC_KEYMENU as usize) | 0x000F, 0),
            Some(0)
        );
        assert_eq!(
            handle_message(WM_SYSCOMMAND, SC_KEYMENU as usize, SPACE_KEY),
            None
        );
        assert_eq!(handle_message(WM_SYSCOMMAND, SC_CLOSE as usize, 0), None);
    }

    #[test]
    fn silences_menuchar_and_syschar_without_filtering_regular_keys() {
        assert_eq!(
            handle_message(WM_MENUCHAR, b'a' as usize, 0),
            Some((MNC_CLOSE as isize) << 16)
        );
        assert_eq!(handle_message(WM_SYSCHAR, b'a' as usize, 0), Some(0));
        assert_eq!(handle_message(WM_KEYDOWN, b'A' as usize, 0), None);
    }
}
