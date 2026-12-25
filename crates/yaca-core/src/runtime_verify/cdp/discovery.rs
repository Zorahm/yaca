//! Cross-platform Chromium browser discovery and lazy `chrome-headless-shell`
//! downloader for Yaca Verify.
//!
//! Priority order:
//! 1. User-level `VerifyUserSettings.browser_path`.
//! 2. Validated `.yaca/verify.toml` `browser_path`.
//! 3. System Chromium-family browsers (native packages ahead of Snap/Flatpak on Linux).
//! 4. Lazy on-demand download cached under `~/.yaca/browsers/chrome-headless-shell/`.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use tokio_util::sync::CancellationToken;

use crate::error::CoreError;

const CFT_API_URL: &str =
    "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredBrowser {
    pub path: PathBuf,
    pub is_headless_shell: bool,
}

/// Discovers a usable Chromium binary following the §6.2 cascade.
pub fn discover_browser(
    user_browser_path: Option<&str>,
    repo_browser_path: Option<&str>,
) -> Option<DiscoveredBrowser> {
    if let Some(raw) = user_browser_path.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Some(make_discovered(path));
        }
    }
    if let Some(raw) = repo_browser_path.map(str::trim).filter(|s| !s.is_empty()) {
        let path = PathBuf::from(raw);
        if path.is_file() {
            return Some(make_discovered(path));
        }
    }
    for path in system_candidates() {
        if path.is_file() {
            return Some(make_discovered(path));
        }
    }
    if let Some(cached) = find_cached_headless_shell() {
        return Some(DiscoveredBrowser {
            path: cached,
            is_headless_shell: true,
        });
    }
    None
}

fn make_discovered(path: PathBuf) -> DiscoveredBrowser {
    let is_headless_shell = path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|n| n.to_ascii_lowercase().contains("headless-shell"));
    DiscoveredBrowser {
        path,
        is_headless_shell,
    }
}

/// Platform identifier used by the Chrome for Testing JSON API.
pub fn cft_platform() -> &'static str {
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "win64"
    }
    #[cfg(all(target_os = "windows", not(target_arch = "x86_64")))]
    {
        "win32"
    }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "mac-arm64"
    }
    #[cfg(all(target_os = "macos", not(target_arch = "aarch64")))]
    {
        "mac-x64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux64"
    }
    #[cfg(all(target_os = "linux", not(target_arch = "x86_64")))]
    {
        "linux64"
    }
}

/// Cache directory where lazy-downloaded `chrome-headless-shell` lives.
pub fn browsers_cache_dir() -> PathBuf {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".yaca").join("browsers").join("chrome-headless-shell")
}

/// Temporary browser `--user-data-dir` for one verification session.
///
/// On Linux/macOS this intentionally lives under `$HOME/.cache/yaca/verify-profiles/`
/// instead of `/tmp` so Snap/Flatpak Chromium sandboxes can access it.
pub fn profile_dir(session_id: &str) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
            return PathBuf::from(local)
                .join("Yaca")
                .join("verify-profiles")
                .join(session_id);
        }
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    home.join(".cache")
        .join("yaca")
        .join("verify-profiles")
        .join(session_id)
}

/// Ranks Linux executable paths so native packages precede Snap and Flatpak.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub(crate) fn rank_linux_candidates(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let priority = |p: &Path| -> u8 {
        let s = p.to_string_lossy().to_ascii_lowercase();
        if s.contains("/snap/") {
            2
        } else if s.contains("flatpak") {
            3
        } else {
            0
        }
    };
    paths.sort_by_key(|p| (priority(p), p.to_string_lossy().into_owned()));
    paths.dedup();
    paths
}

fn system_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(target_os = "windows")]
    {
        let roots: Vec<PathBuf> = ["ProgramFiles(x86)", "ProgramFiles", "LocalAppData"]
            .into_iter()
            .filter_map(std::env::var_os)
            .map(PathBuf::from)
            .collect();
        let rels = [
            "Microsoft\\Edge\\Application\\msedge.exe",
            "Google\\Chrome\\Application\\chrome.exe",
            "BraveSoftware\\Brave-Browser\\Application\\brave.exe",
            "Chromium\\Application\\chrome.exe",
        ];
        for rel in rels {
            for root in &roots {
                out.push(root.join(rel));
            }
        }
        for name in ["msedge.exe", "chrome.exe", "brave.exe", "chromium.exe"] {
            if let Some(p) = find_on_path(name) {
                out.push(p);
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let apps = [
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
            "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
            "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
            "/Applications/Arc.app/Contents/MacOS/Arc",
            "/Applications/Chromium.app/Contents/MacOS/Chromium",
        ];
        for app in apps {
            out.push(PathBuf::from(app));
        }
    }
    #[cfg(target_os = "linux")]
    {
        let mut found = Vec::new();
        let names = [
            "google-chrome",
            "google-chrome-stable",
            "chromium",
            "chromium-browser",
            "brave-browser",
            "microsoft-edge",
        ];
        if let Some(path_var) = std::env::var_os("PATH") {
            for dir in std::env::split_paths(&path_var) {
                for name in names {
                    let cand = dir.join(name);
                    if cand.is_file() {
                        found.push(cand);
                    }
                }
            }
        }
        out.extend(rank_linux_candidates(found));
    }
    out
}

#[cfg(target_os = "windows")]
fn find_on_path(exe: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .map(|d| d.join(exe))
        .find(|p| p.is_file())
}

fn find_cached_headless_shell() -> Option<PathBuf> {
    find_binary_recursive(&browsers_cache_dir())
}

fn find_binary_recursive(dir: &Path) -> Option<PathBuf> {
    let target = if cfg!(windows) {
        "chrome-headless-shell.exe"
    } else {
        "chrome-headless-shell"
    };
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_binary_recursive(&path) {
                return Some(found);
            }
        } else if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(target))
        {
            return Some(path);
        }
    }
    None
}

/// Downloads and unpacks Google's official `chrome-headless-shell` archive from
/// the Chrome for Testing API into `dest_dir`.
pub async fn download_chrome_headless_shell(
    dest_dir: &Path,
    cancel: &CancellationToken,
) -> Result<PathBuf, CoreError> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(180))
        .build()
        .map_err(|e| CoreError::Config(format!("http client error: {e}")))?;

    let meta_json: serde_json::Value = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
        res = client.get(CFT_API_URL).send() => {
            let resp = res.map_err(|e| CoreError::Config(format!("failed to fetch Chrome for Testing metadata: {e}")))?;
            resp.json().await.map_err(|e| CoreError::Config(format!("invalid Chrome for Testing JSON: {e}")))?
        }
    };

    let platform = cft_platform();
    let download_url = meta_json
        .pointer("/channels/Stable/downloads/chrome-headless-shell")
        .and_then(|v| v.as_array())
        .and_then(|arr| {
            arr.iter().find(|item| {
                item.get("platform").and_then(|p| p.as_str()) == Some(platform)
            })
        })
        .and_then(|item| item.get("url"))
        .and_then(|u| u.as_str())
        .ok_or_else(|| {
            CoreError::Config(format!(
                "no chrome-headless-shell download found for platform `{platform}`"
            ))
        })?
        .to_string();

    let archive_bytes = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(CoreError::Cancelled),
        res = client.get(&download_url).send() => {
            let resp = res.map_err(|e| CoreError::Config(format!("failed to download chrome-headless-shell: {e}")))?;
            if !resp.status().is_success() {
                return Err(CoreError::Config(format!("chrome-headless-shell download returned HTTP {}", resp.status())));
            }
            resp.bytes().await.map_err(|e| CoreError::Config(format!("failed reading archive bytes: {e}")))?
        }
    };

    let dest = dest_dir.to_path_buf();
    let bytes_vec = archive_bytes.to_vec();
    tokio::task::spawn_blocking(move || extract_zip(&bytes_vec, &dest))
        .await
        .map_err(|e| CoreError::Config(e.to_string()))??;

    find_binary_recursive(dest_dir).ok_or_else(|| {
        CoreError::Config("chrome-headless-shell binary missing after archive extraction".into())
    })
}

fn extract_zip(bytes: &[u8], dest: &Path) -> Result<(), CoreError> {
    std::fs::create_dir_all(dest)
        .map_err(|e| CoreError::Config(format!("failed to create browser cache dir: {e}")))?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|e| CoreError::Config(format!("invalid zip archive: {e}")))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| CoreError::Config(format!("zip entry error: {e}")))?;
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let out_path = dest.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&out_path)
                .map_err(|e| CoreError::Config(format!("mkdir failed: {e}")))?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| CoreError::Config(format!("mkdir failed: {e}")))?;
        }
        let mut out_file = std::fs::File::create(&out_path)
            .map_err(|e| CoreError::Config(format!("create file failed: {e}")))?;
        std::io::copy(&mut entry, &mut out_file)
            .map_err(|e| CoreError::Config(format!("extract file failed: {e}")))?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    #[test]
    fn linux_discovery_prefers_native_over_snap_and_flatpak() {
        let ranked = rank_linux_candidates(vec![
            PathBuf::from("/snap/bin/chromium"),
            PathBuf::from("/var/lib/flatpak/exports/bin/com.google.Chrome"),
            PathBuf::from("/usr/bin/google-chrome"),
            PathBuf::from("/usr/local/bin/chromium"),
        ]);
        assert_eq!(ranked[0], PathBuf::from("/usr/bin/google-chrome"));
        assert_eq!(ranked[1], PathBuf::from("/usr/local/bin/chromium"));
        assert_eq!(ranked[2], PathBuf::from("/snap/bin/chromium"));
        assert_eq!(
            ranked[3],
            PathBuf::from("/var/lib/flatpak/exports/bin/com.google.Chrome")
        );
    }

    #[test]
    fn explicit_user_browser_path_wins_over_repo_path() {
        let dir = TempDir::new();
        let user_bin = dir.write("user-chrome", "");
        let repo_bin = dir.write("repo-chrome", "");
        let found = discover_browser(user_bin.to_str(), repo_bin.to_str()).unwrap();
        assert_eq!(found.path, user_bin);
    }

    #[test]
    fn profile_dir_never_uses_tmp_on_unix() {
        let dir = profile_dir("sess-1");
        #[cfg(unix)]
        assert!(!dir.starts_with("/tmp"), "{}", dir.display());
        assert!(dir.ends_with("sess-1"));
    }
}
