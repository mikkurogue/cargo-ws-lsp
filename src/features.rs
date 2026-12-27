//! Checking `features = [...]` against what the crate actually defines.

use std::collections::HashMap;
use std::ops::Range as Span;

use tower_lsp_server::ls_types::{
    CodeAction, CodeActionKind, CodeActionOrCommand, Diagnostic, DiagnosticSeverity, Range,
    TextEdit, WorkspaceEdit,
};

use crate::analysis::Snapshot;
use crate::registry::{Lookup, Registry};

pub struct Unknown {
    pub span: Span<usize>,
    pub name: String,
    pub krate: String,
    pub version: String,
    pub suggestion: Option<String>,
}

/// Features that the resolved version of each dependency does not define.
pub fn unknown(snap: &Snapshot, registry: &Registry) -> Vec<Unknown> {
    let mut out = Vec::new();
    for dep in &snap.file.manifest.deps {
        if dep.features.is_empty() {
            continue;
        }
        // For `foo = { workspace = true, features = [..] }` the version comes
        // from the workspace entry.
        let Ok((target, _)) = snap.effective(dep) else {
            continue;
        };
        if !target.is_crates_io() {
            continue;
        }
        let Some(Lookup::Found(info)) = registry.peek(&target.package) else {
            continue;
        };
        let Some(version) = info.resolve(target.req.as_deref()) else {
            continue;
        };
        for (name, span) in &dep.features {
            let Some(span) = span else { continue };
            if name == "default" || version.features.iter().any(|f| f == name) {
                continue;
            }
            out.push(Unknown {
                span: span.clone(),
                name: name.clone(),
                krate: target.package.clone(),
                version: version.version.to_string(),
                suggestion: closest(name, &version.features),
            });
        }
    }
    out
}

pub fn diagnostics(snap: &Snapshot, registry: &Registry) -> Vec<Diagnostic> {
    unknown(snap, registry)
        .into_iter()
        .map(|u| Diagnostic {
            range: snap.file.range(u.span, snap.enc),
            severity: Some(DiagnosticSeverity::WARNING),
            source: Some("cargo-ws-lsp".into()),
            message: format!(
                "`{}` {} has no feature `{}`{}",
                u.krate,
                u.version,
                u.name,
                u.suggestion
                    .map(|s| format!("; did you mean `{s}`?"))
                    .unwrap_or_default()
            ),
            ..Default::default()
        })
        .collect()
}

pub fn code_actions(
    snap: &Snapshot,
    registry: &Registry,
    range: Range,
) -> Vec<CodeActionOrCommand> {
    let Some(uri) = &snap.file.uri else {
        return vec![];
    };
    unknown(snap, registry)
        .into_iter()
        .filter_map(|u| {
            let r = snap.file.range(u.span.clone(), snap.enc);
            if r.end.line < range.start.line || r.start.line > range.end.line {
                return None;
            }
            let s = u.suggestion?;
            let edit = TextEdit {
                range: snap.file.range(u.span.start + 1..u.span.end - 1, snap.enc),
                new_text: s.clone(),
            };
            Some(CodeActionOrCommand::CodeAction(CodeAction {
                title: format!("Change feature to `{s}`"),
                kind: Some(CodeActionKind::QUICKFIX),
                edit: Some(WorkspaceEdit {
                    changes: Some(HashMap::from([(uri.clone(), vec![edit])])),
                    ..Default::default()
                }),
                is_preferred: Some(true),
                ..Default::default()
            }))
        })
        .collect()
}

/// The most similar candidate, if it is plausibly a typo.
fn closest(name: &str, candidates: &[String]) -> Option<String> {
    let lower = name.to_lowercase().replace('_', "-");
    candidates
        .iter()
        .map(|c| {
            let norm = c.to_lowercase().replace('_', "-");
            let d = if norm == lower {
                0
            } else {
                levenshtein(&lower, &norm).max(1)
            };
            (d, c)
        })
        .filter(|(d, c)| *d <= (name.len().max(c.len()) / 3).max(1))
        .min_by_key(|(d, _)| *d)
        .map(|(_, c)| c.clone())
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != *cb);
            cur.push((prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions() {
        let c: Vec<String> = ["derive", "std", "rc", "serde_derive"]
            .map(String::from)
            .into();
        assert_eq!(closest("drive", &c).as_deref(), Some("derive"));
        assert_eq!(closest("Derive", &c).as_deref(), Some("derive"));
        assert_eq!(closest("serde-derive", &c).as_deref(), Some("serde_derive"));
        assert_eq!(closest("tokio", &c), None);
    }
}
