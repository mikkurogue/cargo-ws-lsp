//! Branches and tags of git dependencies, for `branch` / `tag` / `rev`
//! completion. Uses `git ls-remote`, so it works with whatever credentials
//! git already has, and never prompts.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use tokio::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Branch,
    Tag,
}

#[derive(Debug, Clone)]
pub struct GitRef {
    pub name: String,
    pub kind: RefKind,
    /// The commit (peeled, for annotated tags).
    pub sha: String,
}

/// When a remote was listed, and its refs.
type Listing = (Instant, Arc<Vec<GitRef>>);

pub struct GitRemotes {
    cache: Mutex<HashMap<String, Listing>>,
}

const TTL: Duration = Duration::from_secs(15 * 60);
/// Failures (offline, no access) are retried sooner.
const FAILURE_TTL: Duration = Duration::from_secs(60);
const TIMEOUT: Duration = Duration::from_secs(10);

impl GitRemotes {
    pub fn new() -> Self {
        Self {
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// The remote's branches (default-looking names first) and tags (newest
    /// version first). Empty if the remote can't be listed.
    pub async fn refs(&self, url: &str) -> Arc<Vec<GitRef>> {
        if let Some((fetched, refs)) = self.cache.lock().get(url) {
            let ttl = if refs.is_empty() { FAILURE_TTL } else { TTL };
            if fetched.elapsed() < ttl {
                return refs.clone();
            }
        }
        let refs = Arc::new(ls_remote(url).await.unwrap_or_default());
        self.cache
            .lock()
            .insert(url.to_owned(), (Instant::now(), refs.clone()));
        refs
    }
}

async fn ls_remote(url: &str) -> Option<Vec<GitRef>> {
    let child = Command::new("git")
        .args(["ls-remote", "--heads", "--tags", "--", url])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();

    let output = tokio::time::timeout(TIMEOUT, child).await.ok()?.ok()?;
    output
        .status
        .success()
        .then(|| parse(&String::from_utf8_lossy(&output.stdout)))
}

/// Parse `git ls-remote` output: `<sha>\trefs/heads/main`, with annotated
/// tags followed by a peeled `refs/tags/v1^{}` line naming the commit.
fn parse(out: &str) -> Vec<GitRef> {
    let mut refs: Vec<GitRef> = Vec::new();
    for line in out.lines() {
        let Some((sha, name)) = line.split_once('\t') else {
            continue;
        };
        if let Some(branch) = name.strip_prefix("refs/heads/") {
            refs.push(GitRef {
                name: branch.to_owned(),
                kind: RefKind::Branch,
                sha: sha.to_owned(),
            });
        } else if let Some(tag) = name.strip_prefix("refs/tags/") {
            if let Some(peeled) = tag.strip_suffix("^{}") {
                if let Some(existing) = refs
                    .iter_mut()
                    .find(|r| r.kind == RefKind::Tag && r.name == peeled)
                {
                    existing.sha = sha.to_owned();
                }
            } else {
                refs.push(GitRef {
                    name: tag.to_owned(),
                    kind: RefKind::Tag,
                    sha: sha.to_owned(),
                });
            }
        }
    }
    refs.sort_by_cached_key(sort_key);
    refs
}

/// Branches before tags; `main`/`master` first; tags by version, newest first.
fn sort_key(r: &GitRef) -> (u8, u8, std::cmp::Reverse<Option<semver::Version>>, String) {
    let default_branch = matches!(r.name.as_str(), "main" | "master");
    let version = semver::Version::parse(r.name.trim_start_matches('v')).ok();
    (
        u8::from(r.kind == RefKind::Tag),
        u8::from(!default_branch),
        std::cmp::Reverse(version),
        r.name.clone(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ls_remote() {
        let out = "aaa\trefs/heads/feature\n\
                   bbb\trefs/heads/main\n\
                   ccc\trefs/tags/v1.2.0\n\
                   ddd\trefs/tags/v1.2.0^{}\n\
                   eee\trefs/tags/v1.10.0\n\
                   fff\trefs/tags/nightly\n";
        let refs = parse(out);
        let names: Vec<&str> = refs.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["main", "feature", "v1.10.0", "v1.2.0", "nightly"]);
        // The annotated tag points at its commit, not the tag object.
        assert_eq!(refs[3].sha, "ddd");
    }
}
