//! Workspace membership: diagnostics and code actions.

use std::collections::HashMap;
use std::path::Path;

use tower_lsp_server::ls_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Diagnostic, DiagnosticSeverity, Range,
    TextEdit, Uri, WorkspaceEdit,
};

use crate::analysis::{File, Snapshot};
use crate::manifest::{self, Dep, DepKind, StrArray};
use crate::text::Encoding;
use crate::workspace::{self, MemberStatus};

/// This file's path relative to the workspace root, if it is a member
/// manifest that cargo would not consider part of the workspace.
fn unlisted(snap: &Snapshot) -> Option<(&File, String)> {
    let root = snap.root.as_ref()?;
    let members = snap.members.as_ref()?;
    snap.file.manifest.package_name.as_ref()?;
    let dir = snap.file.dir()?;
    if members.status(dir) != MemberStatus::NotListed {
        return None;
    }
    Some((root, workspace::relative(root.dir()?, dir)?))
}

pub fn diagnostics(snap: &Snapshot) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let diag = |range, severity, message: String| Diagnostic {
        range,
        severity: Some(severity),
        source: Some("cargo-ws-lsp".into()),
        message,
        ..Default::default()
    };

    if let Some((root, rel)) = unlisted(snap) {
        let line = snap.file.header_line(&["package"]).unwrap_or(0);
        let range = line_range(&snap.file, line, snap.enc);
        let root_path = root
            .path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        out.push(diag(
            range,
            DiagnosticSeverity::ERROR,
            format!(
                "`{rel}` is inside the workspace at `{root_path}` but is not in its `members` \
                 (cargo will refuse to build it). Add it to `members`, or to `exclude` to keep it \
                 out of the workspace."
            ),
        ));
    }

    // In the root: `members` entries that match nothing.
    if snap.file.manifest.is_workspace
        && let (Some(members), Some(array)) = (&snap.members, &snap.file.manifest.workspace_members)
    {
        for &i in &members.dangling {
            let (entry, span) = &array.items[i];
            if let Some(span) = span {
                out.push(diag(
                    snap.file.range(span.clone(), snap.enc),
                    DiagnosticSeverity::WARNING,
                    format!("`{entry}` does not match any directory containing a Cargo.toml"),
                ));
            }
        }
    }
    out
}

pub fn code_actions(snap: &Snapshot) -> Vec<CodeActionOrCommand> {
    let Some((root, rel)) = unlisted(snap) else {
        return vec![];
    };
    let Some(uri) = &root.uri else {
        return vec![];
    };
    let mut actions = Vec::new();
    for (key, array, preferred) in [
        ("members", root.manifest.workspace_members.as_ref(), true),
        ("exclude", root.manifest.workspace_exclude.as_ref(), false),
    ] {
        let entry = workspace::styled_entry(root.manifest.workspace_members.as_ref(), &rel);
        let Some(edit) = append_to_array(root, array, key, &entry, snap.enc) else {
            continue;
        };
        actions.push(CodeActionOrCommand::CodeAction(CodeAction {
            title: format!("Add `{entry}` to workspace `{key}`"),
            kind: Some(CodeActionKind::QUICKFIX),
            edit: Some(WorkspaceEdit {
                changes: Some(HashMap::from([(uri.clone(), vec![edit])])),
                ..Default::default()
            }),
            is_preferred: Some(preferred),
            ..Default::default()
        }));
    }
    actions
}

/// In the root, on a `[workspace.dependencies]` entry: "Add `tokio` to
/// `depot`" for every member whose `[dependencies]` doesn't have it yet.
/// `read` returns a manifest's text, open buffers first.
pub fn add_to_member_actions(
    snap: &Snapshot,
    range: Range,
    read: impl Fn(&Path) -> Option<String>,
) -> Vec<CodeActionOrCommand> {
    let file = &snap.file;
    let (Some(members), Some(root_dir)) = (&snap.members, file.dir()) else {
        return vec![];
    };
    if !file.manifest.is_workspace {
        return vec![];
    }
    let deps: Vec<&Dep> = file
        .manifest
        .workspace_deps()
        .filter(|d| {
            d.key_span.as_ref().is_some_and(|s| {
                let line = file.index.line_of(s.start) as u32;
                range.start.line <= line && line <= range.end.line
            })
        })
        .collect();
    if deps.is_empty() {
        return vec![];
    }

    // Member manifests, sorted by package name. The root package (if any)
    // is this very file.
    let root_canonical = root_dir.canonicalize().unwrap_or(root_dir.to_path_buf());
    let mut targets: Vec<(String, File)> = members
        .dirs
        .iter()
        .filter_map(|dir| {
            let member = if *dir == root_canonical {
                File::new(file.uri.clone(), file.path.clone(), file.text.clone())
            } else {
                let path = dir.join("Cargo.toml");
                let text = read(&path)?;
                File::new(Uri::from_file_path(&path), Some(path), text.into())
            };
            let name = member
                .manifest
                .package_name
                .clone()
                .or_else(|| Some(dir.file_name()?.to_string_lossy().into_owned()))?;
            Some((name, member))
        })
        .collect();
    targets.sort_by(|a, b| a.0.cmp(&b.0));

    let mut actions = Vec::new();
    for dep in deps {
        let entry = if snap.config.inline_workspace_deps {
            format!("{} = {{ workspace = true }}", dep.key)
        } else {
            format!("{}.workspace = true", dep.key)
        };
        for (name, member) in &targets {
            let has_it = member
                .manifest
                .deps
                .iter()
                .any(|d| d.kind == DepKind::Normal && d.key == dep.key);
            let Some(uri) = member.uri.clone().filter(|_| !has_it) else {
                continue;
            };
            let edit = insert_dependency(member, &entry, snap.enc);
            actions.push(CodeActionOrCommand::CodeAction(CodeAction {
                title: format!("Add `{}` to `{name}`", dep.key),
                kind: Some(CodeActionKind::REFACTOR),
                edit: Some(WorkspaceEdit {
                    changes: Some(HashMap::from([(uri, vec![edit])])),
                    ..Default::default()
                }),
                ..Default::default()
            }));
        }
    }
    actions
}

/// An edit adding `entry` as the last line of the `[dependencies]` table,
/// creating the table at the end of the file if there is none.
pub fn insert_dependency(file: &File, entry: &str, enc: Encoding) -> TextEdit {
    let text = &*file.text;
    let lines: Vec<&str> = text.lines().collect();
    let insert = |at: usize, new_text: String| TextEdit {
        range: file.range(at..at, enc),
        new_text,
    };
    let Some(header) = file.header_line(&["dependencies"]) else {
        // One blank line before the new table.
        let sep = if text.is_empty() || text.ends_with("\n\n") {
            ""
        } else if text.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        return insert(text.len(), format!("{sep}[dependencies]\n{entry}\n"));
    };
    // The last non-blank line before the next header.
    let last = (header + 1..lines.len())
        .take_while(|&l| manifest::header_of(lines[l]).is_none())
        .filter(|&l| !lines[l].trim().is_empty())
        .last()
        .unwrap_or(header);
    insert(file.index.line_end(text, last), format!("\n{entry}"))
}

fn line_range(file: &File, line: usize, enc: Encoding) -> Range {
    let start = file.index.line_start(line);
    let end = file.index.line_end(&file.text, line);
    file.range(start..end, enc)
}

/// An edit appending `"value"` to the `[workspace]` array `key`, following the
/// array's layout (one entry per line or inline, trailing comma or not).
/// Creates `key = ["value"]` under `[workspace]` if the array does not exist.
pub fn append_to_array(
    file: &File,
    array: Option<&StrArray>,
    key: &str,
    value: &str,
    enc: Encoding,
) -> Option<TextEdit> {
    let text = &*file.text;
    let quoted = format!("\"{value}\"");
    let insert = |at: usize, new_text: String| {
        Some(TextEdit {
            range: file.range(at..at, enc),
            new_text,
        })
    };

    let Some(span) = array.and_then(|a| a.span.clone()) else {
        let line = file.header_line(&["workspace"])?;
        return insert(
            file.index.line_end(text, line),
            format!("\n{key} = [{quoted}]"),
        );
    };
    let close = span.end - 1;
    let multiline = text[span].contains('\n');
    let Some(last) = array
        .and_then(|a| a.items.last())
        .and_then(|(_, s)| s.clone())
    else {
        return insert(close, quoted);
    };
    let between = &text[last.end..close];
    // A comma right after the last entry (only whitespace in between).
    let comma = between
        .find(',')
        .filter(|&i| between[..i].trim().is_empty())
        .map(|i| last.end + i + 1);

    if multiline {
        let line = file.index.line_text(text, file.index.line_of(last.start));
        let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
        match comma {
            Some(at) => insert(at, format!("\n{indent}{quoted},")),
            None => insert(last.end, format!(",\n{indent}{quoted}")),
        }
    } else {
        match comma {
            Some(at) => insert(at, format!(" {quoted}")),
            None => insert(last.end, format!(", {quoted}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn apply(text: &str, key: &str, value: &str) -> String {
        let file = File::new(None, None, Arc::from(text));
        let array = match key {
            "members" => file.manifest.workspace_members.as_ref(),
            _ => file.manifest.workspace_exclude.as_ref(),
        };
        let edit = append_to_array(&file, array, key, value, Encoding::Utf8).unwrap();
        let at = file.index.offset(text, edit.range.start, Encoding::Utf8);
        format!("{}{}{}", &text[..at], edit.new_text, &text[at..])
    }

    fn add_dep(text: &str) -> String {
        let file = File::new(None, None, Arc::from(text));
        let edit = insert_dependency(&file, "tokio.workspace = true", Encoding::Utf8);
        let at = file.index.offset(text, edit.range.start, Encoding::Utf8);
        format!("{}{}{}", &text[..at], edit.new_text, &text[at..])
    }

    #[test]
    fn inserts_dependency() {
        assert_eq!(
            add_dep(
                "[package]\nname = \"a\"\n\n[dependencies]\nserde = \"1\"\n\n[dev-dependencies]\n"
            ),
            "[package]\nname = \"a\"\n\n[dependencies]\nserde = \"1\"\ntokio.workspace = true\n\n[dev-dependencies]\n"
        );
        assert_eq!(
            add_dep("[package]\nname = \"a\"\n\n[dependencies]\n"),
            "[package]\nname = \"a\"\n\n[dependencies]\ntokio.workspace = true\n"
        );
        assert_eq!(
            add_dep("[package]\nname = \"a\"\n"),
            "[package]\nname = \"a\"\n\n[dependencies]\ntokio.workspace = true\n"
        );
    }

    #[test]
    fn appends_in_style() {
        assert_eq!(
            apply("[workspace]\nmembers = [\"a\"]\n", "members", "b"),
            "[workspace]\nmembers = [\"a\", \"b\"]\n"
        );
        assert_eq!(
            apply("[workspace]\nmembers = []\n", "members", "b"),
            "[workspace]\nmembers = [\"b\"]\n"
        );
        assert_eq!(
            apply("[workspace]\nmembers = [\n  \"a\",\n]\n", "members", "b"),
            "[workspace]\nmembers = [\n  \"a\",\n  \"b\",\n]\n"
        );
        assert_eq!(
            apply("[workspace]\nmembers = [\n    \"a\"\n]\n", "members", "b"),
            "[workspace]\nmembers = [\n    \"a\",\n    \"b\"\n]\n"
        );
        assert_eq!(
            apply("[workspace]\nresolver = \"3\"\n", "exclude", "x"),
            "[workspace]\nexclude = [\"x\"]\nresolver = \"3\"\n"
        );
    }
}
