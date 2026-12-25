//! One project's own settings: `.yaca/settings.json` (§10).
//!
//! The shape belongs to the core ([`yaca_core::Settings`]) and so does the
//! writing, so this file is only the door the settings window knocks on. Two
//! commands and nothing else: a second description of the file here would be
//! a second thing to keep in step.
//!
//! **These settings describe how a session starts.** The core reads the file
//! at `spawn` and keeps what it read, so a mode or a rule changed here reaches
//! the next chat, not the one already running — which is why §10 calls it
//! "default mode". Reaching into a live session is what the composer's
//! `⇧⇥` is for.

use std::path::PathBuf;

use yaca_core::Settings;

/// The same canonical spelling every other path in the shell goes through,
/// restricted to registered/live projects and service roots.
fn root(app: &tauri::AppHandle, path: &str) -> Result<PathBuf, String> {
    crate::allowed_project(app, path)
}

/// What the project would start a session with, as it is on disk.
///
/// A file that does not parse comes back as an error rather than as the
/// defaults: the settings window must not show an empty rule list to a human
/// whose rules are merely mistyped (§0).
#[tauri::command]
pub fn project_settings(app: tauri::AppHandle, project: String) -> Result<Settings, String> {
    Settings::load(&root(&app, &project)?).map_err(|e| e.to_string())
}

/// Writes the file whole.
///
/// Whole, not field by field: the window holds the settings it just read, and
/// a patch API would have to answer what happens when two windows patch at
/// once. One project, one settings window, one write.
#[tauri::command]
pub fn save_project_settings(
    app: tauri::AppHandle,
    project: String,
    settings: Settings,
) -> Result<(), String> {
    let project_root = root(&app, &project)?;
    settings.save(&project_root).map_err(|e| e.to_string())?;
    // The human explicitly saved these project settings through the UI, so
    // record approval for this fingerprint right away.
    if let Ok(dir) = crate::config_dir() {
        yaca_core::project_trust::ProjectApprovals::new(Some(&dir), &project_root)
            .record(&settings);
    }
    crate::providers::announce(&app);
    Ok(())
}

/// Lists all `.yaca/memory/*.md` notes for the Settings Memory tab.
#[tauri::command]
pub fn project_memory_list(
    app: tauri::AppHandle,
    project: String,
) -> Result<Vec<yaca_core::tool::memory::store::MemoryNote>, String> {
    let ws = yaca_core::Workspace::open(root(&app, &project)?).map_err(|e| e.to_string())?;
    yaca_core::tool::memory::store::list(&ws).map_err(|e| e.to_string())
}

/// Creates or updates a `.yaca/memory/<name>` note and rebuilds `MEMORY.md`.
#[tauri::command]
pub fn project_memory_save(
    app: tauri::AppHandle,
    project: String,
    name: String,
    title: Option<String>,
    hook: String,
    body: String,
) -> Result<(), String> {
    let ws = yaca_core::Workspace::open(root(&app, &project)?).map_err(|e| e.to_string())?;
    yaca_core::tool::memory::store::write(&ws, &name, title.as_deref(), &hook, &body)
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Deletes a `.yaca/memory/<name>` note and rebuilds `MEMORY.md`.
#[tauri::command]
pub fn project_memory_delete(
    app: tauri::AppHandle,
    project: String,
    name: String,
) -> Result<(), String> {
    let ws = yaca_core::Workspace::open(root(&app, &project)?).map_err(|e| e.to_string())?;
    yaca_core::tool::memory::store::delete(&ws, &name).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn global_models() -> Result<yaca_core::model_defaults::ModelDefaults, String> {
    yaca_core::model_defaults::ModelDefaults::load(&crate::config_dir()?).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn save_global_models(
    app: tauri::AppHandle,
    defaults: yaca_core::model_defaults::ModelDefaults,
) -> Result<(), String> {
    let dir = crate::config_dir()?;
    let previous =
        yaca_core::model_defaults::ModelDefaults::load(&dir).map_err(|e| e.to_string())?;
    defaults.save(&dir).map_err(|e| e.to_string())?;
    if previous.model != defaults.model || previous.provider != defaults.provider {
        // An older composer pick must not silently defeat a newly chosen default.
        crate::settings::AppSettings::update(&dir, |settings| {
            settings.clear_last_startup();
        })
        .map_err(|e| e.to_string())?;
    }
    crate::providers::announce(&app);
    Ok(())
}

#[tauri::command]
pub fn project_instructions_preview(
    app: tauri::AppHandle,
    project: String,
) -> Result<Option<(String, String)>, String> {
    let ws = yaca_core::Workspace::open(root(&app, &project)?).map_err(|e| e.to_string())?;
    Ok(yaca_core::instructions::load(&ws)
        .and_then(|found| found.root)
        .map(|file| (file.path, file.text)))
}

fn validate_text_instruction_file(target: &std::path::Path) -> Result<(), String> {
    if !target.is_file() {
        return Err("instructions target is not a regular file".into());
    }
    let ext = target
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let text_ext = ext.is_empty()
        || matches!(
            ext.as_str(),
            "md" | "markdown" | "txt" | "text" | "rst" | "adoc"
        );
    if !text_ext {
        return Err(format!("refusing to open non-text instructions file (.{ext})"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(target)
            .map_err(|e| e.to_string())?
            .permissions()
            .mode();
        if (mode & 0o111) != 0 {
            return Err("refusing to open executable instructions file".into());
        }
    }
    let content = std::fs::read_to_string(target)
        .map_err(|_| "instructions file is not valid UTF-8 text".to_string())?;
    if content.contains('\0') {
        return Err("instructions file contains binary NUL bytes".into());
    }
    Ok(())
}

#[tauri::command]
pub fn open_project_instructions(app: tauri::AppHandle, project: String) -> Result<(), String> {
    let base = root(&app, &project)?;
    let path = project_instructions(app.clone(), project)?.ok_or("instructions file not found")?;
    let target = crate::resolve_project_file(&base, &path)?;
    validate_text_instruction_file(&target)?;
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-t")
            .arg(&target)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(());
    }
    #[cfg(not(target_os = "macos"))]
    {
        use tauri_plugin_opener::OpenerExt;
        #[cfg(target_os = "windows")]
        let editor = Some("notepad.exe");
        #[cfg(not(target_os = "windows"))]
        let editor = None::<&str>;
        app.opener()
            .open_path(target.to_string_lossy().as_ref(), editor)
            .map_err(|e| e.to_string())
    }
}

/// Directories the snapshot walk never enters, whatever the project says
/// (§5.8, §10).
///
/// Asked of the core rather than written down in the window: the list is the
/// core's, and a copy in the frontend would drift from it on the first
/// addition.
#[tauri::command]
pub fn shadow_excluded_dirs() -> Vec<&'static str> {
    yaca_core::checkpoint::scan::excluded_dirs().to_vec()
}

/// Which instructions file the project actually uses, relative to its root
/// (§10), or `None` when it keeps none.
///
/// The path, never the text: the settings window says which file is in force
/// and offers to open it, and pumping 64 KB of prompt through the bridge to
/// show one line would be paying for a thing nobody reads here.
#[tauri::command]
pub fn project_instructions(app: tauri::AppHandle, project: String) -> Result<Option<String>, String> {
    let ws = yaca_core::Workspace::open(root(&app, &project)?).map_err(|e| e.to_string())?;
    // The root file only: nested ones govern their own directories and are
    // not "the" instructions file of the project.
    Ok(yaca_core::instructions::load(&ws)
        .and_then(|found| found.root)
        .map(|root| root.path))
}
