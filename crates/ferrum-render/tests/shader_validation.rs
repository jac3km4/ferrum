//! WESL preprocessing and Naga validation for every shader embedded by
//! `ferrum-render`.
//!
//! `bevy_shader` compiles WESL modules through the `wesl` crate before handing
//! the resulting WGSL to Naga. The unit tests elsewhere only parse the source,
//! so this integration test mirrors the runtime pipeline (including Bevy's own
//! WESL libraries and the `constants` virtual module) across representative
//! material variants.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::error::Error;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde::Deserialize;
use wesl::error::ResolveError;
use wesl::syntax::{ModulePath, PathOrigin};
use wesl::{CompileOptions, Feature, Resolver};

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const SHADER_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/shaders");

/// Constants normally injected into the virtual `constants` module by Bevy's
/// shader pipeline. Values match Bevy's default (non-WebGL) pipeline.
const CONSTANTS_SOURCE: &str = "\
const MATERIAL_BIND_GROUP = 3;
const MAX_DIRECTIONAL_LIGHTS = 10;
const MAX_CASCADES_PER_LIGHT = 4;
const MAX_RECT_LIGHTS = 8;
const PER_OBJECT_BUFFER_BATCH_SIZE = 256;
const SAMPLES_PER_SLICE_SIDE = 4;
const SCREEN_SPACE_SPECULAR_TRANSMISSION_BLUR_TAPS = 16;
const SHADOW_SAMPLES = 1;
const SLICE_COUNT = 1;
const SORTED_FRAGMENT_MAX_COUNT = 8;
const TONEMAPPING_LUT_SAMPLER_BINDING_INDEX = 19;
const TONEMAPPING_LUT_TEXTURE_BINDING_INDEX = 18;
";

#[derive(Deserialize)]
struct CargoMetadata {
    packages: Vec<MetadataPackage>,
}

#[derive(Deserialize)]
struct MetadataPackage {
    name: String,
    manifest_path: PathBuf,
}

#[derive(Clone)]
struct ShaderModules {
    modules: HashMap<ModulePath, String>,
}

impl ShaderModules {
    /// Loads and caches Bevy's WESL libraries once for the whole test binary instead of
    /// invoking `cargo metadata` and reading registry sources for every test.
    fn shared() -> TestResult<&'static Self> {
        static SHARED: OnceLock<Result<ShaderModules, String>> = OnceLock::new();
        match SHARED.get_or_init(|| Self::load().map_err(|error| error.to_string())) {
            Ok(modules) => Ok(modules),
            Err(error) => Err(error.clone().into()),
        }
    }

    fn load() -> TestResult<Self> {
        let mut modules = HashMap::new();
        let metadata = cargo_metadata()?;

        for package in metadata.packages {
            if package.name != "bevy" && !package.name.starts_with("bevy_") {
                continue;
            }
            let Some(manifest_dir) = package.manifest_path.parent() else {
                continue;
            };
            let src_dir = manifest_dir.join("src");
            if !src_dir.is_dir() {
                continue;
            }
            let crate_name = package.name.replace('-', "_");
            let mut files = Vec::new();
            collect_shader_files(&src_dir, &mut files)?;
            for file in files {
                let module_path = module_path_for(&crate_name, &src_dir, &file)?;
                modules.insert(module_path, fs::read_to_string(file)?);
            }
        }

        let local_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut local_files = Vec::new();
        collect_shader_files(Path::new(SHADER_DIR), &mut local_files)?;
        for file in local_files {
            let module_path = module_path_for("ferrum_render", &local_src, &file)?;
            modules.insert(module_path, fs::read_to_string(file)?);
        }

        modules.insert(
            ModulePath {
                origin: PathOrigin::Package("constants".to_string()),
                components: Vec::new(),
            },
            CONSTANTS_SOURCE.to_string(),
        );

        Ok(Self { modules })
    }

    /// Minimal module set for tests that only check WESL/Naga rejection paths
    /// without loading Bevy's shader libraries via `cargo metadata`.
    fn synthetic() -> Self {
        let mut modules = HashMap::new();
        modules.insert(
            ModulePath {
                origin: PathOrigin::Package("constants".to_string()),
                components: Vec::new(),
            },
            CONSTANTS_SOURCE.to_string(),
        );
        Self { modules }
    }

    fn insert(&mut self, package: &str, components: &[&str], source: &str) -> ModulePath {
        let path = ModulePath {
            origin: PathOrigin::Package(package.to_string()),
            components: components.iter().map(|part| (*part).to_string()).collect(),
        };
        self.modules.insert(path.clone(), source.to_string());
        path
    }
}

impl ShaderModules {
    fn canonicalize(path: &ModulePath) -> ModulePath {
        match &path.origin {
            PathOrigin::Package(pkg) if pkg.contains('/') => ModulePath {
                origin: PathOrigin::Package(
                    pkg.rsplit('/').next().unwrap_or(pkg.as_str()).to_string(),
                ),
                components: path.components.clone(),
            },
            _ => path.clone(),
        }
    }
}

impl Resolver for ShaderModules {
    fn resolve_source<'a>(&'a self, path: &ModulePath) -> Result<Cow<'a, str>, ResolveError> {
        let canonical = Self::canonicalize(path);
        self.modules
            .get(&canonical)
            .map(|source| Cow::Borrowed(source.as_str()))
            .ok_or_else(|| ResolveError::ModuleNotFound(path.clone(), "test shader modules".into()))
    }

    fn canonical_path(&self, path: &ModulePath) -> ModulePath {
        Self::canonicalize(path)
    }
}

fn cargo_metadata() -> TestResult<CargoMetadata> {
    let output = Command::new("cargo")
        .args(["metadata", "--format-version", "1", "--offline", "--locked"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn collect_shader_files(dir: &Path, out: &mut Vec<PathBuf>) -> TestResult {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_shader_files(&path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "wesl") {
            out.push(path);
        }
    }
    Ok(())
}

fn module_path_for(crate_name: &str, src_root: &Path, file: &Path) -> TestResult<ModulePath> {
    let relative = file.strip_prefix(src_root)?;
    let mut components = Vec::new();
    for component in relative.with_extension("").components() {
        match component {
            Component::Normal(part) => components.push(part.to_string_lossy().into_owned()),
            _ => {
                return Err(
                    format!("unexpected shader path component in {}", file.display()).into(),
                );
            }
        }
    }
    Ok(ModulePath {
        origin: PathOrigin::Package(crate_name.to_string()),
        components,
    })
}

fn compile_and_validate(
    modules: &ShaderModules,
    main_path: &ModulePath,
    enabled_flags: &BTreeSet<&'static str>,
) -> TestResult<String> {
    let mut options = CompileOptions {
        imports: true,
        condcomp: true,
        visibility: false,
        ..Default::default()
    };
    for flag in enabled_flags {
        options
            .features
            .flags
            .insert((*flag).to_string(), Feature::Enable);
    }

    let compiled = wesl::compile(main_path, &options, modules).map_err(|error| {
        format!(
            "WESL compilation of {} failed:\n{}",
            main_path,
            error.diagnostic().render_plain()
        )
    })?;
    let wgsl = compiled.to_string();
    if wgsl.contains("@if") || wgsl.contains("@elif") {
        return Err(
            format!("WESL output for {main_path} still contains conditional attributes").into(),
        );
    }

    let parsed = naga::front::wgsl::parse_str(&wgsl).map_err(|error| {
        format!(
            "Naga parse error for {main_path}:\n{}",
            error.emit_to_string(&wgsl)
        )
    })?;
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator.validate(&parsed).map_err(|error| {
        format!(
            "Naga validation error for {main_path}:\n{}",
            error.emit_to_string(&wgsl)
        )
    })?;
    Ok(wgsl)
}

type Variant = BTreeSet<&'static str>;

fn variant(flags: &[&'static str]) -> Variant {
    flags.iter().copied().collect()
}

fn variants_for(shader: &str) -> Vec<Variant> {
    let mut variants = vec![variant(&[])];
    match shader {
        "surface" => {
            variants.push(variant(&[
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_UVS_B",
                "VERTEX_TANGENTS",
                "VERTEX_COLORS",
                "VERTEX_OUTPUT_INSTANCE_INDEX",
            ]));
            variants.push(variant(&[
                "PREPASS_PIPELINE",
                "PREPASS_FRAGMENT",
                "DEFERRED_PREPASS",
                "NORMAL_PREPASS_OR_DEFERRED_PREPASS",
                "VERTEX_NORMALS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_COLORS",
            ]));
            variants.push(variant(&[
                "PREPASS_PIPELINE",
                "PREPASS_FRAGMENT",
                "DEFERRED_PREPASS",
                "NORMAL_PREPASS_OR_DEFERRED_PREPASS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_UVS_B",
                "VERTEX_COLORS",
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_TANGENTS",
                "SKINNED",
                "MORPH_TARGETS",
                "HAS_PREVIOUS_MORPH",
                "HAS_PREVIOUS_SKIN",
                "MOTION_VECTOR_PREPASS",
                "VERTEX_OUTPUT_INSTANCE_INDEX",
                "VISIBILITY_RANGE_DITHER",
                "UNCLIPPED_DEPTH_ORTHO_EMULATION",
            ]));
        }
        "surface_vert" | "water_vert" => {
            variants.push(variant(&[
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_UVS_B",
                "VERTEX_TANGENTS",
                "VERTEX_COLORS",
                "VERTEX_OUTPUT_INSTANCE_INDEX",
                "VISIBILITY_RANGE_DITHER",
            ]));
            variants.push(variant(&[
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_NORMALS_COMPRESSED",
                "VERTEX_POSITIONS_COMPRESSED",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_UVS_A_COMPRESSED",
                "VERTEX_UVS_B",
                "VERTEX_TANGENTS",
                "VERTEX_TANGENTS_COMPRESSED",
                "VERTEX_COLORS",
                "SKINNED",
                "MORPH_TARGETS",
                "VERTEX_OUTPUT_INSTANCE_INDEX",
                "VISIBILITY_RANGE_DITHER",
            ]));
            variants.push(variant(&[
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_NORMALS_COMPRESSED",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_TANGENTS",
                "SKINNED",
                "MORPH_TARGETS",
                "VERTEX_OUTPUT_INSTANCE_INDEX",
                "VISIBILITY_RANGE_DITHER",
            ]));
        }
        "surface_prepass_vert" => {
            variants.push(variant(&[
                "PREPASS_PIPELINE",
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_TANGENTS",
                "VERTEX_COLORS",
                "NORMAL_PREPASS_OR_DEFERRED_PREPASS",
                "UNCLIPPED_DEPTH_ORTHO_EMULATION",
                "MOTION_VECTOR_PREPASS",
                "VERTEX_OUTPUT_INSTANCE_INDEX",
                "VISIBILITY_RANGE_DITHER",
            ]));
            variants.push(variant(&[
                "PREPASS_PIPELINE",
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_UVS_B",
                "VERTEX_TANGENTS",
                "VERTEX_COLORS",
                "SKINNED",
                "MORPH_TARGETS",
                "HAS_PREVIOUS_MORPH",
                "HAS_PREVIOUS_SKIN",
                "NORMAL_PREPASS_OR_DEFERRED_PREPASS",
                "UNCLIPPED_DEPTH_ORTHO_EMULATION",
                "MOTION_VECTOR_PREPASS",
                "VERTEX_OUTPUT_INSTANCE_INDEX",
                "VISIBILITY_RANGE_DITHER",
            ]));
            variants.push(variant(&[
                "PREPASS_PIPELINE",
                "DEPTH_PREPASS",
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_TANGENTS",
                "SKINNED",
                "MOTION_VECTOR_PREPASS",
                "HAS_PREVIOUS_SKIN",
            ]));
        }
        "water" => {
            variants.push(variant(&[
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_UVS_B",
                "VERTEX_TANGENTS",
                "VERTEX_COLORS",
                "DEPTH_PREPASS",
                "VIEW_TRANSMISSION_TEXTURE",
            ]));
            variants.push(variant(&[
                "PREPASS_PIPELINE",
                "PREPASS_FRAGMENT",
                "DEFERRED_PREPASS",
                "NORMAL_PREPASS_OR_DEFERRED_PREPASS",
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_TANGENTS",
                "VERTEX_COLORS",
                "DEPTH_PREPASS",
                "VIEW_TRANSMISSION_TEXTURE",
            ]));
        }
        "sky" => {
            variants.push(variant(&[
                "PREPASS_PIPELINE",
                "PREPASS_FRAGMENT",
                "DEFERRED_PREPASS",
                "NORMAL_PREPASS_OR_DEFERRED_PREPASS",
                "VERTEX_POSITIONS",
                "VERTEX_NORMALS",
                "VERTEX_UVS",
                "VERTEX_UVS_A",
                "VERTEX_TANGENTS",
                "VERTEX_COLORS",
            ]));
        }
        _ => {}
    }
    if matches!(shader, "surface" | "water" | "sky") {
        // Bevy always sets this for mesh material pipelines; `pbr_fragment`
        // reads `VertexOutput::instance_index` unconditionally.
        for flags in &mut variants {
            flags.insert("VERTEX_OUTPUT_INSTANCE_INDEX");
        }
    }
    variants
}

/// Extract flag identifiers referenced by `@if(...)` / `@elif(...)` in one
/// shader source so a new flag cannot silently escape the variant matrix.
fn condition_flags(source: &str) -> BTreeSet<String> {
    let mut flags = BTreeSet::new();
    let bytes = source.as_bytes();
    let mut index = 0usize;
    while index + 4 <= bytes.len() {
        let attribute = if source[index..].starts_with("@if(") {
            Some(index + 4)
        } else if source[index..].starts_with("@elif(") {
            Some(index + 6)
        } else {
            None
        };
        if let Some(start) = attribute {
            let mut cursor = start;
            let mut depth = 1usize;
            while cursor < bytes.len() && depth > 0 {
                match bytes[cursor] {
                    b'(' => depth += 1,
                    b')' => depth -= 1,
                    _ => {}
                }
                cursor += 1;
            }
            let condition = &source[start..cursor.saturating_sub(1)];
            let mut token = String::new();
            for ch in condition.chars().chain(std::iter::once(' ')) {
                if ch.is_ascii_alphanumeric() || ch == '_' {
                    token.push(ch);
                } else if !token.is_empty() {
                    if token
                        .chars()
                        .next()
                        .is_some_and(|first| first.is_ascii_uppercase())
                    {
                        flags.insert(token.clone());
                    }
                    token.clear();
                }
            }
            index = cursor;
        } else {
            index += 1;
        }
    }
    flags
}

fn load_local_shaders() -> TestResult<BTreeMap<String, String>> {
    let mut files = Vec::new();
    collect_shader_files(Path::new(SHADER_DIR), &mut files)?;
    files.sort();
    let mut shaders = BTreeMap::new();
    for file in files {
        let name = file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .ok_or_else(|| format!("invalid shader filename {}", file.display()))?
            .to_string();
        shaders.insert(name, fs::read_to_string(file)?);
    }
    Ok(shaders)
}

#[test]
fn all_embedded_wesl_shaders_compile_and_validate() -> TestResult {
    let modules = ShaderModules::shared()?;
    let shaders = load_local_shaders()?;
    assert!(!shaders.is_empty(), "no shaders discovered");

    for (name, source) in &shaders {
        let main_path = ModulePath {
            origin: PathOrigin::Package("ferrum_render".to_string()),
            components: vec!["shaders".to_string(), name.clone()],
        };
        let variants = variants_for(name);
        assert!(
            !variants.is_empty(),
            "{name}.wesl has no validation variants"
        );

        let mut saw_enabled = BTreeSet::new();
        let mut saw_disabled = BTreeSet::new();
        for flags in &variants {
            compile_and_validate(modules, &main_path, flags)
                .map_err(|error| format!("{name}.wesl ({flags:?}): {error}"))?;
            for flag in condition_flags(source) {
                if flags.contains(flag.as_str()) {
                    saw_enabled.insert(flag);
                } else {
                    saw_disabled.insert(flag);
                }
            }
        }

        for flag in condition_flags(source) {
            assert!(
                saw_enabled.contains(&flag),
                "{name}.wesl flag {flag} is never enabled in a validated variant"
            );
            assert!(
                saw_disabled.contains(&flag),
                "{name}.wesl flag {flag} is never disabled in a validated variant"
            );
        }
    }
    Ok(())
}

#[test]
fn missing_dependency_is_rejected() -> TestResult {
    let mut modules = ShaderModules::synthetic();
    let main_path = modules.insert(
        "ferrum_render",
        &["shaders", "missing_import"],
        "import bevy_pbr::does_not_exist::thing;\n@fragment fn fragment() -> @location(0) vec4<f32> { return vec4<f32>(thing); }\n",
    );
    let error = compile_and_validate(&modules, &main_path, &BTreeSet::new())
        .err()
        .ok_or("missing WESL import should fail")?
        .to_string();
    assert!(
        error.contains("does_not_exist") || error.contains("module not found"),
        "unexpected error for missing import: {error}"
    );
    Ok(())
}

#[test]
fn deliberately_broken_shader_fails_validation() -> TestResult {
    let mut modules = ShaderModules::synthetic();
    let main_path = modules.insert(
        "ferrum_render",
        &["shaders", "broken"],
        "@fragment\nfn fragment() -> @location(0) vec4<f32> {\n    return vec4<f32>(not_a_real_identifier);\n}\n",
    );
    let error = compile_and_validate(&modules, &main_path, &BTreeSet::new())
        .err()
        .ok_or("deliberately broken shader should fail WESL/Naga validation")?
        .to_string();
    assert!(
        error.contains("not_a_real_identifier"),
        "unexpected error for broken identifier: {error}"
    );
    Ok(())
}

#[test]
fn known_broken_shader_syntax_fails_parse() -> TestResult {
    let mut modules = ShaderModules::synthetic();
    let main_path = modules.insert(
        "ferrum_render",
        &["shaders", "bad_syntax"],
        "@fragment\nfn fragment() -> @location(0) vec4<f32> {\n    return vec4<f32>(\n}\n",
    );
    let error = compile_and_validate(&modules, &main_path, &BTreeSet::new())
        .err()
        .ok_or("malformed shader should fail WESL/Naga validation")?
        .to_string();
    assert!(
        error.contains("error:"),
        "unexpected error for malformed shader: {error}"
    );
    Ok(())
}
