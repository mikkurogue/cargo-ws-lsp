//! Built-in documentation for Cargo.toml keys (hover + completion).

pub struct KeyDoc {
    pub key: &'static str,
    pub doc: &'static str,
    /// Anchor on https://doc.rust-lang.org/cargo/reference/manifest.html
    pub anchor: &'static str,
    /// Can be `key.workspace = true` (inherited from `[workspace.package]`).
    pub inheritable: bool,
}

const fn k(
    key: &'static str,
    doc: &'static str,
    anchor: &'static str,
    inheritable: bool,
) -> KeyDoc {
    KeyDoc {
        key,
        doc,
        anchor,
        inheritable,
    }
}

pub const PACKAGE_KEYS: &[KeyDoc] = &[
    k(
        "name",
        "The name of the package. Used as the crate name on crates.io and the default name of the library target.",
        "the-name-field",
        false,
    ),
    k(
        "version",
        "The version of the package, in SemVer form (`MAJOR.MINOR.PATCH`). Defaults to `0.0.0` and is required to publish.",
        "the-version-field",
        true,
    ),
    k(
        "authors",
        "The authors of the package (deprecated for new crates).",
        "the-authors-field",
        true,
    ),
    k(
        "edition",
        "The Rust edition to compile with: `2015`, `2018`, `2021` or `2024`.",
        "the-edition-field",
        true,
    ),
    k(
        "rust-version",
        "The minimum supported Rust version (MSRV), e.g. `\"1.80\"`.",
        "the-rust-version-field",
        true,
    ),
    k(
        "description",
        "A short blurb about the package, shown on crates.io. Required to publish.",
        "the-description-field",
        true,
    ),
    k(
        "documentation",
        "URL of the crate's documentation. Defaults to docs.rs.",
        "the-documentation-field",
        true,
    ),
    k(
        "readme",
        "Path to the README file, or `false` to disable.",
        "the-readme-field",
        true,
    ),
    k(
        "homepage",
        "URL of the package's homepage.",
        "the-homepage-field",
        true,
    ),
    k(
        "repository",
        "URL of the package's source repository.",
        "the-repository-field",
        true,
    ),
    k(
        "license",
        "SPDX 2.3 license expression, e.g. `\"MIT OR Apache-2.0\"`.",
        "the-license-and-license-file-fields",
        true,
    ),
    k(
        "license-file",
        "Path to a file with a non-standard license.",
        "the-license-and-license-file-fields",
        true,
    ),
    k(
        "keywords",
        "Up to five keywords for crates.io search.",
        "the-keywords-field",
        true,
    ),
    k(
        "categories",
        "Up to five crates.io category slugs.",
        "the-categories-field",
        true,
    ),
    k(
        "workspace",
        "Path to the workspace root, if it cannot be found by walking up the directory tree.",
        "the-workspace-field",
        false,
    ),
    k(
        "build",
        "Path to the build script (default `build.rs`), or `false` to disable auto-detection.",
        "the-build-field",
        false,
    ),
    k(
        "links",
        "Name of a native library this package links to. Only one package in the graph may link a given library.",
        "the-links-field",
        false,
    ),
    k(
        "exclude",
        "Glob patterns of files to exclude when packaging.",
        "the-exclude-and-include-fields",
        true,
    ),
    k(
        "include",
        "Glob patterns of files to include when packaging (overrides `exclude`).",
        "the-exclude-and-include-fields",
        true,
    ),
    k(
        "publish",
        "`false` to prevent publishing, or a list of registries it may be published to.",
        "the-publish-field",
        true,
    ),
    k(
        "metadata",
        "Extra configuration for external tools; ignored by cargo.",
        "the-metadata-table",
        false,
    ),
    k(
        "default-run",
        "The binary target `cargo run` picks by default.",
        "the-default-run-field",
        false,
    ),
    k(
        "autolib",
        "Disable automatic library target discovery.",
        "target-auto-discovery",
        false,
    ),
    k(
        "autobins",
        "Disable automatic binary target discovery.",
        "target-auto-discovery",
        false,
    ),
    k(
        "autoexamples",
        "Disable automatic example target discovery.",
        "target-auto-discovery",
        false,
    ),
    k(
        "autotests",
        "Disable automatic test target discovery.",
        "target-auto-discovery",
        false,
    ),
    k(
        "autobenches",
        "Disable automatic benchmark target discovery.",
        "target-auto-discovery",
        false,
    ),
    k(
        "resolver",
        "The dependency resolver version: `\"1\"`, `\"2\"` or `\"3\"`.",
        "the-resolver-field",
        false,
    ),
];

pub const DEP_KEYS: &[KeyDoc] = &[
    k(
        "version",
        "SemVer requirement, e.g. `\"1.2\"` (= `^1.2`), `\"~1.2.3\"`, `\"=1.2.3\"`.",
        "specifying-dependencies",
        false,
    ),
    k(
        "features",
        "Features of the dependency to enable.",
        "specifying-dependencies",
        false,
    ),
    k(
        "default-features",
        "Set to `false` to disable the dependency's default features.",
        "specifying-dependencies",
        false,
    ),
    k(
        "optional",
        "Make the dependency optional; it becomes an implicit feature.",
        "specifying-dependencies",
        false,
    ),
    k(
        "workspace",
        "`true` to inherit this dependency from `[workspace.dependencies]`.",
        "specifying-dependencies",
        false,
    ),
    k(
        "path",
        "Path to a local crate.",
        "specifying-dependencies",
        false,
    ),
    k(
        "git",
        "URL of a git repository.",
        "specifying-dependencies",
        false,
    ),
    k(
        "branch",
        "Git branch to use.",
        "specifying-dependencies",
        false,
    ),
    k("tag", "Git tag to use.", "specifying-dependencies", false),
    k(
        "rev",
        "Git revision (commit hash or ref) to use.",
        "specifying-dependencies",
        false,
    ),
    k(
        "package",
        "The real crate name, when the dependency is renamed.",
        "specifying-dependencies",
        false,
    ),
    k(
        "registry",
        "Name of an alternate registry (from `.cargo/config.toml`).",
        "specifying-dependencies",
        false,
    ),
];

pub const SECTIONS: &[KeyDoc] = &[
    k(
        "package",
        "Defines a package.",
        "the-package-section",
        false,
    ),
    k(
        "dependencies",
        "Package library dependencies.",
        "the-dependencies-section",
        false,
    ),
    k(
        "dev-dependencies",
        "Dependencies for examples, tests, and benchmarks.",
        "the-dev-dependencies-section",
        false,
    ),
    k(
        "build-dependencies",
        "Dependencies for build scripts.",
        "the-build-dependencies-section",
        false,
    ),
    k(
        "target",
        "Platform-specific dependencies, e.g. `[target.'cfg(unix)'.dependencies]`.",
        "the-target-section",
        false,
    ),
    k(
        "features",
        "Conditional compilation features.",
        "the-features-section",
        false,
    ),
    k("lib", "Library target settings.", "the-lib-section", false),
    k("bin", "Binary target settings.", "the-bin-section", false),
    k(
        "example",
        "Example target settings.",
        "the-example-section",
        false,
    ),
    k("test", "Test target settings.", "the-test-section", false),
    k(
        "bench",
        "Benchmark target settings.",
        "the-bench-section",
        false,
    ),
    k(
        "lints",
        "Configure linters for this package. `workspace = true` inherits `[workspace.lints]`.",
        "the-lints-section",
        false,
    ),
    k(
        "badges",
        "Badges to display on a registry.",
        "the-badges-section",
        false,
    ),
    k(
        "patch",
        "Override dependencies.",
        "the-patch-section",
        false,
    ),
    k(
        "replace",
        "Override dependencies (deprecated).",
        "the-replace-section",
        false,
    ),
    k(
        "profile",
        "Compiler settings and optimizations.",
        "the-profile-sections",
        false,
    ),
    k(
        "workspace",
        "The workspace definition.",
        "the-workspace-section",
        false,
    ),
    k(
        "workspace.package",
        "Keys members can inherit with `key.workspace = true`.",
        "the-package-table",
        false,
    ),
    k(
        "workspace.dependencies",
        "Dependencies members can inherit with `name.workspace = true`.",
        "the-dependencies-table",
        false,
    ),
    k(
        "workspace.lints",
        "Lints members can inherit with `[lints] workspace = true`.",
        "the-lints-table",
        false,
    ),
    k(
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
