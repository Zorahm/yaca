//! Plugin and skill installation, review, discovery, and copy selection for
//! the settings screen.

use std::io::Read;
use std::path::{Path, PathBuf};

use yaca_core::plugin::install::{
    CatalogEntry, InstallInspection, Installer, MarketplaceSummary, PluginPreview,
};
use yaca_core::plugin::{self, PluginReport, PluginScope, PluginSummary};
use yaca_core::skills::install::{
    self as skill_install, InstalledSkillSummary, RemoteSkillHit, SkillInstallOutcome,
    SkillInstallScope, SkillUpdateOutcome,
};
use yaca_core::skills::{catalog::FILE as SKILL_FILE, SkillRoots, SkillScope};

const MAX_SKILL_DOC_BYTES: usize = 512 * 1024;

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillDoc {
    pub name: String,
    pub path: String,
    pub content: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum SkillDocTarget {
    Plugin {
        #[serde(rename = "pluginId")]
        plugin_id: String,
        skill: String,
    },
    Installed {
        name: String,
        scope: SkillInstallScope,
    },
    Context {
        name: String,
        scope: String,
    },
}

fn read_bounded_utf8(path: &Path) -> Result<(String, bool), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("SKILL.md is not a regular file".into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(MAX_SKILL_DOC_BYTES + 1));
    file.take((MAX_SKILL_DOC_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    let truncated = buf.len() > MAX_SKILL_DOC_BYTES;
    if truncated {
        buf.truncate(MAX_SKILL_DOC_BYTES);
    }
    let content = match String::from_utf8(buf) {
        Ok(s) => s,
        Err(err) if truncated => {
            let valid = err.utf8_error().valid_up_to();
            let mut bytes = err.into_bytes();
            bytes.truncate(valid);
            String::from_utf8(bytes).map_err(|_| "SKILL.md is not valid UTF-8".to_string())?
        }
        Err(_) => return Err("SKILL.md is not valid UTF-8".into()),
    };
    Ok((content, truncated))
}

fn resolve_plugin_skill_path(
    plugin: &plugin::Plugin,
    skill: &str,
) -> Result<PathBuf, String> {
    if skill.is_empty() || skill.contains('/') || skill.contains('\\') || skill.contains("..") {
        return Err("invalid skill name".into());
    }
    let canon_root = std::fs::canonicalize(&plugin.root).map_err(|e| e.to_string())?;
    for dir in &plugin.skill_dirs {
        let dir_direct = dir.join(SKILL_FILE);
        if dir_direct.is_file()
            && dir.file_name().and_then(|n| n.to_str()) == Some(skill)
        {
            let canon = std::fs::canonicalize(&dir_direct).map_err(|e| e.to_string())?;
            if canon.starts_with(&canon_root) {
                return Ok(canon);
            }
        }
        let nested = dir.join(skill).join(SKILL_FILE);
        if nested.is_file() {
            let canon = std::fs::canonicalize(&nested).map_err(|e| e.to_string())?;
            if canon.starts_with(&canon_root) {
                return Ok(canon);
            }
        }
    }
    Err(format!("skill \"{skill}\" was not found in plugin \"{}\"", plugin.name))
}

#[tauri::command]
pub(crate) fn read_skill_doc(
    app: tauri::AppHandle,
    target: SkillDocTarget,
    project: Option<String>,
) -> Result<SkillDoc, String> {
    let config = super::config_dir()?;
    let proj = resolve_optional_project(&app, project)?;
    let (name, file_path) = match target {
        SkillDocTarget::Plugin { plugin_id, skill } => {
            let catalog = plugin::PluginSources::standard(&config)
                .with_project(proj)
                .load();
            let found = catalog
                .get(&plugin_id)
                .ok_or_else(|| format!("plugin \"{plugin_id}\" was not found"))?;
            let path = resolve_plugin_skill_path(found, &skill)?;
            (skill, path)
        }
        SkillDocTarget::Installed { name, scope } => {
            let list = skill_install::list_installed(&config, proj.as_deref());
            let found = list
                .into_iter()
                .find(|s| s.name == name && s.scope == scope)
                .ok_or_else(|| format!("installed skill \"{name}\" was not found"))?;
            let raw = PathBuf::from(&found.path);
            let candidate = if raw
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(SKILL_FILE))
            {
                raw.clone()
            } else {
                raw.join(SKILL_FILE)
            };
            let fence = if raw
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(SKILL_FILE))
            {
                raw.parent().unwrap_or(&raw).to_path_buf()
            } else {
                raw
            };
            let canon_fence = std::fs::canonicalize(&fence).map_err(|e| e.to_string())?;
            let canon = std::fs::canonicalize(&candidate).map_err(|e| e.to_string())?;
            if !canon.starts_with(&canon_fence) {
                return Err("skill path escaped its directory".into());
            }
            (name, canon)
        }
        SkillDocTarget::Context { name, scope } => {
            let wanted = match scope.as_str() {
                "project" => SkillScope::Project,
                "user" => SkillScope::User,
                "plugin" => SkillScope::Plugin,
                other => return Err(format!("unknown skill scope \"{other}\"")),
            };
            let Some(project_root) = proj else {
                return Err("open a project to inspect project skills".into());
            };
            let plugins = plugin::PluginSources::standard(&config)
                .with_project(Some(project_root.clone()))
                .load()
                .enabled();
            let report = SkillRoots::new(
                &project_root,
                yaca_core::skills::user_dirs(&config),
            )
            .with_plugins(&plugins)
            .scan()
            .report();
            let found = report
                .skills
                .into_iter()
                .find(|s| s.name == name && s.scope == wanted)
                .ok_or_else(|| format!("skill \"{name}\" was not found"))?;
            let canon = std::fs::canonicalize(&found.path).map_err(|e| e.to_string())?;
            (name, canon)
        }
    };
    let (content, truncated) = read_bounded_utf8(&file_path)?;
    let raw_path = file_path.to_string_lossy();
    let display_path = if let Some(unc) = raw_path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw_path.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw_path.into_owned()
    };
    Ok(SkillDoc {
        name,
        path: display_path,
        content,
        truncated,
    })
}

fn resolve_optional_project(
    app: &tauri::AppHandle,
    project: Option<String>,
) -> Result<Option<PathBuf>, String> {
    match project {
        Some(p) if !p.trim().is_empty() => Ok(Some(super::allowed_project(app, &p)?)),
        _ => Ok(None),
    }
}

#[tauri::command]
pub(crate) async fn preview_plugin(
    app: tauri::AppHandle,
    id: String,
    project: Option<String>,
) -> Result<PluginPreview, String> {
    let proj = resolve_optional_project(&app, project)?;
    super::installing(move |i| i.preview_for_project(&id, proj.as_deref())).await
}

#[tauri::command]
pub(crate) async fn install_reviewed_plugin(
    app: tauri::AppHandle,
    token: String,
    scope: Option<PluginScope>,
    project: Option<String>,
) -> Result<PluginSummary, String> {
    let proj = resolve_optional_project(&app, project)?;
    let scope = scope.unwrap_or(PluginScope::User);
    super::installing(move |i| i.install_preview_with_scope(&token, scope, proj.as_deref())).await
}

#[tauri::command]
pub(crate) async fn discard_plugin_preview(token: String) -> Result<(), String> {
    super::installing(move |i| i.discard_preview(&token)).await
}

#[tauri::command]
pub(crate) async fn inspect_install_source(
    app: tauri::AppHandle,
    input: String,
    project: Option<String>,
) -> Result<InstallInspection, String> {
    let proj = resolve_optional_project(&app, project)?;
    super::installing(move |i| i.inspect(&input, proj.as_deref())).await
}

#[tauri::command]
pub(crate) async fn confirm_plugin_install(
    app: tauri::AppHandle,
    token: String,
    scope: Option<PluginScope>,
    project: Option<String>,
    add_marketplace: Option<bool>,
) -> Result<PluginSummary, String> {
    let proj = resolve_optional_project(&app, project)?;
    let scope = scope.unwrap_or(PluginScope::User);
    let subscribe = add_marketplace.unwrap_or(false);
    super::installing(move |i| i.confirm_plugin(&token, scope, proj.as_deref(), subscribe)).await
}

#[tauri::command]
pub(crate) async fn confirm_marketplace_install(
    token: String,
) -> Result<MarketplaceSummary, String> {
    super::installing(move |i| i.confirm_marketplace(&token)).await
}

#[tauri::command]
pub(crate) async fn confirm_skills_install(
    app: tauri::AppHandle,
    token: String,
    skills: Vec<String>,
    scope: SkillInstallScope,
    project: Option<String>,
) -> Result<SkillInstallOutcome, String> {
    let proj = resolve_optional_project(&app, project)?;
    super::installing(move |i| i.confirm_skills(&token, &skills, scope, proj.as_deref())).await
}

#[tauri::command]
pub(crate) async fn discover_catalog(
    app: tauri::AppHandle,
    project: Option<String>,
) -> Result<Vec<CatalogEntry>, String> {
    let proj = resolve_optional_project(&app, project)?;
    super::installing(move |i| Ok(i.discover_catalog(proj.as_deref()))).await
}

#[tauri::command]
pub(crate) async fn search_remote_skills(
    query: String,
    limit: Option<u32>,
) -> Result<Vec<RemoteSkillHit>, String> {
    let limit = limit.unwrap_or(20) as usize;
    tauri::async_runtime::spawn_blocking(move || skill_install::search_skills_sh(&query, limit))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) fn list_installed_skills(
    app: tauri::AppHandle,
    project: Option<String>,
) -> Result<Vec<InstalledSkillSummary>, String> {
    let config = super::config_dir()?;
    let proj = resolve_optional_project(&app, project)?;
    Ok(skill_install::list_installed(&config, proj.as_deref()))
}

#[tauri::command]
pub(crate) async fn update_installed_skill(
    app: tauri::AppHandle,
    name: String,
    scope: SkillInstallScope,
    project: Option<String>,
) -> Result<SkillUpdateOutcome, String> {
    let config = super::config_dir()?;
    let proj = resolve_optional_project(&app, project)?;
    tauri::async_runtime::spawn_blocking(move || {
        skill_install::update_installed(&config, proj.as_deref(), &name, scope)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) fn remove_installed_skill(
    app: tauri::AppHandle,
    name: String,
    scope: SkillInstallScope,
    project: Option<String>,
) -> Result<(), String> {
    let config = super::config_dir()?;
    let proj = resolve_optional_project(&app, project)?;
    skill_install::remove_installed(&config, proj.as_deref(), &name, scope)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn prefer_plugin_copy(
    app: tauri::AppHandle,
    name: String,
    path: String,
    project: Option<String>,
) -> Result<PluginReport, String> {
    let config = super::config_dir()?;
    let proj = resolve_optional_project(&app, project)?;
    plugin::prefer_copy_in(&config, proj.as_deref(), &name, &path).map_err(|e| e.to_string())?;
    Ok(plugin::PluginSources::standard(&config)
        .with_project(proj)
        .load()
        .report())
}

#[tauri::command]
pub(crate) fn ignore_plugin_duplicates(
    app: tauri::AppHandle,
    name: String,
    ignored: bool,
    project: Option<String>,
) -> Result<PluginReport, String> {
    let config = super::config_dir()?;
    let proj = resolve_optional_project(&app, project)?;
    plugin::ignore_duplicates(&config, &name, ignored).map_err(|e| e.to_string())?;
    Ok(plugin::PluginSources::standard(&config)
        .with_project(proj)
        .load()
        .report())
}

#[tauri::command]
pub(crate) fn open_plugins_folder(app: tauri::AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let dir = super::config_dir()?.join(plugin::DIR);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    app.opener()
        .open_path(dir.to_string_lossy().as_ref(), None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub(crate) fn reveal_marketplace_dir(
    app: tauri::AppHandle,
    name: String,
    project: Option<String>,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let config = super::config_dir()?;
    let proj = resolve_optional_project(&app, project)?;
    let market = Installer::standard(&config)
        .marketplaces_for_project(proj.as_deref())
        .into_iter()
        .find(|m| m.name == name)
        .ok_or_else(|| format!("marketplace \"{name}\" was not found"))?;
    let source = market.source.trim();
    if source.starts_with("http://") || source.starts_with("https://") {
        return Err("marketplace source is a remote URL".into());
    }
    let dir = Path::new(source);
    let canon = std::fs::canonicalize(dir).map_err(|e| e.to_string())?;
    app.opener()
        .reveal_item_in_dir(canon)
        .map_err(|e| e.to_string())
}
