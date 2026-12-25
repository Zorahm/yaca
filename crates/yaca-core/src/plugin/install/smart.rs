//! Unified smart inspection & staged confirmation for plugins, marketplaces,
//! and `npx skills add` sources.
//!
//! One entry point (`Installer::inspect`) accepts any address or pasted command,
//! clones/fetches ONCE into a staging review directory, detects whether the
//! target is a single plugin, a multi-plugin marketplace, or Agent Skills, and
//! hands back a typed review payload whose token confirms installation from the
//! exact reviewed files.

use std::path::Path;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::marketplace::{self, EntrySource, MarketplaceSource};
use super::registry::{From, Registry};
use super::source::{parse_input, Intent, SourceLocation};
use super::{err, fetch, git, write_json, CatalogEntry, Installer, MarketplaceSummary, CACHE_DIR, DIRECT};
use crate::error::CoreError;
use crate::plugin::claude::{self, is_namespace};
use crate::plugin::{agent, contained, presentation, read_package, PluginContents, PluginScope, PluginSummary};
use crate::skills::install::discover::{discover, DiscoveredSkill};
use crate::skills::install::{
    self as skill_install, InstalledSkillSummary, SkillInstallOutcome, SkillInstallScope,
    SkillSourceOrigin,
};

const SMART_RECEIPT: &str = "smart.json";
const STALE_REVIEW_AGE: Duration = Duration::from_secs(3600);

/// One skill found inside a staged source, with pre-selection state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS)]
#[ts(export)]
#[serde(rename_all = "camelCase")]
pub struct StagedSkill {
    pub name: String,
    pub description: String,
    pub rel_path: String,
    pub files_count: u32,
    pub selected: bool,
    pub already_installed: bool,
}

/// Result of inspecting an arbitrary URL, repository, folder, or install command.
#[derive(Debug, Clone, Serialize, TS)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum InstallInspection {
    /// A single plugin staged for review and 1-click confirmation.
    Plugin {
        token: String,
        name: String,
        version: Option<String>,
        description: Option<String>,
        source: String,
        contents: Box<PluginContents>,
        notes: Vec<String>,
        /// Present when the source repository also declares a `marketplace.json`.
        marketplace_name: Option<String>,
        /// Suggested scope from flags (`--scope project` / `-g`).
        default_scope: PluginScope,
    },
    /// A marketplace catalog (multiple plugins, or explicitly added as a marketplace).
    Marketplace {
        token: String,
        name: String,
        source: String,
        entries: Vec<CatalogEntry>,
        already_added: bool,
    },
    /// One or more Agent Skills (`SKILL.md`, e.g. `npx skills add ...`).
    Skills {
        token: String,
        source: String,
        default_scope: SkillInstallScope,
        skills: Vec<StagedSkill>,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum SmartReceipt {
    Plugin {
        name: String,
        /// Existing marketplace name if inspected from `plugin@marketplace`.
        catalog_marketplace: Option<String>,
        /// Source address string for `From::Address` when installed directly.
        address: String,
        version: Option<String>,
        revision: Option<String>,
        content: String,
        /// Optional marketplace metadata when the repo also ships `marketplace.json`.
        repo_marketplace: Option<RepoMarketplaceMeta>,
    },
    Marketplace {
        name: String,
        source: MarketplaceSource,
    },
    Skills {
        origin: SkillSourceOrigin,
        revision: Option<String>,
        source_rel: String,
        skills: Vec<DiscoveredSkill>,
    },
}

#[derive(Serialize, Deserialize)]
struct RepoMarketplaceMeta {
    name: String,
    entry: String,
    source: MarketplaceSource,
}

impl Installer {
    /// Inspects any address, repository, local folder, `plugin@marketplace`, or
    /// pasted command (`npx skills add ...`, `/plugin marketplace add ...`,
    /// `/plugin install ...`) and stages the exact files for confirmation.
    pub fn inspect(
        &self,
        raw: &str,
        project: Option<&Path>,
    ) -> Result<InstallInspection, CoreError> {
        self.cleanup_stale_reviews();
        let parsed = parse_input(raw).map_err(err)?;
        let token = uuid::Uuid::new_v4().simple().to_string();
        let staging = self.review_dir(&token)?;
        std::fs::create_dir_all(&staging).map_err(|e| err(e.to_string()))?;

        let result = (|| match &parsed.location {
            SourceLocation::CatalogEntry {
                plugin,
                marketplace: market,
            } => self.inspect_catalog_entry(&token, &staging, plugin, market, parsed.global, project),
            SourceLocation::MarketplaceJson { url } => {
                self.inspect_marketplace_json(&token, &staging, url, project)
            }
            SourceLocation::WellKnown { url } => self.inspect_well_known(
                &token,
                &staging,
                url,
                &parsed.skills,
                parsed.select_all,
                parsed.global,
                project,
            ),
            SourceLocation::LocalDir { path } => self.inspect_tree(
                &token,
                &staging,
                path,
                true,
                None,
                &parsed,
                MarketplaceSource::Directory { path: path.clone() },
                SkillSourceOrigin::LocalDir { path: path.clone() },
                crate::workspace::roots::plain(path),
                crate::workspace::roots::plain(path),
                git::head(path),
                project,
            ),
            SourceLocation::Git {
                url,
                display,
                reference,
                subpath,
            } => {
                let repo_dir = staging.join("repo");
                let commit = git::fetch(url, reference.as_deref(), &repo_dir).map_err(err)?;
                let canon_repo =
                    std::fs::canonicalize(&repo_dir).map_err(|e| err(e.to_string()))?;
                let target = match subpath {
                    Some(sub)
                        if !sub.trim_start_matches("./").trim_start_matches('/').is_empty() =>
                    {
                        let clean = sub.trim_start_matches("./").trim_start_matches('/');
                        contained(&canon_repo, &canon_repo.join(clean)).ok_or_else(|| {
                            err(format!("the repository has no directory «{sub}»"))
                        })?
                    }
                    _ => canon_repo,
                };
                let mkt_source = MarketplaceSource::Git {
                    url: url.clone(),
                    reference: reference.clone(),
                };
                let skill_origin = SkillSourceOrigin::Git {
                    url: url.clone(),
                    display: display.clone(),
                    reference: reference.clone(),
                    subpath: subpath.clone(),
                };
                let canonical_address =
                    canonical_git_address(url, reference.as_deref(), subpath.as_deref());
                self.inspect_tree(
                    &token,
                    &staging,
                    &target,
                    false,
                    subpath.as_deref(),
                    &parsed,
                    mkt_source,
                    skill_origin,
                    display.clone(),
                    canonical_address,
                    Some(commit),
                    project,
                )
            }
        })();

        if result.is_err() {
            git::remove_tree(&staging);
        }
        result
    }

    /// Confirms installation of a staged plugin from [`Installer::inspect`].
    pub fn confirm_plugin(
        &self,
        token: &str,
        scope: PluginScope,
        project: Option<&Path>,
        add_marketplace: bool,
    ) -> Result<PluginSummary, CoreError> {
        let staging = self.review_dir(token)?;
        let result = (|| {
            let receipt: SmartReceipt = read_smart_receipt(&staging)?;
            let SmartReceipt::Plugin {
                name,
                catalog_marketplace,
                address,
                version,
                revision,
                content,
                repo_marketplace,
            } = receipt
            else {
                return Err(err("review token is not a plugin"));
            };
            let package = staging.join("package");
            if super::registry::content_hash(&package) != content {
                return Err(err(
                    "reviewed plugin files changed; review the plugin again",
                ));
            }

            let (id, install_name, market, from) = if let Some(mkt) = catalog_marketplace {
                (
                    format!("{name}@{mkt}"),
                    name.clone(),
                    mkt.clone(),
                    From::Marketplace {
                        marketplace: mkt,
                        entry: name.clone(),
                    },
                )
            } else if add_marketplace {
                if let Some(meta) = repo_marketplace {
                    self.register_staged_marketplace(&staging, &meta.name, meta.source)?;
                    (
                        format!("{}@{}", meta.entry, meta.name),
                        meta.entry.clone(),
                        meta.name.clone(),
                        From::Marketplace {
                            marketplace: meta.name,
                            entry: meta.entry,
                        },
                    )
                } else {
                    (
                        format!("{name}@{DIRECT}"),
                        name.clone(),
                        DIRECT.to_string(),
                        From::Address { address },
                    )
                }
            } else {
                (
                    format!("{name}@{DIRECT}"),
                    name.clone(),
                    DIRECT.to_string(),
                    From::Address { address },
                )
            };

            self.put_scoped(&id, &install_name, &market, version, from, scope, project, |_| {
                Ok(fetch::Fetched { package, revision })
            })
            .map(|(s, _)| s)
        })();
        git::remove_tree(&staging);
        result
    }

    /// Confirms adding a staged marketplace from [`Installer::inspect`], reusing
    /// the already-fetched repository without cloning again.
    pub fn confirm_marketplace(&self, token: &str) -> Result<MarketplaceSummary, CoreError> {
        let staging = self.review_dir(token)?;
        let result = (|| {
            let receipt: SmartReceipt = read_smart_receipt(&staging)?;
            let SmartReceipt::Marketplace { name, source } = receipt else {
                return Err(err("review token is not a marketplace"));
            };
            self.register_staged_marketplace(&staging, &name, source)?;
            let known = self.find(&name)?;
            Ok(self.summary(&known))
        })();
        git::remove_tree(&staging);
        result
    }

    /// Confirms installing selected skills from [`Installer::inspect`].
    pub fn confirm_skills(
        &self,
        token: &str,
        selected: &[String],
        scope: SkillInstallScope,
        project: Option<&Path>,
    ) -> Result<SkillInstallOutcome, CoreError> {
        let staging = self.review_dir(token)?;
        let result = (|| {
            let receipt: SmartReceipt = read_smart_receipt(&staging)?;
            let SmartReceipt::Skills {
                origin,
                revision,
                source_rel,
                skills,
            } = receipt
            else {
                return Err(err("review token is not a skills package"));
            };
            let source_root = if source_rel == "." {
                staging.clone()
            } else {
                staging.join(&source_rel)
            };
            skill_install::install_from_staged(
                &self.config_dir,
                project,
                &source_root,
                &skills,
                selected,
                scope,
                &origin,
                revision,
            )
        })();
        git::remove_tree(&staging);
        result
    }

    /// Every entry across all fetched marketplaces, for unified Discover search.
    pub fn discover_catalog(&self, project: Option<&Path>) -> Vec<CatalogEntry> {
        let registry = Registry::load(&self.config_dir);
        let mut out = Vec::new();
        for known in self.known_for_project(project) {
            let dir = known.dir(&self.config_dir);
            let Ok(manifest) = marketplace::read(&dir) else {
                continue;
            };
            out.extend(catalog_entries(&known.name, &manifest, &registry));
        }
        out
    }

    fn inspect_catalog_entry(
        &self,
        token: &str,
        staging: &Path,
        plugin: &str,
        market: &str,
        global: Option<bool>,
        project: Option<&Path>,
    ) -> Result<InstallInspection, CoreError> {
        let known = self.find_for_project(market, project)?;
        let manifest = self.manifest(&known)?;
        let entry = manifest
            .plugins
            .iter()
            .find(|e| e.name == plugin)
            .ok_or_else(|| err(format!("marketplace {market} has no plugin {plugin}")))?;
        let fetched = fetch::from_entry(
            &known.dir(&self.config_dir),
            &manifest,
            entry,
            staging,
            known.allows_file(),
        )
        .map_err(err)?;
        let root = std::fs::canonicalize(&fetched.package).map_err(|e| err(e.to_string()))?;
        let (_, c) = read_package(&root, Some(plugin)).map_err(err)?;
        let content = super::registry::content_hash(&root);
        let version = entry.version.clone().or(c.version.clone());
        let description = c.description.clone().or_else(|| entry.description.clone());
        write_json(
            &staging.join(SMART_RECEIPT),
            &SmartReceipt::Plugin {
                name: c.name.clone(),
                catalog_marketplace: Some(market.to_string()),
                address: format!("{plugin}@{market}"),
                version: entry.version.clone(),
                revision: fetched.revision,
                content,
                repo_marketplace: None,
            },
        )?;
        Ok(InstallInspection::Plugin {
            token: token.to_string(),
            name: c.name.clone(),
            version,
            description,
            source: format!("{plugin}@{market}"),
            contents: Box::new(presentation::contents(
                &root,
                &c.name,
                &c.skill_dirs,
                &c.agent_dirs,
                &c.commands,
                &c.mcp_servers,
                &c.lsp_servers,
                &c.hooks,
            )),
            notes: c.notes,
            marketplace_name: None,
            default_scope: default_plugin_scope(global, project),
        })
    }

    fn inspect_marketplace_json(
        &self,
        token: &str,
        staging: &Path,
        url: &str,
        project: Option<&Path>,
    ) -> Result<InstallInspection, CoreError> {
        let repo_dir = staging.join("repo");
        let manifest = fetch::fetch_marketplace_url(url, &repo_dir).map_err(err)?;
        if !is_namespace(&manifest.name) {
            return Err(err(format!("invalid marketplace name «{}»", manifest.name)));
        }
        let already_added = self
            .known_for_project(project)
            .iter()
            .any(|k| k.name == manifest.name);
        let entries = catalog_entries(&manifest.name, &manifest, &Registry::load(&self.config_dir));
        write_json(
            &staging.join(SMART_RECEIPT),
            &SmartReceipt::Marketplace {
                name: manifest.name.clone(),
                source: MarketplaceSource::Url {
                    url: url.to_string(),
                },
            },
        )?;
        Ok(InstallInspection::Marketplace {
            token: token.to_string(),
            name: manifest.name,
            source: url.to_string(),
            entries,
            already_added,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn inspect_well_known(
        &self,
        token: &str,
        staging: &Path,
        url: &str,
        filter_skills: &[String],
        select_all: bool,
        global: Option<bool>,
        project: Option<&Path>,
    ) -> Result<InstallInspection, CoreError> {
        let source_dir = staging.join("source");
        let resolved_url = skill_install::well_known::fetch(url, &source_dir).map_err(err)?;
        let discovered = discover(&source_dir, !filter_skills.is_empty());
        if discovered.is_empty() {
            return Err(err(format!("no skills found at {resolved_url}")));
        }
        let default_scope = default_skill_scope(global, project);
        let staged = build_staged_skills(
            &discovered,
            filter_skills,
            select_all,
            &skill_install::list_installed(&self.config_dir, project),
        );
        write_json(
            &staging.join(SMART_RECEIPT),
            &SmartReceipt::Skills {
                origin: SkillSourceOrigin::WellKnown {
                    url: resolved_url.clone(),
                },
                revision: None,
                source_rel: "source".into(),
                skills: discovered,
            },
        )?;
        Ok(InstallInspection::Skills {
            token: token.to_string(),
            source: resolved_url,
            default_scope,
            skills: staged,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn inspect_tree(
        &self,
        token: &str,
        staging: &Path,
        target: &Path,
        is_local: bool,
        subpath: Option<&str>,
        parsed: &super::source::ParsedInput,
        mkt_source: MarketplaceSource,
        skill_origin: SkillSourceOrigin,
        display_source: String,
        canonical_address: String,
        revision: Option<String>,
        project: Option<&Path>,
    ) -> Result<InstallInspection, CoreError> {
        let has_claude = target
            .join(claude::MANIFEST_DIR)
            .join(claude::MANIFEST)
            .is_file();
        let has_agent = target.join(agent::MANIFEST).is_file();
        let mkt_manifest = if subpath.is_none() {
            marketplace::read(target).ok()
        } else {
            None
        };

        // 1. Explicit skills request (`npx skills add ...`, `owner/repo@skill`, `--skill`)
        if parsed.intent == Intent::Skills {
            return self.stage_skills_from_tree(
                token,
                staging,
                target,
                is_local,
                parsed,
                skill_origin,
                display_source,
                revision,
                project,
            );
        }

        // 2. Explicit marketplace request (`/plugin marketplace add ...`)
        if parsed.intent == Intent::Marketplace {
            let manifest = mkt_manifest
                .ok_or_else(|| err("no .claude-plugin/marketplace.json found in repository"))?;
            return self.stage_marketplace(
                token,
                staging,
                manifest,
                mkt_source,
                display_source,
                project,
            );
        }

        // 3. Multi-plugin marketplace -> return Marketplace catalog directly
        if let Some(manifest) = &mkt_manifest {
            if manifest.plugins.len() > 1 && !(parsed.intent == Intent::Plugin && (has_claude || has_agent)) {
                return self.stage_marketplace(
                    token,
                    staging,
                    manifest.clone(),
                    mkt_source,
                    display_source,
                    project,
                );
            }
        }

        // 4. Single-plugin marketplace (e.g. `Leonxlnx/taste-skill`) -> stage plugin in 1 click!
        if let Some(manifest) = &mkt_manifest {
            if manifest.plugins.len() == 1 {
                let entry = &manifest.plugins[0];
                if !matches!(entry.source, EntrySource::Unsupported(_)) {
                    let allow_file = is_local || mkt_source.allows_file();
                    let fetched = fetch::from_entry(target, manifest, entry, staging, allow_file)
                        .map_err(err)?;
                    let root =
                        std::fs::canonicalize(&fetched.package).map_err(|e| err(e.to_string()))?;
                    let (_, c) = read_package(&root, Some(&entry.name)).map_err(err)?;
                    let content = super::registry::content_hash(&root);
                    let version = entry.version.clone().or(c.version.clone());
                    let description = c.description.clone().or_else(|| entry.description.clone());
                    let already_has_mkt = self
                        .known_for_project(project)
                        .iter()
                        .any(|k| k.name == manifest.name);
                    let repo_marketplace = if is_namespace(&manifest.name) {
                        Some(RepoMarketplaceMeta {
                            name: manifest.name.clone(),
                            entry: entry.name.clone(),
                            source: mkt_source,
                        })
                    } else {
                        None
                    };
                    write_json(
                        &staging.join(SMART_RECEIPT),
                        &SmartReceipt::Plugin {
                            name: c.name.clone(),
                            catalog_marketplace: None,
                            address: canonical_address,
                            version: entry.version.clone(),
                            revision: fetched.revision.or(revision),
                            content,
                            repo_marketplace: repo_marketplace.as_ref().map(|m| RepoMarketplaceMeta {
                                name: m.name.clone(),
                                entry: m.entry.clone(),
                                source: m.source.clone(),
                            }),
                        },
                    )?;
                    return Ok(InstallInspection::Plugin {
                        token: token.to_string(),
                        name: c.name.clone(),
                        version,
                        description,
                        source: display_source,
                        contents: Box::new(presentation::contents(
                            &root,
                            &c.name,
                            &c.skill_dirs,
                            &c.agent_dirs,
                            &c.commands,
                            &c.mcp_servers,
                            &c.lsp_servers,
                            &c.hooks,
                        )),
                        notes: c.notes,
                        marketplace_name: repo_marketplace
                            .as_ref()
                            .filter(|_| !already_has_mkt)
                            .map(|m| m.name.clone()),
                        default_scope: default_plugin_scope(parsed.global, project),
                    });
                }
            }
        }

        // 5. Direct plugin package (`.claude-plugin/plugin.json` or Agent Plugins `plugin.json`)
        if has_claude || has_agent {
            let package = staging.join("package");
            git::copy_tree(target, &package).map_err(err)?;
            let root = std::fs::canonicalize(&package).map_err(|e| err(e.to_string()))?;
            let (_, c) = read_package(&root, None).map_err(err)?;
            let content = super::registry::content_hash(&root);
            write_json(
                &staging.join(SMART_RECEIPT),
                &SmartReceipt::Plugin {
                    name: c.name.clone(),
                    catalog_marketplace: None,
                    address: canonical_address,
                    version: c.version.clone(),
                    revision,
                    content,
                    repo_marketplace: None,
                },
            )?;
            return Ok(InstallInspection::Plugin {
                token: token.to_string(),
                name: c.name.clone(),
                version: c.version,
                description: c.description,
                source: display_source,
                contents: Box::new(presentation::contents(
                    &root,
                    &c.name,
                    &c.skill_dirs,
                    &c.agent_dirs,
                    &c.commands,
                    &c.mcp_servers,
                    &c.lsp_servers,
                    &c.hooks,
                )),
                notes: c.notes,
                marketplace_name: None,
                default_scope: default_plugin_scope(parsed.global, project),
            });
        }

        // 6. Skills-only repository (no plugin.json / marketplace.json -> discover `SKILL.md`)
        let discovered = discover(target, !parsed.skills.is_empty());
        if !discovered.is_empty() {
            return self.stage_skills_from_tree(
                token,
                staging,
                target,
                is_local,
                parsed,
                skill_origin,
                display_source,
                revision,
                project,
            );
        }

        // 7. Empty marketplace manifest as last resort
        if let Some(manifest) = mkt_manifest {
            return self.stage_marketplace(
                token,
                staging,
                manifest,
                mkt_source,
                display_source,
                project,
            );
        }

        Err(err(
            "no plugin manifest (.claude-plugin/plugin.json, plugin.json), marketplace.json, or SKILL.md found",
        ))
    }

    #[allow(clippy::too_many_arguments)]
    fn stage_skills_from_tree(
        &self,
        token: &str,
        staging: &Path,
        target: &Path,
        is_local: bool,
        parsed: &super::source::ParsedInput,
        origin: SkillSourceOrigin,
        display_source: String,
        revision: Option<String>,
        project: Option<&Path>,
    ) -> Result<InstallInspection, CoreError> {
        let source_dir = staging.join("source");
        if is_local || !target.starts_with(staging) || target != source_dir {
            git::copy_tree(target, &source_dir).map_err(err)?;
        }
        let discovered = discover(&source_dir, !parsed.skills.is_empty());
        if discovered.is_empty() {
            return Err(err("no SKILL.md files found at the given source"));
        }
        let default_scope = default_skill_scope(parsed.global, project);
        let staged = build_staged_skills(
            &discovered,
            &parsed.skills,
            parsed.select_all,
            &skill_install::list_installed(&self.config_dir, project),
        );
        write_json(
            &staging.join(SMART_RECEIPT),
            &SmartReceipt::Skills {
                origin,
                revision,
                source_rel: "source".into(),
                skills: discovered,
            },
        )?;
        Ok(InstallInspection::Skills {
            token: token.to_string(),
            source: display_source,
            default_scope,
            skills: staged,
        })
    }

    fn stage_marketplace(
        &self,
        token: &str,
        staging: &Path,
        manifest: marketplace::Manifest,
        source: MarketplaceSource,
        display_source: String,
        project: Option<&Path>,
    ) -> Result<InstallInspection, CoreError> {
        if !is_namespace(&manifest.name) {
            return Err(err(format!("invalid marketplace name «{}»", manifest.name)));
        }
        let already_added = self
            .known_for_project(project)
            .iter()
            .any(|k| k.name == manifest.name);
        let entries = catalog_entries(&manifest.name, &manifest, &Registry::load(&self.config_dir));
        write_json(
            &staging.join(SMART_RECEIPT),
            &SmartReceipt::Marketplace {
                name: manifest.name.clone(),
                source,
            },
        )?;
        Ok(InstallInspection::Marketplace {
            token: token.to_string(),
            name: manifest.name,
            source: display_source,
            entries,
            already_added,
        })
    }

    fn register_staged_marketplace(
        &self,
        staging: &Path,
        name: &str,
        source: MarketplaceSource,
    ) -> Result<(), CoreError> {
        if !is_namespace(name) {
            return Err(err(format!("invalid marketplace name «{name}»")));
        }
        if !matches!(source, MarketplaceSource::Directory { .. }) {
            let repo = staging.join("repo");
            if repo.is_dir() {
                let target = self.config_dir.join(marketplace::CLONES_DIR).join(name);
                git::remove_tree(&target);
                std::fs::create_dir_all(target.parent().unwrap_or(&self.config_dir))
                    .map_err(|e| err(e.to_string()))?;
                std::fs::rename(&repo, &target)
                    .map_err(|e| err(format!("cannot move the marketplace into place: {e}")))?;
            }
        }
        let mut list = marketplace::ListFile::load(&self.config_dir);
        list.hidden.retain(|h| h != name);
        list.marketplaces
            .insert(name.to_string(), marketplace::Stored { source });
        list.save(&self.config_dir)
    }

    fn cleanup_stale_reviews(&self) {
        let cache = self.config_dir.join(CACHE_DIR);
        let Ok(read) = std::fs::read_dir(&cache) else {
            return;
        };
        let now = SystemTime::now();
        for entry in read.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with(".review-") {
                continue;
            }
            let stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > STALE_REVIEW_AGE);
            if stale {
                git::remove_tree(&entry.path());
            }
        }
    }
}

pub(super) fn catalog_entries(
    market_name: &str,
    manifest: &marketplace::Manifest,
    registry: &Registry,
) -> Vec<CatalogEntry> {
    manifest
        .plugins
        .iter()
        .map(|e| {
            let id = format!("{}@{market_name}", e.name);
            CatalogEntry {
                installed: registry
                    .plugins
                    .iter()
                    .find(|(k, v)| v.plugin_id(k) == id)
                    .map(|(_, i)| i.version.clone()),
                unavailable: match &e.source {
                    EntrySource::Unsupported(kind) => {
                        Some(format!("source «{kind}» is not supported in Yaca"))
                    }
                    _ => None,
                },
                id,
                marketplace: market_name.to_string(),
                name: e.name.clone(),
                description: e.description.clone(),
                version: e.version.clone(),
                category: e.category.clone(),
                homepage: e.homepage.clone(),
                source: e.source.display(),
            }
        })
        .collect()
}

fn build_staged_skills(
    discovered: &[DiscoveredSkill],
    filter: &[String],
    select_all: bool,
    installed: &[InstalledSkillSummary],
) -> Vec<StagedSkill> {
    let any_matched = !filter.is_empty()
        && discovered
            .iter()
            .any(|s| filter.iter().any(|f| skill_install::matches_skill_filter(s, f)));
    discovered
        .iter()
        .map(|s| {
            let selected = if select_all || !any_matched {
                true
            } else {
                filter
                    .iter()
                    .any(|f| skill_install::matches_skill_filter(s, f))
            };
            let already_installed = installed.iter().any(|i| i.name == s.name);
            StagedSkill {
                name: s.name.clone(),
                description: s.description.clone(),
                rel_path: s.rel_path.clone(),
                files_count: s.files_count,
                selected,
                already_installed,
            }
        })
        .collect()
}

fn default_skill_scope(global: Option<bool>, project: Option<&Path>) -> SkillInstallScope {
    match global {
        Some(true) => SkillInstallScope::User,
        Some(false) if project.is_some() => SkillInstallScope::Project,
        _ => SkillInstallScope::User,
    }
}

fn default_plugin_scope(global: Option<bool>, project: Option<&Path>) -> PluginScope {
    match global {
        Some(false) if project.is_some() => PluginScope::Project,
        _ => PluginScope::User,
    }
}

fn canonical_git_address(url: &str, reference: Option<&str>, subpath: Option<&str>) -> String {
    if let Some(slug) = url
        .strip_prefix("https://github.com/")
        .and_then(|s| s.strip_suffix(".git"))
    {
        return match (subpath, reference) {
            (Some(sub), Some(r)) => format!("{slug}/{sub}#{r}"),
            (Some(sub), None) => format!("{slug}/{sub}"),
            (None, Some(r)) => format!("{slug}#{r}"),
            (None, None) => slug.to_string(),
        };
    }
    if url.contains("gitlab.com") {
        let base = url.trim_end_matches(".git");
        if let (Some(sub), Some(r)) = (subpath, reference) {
            return format!("{base}/-/tree/{r}/{sub}");
        }
        if let Some(sub) = subpath {
            return format!("{base}/-/tree/HEAD/{sub}");
        }
        if let Some(r) = reference {
            return format!("{base}/-/tree/{r}");
        }
    }
    match reference {
        Some(r) => format!("{url}#{r}"),
        None => url.to_string(),
    }
}

fn read_smart_receipt(staging: &Path) -> Result<SmartReceipt, CoreError> {
    let text = std::fs::read_to_string(staging.join(SMART_RECEIPT))
        .map_err(|e| err(format!("review session expired or not found: {e}")))?;
    serde_json::from_str(&text).map_err(|e| err(e.to_string()))
}
