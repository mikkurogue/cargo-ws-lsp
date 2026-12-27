//! Workspace membership: diagnostics and code actions.

use std::collections::HashMap;
use std::path::Path;

use tower_lsp_server::ls_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Command, Diagnostic, DiagnosticSeverity,
    Range, TextEdit, Uri, WorkspaceEdit,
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

/// The command that adds a dependency to a manifest on disk, for members that
/// are not open in the editor (so there is no unsaved buffer to deal with).
pub const ADD_DEPENDENCY: &str = "cargo-ws-lsp.addDependency";

/// Every member manifest, sorted by package name. The root package (if any)
/// is the root file itself. `read` returns a manifest's text, open buffers
/// first.
pub fn member_files(
    snap: &Snapshot,
    read: impl Fn(&Path) -> Option<String>,
) -> Vec<(String, File)> {
    let (Some(members), Some(root)) = (&snap.members, snap.root()) else {
        return vec![];
    };
    let Some(root_dir) = root.dir() else {
        return vec![];
    };
    let root_canonical = root_dir.canonicalize().unwrap_or(root_dir.to_path_buf());
    let mut files: Vec<(String, File)> = members
        .dirs
        .iter()
        .filter_map(|dir| {
            let member = if *dir == root_canonical {
                File::new(root.uri.clone(), root.path.clone(), root.text.clone())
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
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

/// In the root, on a `[workspace.dependencies]` entry: "Add `tokio` to
/// `depot`" for every member whose `[dependencies]` doesn't have it yet.
///
/// A member that is open in the editor (`is_open`) gets a normal edit, so its
/// buffer stays the source of truth. Any other member is written on disk in
/// the background, through the [`ADD_DEPENDENCY`] command.
pub fn add_to_member_actions(
    snap: &Snapshot,
    range: Range,
    read: impl Fn(&Path) -> Option<String>,
    is_open: impl Fn(&Path) -> bool,
) -> Vec<CodeActionOrCommand> {
    let file = &snap.file;
    if !file.manifest.is_workspace {
        return vec![];
    }
    let deps: Vec<&Dep> = file
        .manifest
        .workspace_deps()
        .filter(|dep| {
            dep.key_span.as_ref().is_some_and(|span| {
                let line = file.index.line_of(span.start) as u32;
                range.start.line <= line && line <= range.end.line
            })
        })
        .collect();
    if deps.is_empty() {
        return vec![];
    }
    let targets = member_files(snap, read);

    let mut actions = Vec::new();
    for dep in deps {
        let entry = inherit_entry(snap, &dep.key);
        for (name, member) in &targets {
            let has_it = member
                .manifest
                .deps
                .iter()
                .any(|existing| existing.kind == DepKind::Normal && existing.key == dep.key);
            if has_it {
                continue;
            }
            let title = format!("Add `{}` to `{name}`", dep.key);
            let in_editor = member.path.as_deref().is_none_or(&is_open);
            let action = if in_editor {
                let Some(uri) = member.uri.clone() else {
                    continue;
                };
                CodeAction {
                    title,
                    kind: Some(CodeActionKind::REFACTOR),
                    edit: Some(WorkspaceEdit {
                        changes: Some(HashMap::from([(
                            uri,
                            vec![insert_dependency(member, &entry, snap.enc)],
                        )])),
                        ..Default::default()
                    }),
                    ..Default::default()
                }
            } else {
                let Some(path) = &member.path else {
                    continue;
                };
                CodeAction {
                    title: title.clone(),
                    kind: Some(CodeActionKind::REFACTOR),
                    command: Some(Command {
                        title,
                        command: ADD_DEPENDENCY.into(),
                        arguments: Some(vec![serde_json::json!({
                            "path": path,
                            "key": dep.key,
                            "entry": entry,
                        })]),
                    }),
                    ..Default::default()
                }
            };
            actions.push(CodeActionOrCommand::CodeAction(action));
        }
    }
    actions
}

/// `tokio.workspace = true`, or the inline form if configured.
pub fn inherit_entry(snap: &Snapshot, key: &str) -> String {
    if snap.config.inline_workspace_deps {
        format!("{key} = {{ workspace = true }}")
    } else {
        format!("{key}.workspace = true")
    }
}

/// Run [`ADD_DEPENDENCY`]: add `entry` to the manifest at `path` on disk,
/// unless it already has `key` in `[dependencies]`. Returns whether the file
/// changed.
pub fn add_dependency_on_disk(path: &Path, key: &str, entry: &str) -> std::io::Result<bool> {
    let text = std::fs::read_to_string(path)?;
    let file = File::new(None, Some(path.to_path_buf()), text.into());
    let has_it = file
        .manifest
        .deps
        .iter()
        .any(|existing| existing.kind == DepKind::Normal && existing.key == key);
    if has_it {
        return Ok(false);
    }
    let (at, insert) = dependency_insertion(&file, entry);
    let mut out = file.text.to_string();
    out.insert_str(at, &insert);
    std::fs::write(path, out)?;
    Ok(true)
}

/// An edit adding `entry` as the last line of the `[dependencies]` table,
/// creating the table at the end of the file if there is none.
pub fn insert_dependency(file: &File, entry: &str, enc: Encoding) -> TextEdit {
    let (at, new_text) = dependency_insertion(file, entry);
    TextEdit {
        range: file.range(at..at, enc),
        new_text,
    }
}

/// Where and what to insert for [`insert_dependency`]: a byte offset and text.
fn dependency_insertion(file: &File, entry: &str) -> (usize, String) {
    let text = &*file.text;
    let lines: Vec<&str> = text.lines().collect();
    let Some(header) = file.header_line(&["dependencies"]) else {
        // One blank line before the new table.
        let sep = if text.is_empty() || text.ends_with("\n\n") {
            ""
        } else if text.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        return (text.len(), format!("{sep}[dependencies]\n{entry}\n"));
    };
    // The last non-blank line before the next header.
    let last = (header + 1..lines.len())
        .take_while(|&line| manifest::header_of(lines[line]).is_none())
        .filter(|&line| !lines[line].trim().is_empty())
        .last()
        .unwrap_or(header);
    (file.index.line_end(text, last), format!("\n{entry}"))
}

pub fn line_range(file: &File, line: usize, enc: Encoding) -> Range {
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
