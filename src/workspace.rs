//! Locating the workspace root of a member manifest.

use std::path::{Path, PathBuf};

use crate::manifest::Manifest;

/// Find the workspace root manifest for the manifest at `manifest_path`.
///
/// Honors `package.workspace = "..."`, otherwise walks up the directory tree
/// like cargo does and returns the first `Cargo.toml` with a `[workspace]`
/// table. `read` returns a manifest's text (open buffers take precedence over
/// disk). Returns `None` if the manifest is not in a workspace or is itself
/// the root.
pub fn find_root(
    manifest_path: &Path,
    manifest: &Manifest,
    read: impl Fn(&Path) -> Option<String>,
) -> Option<(PathBuf, String)> {
    let dir = manifest_path.parent()?;

    if let Some(rel) = &manifest.workspace_path {
        let mut p = dir.join(rel);
        if p.is_dir() || !p.ends_with("Cargo.toml") {
            p = p.join("Cargo.toml");
        }
        let text = read(&p)?;
        return Some((p, text));
    }

    for ancestor in dir.ancestors().skip(1) {
        let candidate = ancestor.join("Cargo.toml");
        let Some(text) = read(&candidate) else {
            continue;
        };
        if Manifest::parse(&text).is_workspace {
            return Some((candidate, text));
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Membership

use std::collections::HashSet;

use crate::manifest::StrArray;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberStatus {
    Member,
    /// Listed in the root's `exclude`: cargo treats it as its own workspace.
    Excluded,
    /// Inside the workspace directory but not a member: cargo refuses to build it.
    NotListed,
}

/// The workspace's members, expanded the way cargo does.
#[derive(Debug, Default)]
pub struct Members {
    /// Canonical member directories.
    pub dirs: HashSet<PathBuf>,
    /// Canonical excluded directories (prefixes).
    pub excluded: Vec<PathBuf>,
    /// Indices into `members.items` of entries that match no package.
    pub dangling: Vec<usize>,
}

/// Whether `dir` is under one of the root's `exclude` entries. Cheap: no
/// globbing, so it can run on every request.
pub fn is_excluded(root_dir: &Path, root: &Manifest, dir: &Path) -> bool {
    let dir = canonical(dir);
    root.workspace_exclude
        .iter()
        .flat_map(|ex| &ex.items)
        .any(|(e, _)| dir.starts_with(canonical(&root_dir.join(clean(e)))))
}

impl Members {
    pub fn status(&self, dir: &Path) -> MemberStatus {
        let dir = canonical(dir);
        if self.dirs.contains(&dir) {
            MemberStatus::Member
        } else if self.excluded.iter().any(|e| dir.starts_with(e)) {
            MemberStatus::Excluded
        } else {
            MemberStatus::NotListed
        }
    }
}

fn canonical(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// `./crates/a` -> `crates/a`
fn clean(entry: &str) -> &str {
    let mut e = entry.trim();
    while let Some(rest) = e.strip_prefix("./") {
        e = rest;
    }
    e.trim_end_matches('/')
}

/// Expand `members` (globs included), apply `exclude`, and add the implicit
/// members: the root package, and path dependencies of members that live
/// inside the workspace directory.
pub fn expand_members(
    root_dir: &Path,
    root: &Manifest,
    read: impl Fn(&Path) -> Option<String>,
) -> Members {
    let root_dir = canonical(root_dir);
    let mut m = Members::default();
    let has_manifest = |d: &Path| d.join("Cargo.toml").is_file();

    if let Some(ex) = &root.workspace_exclude {
        m.excluded = ex
            .items
            .iter()
            .map(|(e, _)| canonical(&root_dir.join(clean(e))))
            .collect();
    }
    let excluded = |d: &Path, ex: &[PathBuf]| ex.iter().any(|e| d.starts_with(e));

    let mut queue: Vec<PathBuf> = Vec::new();
    if root.package_name.is_some() {
        queue.push(root_dir.clone());
    }
    if let Some(members) = &root.workspace_members {
        for (i, (entry, _)) in members.items.iter().enumerate() {
            // The root path itself may contain glob characters.
            let pattern = format!(
                "{}/{}",
                glob::Pattern::escape(&root_dir.to_string_lossy()),
                clean(entry)
            );
            let found: Vec<PathBuf> = match glob::glob(&pattern) {
                Ok(paths) => paths
                    .filter_map(Result::ok)
                    .filter(|p| has_manifest(p))
                    .map(|p| canonical(&p))
                    .collect(),
                Err(_) => vec![],
            };
            if found.is_empty() {
                m.dangling.push(i);
            }
            queue.extend(found.into_iter().filter(|d| !excluded(d, &m.excluded)));
        }
    }

    // Breadth-first over path dependencies.
    while let Some(dir) = queue.pop() {
        if !m.dirs.insert(dir.clone()) {
            continue;
        }
        let manifest = if dir == root_dir {
            root.clone()
        } else {
            match read(&dir.join("Cargo.toml")) {
                Some(t) => Manifest::parse(&t),
                None => continue,
            }
        };
        for dep in &manifest.deps {
            let path = if dep.workspace {
                root.workspace_dep(&dep.key)
                    .and_then(|d| d.path.as_ref())
                    .map(|p| root_dir.join(p))
            } else if dep.kind != crate::manifest::DepKind::Workspace {
                dep.path.as_ref().map(|p| dir.join(p))
            } else {
                None
            };
            let Some(path) = path.map(|p| canonical(&p)) else {
                continue;
            };
            if path.starts_with(&root_dir)
                && !excluded(&path, &m.excluded)
                && !m.dirs.contains(&path)
            {
                queue.push(path);
            }
        }
    }
    m
}

/// Path of `dir` relative to `root_dir`, `/`-separated, for use in `members`.
pub fn relative(root_dir: &Path, dir: &Path) -> Option<String> {
    let rel = dir
        .strip_prefix(root_dir)
        .ok()
        .map(Path::to_path_buf)
        .or_else(|| {
            canonical(dir)
                .strip_prefix(canonical(root_dir))
                .ok()
                .map(Path::to_path_buf)
        })?;
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// Write `rel` the way the existing entries are written (`./` prefix or not).
pub fn styled_entry(array: Option<&StrArray>, rel: &str) -> String {
    let dotted = array
        .is_some_and(|a| !a.items.is_empty() && a.items.iter().all(|(e, _)| e.starts_with("./")));
    if dotted {
        format!("./{rel}")
    } else {
        rel.to_owned()
    }
}

/// Directories under the workspace root that contain a `Cargo.toml`
/// (the root itself excluded), relative to the root.
pub fn package_dirs(root_dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![(root_dir.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.filter_map(Result::ok) {
            let p = e.path();
            let name = e.file_name();
            let name = name.to_string_lossy();
            if !e.file_type().is_ok_and(|t| t.is_dir())
                || name.starts_with('.')
                || matches!(name.as_ref(), "target" | "node_modules")
            {
                continue;
            }
            if p.join("Cargo.toml").is_file()
                && let Some(rel) = relative(root_dir, &p)
            {
                out.push(rel);
            }
            if depth < 5 {
                stack.push((p, depth + 1));
            }
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membership() {
        let tmp = std::env::temp_dir().join(format!("cargo-ws-lsp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        for (path, text) in [
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"./crates/*\", \"gone\"]\nexclude = [\"crates/skip\"]\n[workspace.dependencies]\nshared = { path = \"libs/shared\" }\n",
            ),
            (
                "crates/a/Cargo.toml",
                "[package]\nname = \"a\"\n[dependencies]\nhelper = { path = \"../../libs/helper\" }\nshared.workspace = true\n",
            ),
            ("crates/skip/Cargo.toml", "[package]\nname = \"skip\"\n"),
            ("libs/helper/Cargo.toml", "[package]\nname = \"helper\"\n"),
            ("libs/shared/Cargo.toml", "[package]\nname = \"shared\"\n"),
            ("libs/orphan/Cargo.toml", "[package]\nname = \"orphan\"\n"),
        ] {
            let p = tmp.join(path);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        let root = Manifest::parse(&std::fs::read_to_string(tmp.join("Cargo.toml")).unwrap());
        let m = expand_members(&tmp, &root, |p| std::fs::read_to_string(p).ok());
        assert_eq!(m.status(&tmp.join("crates/a")), MemberStatus::Member);
        assert_eq!(
            m.status(&tmp.join("libs/helper")),
            MemberStatus::Member,
            "implicit path dep"
        );
        assert_eq!(
            m.status(&tmp.join("libs/shared")),
            MemberStatus::Member,
            "inherited path dep"
        );
        assert_eq!(m.status(&tmp.join("crates/skip")), MemberStatus::Excluded);
        assert_eq!(m.status(&tmp.join("libs/orphan")), MemberStatus::NotListed);
        assert_eq!(m.dangling, [1]);
        assert_eq!(
            relative(&tmp, &tmp.join("libs/orphan")).as_deref(),
            Some("libs/orphan")
        );
        assert_eq!(
            styled_entry(root.workspace_members.as_ref(), "libs/orphan"),
            "libs/orphan"
        );
        assert_eq!(package_dirs(&tmp).len(), 5);
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
