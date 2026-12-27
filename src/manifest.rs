//! Parsing a Cargo.toml into the bits we care about, with byte spans.

use std::ops::Range;

use toml_edit::{Document, Item, TableLike};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DepKind {
    Normal,
    Dev,
    Build,
    /// An entry of `[workspace.dependencies]`.
    Workspace,
}

impl DepKind {
    pub fn from_table_name(name: &str) -> Option<Self> {
        match name {
            "dependencies" => Some(Self::Normal),
            "dev-dependencies" | "dev_dependencies" => Some(Self::Dev),
            "build-dependencies" | "build_dependencies" => Some(Self::Build),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Dep {
    /// The key in the dependency table (what code refers to it as).
    pub key: String,
    /// The crate name on the registry (`package = "..."` or the key).
    pub package: String,
    pub kind: DepKind,
    pub req: Option<String>,
    /// Span of the version string literal, quotes included.
    pub req_span: Option<Range<usize>>,
    pub key_span: Option<Range<usize>>,
    /// Byte offset whose line the inlay hint is attached to.
    pub anchor: usize,
    /// `workspace = true`
    pub workspace: bool,
    pub path: Option<String>,
    pub git: Option<String>,
    /// A non-crates.io registry.
    pub registry: Option<String>,
    /// `features = [...]` entries, with the spans of their string literals.
    pub features: Vec<(String, Option<Range<usize>>)>,
    /// `optional = true`
    pub optional: bool,
}

impl Dep {
    /// Whether we should ask crates.io about this dependency.
    pub fn is_crates_io(&self) -> bool {
        self.req.is_some() && self.registry.is_none() && self.git.is_none() && !self.workspace
    }

    pub fn contains(&self, offset: usize) -> bool {
        let inside = |s: &Option<Range<usize>>| {
            s.as_ref()
                .is_some_and(|s| s.start <= offset && offset <= s.end)
        };
        inside(&self.key_span) || inside(&self.req_span)
    }
}

/// A string array under `[workspace]`, like `members`.
#[derive(Debug, Clone, Default)]
pub struct StrArray {
    /// Span of the whole array, brackets included.
    pub span: Option<Range<usize>>,
    /// Each entry, with the span of its string literal (quotes included).
    pub items: Vec<(String, Option<Range<usize>>)>,
}

#[derive(Debug, Clone, Default)]
pub struct Manifest {
    pub package_name: Option<String>,
    /// Explicit `package.workspace = "../path"`.
    pub workspace_path: Option<String>,
    pub is_workspace: bool,
    pub deps: Vec<Dep>,
    /// Keys defined in `[workspace.package]`, for inheritance completion.
    pub workspace_package_keys: Vec<(String, String)>,
    pub workspace_members: Option<StrArray>,
    pub workspace_exclude: Option<StrArray>,
}

impl Manifest {
    pub fn workspace_deps(&self) -> impl Iterator<Item = &Dep> {
        self.deps.iter().filter(|d| d.kind == DepKind::Workspace)
    }

    pub fn workspace_dep(&self, key: &str) -> Option<&Dep> {
        self.workspace_deps().find(|d| d.key == key)
    }

    /// Parse, tolerating syntax errors: offending lines are blanked out (byte
    /// offsets are preserved) and parsing is retried, so a half-typed line
    /// does not make every hint in the file disappear.
    pub fn parse(text: &str) -> Self {
        let mut buf = text.to_owned();
        for _ in 0..16 {
            match Document::parse(buf.as_str()) {
                Ok(doc) => return Self::from_document(&doc),
                Err(err) => {
                    let Some(span) = err.span() else { break };
                    if !blank_line_at(&mut buf, span.start) {
                        break;
                    }
                }
            }
        }
        Self::default()
    }

    fn from_document(doc: &Document<&str>) -> Self {
        let mut m = Manifest::default();

        if let Some(pkg) = doc.get("package").and_then(Item::as_table_like) {
            m.package_name = pkg.get("name").and_then(Item::as_str).map(str::to_owned);
            m.workspace_path = pkg
                .get("workspace")
                .and_then(Item::as_str)
                .map(str::to_owned);
        }

        for (name, item) in doc.iter() {
            if let (Some(kind), Some(table)) =
                (DepKind::from_table_name(name), item.as_table_like())
            {
                collect_deps(table, kind, &mut m.deps);
            }
        }

        if let Some(targets) = doc.get("target").and_then(Item::as_table_like) {
            for (_, target) in targets.iter() {
                let Some(target) = target.as_table_like() else {
                    continue;
                };
                for (name, item) in target.iter() {
                    if let (Some(kind), Some(table)) =
                        (DepKind::from_table_name(name), item.as_table_like())
                    {
                        collect_deps(table, kind, &mut m.deps);
                    }
                }
            }
        }

        if let Some(ws) = doc.get("workspace").and_then(Item::as_table_like) {
            m.is_workspace = true;
            if let Some(table) = ws.get("dependencies").and_then(Item::as_table_like) {
                collect_deps(table, DepKind::Workspace, &mut m.deps);
            }
            let str_array = |key: &str| {
                let item = ws.get(key)?;
                let arr = item.as_array()?;
                Some(StrArray {
                    span: item.span(),
                    items: arr
                        .iter()
                        .filter_map(|v| Some((v.as_str()?.to_owned(), v.span())))
                        .collect(),
                })
            };
            m.workspace_members = str_array("members");
            m.workspace_exclude = str_array("exclude");
            if let Some(pkg) = ws.get("package").and_then(Item::as_table_like) {
                for (k, v) in pkg.iter() {
                    let shown = match v.as_value() {
                        Some(v) => v.to_string().trim().to_owned(),
                        None => String::new(),
                    };
                    m.workspace_package_keys.push((k.to_owned(), shown));
                }
            }
        }

        m
    }
}

fn collect_deps(table: &dyn TableLike, kind: DepKind, out: &mut Vec<Dep>) {
    for (name, item) in table.iter() {
        let key_span = table.key(name).and_then(|k| k.span());
        let mut dep = Dep {
            key: name.to_owned(),
            package: name.to_owned(),
            kind,
            req: None,
            req_span: None,
            key_span: key_span.clone(),
            anchor: key_span
                .as_ref()
                .map(|s| s.start)
                .or_else(|| item.span().map(|s| s.start))
                .unwrap_or(0),
            workspace: false,
            path: None,
            git: None,
            registry: None,
            features: Vec::new(),
            optional: false,
        };
        if let Some(s) = item.as_str() {
            dep.req = Some(s.to_owned());
            dep.req_span = item.span();
        } else if let Some(t) = item.as_table_like() {
            if let Some(arr) = t.get("features").and_then(Item::as_array) {
                dep.features = arr
                    .iter()
                    .filter_map(|v| Some((v.as_str()?.to_owned(), v.span())))
                    .collect();
            }
            let str_field = |k: &str| t.get(k).and_then(Item::as_str).map(str::to_owned);
            if let Some(v) = t.get("version") {
                dep.req = v.as_str().map(str::to_owned);
                dep.req_span = v.span();
            }
            dep.package = str_field("package").unwrap_or(dep.package);
            dep.path = str_field("path");
            dep.git = str_field("git");
            dep.registry = str_field("registry");
            dep.optional = t.get("optional").and_then(Item::as_bool) == Some(true);
            if let Some(w) = t.get("workspace") {
                dep.workspace = w.as_bool() == Some(true);
                if dep.workspace && dep.req_span.is_none() {
                    // `[dependencies.foo]\nworkspace = true`: hint goes on that line.
                    if let Some(s) = t.key("workspace").and_then(|k| k.span()) {
                        dep.anchor = s.start;
                    }
                }
            }
        }

        if let Some(s) = &dep.req_span {
            dep.anchor = s.start;
        }
        out.push(dep);
    }
}

/// Replace every byte of the line containing `offset` with a space.
fn blank_line_at(buf: &mut String, offset: usize) -> bool {
    let offset = offset.min(buf.len());
    let bytes = buf.as_bytes();
    let start = bytes[..offset]
        .iter()
        .rposition(|&b| b == b'\n')
        .map_or(0, |i| i + 1);
    let end = bytes[offset..]
        .iter()
        .position(|&b| b == b'\n')
        .map_or(bytes.len(), |i| offset + i);
    if bytes[start..end].iter().all(|&b| b == b' ' || b == b'\r') {
        return false;
    }
    // SAFETY-free: replacing a whole line with ASCII spaces keeps UTF-8 valid
    // because the range starts and ends on line boundaries.
    let spaces = " ".repeat(end - start);
    buf.replace_range(start..end, &spaces);
    true
}

// ---------------------------------------------------------------------------
// Line-based helpers, for features (completion) that must work on text that
// is not valid TOML yet.

/// Split a table header like `target.'cfg(unix)'.dependencies` into parts.
pub fn split_header(header: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for ch in header.chars() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '"' | '\'') => quote = Some(ch),
            (None, '.') => parts.push(std::mem::take(&mut cur).trim().to_owned()),
            (None, c) => cur.push(c),
        }
    }
    parts.push(cur.trim().to_owned());
    parts
}

/// If `line` is a table header, its parts.
pub fn header_of(line: &str) -> Option<Vec<String>> {
    let t = line.trim_start();
    if !t.starts_with('[') {
        return None;
    }
    let inner = t.trim_start_matches('[');
    let end = inner.find(']').unwrap_or(inner.len());
    Some(split_header(&inner[..end]))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Section {
    /// Top of the file, before any header.
    Root,
    Package,
    /// A dependency table: `[dependencies]`, `[workspace.dependencies]`, ...
    Deps(DepKind),
    /// A single dependency as its own table: `[dependencies.tokio]`.
    DepEntry(DepKind, String),
    Other(Vec<String>),
}

impl Section {
    pub fn classify(parts: &[String]) -> Self {
        let p: Vec<&str> = parts.iter().map(String::as_str).collect();
        match p.as_slice() {
            ["package"] => Section::Package,
            ["workspace", "dependencies"] => Section::Deps(DepKind::Workspace),
            ["workspace", "dependencies", name] => {
                Section::DepEntry(DepKind::Workspace, name.to_string())
            }
            [t] => table_section(t, None).unwrap_or_else(|| Section::Other(parts.to_vec())),
            [t, name] => {
                table_section(t, Some(name)).unwrap_or_else(|| Section::Other(parts.to_vec()))
            }
            ["target", _, t] => {
                table_section(t, None).unwrap_or_else(|| Section::Other(parts.to_vec()))
            }
            ["target", _, t, name] => {
                table_section(t, Some(name)).unwrap_or_else(|| Section::Other(parts.to_vec()))
            }
            _ => Section::Other(parts.to_vec()),
        }
    }
}

fn table_section(table: &str, name: Option<&str>) -> Option<Section> {
    let kind = DepKind::from_table_name(table)?;

    Some(match name {
        Some(name) => Section::DepEntry(kind, String::from(name)),
        None => Section::Deps(kind),
    })
}

/// The section `line` is in, and the line its header is on.
pub fn section_at(lines: &[&str], line: usize) -> (Section, Option<usize>) {
    for l in (0..line.min(lines.len())).rev() {
        if let Some(parts) = header_of(lines[l]) {
            return (Section::classify(&parts), Some(l));
        }
    }
    (Section::Root, None)
}

/// The bare key a line starts with (`tokio` for `tokio.workspace = true`).
pub fn leading_key(line: &str) -> Option<&str> {
    let t = line.trim_start();
    let end = t
        .find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(t.len());
    (end > 0).then(|| &t[..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    const WS: &str = r#"
[workspace]
members = ["a"]

[workspace.package]
edition = "2021"

[workspace.dependencies]
tokio = { version = "1.40", features = ["full"] }
serde = "1"
local = { path = "crates/local" }
renamed = { package = "real-name", version = "0.3" }
"#;

    #[test]
    fn parses_workspace() {
        let m = Manifest::parse(WS);
        assert!(m.is_workspace);
        let names: Vec<_> = m.workspace_deps().map(|d| d.key.as_str()).collect();
        assert_eq!(names, ["tokio", "serde", "local", "renamed"]);
        let tokio = m.workspace_dep("tokio").unwrap();
        assert_eq!(tokio.req.as_deref(), Some("1.40"));
        assert_eq!(&WS[tokio.req_span.clone().unwrap()], "\"1.40\"");
        assert_eq!(m.workspace_dep("renamed").unwrap().package, "real-name");
        assert!(!m.workspace_dep("local").unwrap().is_crates_io());
        assert_eq!(m.workspace_package_keys[0].0, "edition");
        let members = m.workspace_members.unwrap();
        assert_eq!(members.items[0].0, "a");
        assert_eq!(&WS[members.items[0].1.clone().unwrap()], "\"a\"");
        assert_eq!(&WS[members.span.unwrap()], "[\"a\"]");
    }

    #[test]
    fn parses_member_and_recovers() {
        let text = "[package]\nname = \"a\"\n\n[dependencies]\ntokio.workspace = true\ntok\nserde = { workspace = true, features = [\"derive\"] }\n\n[dependencies.anyhow]\nversion = \"1.0\"\n";
        let m = Manifest::parse(text);
        assert_eq!(m.package_name.as_deref(), Some("a"));
        let keys: Vec<_> = m
            .deps
            .iter()
            .map(|d| (d.key.as_str(), d.workspace))
            .collect();
        assert_eq!(keys, [("tokio", true), ("serde", true), ("anyhow", false)]);
        let anyhow = &m.deps[2];
        assert_eq!(&text[anyhow.req_span.clone().unwrap()], "\"1.0\"");
        let serde = &m.deps[1];
        assert_eq!(serde.features[0].0, "derive");
        assert_eq!(&text[serde.features[0].1.clone().unwrap()], "\"derive\"");
    }

    #[test]
    fn sections() {
        let parts = header_of("[target.'cfg(unix)'.dev-dependencies]").unwrap();
        assert_eq!(Section::classify(&parts), Section::Deps(DepKind::Dev));
        let parts = header_of("[ workspace . dependencies ]").unwrap();
        assert_eq!(Section::classify(&parts), Section::Deps(DepKind::Workspace));
        let parts = header_of("[dependencies.tokio]").unwrap();
        assert_eq!(
            Section::classify(&parts),
            Section::DepEntry(DepKind::Normal, "tokio".into())
        );
        assert_eq!(leading_key("  tokio.workspace = true"), Some("tokio"));
    }
}
