//! Dependency-layering, dev-only testkit, and `unsafe` lint guards.
//!
//! Reads workspace members and their dependency kinds from `cargo metadata` so
//! new crates are validated automatically without a hand-rolled TOML parser.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::assert_is_empty)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Default)]
struct Deps {
    runtime: BTreeSet<String>,
    dev: BTreeSet<String>,
    build: BTreeSet<String>,
}

impl Deps {
    fn all(&self) -> impl Iterator<Item = &String> {
        self.runtime
            .iter()
            .chain(self.dev.iter())
            .chain(self.build.iter())
    }

    fn runtime_and_build(&self) -> impl Iterator<Item = &String> {
        self.runtime.iter().chain(self.build.iter())
    }
}

struct Package {
    name: String,
    manifest_path: PathBuf,
    deps: Deps,
}

/// Explicit dependency DAG:
/// - foundation: `ferrum-core`
/// - storage/assets: `ferrum-vfs`, `ferrum-assets`
/// - runtime subsystems: `ferrum-world`, `ferrum-kinematics`, `ferrum-animation`,
///   `ferrum-render`, `ferrum-audio`, `ferrum-ui`
/// - scripting/save: `ferrum-vm`, `ferrum-scripting`, `ferrum-save`
/// - entrypoints/engines: `ferrum`, `ferrum-dmusic`, `ferrum-testkit` (dev-only)
const ALLOWED_CRATE_DEPS: &[(&str, &[&str])] = &[
    ("ferrum-core", &[]),
    ("ferrum-vfs", &["ferrum-core"]),
    ("ferrum-assets", &["ferrum-core"]),
    ("ferrum-world", &["ferrum-core", "ferrum-assets"]),
    ("ferrum-kinematics", &["ferrum-core", "ferrum-assets"]),
    ("ferrum-animation", &["ferrum-core", "ferrum-assets"]),
    ("ferrum-ui", &["ferrum-core", "ferrum-assets"]),
    (
        "ferrum-render",
        &["ferrum-core", "ferrum-assets", "ferrum-world"],
    ),
    (
        "ferrum-audio",
        &["ferrum-core", "ferrum-vfs", "ferrum-dmusic"],
    ),
    ("ferrum-vm", &[]),
    (
        "ferrum-scripting",
        &[
            "ferrum-core",
            "ferrum-vfs",
            "ferrum-assets",
            "ferrum-world",
            "ferrum-kinematics",
            "ferrum-animation",
            "ferrum-render",
            "ferrum-audio",
            "ferrum-ui",
            "ferrum-vm",
        ],
    ),
    (
        "ferrum-save",
        &[
            "ferrum-core",
            "ferrum-world",
            "ferrum-vm",
            "ferrum-scripting",
        ],
    ),
    (
        "ferrum",
        &[
            "ferrum-core",
            "ferrum-vfs",
            "ferrum-assets",
            "ferrum-world",
            "ferrum-kinematics",
            "ferrum-animation",
            "ferrum-render",
            "ferrum-audio",
            "ferrum-ui",
            "ferrum-vm",
            "ferrum-scripting",
            "ferrum-save",
        ],
    ),
    (
        "ferrum-testkit",
        &[
            "ferrum-core",
            "ferrum-vfs",
            "ferrum-assets",
            "ferrum-world",
            "ferrum-kinematics",
            "ferrum-scripting",
            "ferrum-vm",
        ],
    ),
    ("ferrum-dmusic", &[]),
];

const FOUNDATION_CRATES: [&str; 3] = ["ferrum-core", "ferrum-vfs", "ferrum-assets"];

const ALLOWED_LOW_BEVY: [&str; 12] = [
    "bevy_app",
    "bevy_asset",
    "bevy_camera",
    "bevy_color",
    "bevy_ecs",
    "bevy_image",
    "bevy_math",
    "bevy_mesh",
    "bevy_reflect",
    "bevy_state",
    "bevy_time",
    "bevy_transform",
];

fn is_ferrum_dependency(name: &str) -> bool {
    name == "ferrum" || name.starts_with("ferrum-")
}

fn validate_crate(name: &str, deps: &Deps) -> Vec<String> {
    let Some((_, allowed)) = ALLOWED_CRATE_DEPS
        .iter()
        .find(|(crate_name, _)| *crate_name == name)
    else {
        return vec![format!(
            "{name}: missing dependency definition in ALLOWED_CRATE_DEPS"
        )];
    };
    let mut errors = Vec::new();
    for dep in deps.runtime_and_build() {
        if is_ferrum_dependency(dep) && !allowed.contains(&dep.as_str()) {
            errors.push(format!(
                "{name}: runtime dependency on `{dep}` breaks dependency DAG"
            ));
        }
    }
    if deps.runtime.contains("ferrum-testkit") || deps.build.contains("ferrum-testkit") {
        errors.push(format!("{name}: ferrum-testkit is dev-dependencies only"));
    }
    if FOUNDATION_CRATES.contains(&name) {
        for dep in deps.all() {
            if (dep == "bevy" || dep.starts_with("bevy_"))
                && !ALLOWED_LOW_BEVY.contains(&dep.as_str())
            {
                errors.push(format!("{name}: forbidden Bevy dependency `{dep}`"));
            }
        }
    }
    errors
}

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn workspace_packages(root: &Path) -> Vec<Package> {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
            "--locked",
        ])
        .current_dir(root)
        .output()
        .expect("cargo metadata should run");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("cargo metadata JSON should parse");
    let packages = metadata["packages"]
        .as_array()
        .expect("metadata packages array");
    let members = metadata["workspace_members"]
        .as_array()
        .expect("metadata workspace_members array");
    assert_eq!(
        packages.len(),
        members.len(),
        "every workspace member must be returned by cargo metadata"
    );

    packages
        .iter()
        .map(|package| {
            let name = package["name"].as_str().expect("package name").to_string();
            let manifest_path = PathBuf::from(
                package["manifest_path"]
                    .as_str()
                    .expect("package manifest_path"),
            );
            let mut deps = Deps::default();
            for dep in package["dependencies"]
                .as_array()
                .expect("package dependencies array")
            {
                let dep_name = dep["name"].as_str().expect("dependency name").to_string();
                match dep["kind"].as_str() {
                    None => {
                        deps.runtime.insert(dep_name);
                    }
                    Some("dev") => {
                        deps.dev.insert(dep_name);
                    }
                    Some(_) => {
                        deps.build.insert(dep_name);
                    }
                }
            }
            Package {
                name,
                manifest_path,
                deps,
            }
        })
        .collect()
}

#[test]
fn workspace_crates_respect_dependency_dag() {
    let root = workspace_root();
    let packages = workspace_packages(&root);
    let root_manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(
        root_manifest.contains("[workspace.lints.rust]")
            && root_manifest.contains("unsafe_code = \"deny\""),
        "workspace must deny `unsafe_code` by default"
    );

    let known: BTreeSet<&str> = ALLOWED_CRATE_DEPS.iter().map(|(name, _)| *name).collect();
    let actual: BTreeSet<&str> = packages
        .iter()
        .map(|package| package.name.as_str())
        .collect();
    assert_eq!(
        actual, known,
        "ALLOWED_CRATE_DEPS must cover every workspace crate exactly"
    );

    let mut errors = Vec::new();
    for package in &packages {
        let manifest = fs::read_to_string(&package.manifest_path).unwrap();
        assert!(
            manifest.contains("[lints]") && manifest.contains("workspace = true"),
            "{} must inherit [lints] workspace = true",
            package.manifest_path.display()
        );
        assert!(
            !manifest.contains("unsafe_code"),
            "{} must not override workspace `unsafe_code` lint",
            package.name
        );
        errors.extend(validate_crate(&package.name, &package.deps));
    }
    assert!(
        errors.is_empty(),
        "layering violations:\n{}",
        errors.join("\n")
    );
}

#[test]
fn forbidden_dependencies_are_rejected() {
    let deps = |runtime: &[&str], dev: &[&str]| {
        let mut parsed = Deps::default();
        parsed
            .runtime
            .extend(runtime.iter().map(|name| (*name).to_string()));
        parsed
            .dev
            .extend(dev.iter().map(|name| (*name).to_string()));
        parsed
    };
    let cases = [
        (
            "ferrum-core",
            deps(&["bevy_render"], &[]),
            "forbidden Bevy dependency `bevy_render`",
        ),
        (
            "ferrum-world",
            deps(&["ferrum-render"], &[]),
            "breaks dependency DAG",
        ),
        (
            "ferrum-vm",
            deps(&["ferrum-core"], &[]),
            "breaks dependency DAG",
        ),
        (
            "ferrum-scripting",
            deps(&["ferrum-save"], &[]),
            "breaks dependency DAG",
        ),
        (
            "ferrum-scripting",
            deps(&["ferrum-testkit"], &[]),
            "dev-dependencies only",
        ),
        (
            "ferrum-unknown",
            deps(&[], &[]),
            "missing dependency definition",
        ),
    ];
    for (name, parsed, needle) in cases {
        let errors = validate_crate(name, &parsed);
        assert!(
            errors.iter().any(|err| err.contains(needle)),
            "expected {needle:?} for {name}, got {errors:?}"
        );
    }
    assert!(
        validate_crate("ferrum-scripting", &deps(&[], &["ferrum-testkit"])).is_empty(),
        "ferrum-testkit is allowed as a dev-dependency"
    );
}

#[test]
fn zero_unsafe_in_workspace() {
    let root = workspace_root();
    let root_manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(root_manifest.contains("unsafe_code = \"deny\""));
    for package in workspace_packages(&root) {
        let manifest = fs::read_to_string(&package.manifest_path).unwrap();
        assert!(
            manifest.contains("[lints]") && manifest.contains("workspace = true"),
            "{} must inherit workspace lints",
            package.manifest_path.display()
        );
        assert!(
            !manifest.contains("unsafe_code"),
            "{} must not override workspace unsafe_code lint",
            package.name
        );
    }
}
