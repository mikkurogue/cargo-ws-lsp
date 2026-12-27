# cargo-ws-lsp

A language server for `Cargo.toml`, built for Cargo workspaces.

## Features

### Version hints

Inlay hints after each dependency: `✓ 1.55.0`, `0.7.3 ⇡ 0.10.5`, `✗ not on crates.io`.
A member's inherited deps show the workspace entry too: `workspace 1.20 · ✓ 1.55.0`.
Version data comes from the crates.io sparse index, cached for 15 minutes.

### Completion

- **Workspace deps** in a member: `tok` → `tokio.workspace = true`.
- **Inheritable `[package]` keys**: `edition.workspace = true`.
- **Versions** and **features**, with features marked as default or optional-dep.
- **Git refs**: inside `branch = "|"`, `tag = "|"` or `rev = "|"` of a git dependency,
  the remote's branches and tags:

  ```toml
  mylib = { git = "https://github.com/me/mylib", branch = "|" }
  #                                               main, feature-x, ...
  ```

  `main`/`master` come first, then other branches, then tags with the newest version
  first. For `rev`, picking a branch or tag inserts its full commit hash. Refs are
  listed with `git ls-remote`, so private repos work with whatever credentials git
  already has; it never prompts. Results are cached for 15 minutes.
- Section headers, and paths in `[workspace]` `members`.

### Workspace dependency hygiene

Checks how `[workspace.dependencies]` is actually used. In the root, on each entry:

| Diagnostic | Fix |
| --- | --- |
| `serde` is not used by any member | Remove the entry |
| No member inherits `tokio`; it is declared directly in `app` | |
| `tokio` is declared directly in `app` instead of inherited | |
| Every member using `clap` (`app`, `cli`) enables `derive`; it could go in the workspace entry | |

The last one only shows up when two or more members inherit the dependency.

In a member, a dependency that's also in `[workspace.dependencies]` gets a warning,
with an "Inherit `tokio` from the workspace" fix that keeps its `features` and
`optional`:

```toml
tokio = { version = "1.40", features = ["full"] }
# becomes
tokio = { workspace = true, features = ["full"] }
```

The fixes only apply to entries written on one line.

### Workspace membership

Uses cargo's rules (`members` globs, `exclude`, path dependencies):

- A crate inside the workspace that isn't a member gets an error, with fixes to add
  it to `members` or `exclude`.
- `members` entries that match no crate get a warning.

### Feature checks

A feature the resolved version doesn't define gets a warning, with a "did you mean
`derive`?" fix.

### Code actions

- Update an outdated requirement, one dependency or all of them.
- On a `[workspace.dependencies]` entry: "Add `tokio` to `<member>`", once per member
  that doesn't have it yet. A member that isn't open in the editor is written to
  disk directly, so there's no buffer to save. An open one gets a normal edit, so
  unsaved changes are never overwritten.

### Hover

Versions and links for a dependency, docs for manifest keys.

## Install

As always, do not just run any random script you see online: read it and check that
it does what you expect.

The installers download the release archive for your platform and check it against
its published SHA-256 before installing anything.

**Linux and macOS** (x86_64 and arm64), installs to `~/.local/bin`:

```sh
curl -fsSL https://raw.githubusercontent.com/mikkurogue/cargo-ws-lsp/master/install.sh | sh

# a specific version or directory
curl -fsSL .../install.sh | sh -s -- --version 0.2.0 --dir /usr/local/bin
```

**Windows** (x86_64; ARM runs it emulated), in PowerShell. Installs to
`%LOCALAPPDATA%\cargo-ws-lsp\bin` and adds that to your user `PATH`:

```powershell
irm https://raw.githubusercontent.com/mikkurogue/cargo-ws-lsp/master/install.ps1 | iex

# a specific version or directory; -NoPath leaves PATH alone
& ([scriptblock]::Create((irm .../install.ps1))) -Version 0.2.0 -Dir C:\tools -NoPath
```

Both read the same settings from the environment: `CARGO_WS_LSP_VERSION` and
`CARGO_WS_LSP_DIR`.

**From source:** `cargo install --path .`

## Neovim (0.11+)

```lua
vim.lsp.config('cargo_ws_lsp', {
  cmd = { 'cargo-ws-lsp' },
  filetypes = { 'toml' },
  root_dir = function(bufnr, on_dir) -- Cargo.toml only
    local name = vim.api.nvim_buf_get_name(bufnr)
    if vim.fs.basename(name) == 'Cargo.toml' then on_dir(vim.fs.dirname(name)) end
  end,
  on_attach = function(_, bufnr) -- inlay hints are off by default
    vim.lsp.inlay_hint.enable(true, { bufnr = bufnr })
  end,
  init_options = { showUpToDate = true, workspaceDependencyStyle = 'dotted' },
})
vim.lsp.enable('cargo_ws_lsp')
```

Completion works with nvim-cmp (`cmp-nvim-lsp`) and blink.cmp without extra setup.
It runs fine next to taplo, which handles formatting and syntax errors.

| Option | Default | |
| --- | --- | --- |
| `showUpToDate` | `true` | Show `✓` hints for deps on the latest release |
| `workspaceDependencyStyle` | `"dotted"` | `"inline"` inserts `tokio = { workspace = true }` |

Options can also be sent at runtime with `workspace/didChangeConfiguration`, under
a `cargo-ws-lsp` key.

## Limitations

- Only crates.io is queried for versions. `git` and alternate-registry deps get no
  version hints, though git deps do get ref completion.
- Git ref completion needs `git` on your `PATH`.
- Versions are what the requirement resolves to, not what `Cargo.lock` has.
- Membership and hygiene are rechecked when you edit a manifest. Changes made outside
  the editor (a new crate, a `git checkout`) show up after your next edit.
