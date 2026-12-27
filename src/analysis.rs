//! Inlay hints, diagnostics, code actions and hover for one manifest.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use semver::Version;
use tower_lsp_server::ls_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Diagnostic, DiagnosticSeverity, InlayHint,
    InlayHintLabel, InlayHintTooltip, Position, Range, TextEdit, Uri, WorkspaceEdit,
};

use crate::docs;
use crate::manifest::{self, Dep, DepKind, Manifest, Section};
use crate::registry::{CrateInfo, Lookup, Registry, Status};
use crate::text::{Encoding, LineIndex};
use crate::workspace::Members;

#[derive(Debug, Clone)]
pub struct Config {
    /// Show a hint for dependencies that are already on the latest version.
    pub show_up_to_date: bool,
    /// Complete workspace deps as `foo = { workspace = true }` instead of
    /// `foo.workspace = true`.
    pub inline_workspace_deps: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            show_up_to_date: true,
            inline_workspace_deps: false,
        }
    }
}

impl Config {
    pub fn from_json(value: &serde_json::Value) -> Self {
        let mut cfg = Self::default();
        if let Some(show_up_to_date) = value.get("showUpToDate").and_then(|val| val.as_bool()) {
            cfg.show_up_to_date = show_up_to_date;
        }
        if let Some(workspace_dep_style) = value
            .get("workspaceDependencyStyle")
            .and_then(|val| val.as_str())
        {
            cfg.inline_workspace_deps = workspace_dep_style == "inline";
        }

        cfg
    }
}

/// A parsed manifest plus its source text.
pub struct File {
    pub uri: Option<Uri>,
    pub path: Option<PathBuf>,
    pub text: Arc<str>,
    pub index: LineIndex,
    pub manifest: Manifest,
}

impl File {
    pub fn new(uri: Option<Uri>, path: Option<PathBuf>, text: Arc<str>) -> Self {
        let index = LineIndex::new(&text);
        let manifest = Manifest::parse(&text);
        Self {
            uri,
            path,
            text,
            index,
            manifest,
        }
    }

    pub fn range(&self, span: std::ops::Range<usize>, enc: Encoding) -> Range {
        self.index.range(&self.text, span, enc)
    }

    pub fn dir(&self) -> Option<&std::path::Path> {
        self.path.as_deref()?.parent()
    }

    /// The line of the first `[header]` with these parts.
    pub fn header_line(&self, parts: &[&str]) -> Option<usize> {
        self.text
            .lines()
            .position(|l| manifest::header_of(l).is_some_and(|h| h == parts))
    }
}

/// Everything needed to answer a request about one manifest.
pub struct Snapshot {
    pub file: File,
    /// The workspace root manifest. `None` if not in a workspace, or if this
    /// file is the root itself (see [`Snapshot::root`]).
    pub root: Option<File>,
    /// The root's expanded members. Only computed for diagnostics, code
    /// actions and completion, since it reads the file system.
    pub members: Option<Members>,
    pub enc: Encoding,
    pub config: Config,
}

pub enum Problem {
    NoWorkspace,
    NotInWorkspace,
}

impl Snapshot {
    pub fn root(&self) -> Option<&File> {
        if self.file.manifest.is_workspace {
            Some(&self.file)
        } else {
            self.root.as_ref()
        }
    }

    /// The dependency declaration that actually carries the version:
    /// the `[workspace.dependencies]` entry for `foo.workspace = true`.
    pub fn effective<'a>(&'a self, dep: &'a Dep) -> Result<(&'a Dep, &'a File), Problem> {
        if !dep.workspace {
            return Ok((dep, &self.file));
        }

        let root = self.root().ok_or(Problem::NoWorkspace)?;
        let target = root
            .manifest
            .workspace_dep(&dep.key)
            .ok_or(Problem::NotInWorkspace)?;

        Ok((target, root))
    }

    /// Crates we need registry data for.
    pub fn lookups(&self) -> Vec<String> {
        self.file
            .manifest
            .deps
            .iter()
            .filter_map(|dep| self.effective(dep).ok())
            .filter(|(dep, _)| dep.is_crates_io())
            .map(|(dep, _)| dep.package.clone())
            .collect()
    }

    fn hint_pos(&self, dep: &Dep) -> Position {
        let line = self.file.index.line_of(dep.anchor);
        let end = self.file.index.line_end(&self.file.text, line);

        self.file.index.position(&self.file.text, end, self.enc)
    }

    pub fn inlay_hints(&self, registry: &Registry, range: Range) -> Vec<InlayHint> {
        let mut out = Vec::new();
        for dep in &self.file.manifest.deps {
            let pos = self.hint_pos(dep);

            if pos.line < range.start.line || pos.line > range.end.line {
                continue;
            }

            let Ok((target, _)) = self.effective(dep) else {
                continue;
            };

            let mut parts: Vec<String> = Vec::new();
            let mut tooltip: Vec<String> = Vec::new();

            if dep.workspace {
                parts.push(format!("workspace {}", describe_source(target, false)));
            }

            if target.is_crates_io() {
                let req = target.req.as_deref().unwrap_or("*");

                match registry.peek(&target.package) {
                    Some(Lookup::Found(info)) => match info.status(req) {
                        Status::UpToDate { matching } => {
                            if self.config.show_up_to_date || dep.workspace {
                                parts.push(format!("✓ {matching}"));
                            }

                            tooltip.push(format!("{matching} is the latest release"));
                        }
                        Status::Outdated { matching, latest } => {
                            parts.push(format!("{matching}  ⇡ {latest}"));
                            tooltip.push(format!(
                                "`{req}` resolves to {matching}; {latest} is available"
                            ));
                        }
                        Status::NoMatch { latest } => {
                            parts.push(match &latest {
                                Some(l) => format!("✗ no match (latest {l})"),
                                None => "✗ no releases".into(),
                            });
                        }
                        Status::InvalidReq(_) => parts.push("✗ invalid requirement".into()),
                    },
                    Some(Lookup::NotFound) => parts.push("✗ not on crates.io".into()),
                    Some(Lookup::Failed(e)) => tooltip.push(format!("lookup failed: {e}")),
                    Some(Lookup::Pending) | None => {}
                }
            }

            if parts.is_empty() {
                continue;
            }

            out.push(InlayHint {
                position: pos,
                label: InlayHintLabel::String(parts.join(" · ")),
                kind: None,
                text_edits: None,
                tooltip: (!tooltip.is_empty())
                    .then(|| InlayHintTooltip::String(tooltip.join("\n"))),
                padding_left: Some(true),
                padding_right: None,
                data: None,
            });
        }
        out
    }

    pub fn diagnostics(&self, registry: &Registry) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        let diag = |span: Option<std::ops::Range<usize>>, sev, msg: String| {
            span.map(|s| Diagnostic {
                range: self.file.range(s, self.enc),
                severity: Some(sev),
                source: Some("cargo-ws-lsp".into()),
                message: msg,
                ..Default::default()
            })
        };
        for dep in &self.file.manifest.deps {
            let key_span = dep.key_span.clone();
            match self.effective(dep) {
                Err(Problem::NoWorkspace) => out.extend(diag(
                    key_span,
                    DiagnosticSeverity::ERROR,
                    format!(
                        "`{}` has `workspace = true`, but no workspace root was found",
                        dep.key
                    ),
                )),
                Err(Problem::NotInWorkspace) => out.extend(diag(
                    key_span,
                    DiagnosticSeverity::ERROR,
                    format!("`{}` is not defined in `[workspace.dependencies]`", dep.key),
                )),
                Ok((target, _)) if !dep.workspace && target.is_crates_io() => {
                    let req = target.req.as_deref().unwrap_or("*");
                    match registry.peek(&target.package) {
                        Some(Lookup::NotFound) => out.extend(diag(
                            key_span,
                            DiagnosticSeverity::ERROR,
                            format!("crate `{}` not found on crates.io", target.package),
                        )),
                        Some(Lookup::Found(info)) => match info.status(req) {
                            Status::NoMatch { latest } => out.extend(diag(
                                dep.req_span.clone(),
                                DiagnosticSeverity::WARNING,
                                format!(
                                    "no published (non-yanked) version of `{}` matches `{req}`{}",
                                    target.package,
                                    latest
                                        .map(|l| format!("; latest is {l}"))
                                        .unwrap_or_default()
                                ),
                            )),
                            Status::InvalidReq(e) => out.extend(diag(
                                dep.req_span.clone(),
                                DiagnosticSeverity::ERROR,
                                format!("invalid version requirement: {e}"),
                            )),
                            _ => {}
                        },
                        _ => {}
                    }
                }
                Ok(_) => {}
            }
        }
        out
    }

    pub fn code_actions(&self, registry: &Registry, range: Range) -> Vec<CodeActionOrCommand> {
        struct Update {
            title: String,
            uri: Uri,
            edit: TextEdit,
            in_range: bool,
        }
        let mut updates = Vec::new();
        for dep in &self.file.manifest.deps {
            let Ok((target, file)) = self.effective(dep) else {
                continue;
            };

            let (Some(req), Some(req_span), Some(uri)) = (&target.req, &target.req_span, &file.uri)
            else {
                continue;
            };

            if !target.is_crates_io() {
                continue;
            }

            let Some(Lookup::Found(info)) = registry.peek(&target.package) else {
                continue;
            };

            let Status::Outdated { latest, .. } = info.status(req) else {
                continue;
            };

            let new_req = bump_req(req, &latest);

            let where_ = if dep.workspace {
                " in the workspace root"
            } else {
                ""
            };

            let line = self.file.index.line_of(dep.anchor) as u32;
            let key_line = dep
                .key_span
                .as_ref()
                .map_or(line, |s| self.file.index.line_of(s.start) as u32);

            updates.push(Update {
                title: format!("Update `{}` to {new_req}{where_}", dep.key),
                uri: uri.clone(),
                edit: TextEdit {
                    // Inside the quotes.
                    range: file.range(req_span.start + 1..req_span.end - 1, self.enc),
                    new_text: new_req,
                },
                in_range: line.min(key_line) <= range.end.line
                    && line.max(key_line) >= range.start.line,
            });
        }

        let mut actions: Vec<CodeActionOrCommand> = updates
            .iter()
            .filter(|update| update.in_range)
            .map(|update| {
                CodeActionOrCommand::CodeAction(CodeAction {
                    title: update.title.clone(),
                    kind: Some(CodeActionKind::QUICKFIX),
                    edit: Some(WorkspaceEdit {
                        changes: Some(HashMap::from([(
                            update.uri.clone(),
                            vec![update.edit.clone()],
                        )])),
                        ..Default::default()
                    }),
                    is_preferred: Some(true),
                    ..Default::default()
                })
            })
            .collect();

        if updates.len() > 1 {
            let mut changes: HashMap<Uri, Vec<TextEdit>> = HashMap::new();
            for update in updates {
                let list = changes.entry(update.uri).or_default();
                // Several members of one dep inheriting the same entry give the same edit.
                if !list.iter().any(|e| e.range == update.edit.range) {
                    list.push(update.edit);
                }
            }
            let n: usize = changes.values().map(Vec::len).sum();
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: format!("Update all {n} outdated dependencies"),
                kind: Some(CodeActionKind::SOURCE),
                edit: Some(WorkspaceEdit {
                    changes: Some(changes),
                    ..Default::default()
                }),
                ..Default::default()
            }));
        }
        actions
    }

    pub fn dep_at(&self, offset: usize) -> Option<&Dep> {
        self.file.manifest.deps.iter().find(|d| d.contains(offset))
    }

    pub fn dep_hover(&self, dep: &Dep, lookup: Option<&Lookup>) -> String {
        let mut md = String::new();
        let target = self.effective(dep);
        let pkg = target
            .as_ref()
            .map(|(t, _)| t.package.as_str())
            .unwrap_or(&dep.package);
        md.push_str(&format!("### {pkg}\n\n"));
        if pkg != dep.key {
            md.push_str(&format!("Renamed to `{}`\n\n", dep.key));
        }
        match &target {
            Err(Problem::NoWorkspace) => {
                md.push_str("⚠ `workspace = true`, but no workspace root found\n\n")
            }
            Err(Problem::NotInWorkspace) => {
                md.push_str("⚠ not defined in `[workspace.dependencies]`\n\n")
            }
            Ok((t, _)) => {
                if dep.workspace {
                    md.push_str(&format!(
                        "Inherited from the workspace: {}\n\n",
                        describe_source(t, true)
                    ));
                } else if dep.kind == DepKind::Workspace {
                    md.push_str(&format!(
                        "Workspace dependency: {}\n\n",
                        describe_source(t, true)
                    ));
                } else {
                    md.push_str(&format!("Requirement: {}\n\n", describe_source(t, true)));
                }
                if let (Some(Lookup::Found(info)), Some(req)) = (&lookup, &t.req) {
                    md.push_str(&version_summary(info, req));
                } else if let Some(Lookup::NotFound) = &lookup {
                    md.push_str("Not found on crates.io\n\n");
                } else if let Some(Lookup::Failed(e)) = &lookup {
                    md.push_str(&format!("Registry lookup failed: {e}\n\n"));
                }
            }
        }
        if target.as_ref().is_ok_and(|(t, _)| t.is_crates_io()) {
            md.push_str(&format!(
                "[crates.io](https://crates.io/crates/{pkg}) · [docs.rs](https://docs.rs/{pkg}) · [lib.rs](https://lib.rs/crates/{pkg})"
            ));
        }
        md
    }

    /// Hover docs for manifest keys and section headers.
    pub fn key_hover(&self, offset: usize) -> Option<String> {
        let idx = &self.file.index;
        let text = &self.file.text;
        let line_no = idx.line_of(offset);
        let line = idx.line_text(text, line_no);
        let col = offset - idx.line_start(line_no);
        let is_word = |c: char| c.is_alphanumeric() || c == '-' || c == '_';
        let start = line[..col]
            .rfind(|c: char| !is_word(c))
            .map_or(0, |i| i + 1);
        let end = line[col..]
            .find(|c: char| !is_word(c))
            .map_or(line.len(), |i| col + i);
        let word = &line[start..end];
        if word.is_empty() {
            return None;
        }

        if let Some(parts) = manifest::header_of(line) {
            let upto = parts
                .iter()
                .position(|p| p == word)
                .map_or(parts.len(), |i| i + 1);
            let joined = parts[..upto].join(".");
            let d =
                docs::find(docs::SECTIONS, &joined).or_else(|| docs::find(docs::SECTIONS, word))?;
            return Some(docs::markdown(d));
        }

        let lines: Vec<&str> = text.lines().collect();
        let (section, _) = manifest::section_at(&lines, line_no);
        let table = match section {
            Section::Package => docs::PACKAGE_KEYS,
            Section::Other(p) if p == ["workspace", "package"] => docs::PACKAGE_KEYS,
            Section::DepEntry(..) => docs::DEP_KEYS,
            // Inside an inline table: `foo = { version = "1", features = [] }`.
            Section::Deps(_) if manifest::leading_key(line) != Some(word) => docs::DEP_KEYS,
            _ => return None,
        };
        docs::find(table, word).map(docs::markdown)
    }
}

/// Where a dependency comes from: its requirement, path or git URL.
fn describe_source(d: &Dep, md: bool) -> String {
    let code = |s: &str| if md { format!("`{s}`") } else { s.to_owned() };
    match (&d.req, &d.path, &d.git) {
        (Some(r), _, _) => code(r),
        (None, Some(p), _) => format!("path {}", code(p)),
        (None, None, Some(g)) => format!("git {}", code(g)),
        _ => code("*"),
    }
}

fn version_summary(info: &CrateInfo, req: &str) -> String {
    let mut md = String::new();
    match info.status(req) {
        Status::UpToDate { matching } => md.push_str(&format!("✓ **{matching}** — up to date\n\n")),
        Status::Outdated { matching, latest } => md.push_str(&format!(
            "Resolves to **{matching}** · latest is **{latest}**\n\nSuggested requirement: `\"{}\"`\n\n",
            bump_req(req, &latest)
        )),
        Status::NoMatch { latest } => md.push_str(&format!(
            "✗ No published version matches `{req}`{}\n\n",
            latest.map(|l| format!(" (latest {l})")).unwrap_or_default()
        )),
        Status::InvalidReq(e) => md.push_str(&format!("✗ Invalid requirement: {e}\n\n")),
    }
    let recent: Vec<String> = info
        .versions
        .iter()
        .filter(|v| !v.yanked)
        .take(6)
        .map(|v| format!("`{}`", v.version))
        .collect();
    if !recent.is_empty() {
        md.push_str(&format!("Recent: {}\n\n", recent.join(", ")));
    }
    md
}

/// New requirement string for `latest`, keeping the operator and the
/// precision of the old one: `"1.40"` -> `"2.1"`, `"~0.3.1"` -> `"~0.4.2"`.
pub fn bump_req(old: &str, latest: &Version) -> String {
    let old = old.trim();
    let op_len = old.find(|c: char| c.is_ascii_digit()).unwrap_or(0);
    let (op, rest) = old.split_at(op_len);
    if !latest.pre.is_empty() || rest.contains(',') || rest.contains('*') {
        return format!("{op}{latest}");
    }
    let precision = rest.split('-').next().unwrap_or("").split('.').count();
    let v = match precision {
        1 => format!("{}", latest.major),
        2 => format!("{}.{}", latest.major, latest.minor),
        _ => format!("{}.{}.{}", latest.major, latest.minor, latest.patch),
    };
    // `"0"` -> `"0"` would not help when the update is 0.x -> 0.y.
    let v = if latest.major == 0 && precision == 1 {
        format!("0.{}", latest.minor)
    } else {
        v
    };
    format!("{op}{v}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bump() {
        let v = |s| Version::parse(s).unwrap();
        assert_eq!(bump_req("1.40", &v("2.1.3")), "2.1");
        assert_eq!(bump_req("1", &v("2.1.3")), "2");
        assert_eq!(bump_req("~0.3.1", &v("0.4.2")), "~0.4.2");
        assert_eq!(bump_req("=1.2.3", &v("1.3.0")), "=1.3.0");
        assert_eq!(bump_req("0", &v("0.4.2")), "0.4");
    }
}
