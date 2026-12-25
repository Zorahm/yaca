//! Installing plugins: marketplaces, fetching, updating, removing.
//!
//! Claude Code's marketplace format (`.claude-plugin/marketplace.json`); Agent
//! Plugins defines none, and a plugin in that format is installed by address.
//! Everything lives under the configuration directory:
//!
//! ```text
//! marketplaces.json                       the human's list (`marketplace`)
//! marketplaces/<name>/                    clones
//! plugin-cache/<marketplace>/<plugin>/<version>/   installed copies, no .git
//! installed_plugins.json                  what is installed, from where (`registry`)
//! ```
//!
//! An install is checked before it counts. The files go to a staging directory
//! first and are read by the same loader a session uses; only a package that
//! loader accepts is moved into place, so a failed install leaves nothing
//! behind and a broken plugin is refused at the door rather than reported on
//! every chat.
//!
//! Installing is the consent, as in Claude Code: the plugin is enabled. What it
//! brings — hooks, MCP servers — is in the summary the install returns.
//!
//! Blocking: this is git and the filesystem. The applications run it off their
//! event loop.

mod fetch;
pub(crate) mod git;
pub(crate) mod http;
pub mod marketplace;
pub(crate) mod registry;
mod review;
mod smart;
pub mod source;
pub use review::PluginPreview;
pub use smart::{InstallInspection, StagedSkill};

#[cfg(test)]
mod tests;

use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::error::CoreError;
use crate::plugin::claude::is_namespace;
use crate::plugin::{read_package, set_enabled_in, PluginScope, PluginSources, PluginSummary};
use crate::workspace::roots::plain;
use marketplace::{Known, MarketplaceOrigin, MarketplaceSource};
mod types;
use registry::{From, Install, Registry};
pub use types::{CatalogEntry, MarketplaceSummary, UpdateOutcome};

pub use registry::{installed, installed_records};

pub const CACHE_DIR: &str = "plugin-cache";
/// The marketplace name of a plugin installed by address.
pub const DIRECT: &str = "direct";

pub struct Installer {
    config_dir: PathBuf,
    claude_home: Option<PathBuf>,
}

fn err(text: impl Into<String>) -> CoreError {
    CoreError::Config(text.into())
}

impl Installer {
    pub fn new(config_dir: impl Into<PathBuf>, claude_home: Option<PathBuf>) -> Self {
        Installer {
            config_dir: config_dir.into(),
            claude_home,
        }
    }

    pub fn standard(config_dir: &Path) -> Self {
        Installer::new(config_dir, crate::plugin::claude_home())
    }

    fn known_for_project(&self, project: Option<&Path>) -> Vec<Known> {
        marketplace::known_for_project(&self.config_dir, self.claude_home.as_deref(), project)
    }

    fn find(&self, name: &str) -> Result<Known, CoreError> {
        self.find_for_project(name, None)
    }

    fn find_for_project(
        &self,
        name: &str,
        project: Option<&Path>,
    ) -> Result<Known, CoreError> {
        self.known_for_project(project)
            .into_iter()
            .find(|k| k.name == name)
            .ok_or_else(|| {
                err(format!(
                    "no marketplace {name}; list them with yaca plugins marketplace list"
                ))
            })
    }

    pub fn marketplaces(&self) -> Vec<MarketplaceSummary> {
        self.marketplaces_for_project(None)
    }

    pub fn marketplaces_for_project(&self, project: Option<&Path>) -> Vec<MarketplaceSummary> {
        self.known_for_project(project)
            .iter()
            .map(|k| self.summary(k))
            .collect()
    }

    fn summary(&self, k: &Known) -> MarketplaceSummary {
        let dir = k.dir(&self.config_dir);
        let manifest_file = marketplace::manifest_path(&dir);
        let fetched = manifest_file.is_some();
        let (plugins, error) = if fetched {
            match marketplace::read(&dir) {
                Ok(m) => (Some(m.plugins.len() as u32), None),
                Err(why) => (None, Some(why)),
            }
        } else {
            (None, None)
        };
        MarketplaceSummary {
            name: k.name.clone(),
            source: k.source.display(),
            origin: k.origin,
            fetched,
            plugins,
            error,
            updated_at: manifest_file
                .and_then(|f| std::fs::metadata(f).ok())
                .and_then(|m| m.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs()),
        }
    }

    /// Adds a marketplace by address and fetches it: its name is in its
    /// `marketplace.json`, so it cannot be listed before that.
    pub fn add_marketplace(&self, raw: &str) -> Result<MarketplaceSummary, CoreError> {
        let source = parse_marketplace_input(raw).map_err(err)?;
        let name = match &source {
            MarketplaceSource::Directory { path } => marketplace::read(path).map_err(err)?.name,
            MarketplaceSource::Url { url } => {
                let staging = self.staging("marketplace")?;
                let result = (|| -> Result<String, CoreError> {
                    let repo = staging.join("repo");
                    let manifest = fetch::fetch_marketplace_url(url, &repo).map_err(err)?;
                    if !is_namespace(&manifest.name) {
                        return Err(err(format!("invalid marketplace name «{}»", manifest.name)));
                    }
                    let target = self
                        .config_dir
                        .join(marketplace::CLONES_DIR)
                        .join(&manifest.name);
                    git::remove_tree(&target);
                    std::fs::create_dir_all(target.parent().unwrap_or(&self.config_dir))
                        .map_err(|e| err(e.to_string()))?;
                    std::fs::rename(&repo, &target)
                        .map_err(|e| err(format!("cannot move the marketplace into place: {e}")))?;
                    Ok(manifest.name)
                })();
                git::remove_tree(&staging);
                result?
            }
            remote => {
                let staging = self.staging("marketplace")?;
                let result = (|| -> Result<String, CoreError> {
                    let url = remote.url().unwrap_or_default();
                    git::fetch(&url, remote.reference(), &staging.join("repo")).map_err(err)?;
                    let name = marketplace::read(&staging.join("repo")).map_err(err)?.name;
                    if !is_namespace(&name) {
                        return Err(err(format!("invalid marketplace name «{name}»")));
                    }
                    let target = self.config_dir.join(marketplace::CLONES_DIR).join(&name);
                    git::remove_tree(&target);
                    std::fs::create_dir_all(target.parent().unwrap_or(&self.config_dir))
                        .map_err(|e| err(e.to_string()))?;
                    std::fs::rename(staging.join("repo"), &target)
                        .map_err(|e| err(format!("cannot move the clone into place: {e}")))?;
                    Ok(name)
                })();
                git::remove_tree(&staging);
                result?
            }
        };
        let mut list = marketplace::ListFile::load(&self.config_dir);
        list.hidden.retain(|h| h != &name);
        list.marketplaces
            .insert(name.clone(), marketplace::Stored { source });
        list.save(&self.config_dir)?;
        let known = self.find(&name)?;
        Ok(self.summary(&known))
    }

    /// Takes a marketplace off the list. A built-in one, or one borrowed from
    /// Claude Code, is hidden rather than forgotten. What was installed from it
    /// stays installed; it can no longer be updated from it.
    pub fn remove_marketplace(&self, name: &str) -> Result<(), CoreError> {
        self.remove_marketplace_for_project(name, None)
    }

    pub fn remove_marketplace_for_project(
        &self,
        name: &str,
        project: Option<&Path>,
    ) -> Result<(), CoreError> {
        if !is_namespace(name) {
            return Err(err(format!("invalid marketplace name «{name}»")));
        }
        let known = self.find_for_project(name, project)?;
        let mut list = marketplace::ListFile::load(&self.config_dir);
        list.marketplaces.remove(name);
        if known.origin != MarketplaceOrigin::Own && !list.hidden.iter().any(|h| h == name) {
            list.hidden.push(name.to_string());
        }
        list.save(&self.config_dir)?;
        if !matches!(known.source, MarketplaceSource::Directory { .. }) && is_namespace(&known.name)
        {
            git::remove_tree(&known.dir(&self.config_dir));
        }
        Ok(())
    }

    /// Fetches a marketplace again, or for the first time. A folder is read
    /// where it is and has nothing to fetch.
    pub fn refresh_marketplace(&self, name: &str) -> Result<MarketplaceSummary, CoreError> {
        self.refresh_marketplace_for_project(name, None)
    }

    pub fn refresh_marketplace_for_project(
        &self,
        name: &str,
        project: Option<&Path>,
    ) -> Result<MarketplaceSummary, CoreError> {
        let known = self.find_for_project(name, project)?;
        self.fetch_marketplace(&known)?;
        Ok(self.summary(&known))
    }

    fn fetch_marketplace(&self, known: &Known) -> Result<(), CoreError> {
        if !is_namespace(&known.name) {
            return Err(err(format!("invalid marketplace name «{}»", known.name)));
        }
        if let Some(json_url) = known.source.json_url() {
            let staging = self.staging("marketplace")?;
            let result = (|| {
                let repo = staging.join("repo");
                fetch::fetch_marketplace_url(json_url, &repo).map_err(err)?;
                let target = known.dir(&self.config_dir);
                git::remove_tree(&target);
                std::fs::create_dir_all(target.parent().unwrap_or(&self.config_dir))
                    .map_err(|e| err(e.to_string()))?;
                std::fs::rename(&repo, &target)
                    .map_err(|e| err(format!("cannot move the marketplace into place: {e}")))
            })();
            git::remove_tree(&staging);
            return result;
        }
        let Some(url) = known.source.url() else {
            return Ok(());
        };
        let staging = self.staging("marketplace")?;
        let result = (|| {
            git::fetch(&url, known.source.reference(), &staging.join("repo")).map_err(err)?;
            let target = known.dir(&self.config_dir);
            git::remove_tree(&target);
            std::fs::create_dir_all(target.parent().unwrap_or(&self.config_dir))
                .map_err(|e| err(e.to_string()))?;
            std::fs::rename(staging.join("repo"), &target)
                .map_err(|e| err(format!("cannot move the clone into place: {e}")))
        })();
        git::remove_tree(&staging);
        result
    }

    /// The marketplace's `marketplace.json`, fetched first if it never was.
    fn manifest(&self, known: &Known) -> Result<marketplace::Manifest, CoreError> {
        let dir = known.dir(&self.config_dir);
        if marketplace::manifest_path(&dir).is_none() {
            self.fetch_marketplace(known)?;
        }
        marketplace::read(&dir).map_err(err)
    }

    /// What a marketplace offers, with what of it is installed.
    pub fn catalog(&self, name: &str) -> Result<Vec<CatalogEntry>, CoreError> {
        self.catalog_for_project(name, None)
    }

    pub fn catalog_for_project(
        &self,
        name: &str,
        project: Option<&Path>,
    ) -> Result<Vec<CatalogEntry>, CoreError> {
        let known = self.find_for_project(name, project)?;
        let manifest = self.manifest(&known)?;
        let registry = Registry::load(&self.config_dir);
        Ok(smart::catalog_entries(name, &manifest, &registry))
    }

    /// Installs `plugin@marketplace` and enables it.
    pub fn install(&self, id: &str) -> Result<PluginSummary, CoreError> {
        self.install_scoped(id, PluginScope::User, None)
    }

    pub fn install_scoped(
        &self,
        id: &str,
        scope: PluginScope,
        project: Option<&Path>,
    ) -> Result<PluginSummary, CoreError> {
        let (entry_name, market) = id
            .split_once('@')
            .ok_or_else(|| err(format!("«{id}» is not plugin@marketplace")))?;
        if !is_namespace(entry_name) || !is_namespace(market) {
            return Err(err(format!("invalid plugin id «{id}»")));
        }
        let known = self.find_for_project(market, project)?;
        let manifest = self.manifest(&known)?;
        let entry = manifest
            .plugins
            .iter()
            .find(|e| e.name == entry_name)
            .ok_or_else(|| err(format!("marketplace {market} has no plugin {entry_name}")))?;
        let dir = known.dir(&self.config_dir);
        let from = From::Marketplace {
            marketplace: market.to_string(),
            entry: entry_name.to_string(),
        };
        let from_entry = |staging: &Path| {
            fetch::from_entry(&dir, &manifest, entry, staging, known.allows_file())
        };
        self.put_scoped(
            id,
            entry_name,
            market,
            entry.version.clone(),
            from,
            scope,
            project,
            from_entry,
        )
        .map(|(summary, _)| summary)
    }

    /// Installs a plugin from an address — a folder, `owner/repo`, a git
    /// address (including GitHub `/tree/` subpaths), or a single-plugin
    /// marketplace repo — under `<name>@direct`.
    pub fn install_from(&self, address: &str) -> Result<PluginSummary, CoreError> {
        self.install_from_scoped(address, PluginScope::User, None)
    }

    pub fn install_from_scoped(
        &self,
        address: &str,
        scope: PluginScope,
        project: Option<&Path>,
    ) -> Result<PluginSummary, CoreError> {
        let parsed = source::parse_input(address).map_err(err)?;
        if let source::SourceLocation::CatalogEntry {
            plugin,
            marketplace,
        } = &parsed.location
        {
            return self.install_scoped(&format!("{plugin}@{marketplace}"), scope, project);
        }
        let probe = self.staging("probe")?;
        let result = (|| {
            let fetched = match &parsed.location {
                source::SourceLocation::LocalDir { path } => {
                    let package = probe.join("package");
                    git::copy_tree(path, &package).map_err(err)?;
                    fetch::Fetched {
                        package,
                        revision: git::head(path),
                    }
                }
                source::SourceLocation::Git {
                    url,
                    reference,
                    subpath,
                    ..
                } => fetch::from_git(url, reference.as_deref(), subpath.as_deref(), &probe)
                    .map_err(err)?,
                _ => fetch::from_address(address, &probe).map_err(err)?,
            };
            let root = std::fs::canonicalize(&fetched.package).map_err(|e| err(e.to_string()))?;
            // Single-plugin marketplace repo (like `Leonxlnx/taste-skill`) installed
            // directly without needing to register the marketplace first. Check this
            // before root `plugin.json` so marketplace entry overrides (`strict: false`,
            // `skills` subset, version) are applied identically to `inspect`.
            let allow_local_entries = matches!(parsed.location, source::SourceLocation::LocalDir { .. })
                || matches!(&parsed.location, source::SourceLocation::Git { url, .. } if url.trim().to_ascii_lowercase().starts_with("file://"));
            let (fetched, fallback_name, declared_version) =
                if let Ok(manifest) = marketplace::read(&root) {
                    if manifest.plugins.len() == 1
                        && !matches!(
                            manifest.plugins[0].source,
                            marketplace::EntrySource::Unsupported(_)
                        )
                    {
                        let entry = &manifest.plugins[0];
                        let inner_staging = probe.join("entry");
                        std::fs::create_dir_all(&inner_staging)
                            .map_err(|e| err(e.to_string()))?;
                        let entry_fetched = fetch::from_entry(
                            &root,
                            &manifest,
                            entry,
                            &inner_staging,
                            allow_local_entries,
                        )
                        .map_err(err)?;
                        (
                            fetch::Fetched {
                                package: entry_fetched.package,
                                revision: entry_fetched.revision.or(fetched.revision),
                            },
                            Some(entry.name.clone()),
                            entry.version.clone(),
                        )
                    } else {
                        (fetched, None, None)
                    }
                } else {
                    (fetched, None, None)
                };
            let pkg_root =
                std::fs::canonicalize(&fetched.package).map_err(|e| err(e.to_string()))?;
            let name = read_package(&pkg_root, fallback_name.as_deref())
                .map_err(err)?
                .1
                .name;
            let id = format!("{name}@{DIRECT}");
            let from = From::Address {
                address: address.to_string(),
            };
            self.put_scoped(
                &id,
                &name,
                DIRECT,
                declared_version,
                from,
                scope,
                project,
                move |_| Ok(fetched),
            )
        })();
        git::remove_tree(&probe);
        result.map(|(summary, _)| summary)
    }

    /// Fetches the plugin again and replaces it if its files changed.
    pub fn update(&self, id: &str) -> Result<UpdateOutcome, CoreError> {
        let registry = Registry::load_strict(&self.config_dir)?;
        let key = registry
            .find_key(id)
            .ok_or_else(|| err(format!("{id} was not installed through Yaca")))?;
        let old = registry
            .plugins
            .get(&key)
            .cloned()
            .ok_or_else(|| err(format!("{id} was not installed through Yaca")))?;
        let logical_id = old.plugin_id(&key).to_string();
        let new = match &old.from {
            From::Marketplace { marketplace, .. } => {
                let known = self.find_for_project(marketplace, old.project.as_deref())?;
                self.fetch_marketplace(&known)?;
                self.install_scoped(&logical_id, old.scope, old.project.as_deref())?;
                Registry::load_strict(&self.config_dir)?
                    .plugins
                    .get(&key)
                    .cloned()
            }
            From::Address { address } => {
                self.install_from_scoped(address, old.scope, old.project.as_deref())?;
                Registry::load_strict(&self.config_dir)?
                    .plugins
                    .get(&key)
                    .cloned()
            }
        }
        .ok_or_else(|| {
            err(format!(
                "{logical_id} disappeared from the registry during the update"
            ))
        })?;
        Ok(UpdateOutcome {
            id: logical_id,
            from: old.version,
            to: new.version,
            changed: old.content != new.content,
        })
    }

    /// Every plugin Yaca installed, updated; one that fails does not stop the
    /// others.
    pub fn update_all(&self) -> Vec<(String, Result<UpdateOutcome, CoreError>)> {
        let keys: Vec<String> = match Registry::load_strict(&self.config_dir) {
            Ok(reg) => reg.plugins.into_keys().collect(),
            Err(e) => return vec![(String::new(), Err(e))],
        };
        keys.into_iter()
            .map(|key| {
                let outcome = self.update(&key);
                (key, outcome)
            })
            .collect()
    }

    /// Removes an installed plugin: its files, its entry and its switch. Its
    /// `PLUGIN_DATA` is kept — that is where a plugin keeps what the human made
    /// with it.
    pub fn uninstall(&self, id: &str) -> Result<(), CoreError> {
        let mut registry = Registry::load_strict(&self.config_dir)?;
        let key = registry
            .find_key(id)
            .ok_or_else(|| err(format!("{id} was not installed through Yaca")))?;
        let install = registry
            .plugins
            .remove(&key)
            .ok_or_else(|| err(format!("{id} was not installed through Yaca")))?;
        let logical_id = install.plugin_id(&key).to_string();
        let still_referenced = registry
            .plugins
            .values()
            .any(|other| other.path == install.path);
        registry.save(&self.config_dir)?;
        if !still_referenced {
            self.remove_install_dir(&install.path);
        }
        let still_has_id = registry
            .plugins
            .iter()
            .any(|(k, v)| v.plugin_id(k) == logical_id && v.scope == install.scope);
        if !still_has_id && install.scope == PluginScope::User {
            crate::plugin::forget_switch(&self.config_dir, &logical_id)?;
        }
        Ok(())
    }

    /// Fetches into staging, checks, moves into place, records.
    ///
    /// Returns the plugin's summary and whether the files differ from the
    /// version that was installed before.
    #[allow(clippy::too_many_arguments)]
    fn put_scoped(
        &self,
        id: &str,
        name: &str,
        market: &str,
        declared_version: Option<String>,
        from: From,
        scope: PluginScope,
        project: Option<&Path>,
        get: impl FnOnce(&Path) -> Result<fetch::Fetched, String>,
    ) -> Result<(PluginSummary, bool), CoreError> {
        if !is_namespace(market) || !is_namespace(name) {
            return Err(err(format!(
                "invalid plugin or marketplace name: {name}@{market}"
            )));
        }
        let canonical_project = match scope {
            PluginScope::Project => {
                let proj = project.ok_or_else(|| {
                    err("project scope requires an active project")
                })?;
                Some(std::fs::canonicalize(proj).map_err(|e| err(e.to_string()))?)
            }
            PluginScope::User => None,
        };
        let staging = self.staging("install")?;
        let result = (|| -> Result<bool, CoreError> {
            let fetched = get(&staging).map_err(err)?;
            let package =
                std::fs::canonicalize(&fetched.package).map_err(|e| err(e.to_string()))?;
            let (_, contents) = read_package(&package, Some(name))
                .map_err(|why| err(format!("the plugin was not accepted: {why}")))?;
            let content = registry::content_hash(&package);
            let version = declared_version
                .or(contents.version.clone())
                .or_else(|| {
                    fetched
                        .revision
                        .as_ref()
                        .map(|r| r.chars().take(12).collect())
                })
                .unwrap_or_else(|| content.clone());

            let mut registry = Registry::load_strict(&self.config_dir)?;
            let entry_key = Registry::entry_key(id, scope, canonical_project.as_deref());
            let previous = registry.plugins.get(&entry_key).cloned();
            let changed = previous.as_ref().is_none_or(|p| p.content != content);
            let target = self
                .config_dir
                .join(CACHE_DIR)
                .join(market)
                .join(name)
                .join(dir_safe(&version));
            let mut backup: Option<PathBuf> = None;
            let mut swapped_target = false;
            if changed || previous.as_ref().is_none_or(|p| p.path != target) || !target.exists() {
                std::fs::create_dir_all(target.parent().unwrap_or(&self.config_dir))
                    .map_err(|e| err(e.to_string()))?;
                if target.exists() {
                    let bkp = target.with_extension(format!("backup-{}", uuid::Uuid::new_v4().simple()));
                    std::fs::rename(&target, &bkp).map_err(|e| {
                        err(format!("cannot back up previous plugin files: {e}"))
                    })?;
                    backup = Some(bkp);
                }
                if let Err(e) = std::fs::rename(&package, &target) {
                    if let Some(bkp) = &backup {
                        let _ = std::fs::rename(bkp, &target);
                    }
                    return Err(err(format!("cannot move the plugin into place: {e}")));
                }
                swapped_target = true;
            }
            registry.plugins.insert(
                entry_key,
                Install {
                    id: Some(id.to_string()),
                    path: target.clone(),
                    version,
                    from,
                    scope,
                    project: canonical_project.clone(),
                    revision: fetched.revision,
                    content,
                    installed_at: now(),
                },
            );
            if let Err(e) = registry.save(&self.config_dir) {
                if swapped_target {
                    git::remove_tree(&target);
                    if let Some(bkp) = &backup {
                        let _ = std::fs::rename(bkp, &target);
                    }
                }
                return Err(e);
            }
            if let Some(bkp) = backup {
                git::remove_tree(&bkp);
            }
            if let Some(p) = &previous {
                if p.path != target
                    && !registry
                        .plugins
                        .values()
                        .any(|other| other.path == p.path)
                {
                    self.remove_install_dir(&p.path);
                }
            }
            if previous.is_none() {
                set_enabled_in(&self.config_dir, canonical_project.as_deref(), id, true)?;
            }
            Ok(changed)
        })();
        git::remove_tree(&staging);
        let changed = result?;
        let report = PluginSources::new(&self.config_dir, self.claude_home.clone())
            .with_project(canonical_project)
            .load()
            .report();
        let summary = report
            .plugins
            .into_iter()
            .find(|p| p.id == id)
            .ok_or_else(|| {
                err(format!(
                    "{id} was installed, but did not load: its name is taken by another plugin"
                ))
            })?;
        Ok((summary, changed))
    }

    /// A directory under the cache that is removed when the installer is done
    /// with it, whatever happened.
    fn staging(&self, what: &str) -> Result<PathBuf, CoreError> {
        let dir = self
            .config_dir
            .join(CACHE_DIR)
            .join(format!(".{what}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir)
            .map_err(|e| err(format!("cannot create {}: {e}", plain(&dir))))?;
        Ok(dir)
    }

    /// Removes an installed copy, and only one: a path outside the cache is
    /// never deleted, whatever the registry says.
    fn remove_install_dir(&self, path: &Path) {
        let cache = self.config_dir.join(CACHE_DIR);
        if !path.starts_with(&cache)
            || path == cache
            || path.components().any(|c| matches!(c, Component::ParentDir))
        {
            return;
        }
        let (Ok(canon_cache), Ok(canon_path)) =
            (std::fs::canonicalize(&cache), std::fs::canonicalize(path))
        else {
            return;
        };
        if canon_path.starts_with(&canon_cache) && canon_path != canon_cache {
            git::remove_tree(&canon_path);
        }
    }
}

fn parse_marketplace_input(raw: &str) -> Result<MarketplaceSource, String> {
    if let Ok(parsed) = source::parse_input(raw) {
        match parsed.location {
            source::SourceLocation::LocalDir { path } => {
                return Ok(MarketplaceSource::Directory { path });
            }
            source::SourceLocation::MarketplaceJson { url } => {
                return Ok(MarketplaceSource::Url { url });
            }
            source::SourceLocation::Git {
                url,
                display,
                reference,
                subpath: None,
            } => {
                if marketplace::is_github_shorthand(&display) {
                    return Ok(MarketplaceSource::Github {
                        repo: display,
                        reference,
                    });
                }
                return Ok(MarketplaceSource::Git { url, reference });
            }
            _ => {}
        }
    }
    MarketplaceSource::parse(raw)
}

fn dir_safe(text: &str) -> String {
    let out: String = text
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_.+".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() || out.starts_with('.') {
        format!("v{out}")
    } else {
        out
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub(super) fn write_json(path: &Path, value: &impl Serialize) -> Result<(), CoreError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| err(format!("cannot create {}: {e}", dir.display())))?;
    }
    let text = serde_json::to_string_pretty(value).map_err(|e| err(e.to_string()))?;
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let temp = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    if let Err(e) = std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, path)) {
        let _ = std::fs::remove_file(&temp);
        return Err(err(format!("cannot write {}: {e}", plain(path))));
    }
    Ok(())
}
