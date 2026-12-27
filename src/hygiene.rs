//! Workspace dependency hygiene: how `[workspace.dependencies]` is used by the
//! members.
//!
//! In the root, on each workspace dependency:
//! - nothing uses it (unused),
//! - members declare it themselves instead of inheriting it,
//! - every member that inherits it enables the same features, which could move
//!   into the workspace entry.
//!
//! In a member: a dependency declared directly that also exists in the
//! workspace, with a fix to inherit it.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use tower_lsp_server::ls_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Diagnostic, DiagnosticSeverity, DiagnosticTag,
    Range, TextEdit, WorkspaceEdit,
};

use crate::analysis::{File, Snapshot};
use crate::manifest::{self, Dep, DepKind, Section};
use crate::members;

/// How the members use one workspace dependency.
struct Usage<'a> {
    workspace_dep: &'a Dep,
    /// Members inheriting it (`key.workspace = true`), with their entry.
    inherited: Vec<(&'a str, &'a Dep)>,
    /// Members declaring the same crate under the same key themselves.
    declared: Vec<(&'a str, &'a Dep)>,
}

/// A member's own dependency (any table, any target) that could be inherited:
/// same key and crate as a workspace dependency, but not `workspace = true`.
fn shadows(dep: &Dep, workspace_dep: &Dep) -> bool {
    dep.kind != DepKind::Workspace
        && !dep.workspace
        && dep.key == workspace_dep.key
        && dep.package == workspace_dep.package
}

fn inherits(dep: &Dep, workspace_dep: &Dep) -> bool {
    dep.kind != DepKind::Workspace && dep.workspace && dep.key == workspace_dep.key
}

fn usages<'a>(root: &'a File, member_files: &'a [(String, File)]) -> Vec<Usage<'a>> {
    root.manifest
        .workspace_deps()
        .map(|workspace_dep| {
            let mut usage = Usage {
                workspace_dep,
                inherited: Vec::new(),
                declared: Vec::new(),
            };

            for (name, member) in member_files {
                let deps = &member.manifest.deps;

                usage.inherited.extend(
                    deps.iter()
                        .filter(|dep| inherits(dep, workspace_dep))
                        .map(|dep| (name.as_str(), dep)),
                );

                usage.declared.extend(
                    deps.iter()
                        .filter(|dep| shadows(dep, workspace_dep))
                        .map(|dep| (name.as_str(), dep)),
                );
            }
            usage
        })
        .collect()
}

fn names(list: &[(&str, &Dep)]) -> String {
    let names: BTreeSet<&str> = list.iter().map(|(name, _)| *name).collect();
    names
        .into_iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Features every inheriting member enables that the workspace entry doesn't.
/// Only for two or more members: with one, the member is the right place.
fn shared_features(usage: &Usage) -> Vec<String> {
    let members: BTreeSet<&str> = usage.inherited.iter().map(|(name, _)| *name).collect();

    if members.len() < 2 {
        return vec![];
    }

    let mut common: Option<BTreeSet<&str>> = None;

    for (_, dep) in &usage.inherited {
        let features: BTreeSet<&str> = dep.features.iter().map(|(f, _)| f.as_str()).collect();

        common = Some(match common {
            None => features,
            Some(common) => common.intersection(&features).copied().collect(),
        });
    }
    let already: BTreeSet<&str> = usage
        .workspace_dep
        .features
        .iter()
        .map(|(f, _)| f.as_str())
        .collect();

    common
        .unwrap_or_default()
        .into_iter()
        .filter(|f| !already.contains(f))
        .map(str::to_owned)
        .collect()
}

fn diagnostic(range: Range, severity: DiagnosticSeverity, message: String) -> Diagnostic {
    Diagnostic {
        range,
        severity: Some(severity),
        source: Some("cargo-ws-lsp".into()),
        message,
        ..Default::default()
    }
}

/// `read` returns a manifest's text, open buffers first.
pub fn diagnostics(snap: &Snapshot, read: impl Fn(&Path) -> Option<String>) -> Vec<Diagnostic> {
    let mut out = member_diagnostics(snap);
    let file = &snap.file;

    if !file.manifest.is_workspace || snap.members.is_none() {
        return out;
    }

    let member_files = members::member_files(snap, read);

    for usage in usages(file, &member_files) {
        let Some(span) = &usage.workspace_dep.key_span else {
            continue;
        };

        let range = file.range(span.clone(), snap.enc);
        let key = &usage.workspace_dep.key;

        match (usage.inherited.is_empty(), usage.declared.is_empty()) {
            (true, true) => {
                let mut diag = diagnostic(
                    range,
                    DiagnosticSeverity::WARNING,
                    format!("`{key}` is not used by any member"),
                );
                diag.tags = Some(vec![DiagnosticTag::UNNECESSARY]);
                out.push(diag);
            }
            (true, false) => out.push(diagnostic(
                range,
                DiagnosticSeverity::WARNING,
                format!(
                    "No member inherits `{key}`; it is declared directly in {}",
                    names(&usage.declared)
                ),
            )),
            (false, false) => out.push(diagnostic(
                range,
                DiagnosticSeverity::INFORMATION,
                format!(
                    "`{key}` is declared directly in {} instead of inherited",
                    names(&usage.declared)
                ),
            )),
            (false, true) => {}
        }

        let features = shared_features(&usage);

        if !features.is_empty() {
            let list = features
                .iter()
                .map(|f| format!("`{f}`"))
                .collect::<Vec<_>>()
                .join(", ");

            out.push(diagnostic(
                range,
                DiagnosticSeverity::INFORMATION,
                format!(
                    "Every member using `{key}` ({}) enables {list}; it could go in the \
                     workspace entry",
                    names(&usage.inherited)
                ),
            ));
        }
    }

    out
}

/// In a member (or the root package): own dependencies that the workspace
/// also defines.
fn member_diagnostics(snap: &Snapshot) -> Vec<Diagnostic> {
    let Some(root) = snap.root() else {
        return vec![];
    };

    let file = &snap.file;

    file.manifest
        .deps
        .iter()
        .filter_map(|dep| {
            let workspace_dep = root.manifest.workspace_dep(&dep.key)?;

            if !shadows(dep, workspace_dep) {
                return None;
            }

            let span = dep.key_span.clone()?;

            let version = workspace_dep
                .req
                .as_deref()
                .map(|req| format!(" (`{req}`)"))
                .unwrap_or_default();

            Some(diagnostic(
                file.range(span, snap.enc),
                DiagnosticSeverity::WARNING,
                format!(
                    "`{}` is also in `[workspace.dependencies]`{version}; inherit it with \
                     `{}.workspace = true`",
                    dep.key, dep.key
                ),
            ))
        })
        .collect()
}

/// Fixes: "Inherit `tokio` from the workspace" in a member, and "Remove
/// unused `serde`" in the root. Both only for entries on a single line.
pub fn code_actions(
    snap: &Snapshot,
    range: Range,
    read: impl Fn(&Path) -> Option<String>,
) -> Vec<CodeActionOrCommand> {
    let file = &snap.file;

    let Some(uri) = &file.uri else {
        return vec![];
    };

    let on_range = |dep: &Dep| {
        dep.key_span.as_ref().is_some_and(|span| {
            let line = file.index.line_of(span.start) as u32;
            range.start.line <= line && line <= range.end.line
        })
    };

    let action = |title: String, edit: TextEdit, preferred: bool| {
        CodeActionOrCommand::CodeAction(CodeAction {
            title,
            kind: Some(CodeActionKind::QUICKFIX),
            edit: Some(WorkspaceEdit {
                changes: Some(HashMap::from([(uri.clone(), vec![edit])])),
                ..Default::default()
            }),
            is_preferred: Some(preferred),
            ..Default::default()
        })
    };

    let mut actions = Vec::new();

    if let Some(root) = snap.root() {
        for dep in file.manifest.deps.iter().filter(|dep| on_range(dep)) {
            let Some(workspace_dep) = root.manifest.workspace_dep(&dep.key) else {
                continue;
            };

            if !shadows(dep, workspace_dep) {
                continue;
            }

            let Some(line) = single_line_entry(file, dep) else {
                continue;
            };

            let edit = TextEdit {
                range: members::line_range(file, line, snap.enc),
                new_text: inherited_entry(snap, dep),
            };

            actions.push(action(
                format!("Inherit `{}` from the workspace", dep.key),
                edit,
                true,
            ));
        }
    }

    if file.manifest.is_workspace && snap.members.is_some() {
        let member_files = members::member_files(snap, read);

        for usage in usages(file, &member_files) {
            let dep = usage.workspace_dep;

            if !on_range(dep) || !usage.inherited.is_empty() || !usage.declared.is_empty() {
                continue;
            }

            let Some(line) = single_line_entry(file, dep) else {
                continue;
            };

            // The whole line, newline included.
            let start = file.index.line_start(line);
            let end = (file.index.line_end(&file.text, line) + 1).min(file.text.len());
            let edit = TextEdit {
                range: file.range(start..end, snap.enc),
                new_text: String::new(),
            };

            actions.push(action(format!("Remove unused `{}`", dep.key), edit, true));
        }
    }

    actions
}

/// Checks to see if the entry is balanced for all the {  } and [  ] pairs for a dependency entry
fn is_balanced(text: &str) -> bool {
    text.matches("{").count() == text.matches("}").count()
        && text.matches("[").count() == text.matches("]").count()
}

/// The line of `dep`, if the whole entry is on it: `tokio = "1"` or
/// `tokio = { version = "1", features = ["full"] }` in a dependency table
/// (not a `[dependencies.tokio]` table, not a multi-line inline table).
fn single_line_entry(file: &File, dep: &Dep) -> Option<usize> {
    let line = file.index.line_of(dep.key_span.as_ref()?.start);
    let text = file.index.line_text(&file.text, line);
    let lines: Vec<&str> = file.text.lines().collect();
    let (section, _) = manifest::section_at(&lines, line);
    let balanced = is_balanced(text);

    (matches!(section, Section::Deps(_))
        && manifest::leading_key(text) == Some(&dep.key)
        && balanced)
        .then_some(line)
}

/// The inheriting form of a member's own entry, keeping what may be set on
/// top of the workspace definition: `features` and `optional`.
fn inherited_entry(snap: &Snapshot, dep: &Dep) -> String {
    let mut extra = Vec::new();

    if !dep.features.is_empty() {
        let features = dep
            .features
            .iter()
            .map(|(f, _)| format!("\"{f}\""))
            .collect::<Vec<_>>()
            .join(", ");

        extra.push(format!("features = [{features}]"));
    }

    if dep.optional {
        extra.push("optional = true".into());
    }

    if extra.is_empty() {
        members::inherit_entry(snap, &dep.key)
    } else {
        format!("{} = {{ workspace = true, {} }}", dep.key, extra.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analysis::Config;
    use crate::text::Encoding;
    use crate::workspace::Members;
    use std::path::PathBuf;
    use tower_lsp_server::ls_types::Uri;

    fn file(path: &str, text: &str) -> File {
        let path = PathBuf::from(path);
        File::new(Uri::from_file_path(&path), Some(path), text.into())
    }

    fn snapshot(file: File, root: Option<File>, dirs: Vec<PathBuf>) -> Snapshot {
        Snapshot {
            file,
            root,
            members: Some(Members {
                dirs: dirs.into_iter().collect(),
                ..Default::default()
            }),
            enc: Encoding::Utf8,
            config: Config::default(),
        }
    }

    const ROOT: &str = r#"[workspace]
members = ["crates/*"]

[workspace.dependencies]
tokio = "1"
serde = "1"
anyhow = "1"
clap = "4"
"#;

    fn members_read(path: &Path) -> Option<String> {
        let text = match path.to_str()? {
            "/ws/crates/app/Cargo.toml" => {
                "[package]\nname = \"app\"\n\n[dependencies]\ntokio = { version = \"1.40\", features = [\"full\"] }\nanyhow.workspace = true\nclap = { workspace = true, features = [\"derive\", \"env\"] }\n"
            }
            "/ws/crates/cli/Cargo.toml" => {
                "[package]\nname = \"cli\"\n\n[dependencies]\nclap = { workspace = true, features = [\"derive\"] }\n"
            }
            _ => return None,
        };
        Some(text.into())
    }

    #[test]
    fn root_diagnostics() {
        let snap = snapshot(
            file("/ws/Cargo.toml", ROOT),
            None,
            vec!["/ws/crates/app".into(), "/ws/crates/cli".into()],
        );
        let messages: Vec<String> = diagnostics(&snap, members_read)
            .into_iter()
            .map(|d| d.message)
            .collect();
        assert_eq!(
            messages,
            [
                "No member inherits `tokio`; it is declared directly in `app`",
                "`serde` is not used by any member",
                "Every member using `clap` (`app`, `cli`) enables `derive`; it could go in the \
                 workspace entry",
            ]
        );

        // Remove the unused `serde` line.
        let serde_line = ROOT.lines().position(|l| l.starts_with("serde")).unwrap() as u32;
        let range = Range::new(
            tower_lsp_server::ls_types::Position::new(serde_line, 0),
            tower_lsp_server::ls_types::Position::new(serde_line, 0),
        );
        let actions = code_actions(&snap, range, members_read);
        let [CodeActionOrCommand::CodeAction(action)] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(action.title, "Remove unused `serde`");
    }

    #[test]
    fn member_inherit_fix() {
        let text = members_read(Path::new("/ws/crates/app/Cargo.toml")).unwrap();
        let snap = snapshot(
            file("/ws/crates/app/Cargo.toml", &text),
            Some(file("/ws/Cargo.toml", ROOT)),
            vec![],
        );
        let diags = diagnostics(&snap, members_read);
        assert_eq!(diags.len(), 1, "{diags:?}");
        assert!(diags[0].message.starts_with("`tokio` is also in"));

        let line = text.lines().position(|l| l.starts_with("tokio")).unwrap() as u32;
        let range = Range::new(
            tower_lsp_server::ls_types::Position::new(line, 0),
            tower_lsp_server::ls_types::Position::new(line, 0),
        );
        let actions = code_actions(&snap, range, members_read);
        let [CodeActionOrCommand::CodeAction(action)] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        let edits = action.edit.as_ref().unwrap().changes.as_ref().unwrap();
        let edit = &edits.values().next().unwrap()[0];
        assert_eq!(
            edit.new_text,
            "tokio = { workspace = true, features = [\"full\"] }"
        );
    }
}
