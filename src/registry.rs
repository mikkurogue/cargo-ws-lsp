//! crates.io sparse index client with an in-memory cache.
//!
//! The sparse index (https://index.crates.io) is what cargo itself uses: one
//! static file per crate, no rate limit, no API token.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use semver::{Version, VersionReq};
use serde::Deserialize;
use tokio::sync::{Notify, Semaphore};

#[derive(Debug, Clone)]
pub struct CrateVersion {
    pub version: Version,
    pub yanked: bool,
    /// Feature names, including implicit features of optional deps.
    pub features: Vec<String>,
    /// What each feature enables (`["dep:foo", "bar/std"]`).
    pub feature_map: HashMap<String, Vec<String>>,
}

#[derive(Debug)]
pub struct CrateInfo {
    /// Newest first.
    pub versions: Vec<CrateVersion>,
}

#[derive(Debug, Clone)]
pub enum Lookup {
    Pending,
    Found(Arc<CrateInfo>),
    NotFound,
    Failed(String),
}

struct Entry {
    state: Lookup,
    at: Instant,
}

pub struct Registry {
    http: reqwest::Client,
    base: String,
    ttl: Duration,
    cache: Mutex<HashMap<String, Entry>>,
    limit: Semaphore,
    done: Notify,
}

#[derive(Deserialize)]
struct IndexLine {
    vers: String,
    #[serde(default)]
    yanked: bool,
    #[serde(default)]
    features: HashMap<String, Vec<String>>,
    #[serde(default)]
    features2: HashMap<String, Vec<String>>,
    #[serde(default)]
    deps: Vec<IndexDep>,
}

#[derive(Deserialize)]
struct IndexDep {
    name: String,
    #[serde(default)]
    optional: bool,
}

impl IndexLine {
    fn into_version(self) -> Option<CrateVersion> {
        let version = Version::parse(&self.vers).ok()?;
        let explicit: Vec<&Vec<String>> = self
            .features
            .values()
            .chain(self.features2.values())
            .collect();
        let mut features: Vec<String> = self
            .features
            .keys()
            .chain(self.features2.keys())
            .cloned()
            .collect();
        let mut feature_map: HashMap<String, Vec<String>> = HashMap::new();
        for d in self.deps.iter().filter(|d| d.optional) {
            let dep_ref = format!("dep:{}", d.name);
            if !explicit.iter().any(|vals| vals.contains(&dep_ref)) && !features.contains(&d.name) {
                features.push(d.name.clone());
                feature_map.insert(d.name.clone(), vec![dep_ref]);
            }
        }
        features.sort();
        feature_map.extend(self.features.into_iter().chain(self.features2));
        Some(CrateVersion {
            version,
            yanked: self.yanked,
            features,
            feature_map,
        })
    }
}

impl Registry {
    /// Fails only if the HTTP client cannot be set up (TLS initialization).
    pub fn new() -> reqwest::Result<Arc<Self>> {
        let http = reqwest::Client::builder()
            .user_agent(concat!("cargo-ws-lsp/", env!("CARGO_PKG_VERSION")))
            .timeout(Duration::from_secs(15))
            .build()?;
        Ok(Arc::new(Self {
            http,
            base: "https://index.crates.io".into(),
            ttl: Duration::from_secs(15 * 60),
            cache: Mutex::new(HashMap::new()),
            limit: Semaphore::new(8),
            done: Notify::new(),
        }))
    }

    fn key(name: &str) -> String {
        name.to_ascii_lowercase()
    }

    /// The cached state, without fetching. `None` if never requested.
    pub fn peek(&self, name: &str) -> Option<Lookup> {
        self.cache
            .lock()
            .get(&Self::key(name))
            .map(|e| e.state.clone())
    }

    /// Fetch every crate that is not cached (or is stale). Returns true if
    /// anything new was resolved, i.e. hints should be refreshed.
    pub async fn ensure(self: &Arc<Self>, names: impl IntoIterator<Item = String>) -> bool {
        let todo: Vec<String> = {
            let mut cache = self.cache.lock();
            let mut todo = Vec::new();
            for name in names {
                let key = Self::key(&name);
                let stale = match cache.get(&key) {
                    None => true,
                    Some(Entry {
                        state: Lookup::Pending,
                        ..
                    }) => false,
                    // Retry failures sooner than successes.
                    Some(Entry {
                        state: Lookup::Failed(_),
                        at,
                    }) => at.elapsed() > Duration::from_secs(30),
                    Some(e) => e.at.elapsed() > self.ttl,
                };
                if stale && !todo.contains(&key) {
                    // Keep serving the stale value while we refetch.
                    match cache.get_mut(&key) {
                        Some(e) if matches!(e.state, Lookup::Found(_)) => e.at = Instant::now(),
                        _ => {
                            cache.insert(
                                key.clone(),
                                Entry {
                                    state: Lookup::Pending,
                                    at: Instant::now(),
                                },
                            );
                        }
                    }
                    todo.push(key);
                }
            }
            todo
        };
        if todo.is_empty() {
            return false;
        }

        let mut set = tokio::task::JoinSet::new();
        for name in todo {
            let this = self.clone();
            set.spawn(async move {
                let state = {
                    let _permit = this.limit.acquire().await;
                    this.fetch(&name).await
                };
                this.cache.lock().insert(
                    name,
                    Entry {
                        state,
                        at: Instant::now(),
                    },
                );
                this.done.notify_waiters();
            });
        }
        while set.join_next().await.is_some() {}
        true
    }

    /// Fetch (if needed) and wait for a single crate.
    pub async fn get(self: &Arc<Self>, name: &str) -> Lookup {
        self.ensure([name.to_owned()]).await;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let notified = self.done.notified();
            match self.peek(name) {
                Some(Lookup::Pending) | None if Instant::now() < deadline => {
                    let _ = tokio::time::timeout(Duration::from_millis(250), notified).await;
                }
                Some(state) => return state,
                None => return Lookup::Pending,
            }
        }
    }

    async fn fetch(&self, name: &str) -> Lookup {
        let url = format!("{}/{}", self.base, index_path(name));
        let resp = match self.http.get(&url).send().await {
            Ok(r) => r,
            Err(e) => return Lookup::Failed(e.to_string()),
        };
        match resp.status().as_u16() {
            200 => {}
            404 | 410 | 451 => return Lookup::NotFound,
            s => return Lookup::Failed(format!("HTTP {s} for {url}")),
        }
        let body = match resp.text().await {
            Ok(b) => b,
            Err(e) => return Lookup::Failed(e.to_string()),
        };
        let mut versions: Vec<CrateVersion> = body
            .lines()
            .filter_map(|l| serde_json::from_str::<IndexLine>(l).ok())
            .filter_map(IndexLine::into_version)
            .collect();
        versions.sort_by(|a, b| b.version.cmp(&a.version));
        Lookup::Found(Arc::new(CrateInfo { versions }))
    }
}

/// https://doc.rust-lang.org/cargo/reference/registry-index.html#index-files
pub fn index_path(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    match n.len() {
        1 => format!("1/{n}"),
        2 => format!("2/{n}"),
        3 => format!("3/{}/{n}", &n[..1]),
        _ => format!("{}/{}/{n}", &n[..2], &n[2..4]),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    InvalidReq(String),
    /// Nothing (non-yanked) satisfies the requirement.
    NoMatch {
        latest: Option<Version>,
    },
    /// The newest release satisfies the requirement.
    UpToDate {
        matching: Version,
    },
    /// A newer release exists that the requirement does not allow.
    Outdated {
        matching: Version,
        latest: Version,
    },
}

impl CrateInfo {
    pub fn latest(&self, include_pre: bool) -> Option<&Version> {
        let live = || {
            self.versions
                .iter()
                .filter(|v| !v.yanked)
                .map(|v| &v.version)
        };
        let stable = live().find(|v| include_pre || v.pre.is_empty());
        stable.or_else(|| live().next())
    }

    /// The version `req` resolves to, or the latest if it matches nothing.
    pub fn resolve(&self, req: Option<&str>) -> Option<&CrateVersion> {
        let parsed = req.and_then(|r| VersionReq::parse(r.trim()).ok());
        let live = || self.versions.iter().filter(|v| !v.yanked);
        parsed
            .and_then(|p| live().find(|v| p.matches(&v.version)))
            .or_else(|| {
                let l = self.latest(false)?;
                live().find(|v| &v.version == l)
            })
    }

    pub fn status(&self, req: &str) -> Status {
        let parsed = match VersionReq::parse(req.trim()) {
            Ok(r) => r,
            Err(e) => return Status::InvalidReq(e.to_string()),
        };
        let wants_pre = parsed.comparators.iter().any(|c| !c.pre.is_empty());
        let latest = self.latest(wants_pre).cloned();
        let matching = self
            .versions
            .iter()
            .find(|v| !v.yanked && parsed.matches(&v.version))
            .map(|v| v.version.clone());
        match (matching, latest) {
            (None, latest) => Status::NoMatch { latest },
            (Some(m), Some(l)) if m < l && !parsed.matches(&l) => Status::Outdated {
                matching: m,
                latest: l,
            },
            (Some(m), _) => Status::UpToDate { matching: m },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(vs: &[(&str, bool)]) -> CrateInfo {
        let mut versions: Vec<_> = vs
            .iter()
            .map(|(v, y)| CrateVersion {
                version: Version::parse(v).unwrap(),
                yanked: *y,
                features: vec![],
                feature_map: HashMap::new(),
            })
            .collect();
        versions.sort_by(|a, b| b.version.cmp(&a.version));
        CrateInfo { versions }
    }

    #[test]
    fn paths() {
        assert_eq!(index_path("a"), "1/a");
        assert_eq!(index_path("ab"), "2/ab");
        assert_eq!(index_path("abc"), "3/a/abc");
        assert_eq!(index_path("Tokio"), "to/ki/tokio");
    }

    #[test]
    fn statuses() {
        let i = info(&[
            ("1.0.0", false),
            ("1.2.0", false),
            ("2.0.0", false),
            ("2.1.0-beta.1", false),
            ("2.0.1", true),
        ]);
        let v = |s| Version::parse(s).unwrap();
        assert_eq!(
            i.status("2"),
            Status::UpToDate {
                matching: v("2.0.0")
            }
        );
        assert_eq!(
            i.status("1"),
            Status::Outdated {
                matching: v("1.2.0"),
                latest: v("2.0.0")
            }
        );
        assert_eq!(
            i.status("3"),
            Status::NoMatch {
                latest: Some(v("2.0.0"))
            }
        );
        assert!(matches!(i.status("not a version"), Status::InvalidReq(_)));
        assert_eq!(
            i.status("2.1.0-beta.1"),
            Status::UpToDate {
                matching: v("2.1.0-beta.1")
            }
        );
    }
}
