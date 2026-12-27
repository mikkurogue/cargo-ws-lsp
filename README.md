# cargo-ws-lsp

A language server for `Cargo.toml`, built for Cargo workspaces.

## Features

- **Version hints** as inlay hints: `✓ 1.55.0`, `0.7.3 ⇡ 0.10.5`, `✗ not on crates.io`.
  Inherited deps show the workspace entry: `workspace 1.20 · ✓ 1.55.0`.
- **Completion**
  - Workspace deps in a member (`tok` → `tokio.workspace = true`).
  - Inheritable `[package]` keys (`edition.workspace = true`).
  - Versions.
  - Features, marked as default or optional-dep.
  - Section headers, and paths in `members`.
- **Feature checks**: a feature the resolved version doesn't define gets a warning,
  with a "did you mean `derive`?" quick fix.
- **Workspace membership**, using cargo's rules:
  - A crate inside the workspace that isn't a member gets an error, with fixes to
    add it to `members` or `exclude`.
  - `members` entries that match no crate get a warning.
- **Code actions**
  - Update an outdated requirement, one dep or all of them.
  - On a `[workspace.dependencies]` entry: "Add `tokio` to `<member>`", once per
    member that doesn't have it.
- **Hover**: versions and links for a dependency, docs for manifest keys.

Version data comes from the crates.io sparse index, cached for 15 minutes.

## Install

As always, do not just run any random shell script you see online, please read and validate that this does what you expect.

```sh
curl -fsSL https://raw.githubusercontent.com/mikkurogue/cargo-ws-lsp/master/install.sh | sh
```

The script installs to `~/.local/bin` (Linux and macOS, x86_64 and arm64), after
checking the download against its published SHA-256. It takes two options:

```sh
curl -fsSL .../install.sh | sh -s -- --version 0.1.0 --dir /usr/local/bin
```

From source: `cargo install --path .`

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

## Development

`cargo test` runs the tests. Code layout:

## Limitations

- Only crates.io is queried. `git` and alternate-registry deps get no version hints.
- Versions are what the requirement resolves to, not what `Cargo.lock` has.
- Membership is rechecked on edits, so a crate created on disk shows up after the next one.
