//! Completion. Works line-by-line on the raw text, because while typing the
//! document is usually not valid TOML.

use std::sync::Arc;

use tower_lsp_server::ls_types::{
    CompletionItem, CompletionItemKind, CompletionItemLabelDetails, CompletionTextEdit,
    Documentation, MarkupContent, MarkupKind, Position, TextEdit,
};

use crate::analysis::Snapshot;
use crate::docs;
use crate::git::{GitRemotes, RefKind};
use crate::manifest::{self, DepKind, Manifest, Section};
use crate::registry::{Lookup, Registry};
use crate::workspace::{self, MemberStatus};

enum Ctx {
    /// `[dep|`
    Sections,
    /// A new key in a dependency table of a workspace member.
    WorkspaceDeps {
        rest_of_line_empty: bool,
    },
    PackageKeys,
    DepKeys,
    Versions {
        krate: String,
    },
    Features {
        krate: String,
    },
    /// `branch = "|"`, `tag = "|"` or `rev = "|"` of a git dependency. `url`
    /// is the `git` value when it is on the same line.
    GitRefs {
        field: String,
        krate: String,
        url: Option<String>,
    },
    /// A path in `[workspace]` `members` / `exclude` / `default-members`.
    MemberPaths {
        key: String,
    },
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_'
}

pub async fn complete(
    snap: &Snapshot,
    registry: &Arc<Registry>,
    git: &GitRemotes,
    pos: Position,
) -> Vec<CompletionItem> {
    let file = &snap.file;
    let text = &*file.text;
    let offset = file.index.offset(text, pos, snap.enc);
    let line_no = file.index.line_of(offset);
    let line_start = file.index.line_start(line_no);
    let line = file.index.line_text(text, line_no);
    let before = &text[line_start..offset];
    let after = &line[(offset - line_start).min(line.len())..];

    let lines: Vec<&str> = text.lines().collect();
    let (section, header) = manifest::section_at(&lines, line_no);

    // `detect` returns the replacement start relative to the line.
    let header_start = header.map_or(0, |h| file.index.line_start(h + 1));
    let detected = member_array(&section, &text[header_start.min(offset)..offset], before)
        .or_else(|| detect(&section, before, after, line));
    let Some((ctx, rel_start)) = detected else {
        return vec![];
    };
    let start = line_start + rel_start;
    let range = file.range(start..offset, snap.enc);
    let edit = |label: &str, new_text: String| {
        Some(CompletionTextEdit::Edit(TextEdit {
            range,
            new_text: if new_text.is_empty() {
                label.into()
            } else {
                new_text
            },
        }))
    };

    // Keys that already exist in this section.
    let existing: Vec<&str> = match header {
        Some(h) => lines
            .iter()
            .enumerate()
            .skip(h + 1)
            .take_while(|(_, l)| manifest::header_of(l).is_none())
            .filter(|(i, _)| *i != line_no)
            .filter_map(|(_, l)| manifest::leading_key(l))
            .collect(),
        None => vec![],
    };

    match ctx {
        Ctx::MemberPaths { key } => member_paths(snap, &key)
            .into_iter()
            .map(|(entry, package)| CompletionItem {
                label: entry.clone(),
                kind: Some(CompletionItemKind::FOLDER),
                detail: package.map(|p| format!("package `{p}`")),
                filter_text: Some(entry.clone()),
                text_edit: edit(&entry, String::new()),
                ..Default::default()
            })
            .collect(),

        Ctx::Sections => docs::SECTIONS
            .iter()
            .map(|d| CompletionItem {
                label: d.key.into(),
                kind: Some(CompletionItemKind::MODULE),
                documentation: Some(markdown(docs::markdown(d))),
                text_edit: edit(d.key, String::new()),
                ..Default::default()
            })
            .collect(),

        Ctx::WorkspaceDeps { rest_of_line_empty } => {
            let Some(root) = snap.root() else {
                return vec![];
            };
            root.manifest
                .workspace_deps()
                .filter(|d| !existing.contains(&d.key.as_str()))
                .map(|d| {
                    let insert = if !rest_of_line_empty {
                        d.key.clone()
                    } else if snap.config.inline_workspace_deps {
                        format!("{} = {{ workspace = true }}", d.key)
                    } else {
                        format!("{}.workspace = true", d.key)
                    };
                    let source = root
                        .index
                        .line_text(&root.text, root.index.line_of(d.anchor))
                        .trim()
                        .to_owned();
                    let version = d
                        .req
                        .as_deref()
                        .or(d.path.as_deref().map(|_| "path"))
                        .unwrap_or("git");
                    CompletionItem {
                        label: d.key.clone(),
                        kind: Some(CompletionItemKind::MODULE),
                        detail: Some(format!("workspace · {version}")),
                        label_details: Some(CompletionItemLabelDetails {
                            detail: Some(".workspace = true".into()),
                            description: Some(version.into()),
                        }),
                        documentation: Some(markdown(format!(
                            "```toml\n# [workspace.dependencies]\n{source}\n```"
                        ))),
                        filter_text: Some(d.key.clone()),
                        sort_text: Some(format!("0{}", d.key)),
                        text_edit: edit(&d.key, insert),
                        ..Default::default()
                    }
                })
                .collect()
        }

        Ctx::PackageKeys => {
            let inherited = snap.root().map(|r| &r.manifest.workspace_package_keys);
            let mut items = Vec::new();
            for d in docs::PACKAGE_KEYS
                .iter()
                .filter(|d| !existing.contains(&d.key))
            {
                let ws_value = inherited
                    .and_then(|keys| keys.iter().find(|(k, _)| k == d.key))
                    .filter(|_| d.inheritable);
                if let Some((_, value)) = ws_value {
                    items.push(CompletionItem {
                        label: format!("{}.workspace", d.key),
                        kind: Some(CompletionItemKind::PROPERTY),
                        detail: Some(format!("inherit from workspace: {value}")),
                        documentation: Some(markdown(docs::markdown(d))),
                        filter_text: Some(d.key.into()),
                        sort_text: Some(format!("0{}", d.key)),
                        text_edit: edit(d.key, format!("{}.workspace = true", d.key)),
                        ..Default::default()
                    });
                }
                items.push(key_item(d, edit(d.key, format!("{} = ", d.key))));
            }
            items
        }

        Ctx::DepKeys => docs::DEP_KEYS
            .iter()
            .filter(|d| {
                !before.contains(&format!("{} ", d.key)) && !before.contains(&format!("{}=", d.key))
            })
            .map(|d| key_item(d, edit(d.key, format!("{} = ", d.key))))
            .collect(),

        Ctx::GitRefs { field, krate, url } => {
            // `[dependencies.foo]` tables have `git` on another line.
            let url = url.or_else(|| {
                file.manifest
                    .deps
                    .iter()
                    .find(|dep| dep.key == krate)
                    .and_then(|dep| dep.git.clone())
            });
            let Some(url) = url else {
                return vec![];
            };
            let refs = git.refs(&url).await;
            refs.iter()
                .filter(|r| match field.as_str() {
                    "branch" => r.kind == RefKind::Branch,
                    "tag" => r.kind == RefKind::Tag,
                    _ => true,
                })
                .enumerate()
                .map(|(i, r)| {
                    let short = &r.sha[..r.sha.len().min(10)];
                    let kind = match r.kind {
                        RefKind::Branch => "branch",
                        RefKind::Tag => "tag",
                    };
                    // `rev` wants the commit; the name is what you search by.
                    let insert = if field == "rev" {
                        r.sha.clone()
                    } else {
                        r.name.clone()
                    };
                    CompletionItem {
                        label: r.name.clone(),
                        kind: Some(CompletionItemKind::REFERENCE),
                        detail: Some(format!("{kind} · {short}")),
                        label_details: Some(CompletionItemLabelDetails {
                            detail: None,
                            description: Some(format!("{kind} {short}")),
                        }),
                        filter_text: Some(if field == "rev" {
                            format!("{} {}", r.name, r.sha)
                        } else {
                            r.name.clone()
                        }),
                        sort_text: Some(format!("{i:05}")),
                        text_edit: edit(&r.name, insert),
                        ..Default::default()
                    }
                })
                .collect()
        }

        Ctx::Versions { krate } => {
            let (package, _) = resolve_crate(snap, &krate);
            let Lookup::Found(info) = registry.get(&package).await else {
                return vec![];
            };
            let latest = info.latest(false).cloned();
            info.versions
                .iter()
                .filter(|v| !v.yanked)
                .take(200)
                .enumerate()
                .map(|(i, v)| {
                    let s = v.version.to_string();
                    CompletionItem {
                        label: s.clone(),
                        kind: Some(CompletionItemKind::VALUE),
                        detail: (Some(&v.version) == latest.as_ref()).then(|| "latest".into()),
                        sort_text: Some(format!("{i:05}")),
                        filter_text: Some(s.clone()),
                        text_edit: edit(&s, String::new()),
                        preselect: Some(i == 0),
                        ..Default::default()
                    }
                })
                .collect()
        }

        Ctx::Features { krate } => {
            let (package, req) = resolve_crate(snap, &krate);
            let Lookup::Found(info) = registry.get(&package).await else {
                return vec![];
            };
            let Some(version) = info.resolve(req.as_deref()) else {
                return vec![];
            };
            let defaults = version.feature_map.get("default");
            version
                .features
                .iter()
                .filter(|f| !before.contains(&format!("\"{f}\"")))
                .map(|f| {
                    let enables = version.feature_map.get(f).cloned().unwrap_or_default();
                    let is_default = defaults.is_some_and(|d| d.contains(f));
                    // Implicit feature of an optional dependency.
                    let is_dep = enables.len() == 1 && enables[0] == format!("dep:{f}");
                    let tag = match (f.as_str(), is_default, is_dep) {
                        ("default", ..) => "default set",
                        (_, true, _) => "feature · default",
                        (_, _, true) => "optional dep",
                        _ => "feature",
                    };
                    let doc = if enables.is_empty() {
                        format!("`{package}` {} feature `{f}`", version.version)
                    } else {
                        format!(
                            "`{package}` {} feature `{f}` enables:\n\n{}",
                            version.version,
                            enables
                                .iter()
                                .map(|e| format!("- `{e}`"))
                                .collect::<Vec<_>>()
                                .join("\n")
                        )
                    };
                    CompletionItem {
                        label: f.clone(),
                        // Shown with a "setting" icon by most completion UIs.
                        kind: Some(CompletionItemKind::PROPERTY),
                        detail: Some(format!("{package} {} · {tag}", version.version)),
                        label_details: Some(CompletionItemLabelDetails {
                            detail: None,
                            description: Some(tag.into()),
                        }),
                        documentation: Some(markdown(doc)),
                        text_edit: edit(f, String::new()),
                        ..Default::default()
                    }
                })
                .collect()
        }
    }
}

fn detect(section: &Section, before: &str, after: &str, line: &str) -> Option<(Ctx, usize)> {
    let word_start = before.rfind(|c: char| !is_word(c)).map_or(0, |i| i + 1);

    let trimmed = before.trim_start();
    if trimmed.starts_with('[') {
        let start = before
            .rfind(|c: char| !(is_word(c) || c == '.'))
            .map_or(0, |i| i + 1);
        return Some((Ctx::Sections, start));
    }

    let in_deps = matches!(section, Section::Deps(_) | Section::DepEntry(..));

    // Inside a string?
    if before.matches('"').count() % 2 == 1 {
        if !in_deps {
            return None;
        }
        let q = before.rfind('"')?;
        let pre = before[..q].trim_end();
        let start = q + 1;

        if let Some(i) = pre.rfind("features") {
            let rest = pre[i + "features".len()..].trim_start();
            if let Some(rest) = rest.strip_prefix('=')
                && rest.trim_start().starts_with('[')
                && !rest.contains(']')
            {
                let krate = crate_of_line(section, line)?;
                return Some((Ctx::Features { krate }, start));
            }
        }

        let pre = pre.strip_suffix('=')?.trim_end();
        let key_start = pre.rfind(|c: char| !is_word(c)).map_or(0, |i| i + 1);
        let key = &pre[key_start..];
        if matches!(key, "branch" | "tag" | "rev") {
            let krate = crate_of_line(section, line)?;
            let ctx = Ctx::GitRefs {
                field: key.to_owned(),
                krate,
                url: git_url_in(line),
            };
            return Some((ctx, start));
        }
        let krate = if key == "version" {
            crate_of_line(section, line)?
        } else if matches!(section, Section::Deps(_)) && pre.trim_start() == key {
            // `tokio = "1.|"`
            key.to_owned()
        } else {
            return None;
        };
        return Some((Ctx::Versions { krate }, start));
    }

    let rest_of_line_empty = after.trim().is_empty();
    if trimmed.chars().all(is_word) {
        // Start of a line: a new key.
        let ctx = match section {
            Section::Deps(DepKind::Workspace) => return None,
            Section::Deps(_) => Ctx::WorkspaceDeps { rest_of_line_empty },
            Section::Package => Ctx::PackageKeys,
            Section::DepEntry(..) => Ctx::DepKeys,
            _ => return None,
        };
        return Some((ctx, word_start));
    }

    // A key inside an inline table: `tokio = { version = "1", fea|`
    let pre = before[..word_start].trim_end();
    if matches!(section, Section::Deps(_))
        && (pre.ends_with('{') || pre.ends_with(','))
        && pre.contains('{')
    {
        return Some((Ctx::DepKeys, word_start));
    }
    None
}

/// The `git = "..."` value on a line, if any.
fn git_url_in(line: &str) -> Option<String> {
    let mut from = 0;
    while let Some(found) = line[from..].find("git") {
        let at = from + found;
        from = at + "git".len();
        let starts_word = line[..at].chars().last().is_none_or(|c| !is_word(c));
        let value = line[from..]
            .trim_start()
            .strip_prefix('=')
            .map(str::trim_start)
            .and_then(|v| v.strip_prefix('"'));
        if starts_word
            && let Some(value) = value
            && let Some(end) = value.find('"')
        {
            return Some(value[..end].to_owned());
        }
    }
    None
}

/// The dependency a line belongs to.
fn crate_of_line(section: &Section, line: &str) -> Option<String> {
    match section {
        Section::DepEntry(_, name) => Some(name.clone()),
        Section::Deps(_) if line.contains('{') => manifest::leading_key(line).map(str::to_owned),
        _ => None,
    }
}

/// Registry name and version requirement for a dependency key, following
/// renames and workspace inheritance.
fn resolve_crate(snap: &Snapshot, key: &str) -> (String, Option<String>) {
    let deps = &snap.file.manifest.deps;
    if let Some(d) = deps.iter().find(|d| d.key == key)
        && let Ok((t, _)) = snap.effective(d)
    {
        return (t.package.clone(), t.req.clone());
    }
    if let Some(t) = snap.root().and_then(|r| r.manifest.workspace_dep(key)) {
        return (t.package.clone(), t.req.clone());
    }
    (key.to_owned(), None)
}

fn key_item(d: &docs::KeyDoc, text_edit: Option<CompletionTextEdit>) -> CompletionItem {
    CompletionItem {
        label: d.key.into(),
        kind: Some(CompletionItemKind::PROPERTY),
        documentation: Some(markdown(docs::markdown(d))),
        filter_text: Some(d.key.into()),
        sort_text: Some(format!("1{}", d.key)),
        text_edit,
        ..Default::default()
    }
}

fn markdown(value: String) -> Documentation {
    Documentation::MarkupContent(MarkupContent {
        kind: MarkupKind::Markdown,
        value,
    })
}

/// Inside a string in a `[workspace]` path array (possibly spanning lines)?
/// `region` is the section's text up to the cursor.
fn member_array(section: &Section, region: &str, before: &str) -> Option<(Ctx, usize)> {
    if *section != Section::Other(vec!["workspace".into()])
        || before.matches('"').count().is_multiple_of(2)
    {
        return None;
    }
    let open = region.rfind('[')?;
    if region[open..].contains(']') {
        return None;
    }
    let pre = region[..open].trim_end().strip_suffix('=')?.trim_end();
    let key = &pre[pre.rfind(|c: char| !is_word(c)).map_or(0, |i| i + 1)..];
    if !matches!(key, "members" | "exclude" | "default-members") {
        return None;
    }
    let start = before.rfind('"')? + 1;
    Some((
        Ctx::MemberPaths {
            key: key.to_owned(),
        },
        start,
    ))
}

/// Package directories under the workspace root that are not yet in `key`,
/// written like the existing entries, with their package names.
fn member_paths(snap: &Snapshot, key: &str) -> Vec<(String, Option<String>)> {
    let root = &snap.file;
    let Some(dir) = root.dir() else {
        return vec![];
    };
    let read = |p: &std::path::Path| std::fs::read_to_string(p).ok();
    let members = workspace::expand_members(dir, &root.manifest, read);
    let style = root.manifest.workspace_members.as_ref();
    workspace::package_dirs(dir)
        .into_iter()
        .filter(|rel| {
            let status = members.status(&dir.join(rel));
            match key {
                "members" => status == MemberStatus::NotListed,
                "exclude" => status != MemberStatus::Excluded,
                _ => status == MemberStatus::Member,
            }
        })
        .map(|rel| {
            let package = read(&dir.join(&rel).join("Cargo.toml"))
                .and_then(|t| Manifest::parse(&t).package_name);
            (workspace::styled_entry(style, &rel), package)
        })
        .collect()
}
