//! Built-in documentation for Cargo.toml keys (hover + completion).

pub struct KeyDoc {
    pub key: &'static str,
    pub doc: &'static str,
    /// Anchor on https://doc.rust-lang.org/cargo/reference/manifest.html
    pub anchor: &'static str,
    /// Can be `key.workspace = true` (inherited from `[workspace.package]`).
    pub inheritable: bool,
}

impl KeyDoc {
    const fn new(
        key: &'static str,
        doc: &'static str,
        anchor: &'static str,
        inheritable: bool,
    ) -> Self {
        Self {
            key,
            doc,
            anchor,
            inheritable,
        }
    }
}

pub const PACKAGE_KEYS: &[KeyDoc] = &[
    KeyDoc::new(
        "name",
        "The name of the package. Used as the crate name on crates.io and the default name of the library target.",
        "the-name-field",
        false,
    ),
    KeyDoc::new(
        "version",
        "The version of the package, in SemVer form (`MAJOR.MINOR.PATCH`). Defaults to `0.0.0` and is required to publish.",
        "the-version-field",
        true,
    ),
    KeyDoc::new(
        "authors",
        "The authors of the package (deprecated for new crates).",
        "the-authors-field",
        true,
    ),
    KeyDoc::new(
        "edition",
        "The Rust edition to compile with: `2015`, `2018`, `2021` or `2024`.",
        "the-edition-field",
        true,
    ),
    KeyDoc::new(
        "rust-version",
        "The minimum supported Rust version (MSRV), e.g. `\"1.80\"`.",
        "the-rust-version-field",
        true,
    ),
    KeyDoc::new(
        "description",
        "A short blurb about the package, shown on crates.io. Required to publish.",
        "the-description-field",
        true,
    ),
    KeyDoc::new(
        "documentation",
        "URL of the crate's documentation. Defaults to docs.rs.",
        "the-documentation-field",
        true,
    ),
    KeyDoc::new(
        "readme",
        "Path to the README file, or `false` to disable.",
        "the-readme-field",
        true,
    ),
    KeyDoc::new(
        "homepage",
        "URL of the package's homepage.",
        "the-homepage-field",
        true,
    ),
    KeyDoc::new(
        "repository",
        "URL of the package's source repository.",
        "the-repository-field",
        true,
    ),
    KeyDoc::new(
        "license",
        "SPDX 2.3 license expression, e.g. `\"MIT OR Apache-2.0\"`.",
        "the-license-and-license-file-fields",
        true,
    ),
    KeyDoc::new(
        "license-file",
        "Path to a file with a non-standard license.",
        "the-license-and-license-file-fields",
        true,
    ),
    KeyDoc::new(
        "keywords",
        "Up to five keywords for crates.io search.",
        "the-keywords-field",
        true,
    ),
    KeyDoc::new(
        "categories",
        "Up to five crates.io category slugs.",
        "the-categories-field",
        true,
    ),
    KeyDoc::new(
        "workspace",
        "Path to the workspace root, if it cannot be found by walking up the directory tree.",
        "the-workspace-field",
        false,
    ),
    KeyDoc::new(
        "build",
        "Path to the build script (default `build.rs`), or `false` to disable auto-detection.",
        "the-build-field",
        false,
    ),
    KeyDoc::new(
        "links",
        "Name of a native library this package links to. Only one package in the graph may link a given library.",
        "the-links-field",
        false,
    ),
    KeyDoc::new(
        "exclude",
        "Glob patterns of files to exclude when packaging.",
        "the-exclude-and-include-fields",
        true,
    ),
    KeyDoc::new(
        "include",
        "Glob patterns of files to include when packaging (overrides `exclude`).",
        "the-exclude-and-include-fields",
        true,
    ),
    KeyDoc::new(
        "publish",
        "`false` to prevent publishing, or a list of registries it may be published to.",
        "the-publish-field",
        true,
    ),
    KeyDoc::new(
        "metadata",
        "Extra configuration for external tools; ignored by cargo.",
        "the-metadata-table",
        false,
    ),
    KeyDoc::new(
        "default-run",
        "The binary target `cargo run` picks by default.",
        "the-default-run-field",
        false,
    ),
    KeyDoc::new(
        "autolib",
        "Disable automatic library target discovery.",
        "target-auto-discovery",
        false,
    ),
    KeyDoc::new(
        "autobins",
        "Disable automatic binary target discovery.",
        "target-auto-discovery",
        false,
    ),
    KeyDoc::new(
        "autoexamples",
        "Disable automatic example target discovery.",
        "target-auto-discovery",
        false,
    ),
    KeyDoc::new(
        "autotests",
        "Disable automatic test target discovery.",
        "target-auto-discovery",
        false,
    ),
    KeyDoc::new(
        "autobenches",
        "Disable automatic benchmark target discovery.",
        "target-auto-discovery",
        false,
    ),
    KeyDoc::new(
        "resolver",
        "The dependency resolver version: `\"1\"`, `\"2\"` or `\"3\"`.",
        "the-resolver-field",
        false,
    ),
];

pub const DEP_KEYS: &[KeyDoc] = &[
    KeyDoc::new(
        "version",
        "SemVer requirement, e.g. `\"1.2\"` (= `^1.2`), `\"~1.2.3\"`, `\"=1.2.3\"`.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new(
        "features",
        "Features of the dependency to enable.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new(
        "default-features",
        "Set to `false` to disable the dependency's default features.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new(
        "optional",
        "Make the dependency optional; it becomes an implicit feature.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new(
        "workspace",
        "`true` to inherit this dependency from `[workspace.dependencies]`.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new(
        "path",
        "Path to a local crate.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new(
        "git",
        "URL of a git repository.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new(
        "branch",
        "Git branch to use.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new("tag", "Git tag to use.", "specifying-dependencies", false),
    KeyDoc::new(
        "rev",
        "Git revision (commit hash or ref) to use.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new(
        "package",
        "The real crate name, when the dependency is renamed.",
        "specifying-dependencies",
        false,
    ),
    KeyDoc::new(
        "registry",
        "Name of an alternate registry (from `.cargo/config.toml`).",
        "specifying-dependencies",
        false,
    ),
];

pub const SECTIONS: &[KeyDoc] = &[
    KeyDoc::new(
        "package",
        "Defines a package.",
        "the-package-section",
        false,
    ),
    KeyDoc::new(
        "dependencies",
        "Package library dependencies.",
        "the-dependencies-section",
        false,
    ),
    KeyDoc::new(
        "dev-dependencies",
        "Dependencies for examples, tests, and benchmarks.",
        "the-dev-dependencies-section",
        false,
    ),
    KeyDoc::new(
        "build-dependencies",
        "Dependencies for build scripts.",
        "the-build-dependencies-section",
        false,
    ),
    KeyDoc::new(
        "target",
        "Platform-specific dependencies, e.g. `[target.'cfg(unix)'.dependencies]`.",
        "the-target-section",
        false,
    ),
    KeyDoc::new(
        "features",
        "Conditional compilation features.",
        "the-features-section",
        false,
    ),
    KeyDoc::new("lib", "Library target settings.", "the-lib-section", false),
    KeyDoc::new("bin", "Binary target settings.", "the-bin-section", false),
    KeyDoc::new(
        "example",
        "Example target settings.",
        "the-example-section",
        false,
    ),
    KeyDoc::new("test", "Test target settings.", "the-test-section", false),
    KeyDoc::new(
        "bench",
        "Benchmark target settings.",
        "the-bench-section",
        false,
    ),
    KeyDoc::new(
        "lints",
        "Configure linters for this package. `workspace = true` inherits `[workspace.lints]`.",
        "the-lints-section",
        false,
    ),
    KeyDoc::new(
        "badges",
        "Badges to display on a registry.",
        "the-badges-section",
        false,
    ),
    KeyDoc::new(
        "patch",
        "Override dependencies.",
        "the-patch-section",
        false,
    ),
    KeyDoc::new(
        "replace",
        "Override dependencies (deprecated).",
        "the-replace-section",
        false,
    ),
    KeyDoc::new(
        "profile",
        "Compiler settings and optimizations.",
        "the-profile-sections",
        false,
    ),
    KeyDoc::new(
        "workspace",
        "The workspace definition.",
        "the-workspace-section",
        false,
    ),
    KeyDoc::new(
        "workspace.package",
        "Keys members can inherit with `key.workspace = true`.",
        "the-package-table",
        false,
    ),
    KeyDoc::new(
        "workspace.dependencies",
        "Dependencies members can inherit with `name.workspace = true`.",
        "the-dependencies-table",
        false,
    ),
    KeyDoc::new(
        "workspace.lints",
        "Lints members can inherit with `[lints] workspace = true`.",
        "the-lints-table",
        false,
    ),
    KeyDoc::new(
        "workspace.metadata",
        "Extra configuration for external tools.",
        "the-metadata-table",
        false,
    ),
];

pub fn url(doc: &KeyDoc) -> String {
    let page = if doc.key.starts_with("workspace") && !doc.anchor.starts_with("the-workspace-field")
    {
        "workspaces.html"
    } else if doc.anchor == "specifying-dependencies" {
        return "https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html".into();
    } else {
        "manifest.html"
    };
    format!(
        "https://doc.rust-lang.org/cargo/reference/{page}#{}",
        doc.anchor
    )
}

pub fn markdown(doc: &KeyDoc) -> String {
    format!(
        "**`{}`**\n\n{}\n\n[Cargo reference]({})",
        doc.key,
        doc.doc,
        url(doc)
    )
}

pub fn find<'a>(table: &'a [KeyDoc], key: &str) -> Option<&'a KeyDoc> {
    table.iter().find(|d| d.key == key)
}
