//! The project: root, boundaries and the registry of what was read.
//!
//! The registry is needed already, although edits arrive in slice 3: §7.2 requires
//! registering a file attached via `@` as read, otherwise it would be pointless:
//! the human attached the file, and the agent must re-read it before an
//! edit.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::error::{CoreError, ToolError};

pub(crate) mod roots;

/// The fingerprint of a file at the time it was read. The snapshot slice 3 checks
/// freshness against: a file that changed after it was read is edited blind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadRecord {
    pub mtime_ms: u64,
    pub len: u64,
}

#[derive(Debug)]
pub struct Workspace {
    /// Where the tools work: the project, or the chat's own worktree of it
    /// (`isolation`).
    root: PathBuf,
    /// Further folders the session may work in, besides `root` (`with_roots`).
    /// Canonical, directories, and none of them inside `root` or inside
    /// another of them. Fixed for the life of the session.
    extra: Vec<PathBuf>,
    /// Where the project keeps `.yaca`. The same as `root` unless the chat is
    /// isolated: settings, journals, memory and the shadow store belong to the
    /// project, not to one chat's checkout.
    home: PathBuf,
    read: Mutex<HashMap<PathBuf, ReadRecord>>,
    /// Canonical paths of images outside workspace roots that were explicitly
    /// attached by the human or read after permission approval in this session.
    /// Shared across subagent forks so the UI can preview them too.
    external_images: Arc<Mutex<HashSet<PathBuf>>>,
    /// The session's folder of command logs, in the chats folder
    /// (`SessionStore::logs_dir`). Outside every root, yet the tools may read
    /// it without asking: a log Bash wrote for this session is the session's
    /// own, and a permission question for it would teach the model to run the
    /// command again instead. `None` where nothing is journaled.
    logs: Option<PathBuf>,
    /// Directory names the project added to the snapshot's skip list (§10).
    /// Set once at session start from `.yaca/settings.json`: the permission
    /// questions need the same list the snapshot walks with, or a directory
    /// the project excludes would look saved when it is not.
    shadow_exclude: Vec<String>,
}

impl Workspace {
    pub fn open(root: impl AsRef<Path>) -> Result<Self, CoreError> {
        let root = root.as_ref();
        let canon = std::fs::canonicalize(root).map_err(|e| {
            CoreError::Config(format!("could not open project {}: {e}", root.display()))
        })?;
        if !canon.is_dir() {
            return Err(CoreError::Config(format!(
                "{} is not a directory",
                canon.display()
            )));
        }
        Ok(Self {
            home: canon.clone(),
            root: canon,
            extra: Vec::new(),
            read: Mutex::new(HashMap::new()),
            external_images: Arc::new(Mutex::new(HashSet::new())),
            logs: None,
            shadow_exclude: Vec::new(),
        })
    }

    /// The same project, worked in from `tree`: a worktree of it.
    ///
    /// The boundary of the tools moves to `tree`, and the project's `.yaca`
    /// stays where it was — relative paths that start with it keep landing
    /// there, so memory, skills and commands are the project's
    /// in every chat.
    pub fn in_tree(mut self, tree: impl AsRef<Path>) -> Result<Self, CoreError> {
        let tree = tree.as_ref();
        let canon = std::fs::canonicalize(tree).map_err(|e| {
            CoreError::Config(format!(
                "could not open working tree {}: {e}",
                tree.display()
            ))
        })?;
        if !canon.is_dir() {
            return Err(CoreError::Config(format!(
                "{} is not a directory",
                canon.display()
            )));
        }
        self.root = canon;
        Ok(self)
    }

    /// Adds the session's further folders, replacing any set given before.
    ///
    /// Checked against the primary root as it is now, so call it after
    /// [`Workspace::in_tree`]: a folder inside the worktree is redundant, a
    /// folder inside the project but outside the worktree is not. See
    /// `roots::validate` for what is dropped and what is refused.
    pub fn with_roots(mut self, extra: &[PathBuf]) -> Result<Self, CoreError> {
        self.extra = roots::validate(&self.root, extra)?;
        Ok(self)
    }

    /// Gives the session a folder for the whole output of its commands.
    ///
    /// The folder itself is made when the first log is written; its parent
    /// (the project's chats folder) exists, and is canonicalized so that the
    /// path compares equal to one the tools resolve.
    pub fn with_logs(mut self, dir: PathBuf) -> Self {
        let canon = match (dir.parent(), dir.file_name()) {
            (Some(parent), Some(name)) => std::fs::canonicalize(parent)
                .map(|parent| parent.join(name))
                .unwrap_or(dir),
            _ => dir,
        };
        self.logs = Some(roots::in_root_form(&canon, &self.root));
        self
    }

    /// The session's folder of command logs, if it has one.
    pub fn logs(&self) -> Option<&Path> {
        self.logs.as_deref()
    }

    fn in_logs(&self, form: &Path) -> bool {
        self.logs.as_deref().is_some_and(|logs| form.starts_with(logs))
    }

    /// Takes the project's snapshot exclusions (`shadow.exclude`). Trimmed and
    /// emptied the same way the snapshot scanner does, so the two agree on
    /// what a name means.
    pub fn with_shadow_exclude(mut self, extra: &[String]) -> Self {
        self.shadow_exclude = extra
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        self
    }

    /// The project's own snapshot exclusions, beside the built-in list.
    pub fn shadow_exclude(&self) -> &[String] {
        &self.shadow_exclude
    }

    /// The same project with nothing read yet.
    ///
    /// For a subagent: what it reads goes into its own conversation, and the
    /// agent that sent it gets a report, not the file. Sharing the registry
    /// would let that agent edit a file it has never seen, which is the one
    /// thing read-before-edit (§8) exists to prevent.
    pub fn fork(&self) -> Self {
        Self {
            root: self.root.clone(),
            extra: self.extra.clone(),
            home: self.home.clone(),
            read: Mutex::new(HashMap::new()),
            external_images: self.external_images.clone(),
            logs: self.logs.clone(),
            shadow_exclude: self.shadow_exclude.clone(),
        }
    }

    /// The primary root: where relative paths start, where `.yaca` is looked
    /// for beside, and what the checkpoints snapshot.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The additional roots, canonical, in the order they were given.
    pub fn additional(&self) -> &[PathBuf] {
        &self.extra
    }

    /// The additional roots as shown to a person or a model: absolute, with
    /// forward slashes and no verbatim prefix. Recorded in the journal and
    /// compared on resume.
    pub fn additional_text(&self) -> Vec<String> {
        self.extra.iter().map(|root| roots::plain(root)).collect()
    }

    /// Every root, the primary one first.
    pub fn roots(&self) -> Vec<&Path> {
        std::iter::once(self.root.as_path())
            .chain(self.extra.iter().map(PathBuf::as_path))
            .collect()
    }

    /// Whether `path` is one of the roots themselves, primary or additional.
    pub fn is_a_root(&self, path: &Path) -> bool {
        self.roots().contains(&path)
    }

    /// Whether `path` lies in an additional root (not the primary one).
    pub fn in_additional(&self, path: &Path) -> bool {
        !path.starts_with(&self.root) && self.extra.iter().any(|root| path.starts_with(root))
    }

    /// The root that holds `path`. Used wherever a check depends on which root
    /// a path is in: git's configuration (`invariant`), the project's `.yaca`
    /// and instructions, the question about what a rollback covers.
    ///
    /// A path in no root (the project's `.yaca` seen from an isolated chat, for
    /// one) gets the primary root, which is what the checks did before there
    /// were additional roots.
    pub fn root_for(&self, path: &Path) -> &Path {
        if path.starts_with(&self.root) {
            return &self.root;
        }
        if let Some(found) = self.extra.iter().find(|root| path.starts_with(root)) {
            return found.as_path();
        }
        if self.is_isolated() && path.starts_with(self.own_dir()) {
            return &self.home;
        }
        &self.root
    }

    /// The project's folder, where `.yaca` is. Not [`Workspace::root`] in an
    /// isolated chat: that is the worktree, which has no `.yaca` of its own.
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The project's `.yaca`, and so the one place a path may leave the root
    /// to.
    fn own_dir(&self) -> PathBuf {
        self.home.join(crate::project::DIR)
    }

    fn is_isolated(&self) -> bool {
        self.root != self.home
    }

    /// The path relative to the root — what the human sees in the feed.
    ///
    /// A file in an additional root or outside the project is shown whole, by
    /// its plain absolute path (no `\\?\` prefix, forward slashes): a relative
    /// form could pass for a file of the main root.
    pub fn display(&self, path: &Path) -> String {
        if let Ok(rel) = path.strip_prefix(&self.root) {
            return rel.to_string_lossy().replace('\\', "/");
        }
        if self.in_additional(path) {
            return roots::plain(path);
        }
        if self.is_isolated() {
            if let Ok(rel) = path.strip_prefix(&self.home) {
                return rel.to_string_lossy().replace('\\', "/");
            }
        }
        roots::plain(path)
    }

    /// `path` in the form the roots are stored in: the same file, spelled so
    /// that it compares equal to a path the tools resolved. For paths that
    /// arrive from outside — a language server names files its own way.
    pub fn in_form(&self, path: &Path) -> PathBuf {
        roots::in_root_form(path, &self.root)
    }

    /// The path of `path` inside the root that holds it, forward slashes.
    ///
    /// The form a glob pattern is matched against: `src/**/*.rs` means the
    /// `src` of every root. [`Workspace::display`] is the form shown to a
    /// person and is absolute for an additional root, so it cannot serve here.
    pub fn within_root(&self, path: &Path) -> String {
        let root = self.root_for(path);
        path.strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Like [`Workspace::within_root`], but when `path` lies outside all
    /// workspace roots (e.g. `Glob` or `Grep` pointed at an external folder),
    /// matches relative to the search's explicit `base` directory.
    pub fn within_base(&self, base: &Path, path: &Path) -> String {
        if self.contains(path) {
            return self.within_root(path);
        }
        path.strip_prefix(base)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/")
    }

    /// Resolves a path strictly within workspace roots (rejecting any `..` or
    /// symlink escaping the project) for security-confined internal stores
    /// (project instructions, `.yaca/memory`).
    pub fn resolve_existing_inside(&self, raw: &str) -> Result<PathBuf, ToolError> {
        let candidate = self.bounded(raw)?;
        let canon = std::fs::canonicalize(&candidate)
            .map_err(|_| ToolError::failed(format!("not found: {raw}")))?;
        // The second time — after the links are dereferenced: a symbolic link
        // pointing outside passes the lexical check and must not pass this one.
        self.ensure_inside(&canon, raw)?;
        Ok(canon)
    }

    /// The same for a path that may not exist yet, strictly confined inside
    /// workspace roots.
    pub fn resolve_new_inside(&self, raw: &str) -> Result<PathBuf, ToolError> {
        self.bounded(raw)
    }

    /// Resolves a path from a tool's arguments.
    ///
    /// The project root is the starting directory for relative paths, while
    /// absolute or parent paths may reach files outside the project (governed
    /// by permissions rather than a path jail).
    pub fn resolve_existing(&self, raw: &str) -> Result<PathBuf, ToolError> {
        let candidate = self.unbounded(raw)?;
        let canon = std::fs::canonicalize(&candidate)
            .map_err(|_| ToolError::failed(format!("not found: {raw}")))?;
        Ok(roots::in_root_form(&canon, &self.root))
    }

    /// The same for a path that may not exist yet.
    pub fn resolve_new(&self, raw: &str) -> Result<PathBuf, ToolError> {
        self.unbounded(raw)
    }

    /// Normalizes a path without confining it to workspace roots, while still
    /// guarding against symlink loops and aligning the nearest existing ancestor
    /// with `canonicalize` so read-tracking keys match.
    fn unbounded(&self, raw: &str) -> Result<PathBuf, ToolError> {
        let normalized = normalize(&self.join(raw));
        self.check_symlinks_unbounded(&normalized, raw)?;

        let mut tail = Vec::new();
        let mut anchor = normalized.as_path();
        let resolved = loop {
            if let Ok(real) = std::fs::canonicalize(anchor) {
                let mut full = real;
                for part in tail.into_iter().rev() {
                    full.push(part);
                }
                break full;
            }
            match (anchor.file_name(), anchor.parent()) {
                (Some(name), Some(parent)) => {
                    tail.push(name.to_os_string());
                    anchor = parent;
                }
                _ => break normalized.clone(),
            }
        };
        Ok(roots::in_root_form(&resolved, &self.root))
    }

    fn check_symlinks_unbounded(&self, path: &Path, raw: &str) -> Result<(), ToolError> {
        let mut hops_left = 16usize;
        let mut active = std::collections::HashSet::new();
        walk_symlinks_unbounded(path, raw, &mut hops_left, &mut active)
    }

    /// Brings the path to a normal form and checks that it is inside the project.
    ///
    /// Two checks, and both are needed. The lexical one catches `..` in a path that
    /// does not exist yet. Canonicalising the nearest existing ancestor catches a symbolic
    /// link pointing outside — lexically such a path looks flawless.
    fn bounded(&self, raw: &str) -> Result<PathBuf, ToolError> {
        let normalized = normalize(&self.join(raw));
        self.ensure_inside(&normalized, raw)?;

        let mut anchor = normalized.as_path();
        loop {
            if let Ok(real) = std::fs::canonicalize(anchor) {
                self.ensure_inside(&real, raw)?;
                break;
            }
            match anchor.parent() {
                Some(parent) => anchor = parent,
                None => break,
            }
        }
        self.check_symlinks(&normalized, raw)?;
        // Returned in the form the roots are stored in, so an absolute path
        // typed by the model is the same key as the one `canonicalize` gives.
        Ok(roots::in_root_form(&normalized, &self.root))
    }

    /// Walks from the matched workspace root down to `path`, resolving any
    /// symlinks (including dangling ones) up to 16 hops and verifying every
    /// target stays inside the workspace.
    fn check_symlinks(&self, path: &Path, raw: &str) -> Result<(), ToolError> {
        let mut hops_left = 16usize;
        let mut active = std::collections::HashSet::new();
        self.walk_symlinks(path, raw, &mut hops_left, &mut active)
    }

    fn walk_symlinks(
        &self,
        path: &Path,
        raw: &str,
        hops_left: &mut usize,
        active: &mut std::collections::HashSet<PathBuf>,
    ) -> Result<(), ToolError> {
        let form = roots::in_root_form(path, &self.root);
        let Some(base) = self.base_for(&form) else {
            return Err(ToolError::rejected(format!(
                "path outside the project: {raw} → {}",
                path.display()
            )));
        };
        let Ok(rel) = form.strip_prefix(base) else {
            return Ok(());
        };
        let mut cur = base.to_path_buf();
        for comp in rel.components() {
            cur.push(comp);
            let Ok(meta) = std::fs::symlink_metadata(&cur) else {
                break;
            };
            if meta.file_type().is_symlink() {
                if *hops_left == 0 {
                    return Err(ToolError::rejected(format!(
                        "too many symlink hops: {raw}"
                    )));
                }
                if !active.insert(cur.clone()) {
                    return Err(ToolError::rejected(format!("symlink loop: {raw}")));
                }
                *hops_left -= 1;
                let target = std::fs::read_link(&cur).map_err(|e| {
                    ToolError::rejected(format!("cannot read symlink {raw}: {e}"))
                })?;
                let next = if target.is_absolute() {
                    normalize(&target)
                } else {
                    let parent = cur.parent().unwrap_or(base);
                    normalize(&parent.join(target))
                };
                let checked = (|| {
                    self.ensure_inside(&next, raw)?;
                    self.walk_symlinks(&next, raw, hops_left, active)
                })();
                active.remove(&cur);
                checked?;
                cur = roots::in_root_form(&next, &self.root);
            }
        }
        Ok(())
    }

    fn base_for(&self, form: &Path) -> Option<&Path> {
        if form.starts_with(&self.root) {
            return Some(&self.root);
        }
        if let Some(extra) = self.extra.iter().find(|root| form.starts_with(root)) {
            return Some(extra.as_path());
        }
        if self.is_isolated() && form.starts_with(self.own_dir()) {
            return Some(&self.home);
        }
        if self.in_logs(form) {
            return self.logs.as_deref();
        }
        None
    }

    fn join(&self, raw: &str) -> PathBuf {
        let p = Path::new(raw);
        if p.is_absolute() {
            p.to_path_buf()
        } else if self.is_isolated() && p.starts_with(crate::project::DIR) {
            // The worktree has no `.yaca`, and one made there would be this
            // chat's alone: its memory would never reach the project.
            self.home.join(p)
        } else {
            self.root.join(p)
        }
    }

    /// Whether `path` is inside the primary root, any additional root, or
    /// (when isolated in a worktree) the project's `.yaca` directory.
    pub fn contains(&self, path: &Path) -> bool {
        let form = roots::in_root_form(path, &self.root);
        form.starts_with(&self.root)
            || self.extra.iter().any(|root| form.starts_with(root))
            || (self.is_isolated() && form.starts_with(self.own_dir()))
            || self.in_logs(&form)
    }

    /// Whether `path` lies outside all workspace roots.
    pub fn is_outside(&self, path: &Path) -> bool {
        !self.contains(path)
    }

    /// Records an external image path that was explicitly attached by the human
    /// or read by a tool in this session so the UI viewer can load it safely.
    pub fn allow_external_image(&self, path: &Path) {
        let Ok(canon) = std::fs::canonicalize(path) else {
            return;
        };
        let form = roots::in_root_form(&canon, &self.root);
        if self.is_outside(&form) {
            self.external_images.lock().unwrap().insert(form);
        }
    }

    /// Resolves an existing path the UI may display as a picture or attachment
    /// for this session: any file inside workspace roots (including worktree,
    /// `.yaca`, and additional roots) or an external image explicitly
    /// attached/read during the session.
    pub fn resolve_readable_picture(&self, raw: &str) -> Result<PathBuf, ToolError> {
        if let Ok(inside) = self.resolve_existing_inside(raw) {
            return Ok(inside);
        }
        let abs = self.resolve_existing(raw)?;
        let form = roots::in_root_form(&abs, &self.root);
        if self.external_images.lock().unwrap().contains(&form) {
            return Ok(abs);
        }
        Err(ToolError::rejected(format!("path outside the project: {raw}")))
    }

    /// The boundary rule for strictly confined internal stores.
    fn ensure_inside(&self, canon: &Path, raw: &str) -> Result<(), ToolError> {
        if self.contains(canon) {
            Ok(())
        } else {
            Err(ToolError::rejected(format!(
                "path outside the project: {raw} → {}",
                canon.display()
            )))
        }
    }

    /// The file's current fingerprint on disk. `None` — the file does not exist.
    pub fn fingerprint(&self, path: &Path) -> Option<ReadRecord> {
        let meta = std::fs::metadata(path).ok()?;
        let mtime_ms = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        Some(ReadRecord {
            mtime_ms,
            len: meta.len(),
        })
    }

    /// Marks the file as read. Called by the read tool and when attached with `@`.
    pub fn mark_read(&self, path: &Path) {
        if let Some(record) = self.fingerprint(path) {
            self.read.lock().unwrap().insert(path.to_path_buf(), record);
        }
    }

    /// The file was created by the agent in the current set: it is not on disk, but
    /// the agent knows its contents — there is no need to read it again.
    pub fn mark_authored(&self, path: &Path) {
        self.read
            .lock()
            .unwrap()
            .entry(path.to_path_buf())
            .or_insert(ReadRecord {
                mtime_ms: 0,
                len: 0,
            });
    }

    /// Forgets the fingerprint: the file changed outside and must be read again (§11).
    pub fn forget(&self, path: &Path) {
        self.read.lock().unwrap().remove(path);
    }

    /// Forget everything read under a directory that is gone.
    pub fn forget_under(&self, dir: &Path) {
        self.read
            .lock()
            .unwrap()
            .retain(|path, _| !path.starts_with(dir));
    }

    pub fn read_record(&self, path: &Path) -> Option<ReadRecord> {
        self.read.lock().unwrap().get(path).copied()
    }

    /// Whether the file was read in this session — the read-before-edit invariant (§8).
    pub fn was_read(&self, path: &Path) -> bool {
        self.read.lock().unwrap().contains_key(path)
    }
}

/// Walks `path` component by component, guarding against circular symlinks or
/// excessive indirection up to 16 hops without confining targets to a root.
fn walk_symlinks_unbounded(
    path: &Path,
    raw: &str,
    hops_left: &mut usize,
    active: &mut std::collections::HashSet<PathBuf>,
) -> Result<(), ToolError> {
    use std::path::Component;

    let mut cur = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(..) | Component::RootDir => {
                cur.push(comp.as_os_str());
                continue;
            }
            Component::CurDir => continue,
            Component::ParentDir => {
                cur.pop();
                continue;
            }
            Component::Normal(part) => cur.push(part),
        }
        let Ok(meta) = std::fs::symlink_metadata(&cur) else {
            break;
        };
        if meta.file_type().is_symlink() {
            if *hops_left == 0 {
                return Err(ToolError::rejected(format!(
                    "too many symlink hops: {raw}"
                )));
            }
            if !active.insert(cur.clone()) {
                return Err(ToolError::rejected(format!("symlink loop: {raw}")));
            }
            *hops_left -= 1;
            let target = std::fs::read_link(&cur)
                .map_err(|e| ToolError::rejected(format!("cannot read symlink {raw}: {e}")))?;
            let next = if target.is_absolute() {
                normalize(&target)
            } else {
                let parent = cur.parent().unwrap_or(Path::new("/"));
                normalize(&parent.join(target))
            };
            let checked = walk_symlinks_unbounded(&next, raw, hops_left, active);
            active.remove(&cur);
            checked?;
            cur = next;
        }
    }
    Ok(())
}

/// Collapses `.` and `..` without touching the disk. That is why the boundary check
/// works for paths that do not exist yet.
fn normalize(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut components = path.components().peekable();
    let mut out = match components.peek() {
        Some(Component::Prefix(..)) => {
            let first = components
                .next()
                .expect("the prefix has just been peeked at");
            PathBuf::from(first.as_os_str())
        }
        _ => PathBuf::new(),
    };

    for component in components {
        match component {
            Component::Prefix(..) => unreachable!("a prefix only ever comes first"),
            Component::RootDir => out.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;

    fn temp_project() -> (TempDir, Workspace) {
        let dir = TempDir::new();
        dir.write("a.txt", "hello");
        dir.mkdir("sub");
        let ws = Workspace::open(dir.path()).unwrap();
        (dir, ws)
    }

    #[test]
    fn relative_path_inside_project_resolves() {
        let (_d, ws) = temp_project();
        let p = ws.resolve_existing("a.txt").unwrap();
        assert!(p.ends_with("a.txt"));
        assert_eq!(ws.display(&p), "a.txt");
    }

    #[test]
    fn dots_inside_the_project_collapse_and_do_no_harm() {
        let (_d, ws) = temp_project();
        let p = ws.resolve_existing("sub/../a.txt").unwrap();
        assert_eq!(ws.display(&p), "a.txt");
    }

    #[test]
    fn external_paths_resolve_outside_the_project() {
        let (_d, ws) = temp_project();
        let outside = TempDir::new();
        outside.write("ext.txt", "ok\n");
        let ext = ws
            .resolve_existing(&as_model_sees(&outside.path().join("ext.txt")))
            .unwrap();
        assert!(ws.is_outside(&ext));
        assert_eq!(ws.display(&ext), as_model_sees(&ext));

        let err = ws.resolve_existing("../../does_not_exist_yaca.env").unwrap_err();
        assert!(matches!(err, ToolError::Failed { .. }), "got {err:?}");

        assert!(ws.resolve_new("sub/new.rs").is_ok());
        let target = ws
            .resolve_new(&as_model_sees(&outside.path().join("new.rs")))
            .unwrap();
        assert!(ws.is_outside(&target));
    }

    #[test]
    fn read_registry_remembers_the_file() {
        let (_d, ws) = temp_project();
        let p = ws.resolve_existing("a.txt").unwrap();
        assert!(!ws.was_read(&p));
        ws.mark_read(&p);
        assert!(ws.was_read(&p));
        assert!(ws.read_record(&p).unwrap().len > 0);
    }

    /// The main root with `a.txt` and an additional one with `b.txt`, and a third directory
    /// outside both.
    fn two_roots() -> (TempDir, TempDir, TempDir, Workspace) {
        let main = TempDir::new();
        main.write("a.txt", "main\n");
        let extra = TempDir::new();
        extra.write("b.txt", "extra\n");
        let outside = TempDir::new();
        outside.write("secret.env", "x\n");
        let ws = Workspace::open(main.path())
            .unwrap()
            .with_roots(&[extra.path().to_path_buf()])
            .unwrap();
        (main, extra, outside, ws)
    }

    /// The path as the model sees it: without `\\?\`, with forward slashes.
    fn as_model_sees(path: &Path) -> String {
        roots::plain(path)
    }

    #[test]
    fn extra_root_file_opens_by_absolute_path() {
        let (_m, extra, _o, ws) = two_roots();
        let by_abs = ws
            .resolve_existing(&extra.path().join("b.txt").to_string_lossy())
            .unwrap();
        assert!(by_abs.starts_with(extra.path()));
        // The same file — the same key: the registry of what was read does not diverge.
        let by_model = ws
            .resolve_existing(&as_model_sees(&extra.path().join("b.txt")))
            .unwrap();
        assert_eq!(by_abs, by_model);
        assert!(ws
            .resolve_new(&as_model_sees(&extra.path().join("new.txt")))
            .is_ok());
    }

    #[test]
    fn relative_path_always_goes_to_the_main_root() {
        let (_m, _e, _o, ws) = two_roots();
        // `b.txt` exists only in the additional root: a relative path does not find it,
        // rather than standing in for it.
        let err = ws.resolve_existing("b.txt").unwrap_err();
        assert!(err.to_string().contains("not found"), "{err}");
        assert!(ws.resolve_existing("a.txt").unwrap().starts_with(ws.root()));
    }

    #[test]
    fn path_outside_all_roots_is_refused_inside_and_allowed_unbounded() {
        let (_m, _e, outside, ws) = two_roots();
        let secret = outside.path().join("secret.env");
        let err = ws
            .resolve_existing_inside(&as_model_sees(&secret))
            .unwrap_err();
        assert!(matches!(err, ToolError::Rejected(_)), "got {err:?}");

        let missing = outside.path().join("missing.env");
        let err = ws.resolve_new_inside(&as_model_sees(&missing)).unwrap_err();
        assert!(matches!(err, ToolError::Rejected(_)), "got {err:?}");

        let resolved = ws.resolve_existing(&as_model_sees(&secret)).unwrap();
        assert!(ws.is_outside(&resolved));
    }

    #[test]
    fn symlink_from_extra_root_pointing_outside_is_refused_by_bounded_check() {
        let (_m, extra, outside, ws) = two_roots();
        let link = extra.path().join("link.env");
        if make_file_link(&outside.path().join("secret.env"), &link).is_err() {
            // The host does not allow creating a link: the check is skipped, not passed.
            eprintln!("skipped: the host cannot create symbolic links");
            return;
        }
        let err = ws
            .resolve_existing_inside(&as_model_sees(&link))
            .unwrap_err();
        assert!(matches!(err, ToolError::Rejected(_)), "got {err:?}");
    }

    #[test]
    fn main_root_display_is_relative_and_extra_root_display_is_absolute() {
        let (_m, extra, _o, ws) = two_roots();
        let main_file = ws.resolve_existing("a.txt").unwrap();
        assert_eq!(ws.display(&main_file), "a.txt");

        let extra_file = ws
            .resolve_existing(&as_model_sees(&extra.path().join("b.txt")))
            .unwrap();
        let shown = ws.display(&extra_file);
        assert_eq!(shown, as_model_sees(&extra_file));
        assert!(!shown.contains(r"\\?\") && !shown.contains('\\'), "{shown}");
        assert!(shown.ends_with("/b.txt"), "{shown}");
        // A relative form would be indistinguishable from a file of the main root.
        assert_ne!(shown, "b.txt");
    }

    #[test]
    fn file_root_and_path_for_pattern_matching() {
        let (_m, extra, _o, ws) = two_roots();
        let extra_file = ws
            .resolve_existing(&as_model_sees(&extra.path().join("b.txt")))
            .unwrap();
        assert_eq!(ws.root_for(&extra_file), ws.additional()[0].as_path());
        assert_eq!(ws.within_root(&extra_file), "b.txt");

        let main_file = ws.resolve_existing("a.txt").unwrap();
        assert_eq!(ws.root_for(&main_file), ws.root());
        assert_eq!(ws.within_root(&main_file), "a.txt");

        assert!(ws.is_a_root(ws.additional()[0].as_path()));
        assert!(ws.is_a_root(ws.root()));
        assert!(!ws.is_a_root(&extra_file));
    }

    #[test]
    fn edit_and_read_in_an_extra_root_share_one_key() {
        let (_m, extra, _o, ws) = two_roots();
        let path = ws
            .resolve_existing(&as_model_sees(&extra.path().join("b.txt")))
            .unwrap();
        ws.mark_read(&path);
        // By the same path the edit gives it, it is recognised as read.
        let edit_path = ws
            .resolve_new(&as_model_sees(&extra.path().join("b.txt")))
            .unwrap();
        assert!(ws.was_read(&edit_path));
    }

    #[test]
    fn duplicate_nested_and_main_roots_are_collapsed() {
        let main = TempDir::new();
        let extra = TempDir::new();
        let inside = main.mkdir("sub");
        let ws = Workspace::open(main.path())
            .unwrap()
            .with_roots(&[
                main.path().to_path_buf(),
                inside,
                extra.path().to_path_buf(),
                extra.path().to_path_buf(),
            ])
            .unwrap();
        // The root itself and what is inside it are already covered; one duplicate.
        assert_eq!(ws.additional(), [extra.path().to_path_buf()]);
        assert_eq!(ws.roots().len(), 2);
    }

    #[test]
    fn nested_extra_root_is_absorbed_by_the_enclosing_one() {
        let main = TempDir::new();
        let outer = TempDir::new();
        let inner = outer.mkdir("inner");
        let ws = Workspace::open(main.path())
            .unwrap()
            .with_roots(&[inner, outer.path().to_path_buf()])
            .unwrap();
        assert_eq!(ws.additional(), [outer.path().to_path_buf()]);
    }

    #[test]
    fn root_containing_the_project_is_refused_not_silently() {
        let parent = TempDir::new();
        let project = parent.mkdir("project");
        let ws = Workspace::open(&project).unwrap();
        let err = ws.with_roots(&[parent.path().to_path_buf()]).unwrap_err();
        assert!(matches!(err, CoreError::Config(_)), "{err:?}");
    }

    #[test]
    fn missing_or_file_extra_root_is_refused() {
        let main = TempDir::new();
        let other = TempDir::new();
        let file = other.write("f.txt", "x\n");
        let missing = main.path().join("missing");
        let ws = Workspace::open(main.path()).unwrap();
        assert!(matches!(
            ws.with_roots(&[missing]),
            Err(CoreError::Config(_))
        ));
        let ws = Workspace::open(main.path()).unwrap();
        assert!(matches!(ws.with_roots(&[file]), Err(CoreError::Config(_))));
    }

    #[test]
    fn fork_keeps_extra_roots() {
        let (_m, extra, _o, ws) = two_roots();
        let forked = ws.fork();
        assert_eq!(forked.additional(), ws.additional());
        assert!(forked
            .resolve_existing(&as_model_sees(&extra.path().join("b.txt")))
            .is_ok());
    }

    /// Make a file link, or report that the host cannot (then the caller skips).
    fn make_file_link(target: &Path, link: &Path) -> std::io::Result<()> {
        #[cfg(unix)]
        return std::os::unix::fs::symlink(target, link);
        #[cfg(windows)]
        return std::os::windows::fs::symlink_file(target, link);
    }

    #[test]
    fn dangling_symlink_pointing_outside_is_refused_by_resolve_new_inside() {
        let dir = TempDir::new();
        let outside = TempDir::new();
        let ws = Workspace::open(dir.path()).unwrap();

        let link = dir.path().join("dangling.txt");
        let missing_target = outside.path().join("does_not_exist.txt");
        if make_file_link(&missing_target, &link).is_err() {
            eprintln!("skipped: the host cannot create symbolic links");
            return;
        }

        let err = ws.resolve_new_inside("dangling.txt").unwrap_err();
        assert!(matches!(err, ToolError::Rejected(_)), "got {err:?}");

        let err_nested = ws.resolve_new_inside("dangling.txt/sub.txt").unwrap_err();
        assert!(
            matches!(err_nested, ToolError::Rejected(_)),
            "got {err_nested:?}"
        );
    }

    #[test]
    fn symlink_loop_is_refused_by_resolve_new() {
        let dir = TempDir::new();
        let ws = Workspace::open(dir.path()).unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        if make_file_link(&b, &a).is_err() || make_file_link(&a, &b).is_err() {
            eprintln!("skipped: the host cannot create symbolic links");
            return;
        }
        let err = ws.resolve_new("a").unwrap_err();
        assert!(matches!(err, ToolError::Rejected(_)), "got {err:?}");
    }

    #[test]
    fn resolve_readable_picture_covers_roots_and_allowed_external_images() {
        let dir = TempDir::new();
        let extra = TempDir::new();
        let outside = TempDir::new();
        let inside = dir.write("docs/shot.png", "png");
        let in_extra = extra.write("mock.png", "png");
        let ext = outside.write("desktop.png", "png");
        let secret = outside.write("secret.png", "png");

        let ws = Workspace::open(dir.path())
            .unwrap()
            .with_roots(&[extra.path().to_path_buf()])
            .unwrap();

        // Relative and absolute paths inside primary and additional roots succeed.
        assert!(ws.resolve_readable_picture("docs/shot.png").is_ok());
        assert!(ws.resolve_readable_picture(&as_model_sees(&inside)).is_ok());
        assert!(ws.resolve_readable_picture(&as_model_sees(&in_extra)).is_ok());

        // Unapproved external image is rejected; once recorded, it resolves.
        assert!(ws.resolve_readable_picture(&as_model_sees(&ext)).is_err());
        ws.allow_external_image(&ext);
        assert!(ws.resolve_readable_picture(&as_model_sees(&ext)).is_ok());
        assert!(ws.resolve_readable_picture(&as_model_sees(&secret)).is_err());

        // Shared across subagent forks.
        let forked = ws.fork();
        assert!(forked.resolve_readable_picture(&as_model_sees(&ext)).is_ok());
    }
}
