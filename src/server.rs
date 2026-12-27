use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::RwLock;

use tower_lsp_server::jsonrpc::Result;
use tower_lsp_server::{
    Client, LanguageServer,
    ls_types::{
        CodeActionParams, CodeActionProviderCapability, CodeActionResponse, CompletionOptions,
        CompletionParams, CompletionResponse, DidChangeConfigurationParams,
        DidChangeTextDocumentParams, DidCloseTextDocumentParams, DidOpenTextDocumentParams,
        DidSaveTextDocumentParams, ExecuteCommandOptions, ExecuteCommandParams, Hover,
        HoverContents, HoverParams, HoverProviderCapability, InitializeParams, InitializeResult,
        InlayHint, InlayHintParams, LSPAny, MarkupContent, MarkupKind, MessageType, OneOf,
        PositionEncodingKind, ServerCapabilities, ServerInfo, TextDocumentSyncCapability,
        TextDocumentSyncKind, Uri,
    },
};

use crate::analysis::{Config, File, Snapshot};
use crate::completion;
use crate::features;
use crate::git::GitRemotes;
use crate::hygiene;
use crate::members;
use crate::registry::Registry;
use crate::text::Encoding;
use crate::workspace;

struct Doc {
    uri: Uri,
    path: Option<PathBuf>,
    text: Arc<str>,
}

pub struct Inner {
    client: Client,
    registry: Arc<Registry>,
    git: GitRemotes,
    docs: RwLock<HashMap<String, Doc>>,
    enc: RwLock<Encoding>,
    config: RwLock<Config>,
    refresh_support: AtomicBool,
}

pub struct Backend(Arc<Inner>);

impl Backend {
    pub fn new(client: Client, registry: Arc<Registry>) -> Self {
        Self(Arc::new(Inner {
            client,
            registry,
            git: GitRemotes::new(),
            docs: RwLock::new(HashMap::new()),
            enc: RwLock::new(Encoding::Utf16),
            config: RwLock::new(Config::default()),
            refresh_support: AtomicBool::new(false),
        }))
    }
}

fn is_manifest(uri: &Uri) -> bool {
    uri.as_str().ends_with("Cargo.toml")
}

impl Inner {
    /// A manifest's text: the open buffer if there is one, else the file.
    fn read(&self, path: &Path) -> Option<String> {
        let docs = self.docs.read();
        if let Some(d) = docs.values().find(|d| d.path.as_deref() == Some(path)) {
            return Some(d.text.to_string());
        }
        drop(docs);
        std::fs::read_to_string(path).ok()
    }

    /// Whether the manifest at `path` is open in the editor.
    fn is_open(&self, path: &Path) -> bool {
        let canonical = path.canonicalize().ok();
        self.docs.read().values().any(|doc| {
            doc.path.as_deref() == Some(path)
                || (canonical.is_some()
                    && doc.path.as_ref().and_then(|p| p.canonicalize().ok()) == canonical)
        })
    }

    fn snapshot(&self, uri: &Uri) -> Option<Snapshot> {
        let (text, path) = {
            let docs = self.docs.read();
            let d = docs.get(uri.as_str())?;
            (d.text.clone(), d.path.clone())
        };
        let file = File::new(Some(uri.clone()), path.clone(), text);
        let root = match (&path, file.manifest.is_workspace) {
            (Some(p), false) => workspace::find_root(p, &file.manifest, |p| self.read(p))
                .map(|(rp, text)| File::new(Uri::from_file_path(&rp), Some(rp), text.into()))
                // An excluded package is its own workspace, as far as cargo is concerned.
                .filter(|root| match (root.dir(), file.dir()) {
                    (Some(rd), Some(d)) => !workspace::is_excluded(rd, &root.manifest, d),
                    _ => true,
                }),
            _ => None,
        };
        Some(Snapshot {
            file,
            root,
            members: None,
            enc: *self.enc.read(),
            config: self.config.read().clone(),
        })
    }

    /// A snapshot with the workspace members expanded (reads the file system).
    fn full_snapshot(&self, uri: &Uri) -> Option<Snapshot> {
        let mut snap = self.snapshot(uri)?;
        if let Some(root) = snap.root()
            && let Some(dir) = root.dir()
        {
            snap.members = Some(workspace::expand_members(dir, &root.manifest, |p| {
                self.read(p)
            }));
        }
        Some(snap)
    }

    async fn publish(&self, uri: &Uri) {
        if let Some(snap) = self.full_snapshot(uri) {
            let mut diags = snap.diagnostics(&self.registry);
            diags.extend(members::diagnostics(&snap));
            diags.extend(features::diagnostics(&snap, &self.registry));
            diags.extend(hygiene::diagnostics(&snap, |path| self.read(path)));
            self.client
                .publish_diagnostics(uri.clone(), diags, None)
                .await;
        }
    }

    async fn refresh_all(&self) {
        let uris: Vec<Uri> = self.docs.read().values().map(|d| d.uri.clone()).collect();
        for uri in &uris {
            self.publish(uri).await;
        }
        if self.refresh_support.load(Ordering::Relaxed) {
            let _ = self.client.inlay_hint_refresh().await;
        }
    }

    /// Publish diagnostics now, fetch any missing registry data, then refresh.
    fn on_change(self: &Arc<Self>, uri: Uri) {
        let this = self.clone();
        tokio::spawn(async move {
            let Some(snap) = this.snapshot(&uri) else {
                return;
            };
            // Any edit inside a workspace can change what the root reports
            // (unused or shadowed dependencies), and a root edit changes what
            // every open member inherits.
            let in_workspace = snap.root().is_some();
            this.publish(&uri).await;
            let fetched = this.registry.ensure(snap.lookups()).await;
            if fetched || in_workspace {
                this.refresh_all().await;
            }
        });
    }
}

impl LanguageServer for Backend {
    async fn initialize(&self, params: InitializeParams) -> Result<InitializeResult> {
        let caps = &params.capabilities;
        let utf8 = caps
            .general
            .as_ref()
            .and_then(|g| g.position_encodings.as_ref())
            .is_some_and(|encs| encs.contains(&PositionEncodingKind::UTF8));
        *self.0.enc.write() = if utf8 {
            Encoding::Utf8
        } else {
            Encoding::Utf16
        };
        let refresh = caps
            .workspace
            .as_ref()
            .and_then(|w| w.inlay_hint.as_ref())
            .and_then(|h| h.refresh_support)
            .unwrap_or(false);
        self.0.refresh_support.store(refresh, Ordering::Relaxed);
        if let Some(opts) = &params.initialization_options {
            *self.0.config.write() = Config::from_json(opts);
        }

        Ok(InitializeResult {
            capabilities: ServerCapabilities {
                position_encoding: Some(if utf8 {
                    PositionEncodingKind::UTF8
                } else {
                    PositionEncodingKind::UTF16
                }),
                text_document_sync: Some(TextDocumentSyncCapability::Kind(
                    TextDocumentSyncKind::FULL,
                )),
                hover_provider: Some(HoverProviderCapability::Simple(true)),
                completion_provider: Some(CompletionOptions {
                    trigger_characters: Some(vec!["\"".into(), "[".into(), ".".into()]),
                    ..Default::default()
                }),
                inlay_hint_provider: Some(OneOf::Left(true)),
                code_action_provider: Some(CodeActionProviderCapability::Simple(true)),
                execute_command_provider: Some(ExecuteCommandOptions {
                    commands: vec![members::ADD_DEPENDENCY.into()],
                    ..Default::default()
                }),
                ..Default::default()
            },
            server_info: Some(ServerInfo {
                name: env!("CARGO_PKG_NAME").into(),
                version: Some(env!("CARGO_PKG_VERSION").into()),
            }),
            ..Default::default()
        })
    }

    async fn shutdown(&self) -> Result<()> {
        Ok(())
    }

    async fn did_change_configuration(&self, params: DidChangeConfigurationParams) {
        let settings = params
            .settings
            .get("cargo-ws-lsp")
            .unwrap_or(&params.settings);
        if settings.is_object() {
            *self.0.config.write() = Config::from_json(settings);
            self.0.refresh_all().await;
        }
    }

    async fn did_open(&self, params: DidOpenTextDocumentParams) {
        let doc = params.text_document;
        if !is_manifest(&doc.uri) {
            return;
        }
        let path = doc.uri.to_file_path().map(|p| p.into_owned());
        self.0.docs.write().insert(
            doc.uri.as_str().to_owned(),
            Doc {
                uri: doc.uri.clone(),
                path,
                text: doc.text.into(),
            },
        );
        self.0.on_change(doc.uri);
    }

    async fn did_change(&self, params: DidChangeTextDocumentParams) {
        let uri = params.text_document.uri;
        let Some(change) = params.content_changes.into_iter().last() else {
            return;
        };
        if let Some(d) = self.0.docs.write().get_mut(uri.as_str()) {
            d.text = change.text.into();
        } else {
            return;
        }
        self.0.on_change(uri);
    }

    async fn did_save(&self, params: DidSaveTextDocumentParams) {
        self.0.on_change(params.text_document.uri);
    }

    async fn did_close(&self, params: DidCloseTextDocumentParams) {
        let uri = params.text_document.uri;
        self.0.docs.write().remove(uri.as_str());
        self.0.client.publish_diagnostics(uri, vec![], None).await;
    }

    async fn inlay_hint(&self, params: InlayHintParams) -> Result<Option<Vec<InlayHint>>> {
        let Some(snap) = self.0.snapshot(&params.text_document.uri) else {
            return Ok(None);
        };
        // Re-fetch anything that expired from the cache in the background.
        let this = self.0.clone();
        let names = snap.lookups();
        tokio::spawn(async move {
            if this.registry.ensure(names).await {
                this.refresh_all().await;
            }
        });
        Ok(Some(snap.inlay_hints(&self.0.registry, params.range)))
    }

    async fn hover(&self, params: HoverParams) -> Result<Option<Hover>> {
        let pos = params.text_document_position_params;
        let Some(snap) = self.0.snapshot(&pos.text_document.uri) else {
            return Ok(None);
        };
        let offset = snap
            .file
            .index
            .offset(&snap.file.text, pos.position, snap.enc);

        let value = if let Some(dep) = snap.dep_at(offset) {
            let lookup = match snap.effective(dep) {
                Ok((t, _)) if t.is_crates_io() => Some(&self.0.registry.get(&t.package).await),
                _ => None,
            };
            snap.dep_hover(dep, lookup)
        } else if let Some(md) = snap.key_hover(offset) {
            md
        } else {
            return Ok(None);
        };
        Ok(Some(Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value,
            }),
            range: None,
        }))
    }

    async fn completion(&self, params: CompletionParams) -> Result<Option<CompletionResponse>> {
        let pos = params.text_document_position;
        let Some(snap) = self.0.snapshot(&pos.text_document.uri) else {
            return Ok(None);
        };
        let items = completion::complete(&snap, &self.0.registry, &self.0.git, pos.position).await;
        Ok(Some(CompletionResponse::Array(items)))
    }

    async fn code_action(&self, params: CodeActionParams) -> Result<Option<CodeActionResponse>> {
        let Some(snap) = self.0.full_snapshot(&params.text_document.uri) else {
            return Ok(None);
        };
        let read = |path: &Path| self.0.read(path);
        let mut actions = members::code_actions(&snap);
        actions.extend(hygiene::code_actions(&snap, params.range, read));
        actions.extend(members::add_to_member_actions(
            &snap,
            params.range,
            read,
            |path| self.0.is_open(path),
        ));
        actions.extend(features::code_actions(
            &snap,
            &self.0.registry,
            params.range,
        ));
        actions.extend(snap.code_actions(&self.0.registry, params.range));
        Ok(Some(actions))
    }

    async fn execute_command(&self, params: ExecuteCommandParams) -> Result<Option<LSPAny>> {
        if params.command != members::ADD_DEPENDENCY {
            return Ok(None);
        }
        let arg = params.arguments.first();
        let field = |name: &str| arg.and_then(|a| a.get(name)).and_then(|v| v.as_str());
        let (Some(path), Some(key), Some(entry)) = (field("path"), field("key"), field("entry"))
        else {
            return Ok(None);
        };
        let path = PathBuf::from(path);
        let (kind, message) = match members::add_dependency_on_disk(&path, key, entry) {
            Ok(true) => (
                MessageType::INFO,
                format!("Added `{key}` to {}", path.display()),
            ),
            Ok(false) => (
                MessageType::INFO,
                format!("{} already has `{key}`", path.display()),
            ),
            Err(err) => (
                MessageType::ERROR,
                format!("Could not add `{key}` to {}: {err}", path.display()),
            ),
        };
        self.0.client.show_message(kind, message).await;
        self.0.refresh_all().await;
        Ok(None)
    }
}
