//! Pure `windows-sys` DACL helpers for AppContainer filesystem isolation (§4.2).
//!
//! Pitfalls handled explicitly:
//! - System/toolchain directories owned by `TrustedInstaller` already grant
//!   `ALL APPLICATION PACKAGES` (`S-1-15-2-1`) RX. Checking first avoids
//!   spurious `ERROR_ACCESS_DENIED (5)` on non-admin runs.
//! - `<project_root>` receives Modify (`0x001301BF`) WITHOUT `FILE_DELETE_CHILD`,
//!   `WRITE_DAC`, or `WRITE_OWNER`, so explicit `DENY (WRITE | DELETE)` ACEs on
//!   `.yaca`, `.git\hooks`, and `.git\config` cannot be bypassed via parent delete.
//! - Cleanup filters out ALL ACEs (both ALLOW and DENY) whose SID matches `EqualSid`.

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_SUCCESS, FALSE,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSidToSidW, GetNamedSecurityInfoW, SetEntriesInAclW,
    SetNamedSecurityInfoW, DENY_ACCESS, EXPLICIT_ACCESS_W, GRANT_ACCESS, SE_FILE_OBJECT,
    TRUSTEE_IS_SID, TRUSTEE_IS_UNKNOWN, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    AddAce, EqualSid, GetAce, GetAclInformation, InitializeAcl, AclSizeInformation,
    ACCESS_ALLOWED_ACE, ACCESS_DENIED_ACE, ACL, ACL_REVISION, ACL_SIZE_INFORMATION,
    CONTAINER_INHERIT_ACE, DACL_SECURITY_INFORMATION, NO_INHERITANCE, OBJECT_INHERIT_ACE,
    PROTECTED_DACL_SECURITY_INFORMATION, PSID, PSECURITY_DESCRIPTOR,
    UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_APPEND_DATA, FILE_DELETE_CHILD, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ,
    FILE_GENERIC_WRITE, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA, FILE_WRITE_EA, WRITE_DAC,
    WRITE_OWNER,
};

use crate::error::{Result, SandboxError};

/// `ALL APPLICATION PACKAGES` well-known SID string.
const ALL_APP_PACKAGES_SID: &str = "S-1-15-2-1";

/// Modify WITHOUT `FILE_DELETE_CHILD`, `WRITE_DAC`, or `WRITE_OWNER`.
const SAFE_MODIFY_MASK: u32 =
    FILE_GENERIC_READ | FILE_GENERIC_WRITE | FILE_GENERIC_EXECUTE | DELETE;

/// Read + Execute.
const RX_MASK: u32 = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;

/// Explicit deny mask applied to `.yaca`, `.git\hooks`, `.git\config`, etc.
/// Excludes `SYNCHRONIZE` and `READ_CONTROL` (bundled in `FILE_GENERIC_WRITE`)
/// so read-only access for `git status` and manifest inspection keeps working.
const DENY_WRITE_DELETE_MASK: u32 = FILE_WRITE_DATA
    | FILE_APPEND_DATA
    | FILE_WRITE_EA
    | FILE_DELETE_CHILD
    | FILE_WRITE_ATTRIBUTES
    | DELETE
    | WRITE_DAC
    | WRITE_OWNER;

const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const ACCESS_DENIED_ACE_TYPE: u8 = 1;

/// Owned Windows SID allocated by `userenv.dll` (`FreeSid`) or `LocalAlloc` (`LocalFree`).
pub struct OwnedSid {
    ptr: PSID,
    from_free_sid: bool,
}

// SAFETY: A Windows SID is an immutable self-contained byte buffer.
unsafe impl Send for OwnedSid {}
unsafe impl Sync for OwnedSid {}

impl OwnedSid {
    /// Wraps a SID returned by `CreateAppContainerProfile` / `DeriveAppContainerSidFromAppContainerName`.
    ///
    /// # Safety
    /// `ptr` must be a valid, non-aliased SID allocated by a Win32 API that frees via `FreeSid`.
    pub unsafe fn from_free_sid(ptr: PSID) -> Self {
        OwnedSid {
            ptr,
            from_free_sid: true,
        }
    }

    /// Wraps a SID returned by `ConvertStringSidToSidW` (freed via `LocalFree`).
    ///
    /// # Safety
    /// `ptr` must be a valid, non-aliased SID allocated by `LocalAlloc` (`ConvertStringSidToSidW`).
    pub unsafe fn from_local_alloc(ptr: PSID) -> Self {
        OwnedSid {
            ptr,
            from_free_sid: false,
        }
    }

    pub fn as_psid(&self) -> PSID {
        self.ptr
    }

    /// Parses a string SID (e.g. `S-1-15-2-...`) into an `OwnedSid`.
    pub fn parse(sid_str: &str) -> Result<Self> {
        let wide = to_wide_null(sid_str);
        let mut psid: PSID = ptr::null_mut();
        let ok = unsafe { ConvertStringSidToSidW(wide.as_ptr(), &mut psid) };
        if ok == FALSE || psid.is_null() {
            return Err(SandboxError::last_win32(
                "ConvertStringSidToSidW",
                format!("invalid SID string: {sid_str}"),
            ));
        }
        Ok(unsafe { OwnedSid::from_local_alloc(psid) })
    }

    /// Formats this SID as its canonical string representation.
    pub fn to_string_sid(&self) -> Result<String> {
        let mut raw: *mut u16 = ptr::null_mut();
        let ok = unsafe { ConvertSidToStringSidW(self.ptr, &mut raw) };
        if ok == FALSE || raw.is_null() {
            return Err(SandboxError::last_win32("ConvertSidToStringSidW", "failed"));
        }
        let s = unsafe { wide_ptr_to_string(raw) };
        unsafe { LocalFree(raw as _) };
        Ok(s)
    }
}

impl Drop for OwnedSid {
    fn drop(&mut self) {
        if self.ptr.is_null() {
            return;
        }
        unsafe {
            if self.from_free_sid {
                windows_sys::Win32::Security::FreeSid(self.ptr);
            } else {
                LocalFree(self.ptr as _);
            }
        }
    }
}

/// Returns the current host user's SID string (for restricting Named Pipe DACLs).
pub fn current_user_sid_string() -> Result<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::Security::{
        GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    unsafe {
        let mut token = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == FALSE {
            return Err(SandboxError::last_win32("OpenProcessToken", "query user"));
        }
        let mut needed: u32 = 0;
        GetTokenInformation(token, TokenUser, ptr::null_mut(), 0, &mut needed);
        let mut buf = vec![0u8; needed as usize];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        );
        CloseHandle(token);
        if ok == FALSE {
            return Err(SandboxError::last_win32("GetTokenInformation", "TokenUser"));
        }
        let tu = &*(buf.as_ptr().cast::<TOKEN_USER>());
        let mut raw: *mut u16 = ptr::null_mut();
        if ConvertSidToStringSidW(tu.User.Sid, &mut raw) == FALSE || raw.is_null() {
            return Err(SandboxError::last_win32("ConvertSidToStringSidW", "user sid"));
        }
        let sid_str = wide_ptr_to_string(raw);
        LocalFree(raw as _);
        Ok(sid_str)
    }
}

/// Returns `true` if `path`'s DACL already grants RX to `ALL APPLICATION PACKAGES`
/// (`S-1-15-2-1`) or directly to `slot_sid` without a conflicting DENY ACE.
pub(crate) fn sid_has_rx_or_all_app_packages(path: &Path, slot_sid: PSID) -> Result<bool> {
    let wide = path_to_wide_null(path);
    let all_app = OwnedSid::parse(ALL_APP_PACKAGES_SID)?;

    unsafe {
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let rc = GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut dacl,
            ptr::null_mut(),
            &mut sd,
        );
        if rc != ERROR_SUCCESS {
            return Err(SandboxError::win32(
                "GetNamedSecurityInfoW",
                rc,
                path.display().to_string(),
            ));
        }
        let has_rx = if dacl.is_null() {
            true
        } else {
            dacl_grants_mask(dacl, slot_sid, all_app.as_psid(), RX_MASK)
        };
        if !sd.is_null() {
            LocalFree(sd as _);
        }
        Ok(has_rx)
    }
}

unsafe fn dacl_grants_mask(
    dacl: *mut ACL,
    slot_sid: PSID,
    all_app_sid: PSID,
    needed_mask: u32,
) -> bool {
    let mut info: ACL_SIZE_INFORMATION = std::mem::zeroed();
    if GetAclInformation(
        dacl,
        (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
        std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
        AclSizeInformation,
    ) == FALSE
    {
        return false;
    }

    let mut allowed = 0u32;
    for i in 0..info.AceCount {
        let mut ace_ptr: *mut c_void = ptr::null_mut();
        if GetAce(dacl, i, &mut ace_ptr) == FALSE || ace_ptr.is_null() {
            continue;
        }
        let header = &*(ace_ptr.cast::<windows_sys::Win32::Security::ACE_HEADER>());
        if header.AceType == ACCESS_DENIED_ACE_TYPE {
            let ace = &*(ace_ptr.cast::<ACCESS_DENIED_ACE>());
            let sid_ptr = (&ace.SidStart as *const u32).cast_mut() as PSID;
            if (EqualSid(sid_ptr, slot_sid) != FALSE || EqualSid(sid_ptr, all_app_sid) != FALSE)
                && (ace.Mask & needed_mask) != 0
            {
                return false;
            }
        } else if header.AceType == ACCESS_ALLOWED_ACE_TYPE {
            let ace = &*(ace_ptr.cast::<ACCESS_ALLOWED_ACE>());
            let sid_ptr = (&ace.SidStart as *const u32).cast_mut() as PSID;
            if EqualSid(sid_ptr, slot_sid) != FALSE || EqualSid(sid_ptr, all_app_sid) != FALSE {
                allowed |= ace.Mask;
            }
        }
    }
    (allowed & needed_mask) == needed_mask
}

/// Ensures `slot_sid` has Read+Execute on `path`. Returns `true` if a new ACE was
/// added (so caller tracks it for `revoke_sid`), or `false` if already covered.
pub fn ensure_read_execute(path: &Path, slot_sid: PSID) -> Result<bool> {
    if !path.exists() {
        return Ok(false);
    }
    if sid_has_rx_or_all_app_packages(path, slot_sid).unwrap_or(false) {
        return Ok(false);
    }
    let inherit = if path.is_dir() {
        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
    } else {
        NO_INHERITANCE
    };
    apply_explicit_access(path, slot_sid, RX_MASK, GRANT_ACCESS, inherit)?;
    Ok(true)
}

/// Grants Modify (`RWX`, without `FILE_DELETE_CHILD` / `WRITE_DAC` / `WRITE_OWNER`).
pub fn grant_modify(path: &Path, slot_sid: PSID) -> Result<()> {
    let inherit = if path.is_dir() {
        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
    } else {
        NO_INHERITANCE
    };
    apply_explicit_access(path, slot_sid, SAFE_MODIFY_MASK, GRANT_ACCESS, inherit)
}

/// Configures the leased slot directory (`slots\slot-N\`) with Modify for `slot_sid`.
pub fn configure_slot_dir_dacl(slot_dir: &Path, slot_sid: PSID) -> Result<()> {
    std::fs::create_dir_all(slot_dir)?;
    grant_modify(slot_dir, slot_sid)
}

/// Breaks inheritance of `<project_root>`'s `ALLOW Modify (slot_sid)` on `path`,
/// strips any existing `slot_sid` ACE, adds explicit `DENY (write/create/delete/ACL)`
/// plus `ALLOW (RX)`, and applies a protected DACL so read-only access still works
/// while every write/create/delete is denied by the kernel.
pub(crate) fn deny_write_and_delete(path: &Path, slot_sid: PSID) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let inherit = if path.is_dir() {
        OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE
    } else {
        NO_INHERITANCE
    };
    let wide = path_to_wide_null(path);
    unsafe {
        let mut old_dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let rc = GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut old_dacl,
            ptr::null_mut(),
            &mut sd,
        );
        if rc != ERROR_SUCCESS {
            return Err(SandboxError::win32(
                "GetNamedSecurityInfoW",
                rc,
                path.display().to_string(),
            ));
        }

        // Copy existing ACEs excluding any entry for `slot_sid` (including the
        // inherited `ALLOW Modify` coming from `<project_root>`).
        let mut base_buf = filter_out_sid_aces(old_dacl, slot_sid)?;
        let base_dacl = base_buf
            .as_mut()
            .map(|b| b.as_mut_ptr().cast::<ACL>() as *const ACL)
            .unwrap_or(ptr::null());

        let trustee = TRUSTEE_W {
            pMultipleTrustee: ptr::null_mut(),
            MultipleTrusteeOperation: 0,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: slot_sid.cast(),
        };
        let entries = [
            EXPLICIT_ACCESS_W {
                grfAccessPermissions: DENY_WRITE_DELETE_MASK,
                grfAccessMode: DENY_ACCESS,
                grfInheritance: inherit,
                Trustee: trustee,
            },
            EXPLICIT_ACCESS_W {
                grfAccessPermissions: RX_MASK,
                grfAccessMode: GRANT_ACCESS,
                grfInheritance: inherit,
                Trustee: trustee,
            },
        ];

        let mut new_dacl: *mut ACL = ptr::null_mut();
        let rc_acl = SetEntriesInAclW(entries.len() as u32, entries.as_ptr(), base_dacl, &mut new_dacl);
        if rc_acl != ERROR_SUCCESS {
            if !sd.is_null() {
                LocalFree(sd as _);
            }
            return Err(SandboxError::win32(
                "SetEntriesInAclW",
                rc_acl,
                path.display().to_string(),
            ));
        }

        let rc_set = SetNamedSecurityInfoW(
            wide.as_ptr() as *mut u16,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            new_dacl,
            ptr::null(),
        );
        LocalFree(new_dacl as _);
        if !sd.is_null() {
            LocalFree(sd as _);
        }
        if rc_set != ERROR_SUCCESS {
            return Err(SandboxError::win32(
                "SetNamedSecurityInfoW",
                rc_set,
                path.display().to_string(),
            ));
        }
    }
    Ok(())
}

/// Builds a fresh ACL copying every ACE from `old_dacl` except those matching `slot_sid`.
/// Also clears `INHERITED_ACE` (0x10) so the filtered ACL is valid when applied with
/// `PROTECTED_DACL_SECURITY_INFORMATION` or `UNPROTECTED_DACL_SECURITY_INFORMATION`.
unsafe fn filter_out_sid_aces(old_dacl: *mut ACL, slot_sid: PSID) -> Result<Option<Vec<u8>>> {
    if old_dacl.is_null() {
        return Ok(None);
    }
    let mut info: ACL_SIZE_INFORMATION = std::mem::zeroed();
    if GetAclInformation(
        old_dacl,
        (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
        std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
        AclSizeInformation,
    ) == FALSE
    {
        return Err(SandboxError::last_win32("GetAclInformation", "filter ACEs"));
    }

    let alloc_size = info.AclBytesInUse.max(std::mem::size_of::<ACL>() as u32) as usize;
    let mut new_buf = vec![0u8; alloc_size];
    let new_dacl = new_buf.as_mut_ptr().cast::<ACL>();
    if InitializeAcl(new_dacl, alloc_size as u32, ACL_REVISION) == FALSE {
        return Err(SandboxError::last_win32("InitializeAcl", "filter ACEs"));
    }

    let mut out_idx = 0u32;
    for i in 0..info.AceCount {
        let mut ace_ptr: *mut c_void = ptr::null_mut();
        if GetAce(old_dacl, i, &mut ace_ptr) == FALSE || ace_ptr.is_null() {
            continue;
        }
        let header = &*(ace_ptr.cast::<windows_sys::Win32::Security::ACE_HEADER>());
        let sid_ptr = match header.AceType {
            ACCESS_ALLOWED_ACE_TYPE => {
                let ace = &*(ace_ptr.cast::<ACCESS_ALLOWED_ACE>());
                Some((&ace.SidStart as *const u32).cast_mut() as PSID)
            }
            ACCESS_DENIED_ACE_TYPE => {
                let ace = &*(ace_ptr.cast::<ACCESS_DENIED_ACE>());
                Some((&ace.SidStart as *const u32).cast_mut() as PSID)
            }
            _ => None,
        };
        if let Some(s) = sid_ptr {
            if EqualSid(s, slot_sid) != FALSE {
                continue;
            }
        }
        if AddAce(
            new_dacl,
            ACL_REVISION,
            out_idx,
            ace_ptr,
            u32::from(header.AceSize),
        ) != FALSE
        {
            out_idx += 1;
        }
    }
    Ok(Some(new_buf))
}

/// Removes ALL explicit ACEs (both ALLOW and DENY) for `slot_sid` from a protected path
/// and restores normal parent inheritance (`UNPROTECTED_DACL_SECURITY_INFORMATION`).
pub fn revoke_protected_sid(path: &Path, slot_sid: PSID) -> Result<()> {
    revoke_sid_inner(path, slot_sid, true)
}

fn apply_explicit_access(
    path: &Path,
    slot_sid: PSID,
    mask: u32,
    mode: i32,
    inheritance: u32,
) -> Result<()> {
    let wide = path_to_wide_null(path);
    unsafe {
        let mut old_dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let rc = GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut old_dacl,
            ptr::null_mut(),
            &mut sd,
        );
        if rc != ERROR_SUCCESS {
            return Err(SandboxError::win32(
                "GetNamedSecurityInfoW",
                rc,
                path.display().to_string(),
            ));
        }

        let ea = EXPLICIT_ACCESS_W {
            grfAccessPermissions: mask,
            grfAccessMode: mode,
            grfInheritance: inheritance,
            Trustee: TRUSTEE_W {
                pMultipleTrustee: ptr::null_mut(),
                MultipleTrusteeOperation: 0,
                TrusteeForm: TRUSTEE_IS_SID,
                TrusteeType: TRUSTEE_IS_UNKNOWN,
                ptstrName: slot_sid.cast(),
            },
        };

        let mut new_dacl: *mut ACL = ptr::null_mut();
        let rc_acl = SetEntriesInAclW(1, &ea, old_dacl, &mut new_dacl);
        if rc_acl != ERROR_SUCCESS {
            if !sd.is_null() {
                LocalFree(sd as _);
            }
            return Err(SandboxError::win32(
                "SetEntriesInAclW",
                rc_acl,
                path.display().to_string(),
            ));
        }

        let rc_set = SetNamedSecurityInfoW(
            wide.as_ptr() as *mut u16,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            new_dacl,
            ptr::null(),
        );
        LocalFree(new_dacl as _);
        if !sd.is_null() {
            LocalFree(sd as _);
        }
        if rc_set != ERROR_SUCCESS {
            return Err(SandboxError::win32(
                "SetNamedSecurityInfoW",
                rc_set,
                path.display().to_string(),
            ));
        }
    }
    Ok(())
}

/// Removes ALL explicit ACEs (both ALLOW and DENY) for `slot_sid` from `path`.
pub fn revoke_sid(path: &Path, slot_sid: PSID) -> Result<()> {
    revoke_sid_inner(path, slot_sid, false)
}

fn revoke_sid_inner(path: &Path, slot_sid: PSID, unprotect: bool) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let wide = path_to_wide_null(path);
    unsafe {
        let mut old_dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let rc = GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut old_dacl,
            ptr::null_mut(),
            &mut sd,
        );
        if rc != ERROR_SUCCESS {
            return Err(SandboxError::win32(
                "GetNamedSecurityInfoW",
                rc,
                path.display().to_string(),
            ));
        }
        if old_dacl.is_null() {
            if !sd.is_null() {
                LocalFree(sd as _);
            }
            return Ok(());
        }

        let filtered = filter_out_sid_aces(old_dacl, slot_sid);
        let new_buf = match filtered {
            Ok(Some(buf)) => buf,
            Ok(None) => {
                if !sd.is_null() {
                    LocalFree(sd as _);
                }
                return Ok(());
            }
            Err(err) => {
                if !sd.is_null() {
                    LocalFree(sd as _);
                }
                return Err(err);
            }
        };

        let sec_info = if unprotect {
            DACL_SECURITY_INFORMATION | UNPROTECTED_DACL_SECURITY_INFORMATION
        } else {
            DACL_SECURITY_INFORMATION
        };
        let new_dacl = new_buf.as_ptr().cast::<ACL>();
        let rc_set = SetNamedSecurityInfoW(
            wide.as_ptr() as *mut u16,
            SE_FILE_OBJECT,
            sec_info,
            ptr::null_mut(),
            ptr::null_mut(),
            new_dacl,
            ptr::null(),
        );
        if !sd.is_null() {
            LocalFree(sd as _);
        }
        if rc_set != ERROR_SUCCESS {
            return Err(SandboxError::win32(
                "SetNamedSecurityInfoW",
                rc_set,
                path.display().to_string(),
            ));
        }
    }
    Ok(())
}

/// Checks whether `path`'s DACL currently contains any explicit ACE for `slot_sid`.
/// Returns `true` if `path`'s DACL currently contains an ACE for `slot_sid`.
///
/// # Safety
/// `slot_sid` must point to a valid Windows SID structure for the duration of the call.
pub unsafe fn dacl_contains_sid(path: &Path, slot_sid: PSID) -> Result<bool> {
    let wide = path_to_wide_null(path);
    unsafe {
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        let rc = GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            &mut dacl,
            ptr::null_mut(),
            &mut sd,
        );
        if rc != ERROR_SUCCESS {
            return Err(SandboxError::win32("GetNamedSecurityInfoW", rc, "check"));
        }
        let mut found = false;
        if !dacl.is_null() {
            let mut info: ACL_SIZE_INFORMATION = std::mem::zeroed();
            if GetAclInformation(
                dacl,
                (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
                AclSizeInformation,
            ) != FALSE
            {
                for i in 0..info.AceCount {
                    let mut ace_ptr: *mut c_void = ptr::null_mut();
                    if GetAce(dacl, i, &mut ace_ptr) == FALSE || ace_ptr.is_null() {
                        continue;
                    }
                    let header = &*(ace_ptr.cast::<windows_sys::Win32::Security::ACE_HEADER>());
                    let sid_ptr = match header.AceType {
                        ACCESS_ALLOWED_ACE_TYPE => {
                            let ace = &*(ace_ptr.cast::<ACCESS_ALLOWED_ACE>());
                            Some((&ace.SidStart as *const u32).cast_mut() as PSID)
                        }
                        ACCESS_DENIED_ACE_TYPE => {
                            let ace = &*(ace_ptr.cast::<ACCESS_DENIED_ACE>());
                            Some((&ace.SidStart as *const u32).cast_mut() as PSID)
                        }
                        _ => None,
                    };
                    if let Some(s) = sid_ptr {
                        if EqualSid(s, slot_sid) != FALSE {
                            found = true;
                            break;
                        }
                    }
                }
            }
        }
        if !sd.is_null() {
            LocalFree(sd as _);
        }
        Ok(found)
    }
}

pub fn path_to_wide_null(path: &Path) -> Vec<u16> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    wide
}

pub fn to_wide_null(s: &str) -> Vec<u16> {
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    wide.push(0);
    wide
}

/// Converts a NUL-terminated UTF-16 pointer into a Rust `String`.
///
/// # Safety
/// `ptr` must be a valid, aligned pointer to a NUL-terminated UTF-16 string.
pub unsafe fn wide_ptr_to_string(ptr: *const u16) -> String {
    let mut len = 0usize;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len))
}
