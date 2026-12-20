//! `termux2avm` — translate a `termux-packages` recipe set into an
//! `avm-eval` plan (PLAN_termux_avm_pkg.md Sprint 2, Task 2.1).
//!
//! The translation is *textual and deterministic*: a recipe's shell is never
//! executed here, so the same tree always produces the same `plan.json` and
//! the same stage scripts. What is read is the small set of assignments the
//! Termux framework itself reads — package name, version, dependencies, and a
//! subpackage's include list — and what is emitted is a `stdenv.build`
//! derivation per recipe plus one per `*.subpackage.sh`.
//!
//! A generated stage script sources the original `build.sh` (so the recipe's
//! own variables and `termux_step_*` functions are the ones that run), points
//! `$TERMUX_PREFIX` at `$out`, and walks Termux's step order. The steps a
//! recipe does not define get the framework's flat defaults (`make`, then
//! `make install PREFIX=$TERMUX_PREFIX`); the header of every script says so,
//! because this is a shim for the *build* half of the framework, not a copy of
//! `termux_step_*`'s patch/fetch machinery.
//!
//! A dependency the recipe names but the recipe set does not contain is not
//! silently dropped from the build: it is listed in the stage script's header
//! and in [`Translation::skipped_dependencies`], while the plan's `dependencies`
//! (which must resolve inside one plan) keeps only names that do. That is the
//! honest split between "the recipe wants this" and "this plan can build it".

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// One archive the recipe downloads: a literal URL and the sha256 it must
/// hash to. `build-chain` fetches and verifies these before the stage runs,
/// so a recipe needs no manual checkout.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Source {
    pub url: String,
    pub sha256: String,
}

/// One derivation the translator emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    pub name: String,
    pub version: String,
    /// Names of other derivations in the same plan, sorted.
    pub dependencies: Vec<String>,
    /// The recipe's literal `TERMUX_PKG_SRCURL`/`TERMUX_PKG_SHA256` pairs.
    pub sources: Vec<Source>,
    /// The stage script body, without the shebang.
    pub script: String,
    /// The recipe directory the derivation came from.
    pub recipe: PathBuf,
}

/// The result of translating a recipe set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Translation {
    /// Every derivation, sorted by name.
    pub derivations: Vec<Derived>,
    /// Recipe-declared dependencies with no recipe in the set, sorted.
    pub skipped_dependencies: BTreeSet<String>,
    /// Recipes that name a source this translator cannot hydrate (a `git+`
    /// URL, a dynamic URL, or no literal sha256), sorted by recipe path. A
    /// recipe here is still translated; its sources are just not in the plan.
    pub unsourced_recipes: BTreeSet<String>,
}

/// One staged build wave (Task 2.3): the packages it installs and the disk
/// budget it must stay under. `remainder` marks the catch-all tier whose
/// members are every package not named by an earlier one.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Tier {
    pub tier: u32,
    pub name: String,
    pub max_bytes: u64,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub remainder: bool,
}

/// `termux/tiers/aarch64.json`: the staged aarch64 tiers a build farm runs in
/// order. Tier 0 is the bootstrap userland, Tier 1 the IDE + Wayland set,
/// Tier 2 the dev toolchains, Tier 3 everything else.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TierManifest {
    pub schema: u32,
    pub arch: String,
    pub tiers: Vec<Tier>,
}

impl TierManifest {
    pub fn parse(text: &str) -> Result<TierManifest, Error> {
        let manifest: TierManifest = serde_json::from_str(text)
            .map_err(|e| Error::Tier(format!("tier manifest: {e}")))?;
        if manifest.schema != 1 {
            return Err(Error::Tier(format!(
                "tier manifest schema {} is not supported (expected 1)",
                manifest.schema
            )));
        }
        Ok(manifest)
    }

    pub fn tier(&self, tier: u32) -> Option<&Tier> {
        self.tiers.iter().find(|entry| entry.tier == tier)
    }
}

/// The selection a tier makes of a whole translation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TierSelection {
    /// The derivations the tier installs, including their dependencies.
    pub translation: Translation,
    /// Tier members with no derivation in the recipe set, sorted. A member
    /// that is absent because the tree is a subset is reported, never silently
    /// narrowed into a smaller tier.
    pub missing: Vec<String>,
}

impl Translation {
    /// The sub-graph one tier builds: its members plus the transitive
    /// dependencies those members name inside the same plan, so the emitted
    /// `plan.json` still resolves. A remainder tier selects everything.
    pub fn select_tier(
        &self,
        manifest: &TierManifest,
        tier: u32,
    ) -> Result<TierSelection, Error> {
        let entry = manifest
            .tier(tier)
            .ok_or_else(|| Error::Tier(format!("the tier manifest has no tier {tier}")))?;
        if entry.remainder {
            return Ok(TierSelection {
                translation: self.clone(),
                missing: Vec::new(),
            });
        }
        let names: BTreeMap<&str, &Derived> = self
            .derivations
            .iter()
            .map(|derived| (derived.name.as_str(), derived))
            .collect();
        let mut selected: BTreeSet<String> = BTreeSet::new();
        let mut missing = Vec::new();
        for member in &entry.members {
            if names.contains_key(member.as_str()) {
                selected.insert(member.clone());
            } else {
                missing.push(member.clone());
            }
        }
        // Dependencies are in the same plan by construction; a name that is
        // not would already have failed `Plan::resolve`, so the closure only
        // adds derivations that exist.
        let mut pending: Vec<String> = selected.iter().cloned().collect();
        while let Some(name) = pending.pop() {
            let Some(derived) = names.get(name.as_str()) else {
                continue;
            };
            for dependency in &derived.dependencies {
                if names.contains_key(dependency.as_str()) && selected.insert(dependency.clone()) {
                    pending.push(dependency.clone());
                }
            }
        }
        missing.sort();
        let derivations = self
            .derivations
            .iter()
            .filter(|derived| selected.contains(&derived.name))
            .cloned()
            .collect();
        Ok(TierSelection {
            translation: Translation {
                derivations,
                skipped_dependencies: self.skipped_dependencies.clone(),
                unsourced_recipes: self.unsourced_recipes.clone(),
            },
            missing,
        })
    }
}

/// A recipe this translator cannot read.
#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The tier manifest is unreadable or names no such tier.
    Tier(String),
    /// A required assignment is absent or is not a literal this translator can
    /// copy without evaluating the shell.
    Field {
        recipe: PathBuf,
        field: String,
        message: String,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Tier(message) => write!(f, "{message}"),
            Error::Field {
                recipe,
                field,
                message,
            } => write!(f, "{}: {field}: {message}", recipe.display()),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

impl Translation {
    /// The `plan.json` document the translator writes. Every derivation is
    /// present, sorted by name. `sources` stays empty — a URL is not a store
    /// digest — and the literal downloads go in `source_urls`, which
    /// `build-chain` fetches, verifies and ingests before the stage runs.
    pub fn plan_json(&self) -> serde_json::Value {
        let derivations: Vec<serde_json::Value> = self
            .derivations
            .iter()
            .map(|derived| {
                serde_json::json!({
                    "name": derived.name,
                    "version": derived.version,
                    "builder_symbol": "stdenv.build",
                    "dependencies": derived.dependencies,
                    "sources": [],
                    "source_urls": derived.sources,
                    "env_vars": [],
                })
            })
            .collect();
        serde_json::json!({ "derivations": derivations })
    }

    /// Writes `plan.json` and one `<name>.sh` per derivation. Existing stage
    /// scripts with the same names are replaced; nothing else is touched.
    pub fn write(&self, plan: &Path, scripts: &Path) -> Result<(), Error> {
        std::fs::create_dir_all(scripts)?;
        let text = serde_json::to_string_pretty(&self.plan_json())
            .map_err(|e| Error::Io(std::io::Error::other(e)))?;
        std::fs::write(plan, format!("{text}\n"))?;
        for derived in &self.derivations {
            let path = scripts.join(format!("{}.sh", derived.name));
            std::fs::write(path, format!("#!/usr/bin/env bash\n{}\n", derived.script))?;
        }
        Ok(())
    }
}

/// Translates every recipe directory under `recipes` (a directory holding
/// `<package>/build.sh`).
pub fn translate(recipes: &Path) -> Result<Translation, Error> {
    translate_all(&[recipes.to_path_buf()])
}

/// Translates several recipe roots as one set. A real `termux-packages`
/// checkout keeps its Wayland/IDE recipes in `x11-packages/`, and a tier names
/// packages from both; the roots must therefore resolve against each other.
pub fn translate_all(roots: &[PathBuf]) -> Result<Translation, Error> {
    let mut package_dirs: Vec<PathBuf> = Vec::new();
    for root in roots {
        package_dirs.extend(
            std::fs::read_dir(root)?
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.join("build.sh").is_file()),
        );
    }
    package_dirs.sort();
    package_dirs.dedup();

    let mut recipes_by_name: BTreeMap<String, (PathBuf, String)> = BTreeMap::new();
    let mut subpackages: Vec<(String, PathBuf, String)> = Vec::new();
    let mut translations: Vec<Derived> = Vec::new();
    let mut skipped: BTreeSet<String> = BTreeSet::new();
    let mut unsourced: BTreeSet<String> = BTreeSet::new();

    // The set of names a plan can resolve: the recipe directory names and the
    // package names those recipes declare, plus subpackage names.
    let mut known: BTreeSet<String> = BTreeSet::new();
    let mut raw: Vec<(PathBuf, String, BTreeMap<String, String>)> = Vec::new();
    for dir in &package_dirs {
        let text = std::fs::read_to_string(dir.join("build.sh"))?;
        let name = match field(&text, "TERMUX_PKG_NAME") {
            Some(raw) => expand(&raw, &text, dir, "TERMUX_PKG_NAME")?,
            None => dir.file_name().unwrap().to_string_lossy().into_owned(),
        };
        if name.is_empty() || name.contains('$') {
            return Err(Error::Field {
                recipe: dir.join("build.sh"),
                field: "TERMUX_PKG_NAME".into(),
                message: format!(
                    "`{name}` is not a literal to copy without evaluating the shell"
                ),
            });
        }
        let directory_name = dir.file_name().unwrap().to_string_lossy().into_owned();
        known.insert(name.clone());
        known.insert(directory_name.clone());
        let mut subpackage_files: Vec<PathBuf> = std::fs::read_dir(dir)?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with(".subpackage.sh"))
            })
            .collect();
        subpackage_files.sort();
        for file in subpackage_files {
            let stem = file
                .file_name()
                .unwrap()
                .to_string_lossy()
                .trim_end_matches(".subpackage.sh")
                .to_string();
            known.insert(stem.clone());
            subpackages.push((stem, file, name.clone()));
        }
        raw.push((dir.clone(), name, BTreeMap::new()));
    }

    // A package that names its own subpackage in TERMUX_PKG_DEPENDS (Termux
    // does this for `util-linux` -> `libsmartcols`) would make the plan's
    // `package -> subpackage -> package` projection a cycle. The subpackage is
    // part of this recipe's own output, so the edge is already satisfied.
    let subpackage_parent: BTreeMap<String, String> = subpackages
        .iter()
        .map(|(stem, _, parent)| (stem.clone(), parent.clone()))
        .collect();

    for (dir, name, _) in &raw {
        let text = std::fs::read_to_string(dir.join("build.sh"))?;
        let version = literal_version(&text, dir)?;
        let full = match field(&text, "TERMUX_PKG_FULLVERSION") {
            Some(raw) => expand(&raw, &text, dir, "TERMUX_PKG_FULLVERSION")?,
            None => version.clone(),
        };
        let sources = source_specs(&text, dir);
        if sources.is_empty() && field(&text, "TERMUX_PKG_SRCURL").is_some() {
            unsourced.insert(dir.display().to_string());
        }
        let mut wants = dependencies(&text);
        let mut deps = Vec::new();
        for dep in wants.drain(..) {
            if subpackage_parent.get(&dep) == Some(name) {
                continue;
            }
            if known.contains(&dep) {
                deps.push(dep);
            } else {
                skipped.insert(dep);
            }
        }
        deps.sort();
        deps.dedup();
        let script = package_script(dir, name, &version, &full, &deps, &skipped, &text);
        translations.push(Derived {
            name: name.clone(),
            version: full,
            dependencies: deps,
            sources,
            script,
            recipe: dir.clone(),
        });
        recipes_by_name.insert(name.clone(), (dir.clone(), version));
    }

    for (stem, file, parent) in &subpackages {
        let text = std::fs::read_to_string(file)?;
        let (_, version) = recipes_by_name
            .get(parent)
            .ok_or_else(|| Error::Field {
                recipe: file.clone(),
                field: "TERMUX_SUBPKG_DEPEND_ON_PARENT".into(),
                message: format!("parent recipe `{parent}` is missing"),
            })?;
        // `TERMUX_SUBPKG_DEPEND_ON_PARENT=false` marks a subpackage that does
        // not need its parent at install time (dotnet's host packs); adding
        // the edge anyway can close a cycle through the parent's own deps.
        let depends_on_parent = field(&text, "TERMUX_SUBPKG_DEPEND_ON_PARENT")
            .map(|value| value != "false")
            .unwrap_or(true);
        let mut deps = if depends_on_parent {
            vec![parent.clone()]
        } else {
            Vec::new()
        };
        for dep in dependencies(&text) {
            if known.contains(&dep) {
                deps.push(dep);
            } else {
                skipped.insert(dep);
            }
        }
        deps.sort();
        deps.dedup();
        let script = subpackage_script(file, stem, parent, &text);
        translations.push(Derived {
            name: stem.clone(),
            version: version.clone(),
            dependencies: deps,
            sources: Vec::new(),
            script,
            recipe: file.clone(),
        });
    }

    translations.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Translation {
        derivations: translations,
        skipped_dependencies: skipped,
        unsourced_recipes: unsourced,
    })
}

/// The step library `build-package.sh` sources for the steps a stage calls, in
/// its order. A recipe overrides a few steps and inherits the rest, so a script
/// that sources only `build.sh` has no `termux_step_configure` to run and falls
/// back to a bare `make` — which is why a cross configure is impossible without
/// this. It is opt-in: `AVM_TERMUX_SCRIPTDIR` names the checkout, so unset the
/// script keeps the fallback it always had.
const TERMUX_STEP_LIB: &str = r##"if [ -n "${AVM_TERMUX_SCRIPTDIR:-}" ]; then
    export TERMUX_SCRIPTDIR="$AVM_TERMUX_SCRIPTDIR"
    # `scripts/properties.sh` resolves its own root from this and refuses a
    # value that is not a checkout, so it is derived, never passed through.
    export TERMUX_PKGS__BUILD__REPO_ROOT_DIR="$AVM_TERMUX_SCRIPTDIR"
    # `termux_step_start_build` re-reads the recipe from this path.
    : "${TERMUX_PKG_BUILDER_SCRIPT:=$TERMUX_PKG_BUILDER_DIR/build.sh}"
    export TERMUX_PKG_BUILDER_SCRIPT
    : "${TERMUX_ON_DEVICE_BUILD:=false}"
    : "${TERMUX_APP_PACKAGE:=com.termux}"
    : "${TERMUX_APP_PACKAGE_MANAGER:=apt}"
    export TERMUX_ON_DEVICE_BUILD TERMUX_APP_PACKAGE TERMUX_APP_PACKAGE_MANAGER
    for lib in \
        scripts/build/termux_error_exit.sh \
        scripts/build/termux_download.sh \
        scripts/build/termux_step_setup_variables.sh \
        scripts/build/termux_step_handle_buildarch.sh \
        scripts/build/termux_step_start_build.sh \
        scripts/build/termux_step_setup_build_folders.sh \
        scripts/build/termux_step_create_timestamp_file.sh \
        scripts/build/termux_step_override_config_scripts.sh \
        scripts/build/termux_extract_dep_info.sh \
        scripts/build/termux_download_deb_pac.sh \
        scripts/build/termux_step_get_dependencies.sh \
        scripts/build/toolchain/termux_setup_toolchain_30.sh \
        scripts/build/termux_step_setup_toolchain.sh \
        scripts/build/configure/termux_step_configure_autotools.sh \
        scripts/build/configure/termux_step_configure_cmake.sh \
        scripts/build/configure/termux_step_configure_meson.sh \
        scripts/build/configure/termux_step_configure_cabal.sh \
        scripts/build/configure/termux_step_configure.sh \
        scripts/build/termux_step_patch_package.sh \
        scripts/build/termux_step_replace_guess_scripts.sh \
        scripts/build/termux_step_make.sh \
        scripts/build/termux_step_make_install.sh \
        scripts/properties.sh; do
        if [ ! -f "$TERMUX_SCRIPTDIR/$lib" ]; then
            echo "termux2avm: $lib is missing under $TERMUX_SCRIPTDIR" >&2
            exit 1
        fi
        . "$TERMUX_SCRIPTDIR/$lib"
    done
    # `properties.sh` hardcodes the device prefix (`com.termux`). The stage
    # writes to `$out`, so re-derive every path variable from it; the second
    # argument skips validation because a build work root is not a device path.
    if [ -n "${out:-}" ] && command -v termux_build_props__set_termux_prefix_dir_and_sub_variables >/dev/null 2>&1; then
        termux_build_props__set_termux_prefix_dir_and_sub_variables "$out" true
        export TERMUX__PREFIX TERMUX_PREFIX
    fi
fi
"##;

/// The setup steps `build-package.sh` runs before the steps a stage calls, in
/// its order. `termux_step_setup_variables` is a *function*: sourcing the file
/// only defines it, so without these calls `TERMUX_HOST_PLATFORM`,
/// `TERMUX_ARCH_BITS` and the toolchain wrappers never exist and
/// `termux_step_configure` dies on the first variable it reads. The recipe is
/// sourced first because these steps read the `TERMUX_PKG_*` it sets.
///
/// `termux_step_get_source` and `termux_step_get_dependencies` are deliberately
/// not called: build-chain unpacks the plan's sources and threads each
/// dependency's output itself. Everything after this stage's paths are
/// re-asserted is the layout the library computed, with only the prefix, build
/// dir and source dir belonging to this stage.
const TERMUX_STEP_SETUP: &str = r##"if [ -n "${AVM_TERMUX_SCRIPTDIR:-}" ]; then
    # Before the calls as well as after: the toolchain step links `sh` into the
    # prefix, and the device prefix does not exist here.
    export TERMUX_PREFIX="$out"
    mkdir -p "$TERMUX_PREFIX/bin"
    termux_step_setup_variables
    # `termux_step_handle_buildarch` is device bookkeeping (it writes
    # /data/TERMUX_ARCH and swaps /data/data), so it is not called here: this
    # stage has no device filesystem, and it carries one arch per plan.
    termux_step_start_build
    termux_step_override_config_scripts
    termux_step_setup_toolchain
    export TERMUX_PREFIX="$out"
    export TERMUX_PKG_SRCDIR="$PWD"
    if [ "${TERMUX_PKG_BUILD_IN_SRC:-false}" = "true" ]; then
        export TERMUX_PKG_BUILDDIR="$TERMUX_PKG_SRCDIR"
    else
        export TERMUX_PKG_BUILDDIR="$PWD"
    fi
fi
"##;

/// The build steps a stage runs after setup, in `build-package.sh` order:
/// source-tree steps first, then configure and make from the build directory.
const TERMUX_STEP_RUN: &str = r##"command -v termux_step_make >/dev/null 2>&1 || termux_step_make() {
    make -j"${TERMUX_PKG_MAKE_PROCESSES:-1}"
}
command -v termux_step_make_install >/dev/null 2>&1 || termux_step_make_install() {
    make install PREFIX="$TERMUX_PREFIX"
}
for step in termux_step_post_get_source termux_step_patch_package \
    termux_step_replace_guess_scripts termux_step_pre_configure; do
    cd "$TERMUX_PKG_SRCDIR"
    if command -v "$step" >/dev/null 2>&1; then "$step"; fi
done
for step in termux_step_configure termux_step_post_configure \
    termux_step_pre_make termux_step_make termux_step_make_install \
    termux_step_post_make_install; do
    cd "$TERMUX_PKG_BUILDDIR"
    if command -v "$step" >/dev/null 2>&1; then "$step"; fi
done
"##;

/// The script a package derivation runs: the recipe's own shell, with the
/// framework's flat defaults for the steps it does not define.
fn package_script(
    dir: &Path,
    name: &str,
    version: &str,
    full: &str,
    deps: &[String],
    skipped: &BTreeSet<String>,
    text: &str,
) -> String {
    let mut out = format!(
        "# generated by termux2avm from {}/build.sh — do not edit\n\
         # Sources are fetched by the plan; when a Termux checkout is named,\n\
         # the stage applies the recipe's patches and runs the framework's\n\
         # configure/make steps.\n\
         set -eu\n\
         export TERMUX_ARCH=\"${{TERMUX_ARCH:-aarch64}}\"\n\
         export TERMUX_ANDROID_MIN_SDK_VERSION=\"${{TERMUX_ANDROID_MIN_SDK_VERSION:-26}}\"\n\
         export TERMUX_PREFIX=\"$out\"\n\
         export TERMUX_PKG_BUILDER_DIR='{}'\n\
         export TERMUX_PKG_BUILDDIR=\"$PWD\"\n\
         export TERMUX_PKG_SRCDIR=\"$PWD\"\n\
         export TERMUX_PKG_NAME='{}'\n\
         export TERMUX_PKG_VERSION='{}'\n\
         export TERMUX_PKG_FULLVERSION='{}'\n",
        escape(&dir.display().to_string()),
        escape(&dir.display().to_string()),
        escape(name),
        escape(version),
        escape(full),
    );
    let external: Vec<&str> = skipped
        .iter()
        .filter(|dep| text.contains(dep.as_str()) && !deps.contains(dep))
        .map(String::as_str)
        .collect();
    if !external.is_empty() {
        out.push_str("# recipe dependencies with no derivation in this plan: ");
        out.push_str(&external.join(" "));
        out.push('\n');
    }
    out.push_str(TERMUX_STEP_LIB);
    out.push_str(
        "set -a\n\
         . \"$TERMUX_PKG_BUILDER_DIR/build.sh\"\n\
         set +a\n",
    );
    out.push_str(TERMUX_STEP_SETUP);
    out.push_str(TERMUX_STEP_RUN);
    out
}

/// A subpackage shares its parent's build and is projected out of the
/// parent's output: its script copies each `TERMUX_SUBPKG_INCLUDE` entry and
/// removes each `!`-prefixed exclusion.
fn subpackage_script(file: &Path, stem: &str, parent: &str, text: &str) -> String {
    let parent_env = format!(
        "AVM_{}_OUT",
        parent.to_uppercase().replace(['-', '.'], "_")
    );
    let mut out = format!(
        "# generated by termux2avm from {} — do not edit\n\
         # A subpackage is a projection of its parent's output, not a second build.\n\
         set -eu\n\
         export TERMUX_PKG_NAME='{}'\n\
         parent=\"${{{parent_env}:?subpackage `{}` needs its parent output}}\"\n",
        escape(&file.display().to_string()),
        escape(stem),
        escape(stem),
    );
    let include = field(text, "TERMUX_SUBPKG_INCLUDE").unwrap_or_default();
    let (includes, excludes): (Vec<&str>, Vec<&str>) = include
        .split([',', ' ', '\n', '\t', '"'])
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .partition(|item| !item.starts_with('!'));
    for pattern in includes {
        out.push_str(&format!(
            "for path in \"$parent\"/{pattern}; do\n\
             \x20   [ -e \"$path\" ] || continue\n\
             \x20   rel=\"${{path#\"$parent\"/}}\"\n\
             \x20   mkdir -p \"$out/$(dirname \"$rel\")\" \n\
             \x20   cp -a \"$path\" \"$out/$rel\"\n\
             done\n"
        ));
    }
    for pattern in excludes {
        if let Some(pattern) = pattern.strip_prefix('!') {
            out.push_str(&format!(
                "for path in \"$parent\"/{pattern}; do\n\
                 \x20   [ -e \"$path\" ] || continue\n\
                 \x20   rel=\"${{path#\"$parent\"/}}\"\n\
                 \x20   rm -rf \"$out/$rel\"\n\
                 done\n"
            ));
        }
    }
    out
}

/// The plan's version: `TERMUX_PKG_FULLVERSION` when the recipe names one,
/// otherwise `TERMUX_PKG_VERSION` (with `-REVISION` when a revision is set,
/// which is the string the recipe would install under).
fn literal_version(text: &str, recipe: &Path) -> Result<String, Error> {
    // A recipe's version can be an array (`TERMUX_PKG_VERSION=(29 4)`);
    // bash's `$TERMUX_PKG_VERSION` sees its first element, so use that.
    let raw = array_values(text, "TERMUX_PKG_VERSION")
        .into_iter()
        .next()
        .ok_or_else(|| Error::Field {
            recipe: recipe.to_path_buf(),
            field: "TERMUX_PKG_VERSION".into(),
            message: "missing (the translator reads a literal assignment)".into(),
        })?;
    let version = expand(&raw, text, recipe, "TERMUX_PKG_VERSION")?;
    if version.is_empty() {
        return Err(Error::Field {
            recipe: recipe.to_path_buf(),
            field: "TERMUX_PKG_VERSION".into(),
            message: format!("`{raw}` is not a literal to copy without evaluating the shell"),
        });
    }
    Ok(match field(text, "TERMUX_PKG_REVISION") {
        Some(revision) if !revision.is_empty() && revision != "0" => {
            format!("{version}-{revision}")
        }
        _ => version,
    })
}

/// Expands `$VAR`/`${VAR}`/`${VAR/pat/repl}`/`${VAR//pat/repl}`/`${VAR:off:len}`
/// from other literal assignments in the same recipe. A value that still
/// names a command substitution or an unresolved variable is refused: the
/// translator never runs the shell.
fn expand(value: &str, text: &str, recipe: &Path, key: &str) -> Result<String, Error> {
    let mut seen = BTreeSet::new();
    let out = expand_inner(value, text, recipe, key, &mut seen)?;
    if out.contains('$') || out.contains('`') {
        return Err(Error::Field {
            recipe: recipe.to_path_buf(),
            field: key.into(),
            message: format!("`{value}` is not a literal to copy without evaluating the shell"),
        });
    }
    Ok(out)
}

fn expand_inner(
    value: &str,
    text: &str,
    recipe: &Path,
    key: &str,
    seen: &mut BTreeSet<String>,
) -> Result<String, Error> {
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '$' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        i += 1;
        if i >= chars.len() {
            break;
        }
        if chars[i] == '{' {
            let start = i + 1;
            let mut depth = 1usize;
            i += 1;
            while i < chars.len() && depth > 0 {
                match chars[i] {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
                i += 1;
            }
            if depth != 0 {
                return Err(unresolved(recipe, key, value));
            }
            let body: String = chars[start..i].iter().collect();
            i += 1;
            out.push_str(&resolve_param(&body, text, recipe, key, seen)?);
        } else {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            if start == i {
                return Err(unresolved(recipe, key, value));
            }
            let name: String = chars[start..i].iter().collect();
            out.push_str(&lookup(&name, text, recipe, key, seen)?);
        }
    }
    Ok(out)
}

fn resolve_param(
    body: &str,
    text: &str,
    recipe: &Path,
    key: &str,
    seen: &mut BTreeSet<String>,
) -> Result<String, Error> {
    let name_end = body
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(body.len());
    let name = &body[..name_end];
    if name.is_empty() {
        return Err(unresolved(recipe, key, body));
    }
    let rest = &body[name_end..];
    if rest.is_empty() {
        return lookup(name, text, recipe, key, seen);
    }
    let base = lookup(name, text, recipe, key, seen)?;
    if let Some(spec) = rest.strip_prefix('[') {
        let Some(end) = spec.find(']') else {
            return Err(unresolved(recipe, key, body));
        };
        let index: usize = spec[..end]
            .parse()
            .map_err(|_| unresolved(recipe, key, body))?;
        return lookup_index(name, index, text, recipe, key, seen);
    }
    if let Some(spec) = rest.strip_prefix("//") {
        let (pat, repl) = spec.split_once('/').ok_or_else(|| unresolved(recipe, key, body))?;
        return Ok(base.replace(pat, repl));
    }
    if let Some(spec) = rest.strip_prefix('/') {
        let (pat, repl) = spec.split_once('/').ok_or_else(|| unresolved(recipe, key, body))?;
        return Ok(base.replacen(pat, repl, 1));
    }
    if let Some(spec) = rest.strip_prefix("%%") {
        return Ok(trim_suffix(&base, spec, true));
    }
    if let Some(spec) = rest.strip_prefix('%') {
        return Ok(trim_suffix(&base, spec, false));
    }
    if let Some(spec) = rest.strip_prefix("##") {
        return Ok(trim_prefix(&base, spec, true));
    }
    if let Some(spec) = rest.strip_prefix('#') {
        return Ok(trim_prefix(&base, spec, false));
    }
    if let Some(spec) = rest.strip_prefix(':') {
        let (offset, length) = match spec.split_once(':') {
            Some((offset, length)) => (offset, Some(length)),
            None => (spec, None),
        };
        let offset: usize = offset.parse().map_err(|_| unresolved(recipe, key, body))?;
        let length: usize = match length {
            Some(length) => length.parse().map_err(|_| unresolved(recipe, key, body))?,
            None => usize::MAX,
        };
        let chars: Vec<char> = base.chars().collect();
        let end = chars.len().min(offset.saturating_add(length));
        if offset >= chars.len() {
            return Ok(String::new());
        }
        return Ok(chars[offset..end].iter().collect());
    }
    Err(unresolved(recipe, key, body))
}

/// `${VAR%pat}`/`${VAR%%pat}`: drop the shortest or longest suffix that
/// matches the glob `pat` (`*` and `?`).
fn trim_suffix(value: &str, pattern: &str, longest: bool) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut chosen: Option<usize> = None;
    for index in 0..=chars.len() {
        let suffix: String = chars[index..].iter().collect();
        if !glob_match(pattern, &suffix) {
            continue;
        }
        chosen = Some(match chosen {
            None => index,
            Some(old) if longest => old.min(index),
            Some(old) => old.max(index),
        });
    }
    let end = chosen.unwrap_or(chars.len());
    chars[..end].iter().collect()
}

/// `${VAR#pat}`/`${VAR##pat}`: drop the shortest or longest prefix that
/// matches the glob `pat`.
fn trim_prefix(value: &str, pattern: &str, longest: bool) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut chosen: Option<usize> = None;
    for end in 0..=chars.len() {
        let prefix: String = chars[..end].iter().collect();
        if !glob_match(pattern, &prefix) {
            continue;
        }
        chosen = Some(match chosen {
            None => end,
            Some(old) if longest => old.max(end),
            Some(old) => old.min(end),
        });
    }
    let start = chosen.unwrap_or(0);
    chars[start..].iter().collect()
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    glob_match_chars(&pattern, &text)
}

fn glob_match_chars(pattern: &[char], text: &[char]) -> bool {
    match (pattern.first(), text.first()) {
        (None, None) => true,
        (Some('*'), _) => {
            glob_match_chars(&pattern[1..], text)
                || (!text.is_empty() && glob_match_chars(pattern, &text[1..]))
        }
        (Some('?'), Some(_)) => glob_match_chars(&pattern[1..], &text[1..]),
        (Some(a), Some(b)) if a == b => glob_match_chars(&pattern[1..], &text[1..]),
        _ => false,
    }
}

fn lookup(
    name: &str,
    text: &str,
    recipe: &Path,
    key: &str,
    seen: &mut BTreeSet<String>,
) -> Result<String, Error> {
    lookup_index(name, 0, text, recipe, key, seen)
}

fn lookup_index(
    name: &str,
    index: usize,
    text: &str,
    recipe: &Path,
    key: &str,
    seen: &mut BTreeSet<String>,
) -> Result<String, Error> {
    let seen_key = format!("{name}[{index}]");
    if !seen.insert(seen_key.clone()) {
        return Err(Error::Field {
            recipe: recipe.to_path_buf(),
            field: key.into(),
            message: format!("`${{{name}[{index}]}}` is assigned in terms of itself"),
        });
    }
    let values = assignment(text, name);
    let Some(values) = values else {
        return Err(Error::Field {
            recipe: recipe.to_path_buf(),
            field: key.into(),
            message: format!("`${name}` has no literal assignment in the recipe"),
        });
    };
    let raw = values.get(index).cloned().unwrap_or_default();
    let value = expand_inner(&raw, text, recipe, key, seen);
    seen.remove(&seen_key);
    value
}

fn unresolved(recipe: &Path, key: &str, value: &str) -> Error {
    Error::Field {
        recipe: recipe.to_path_buf(),
        field: key.into(),
        message: format!("`{value}` is not a literal to copy without evaluating the shell"),
    }
}

/// The recipe's hydratable `TERMUX_PKG_SRCURL`/`TERMUX_PKG_SHA256` pairs. A
/// `git+` URL, a dynamic URL, or an entry with no literal sha256 is skipped:
/// `build-chain` can only fetch and verify a plain archive with a sha256.
fn source_specs(text: &str, recipe: &Path) -> Vec<Source> {
    let urls = array_values(text, "TERMUX_PKG_SRCURL");
    let hashes = array_values(text, "TERMUX_PKG_SHA256");
    let mut out = Vec::new();
    for (index, url) in urls.iter().enumerate() {
        let hash = hashes.get(index).or_else(|| {
            if hashes.len() == 1 {
                hashes.first()
            } else {
                None
            }
        });
        let Some(hash) = hash else { continue };
        // Most recipes write the version into the URL as `${TERMUX_PKG_VERSION}`
        // (or a parameter expansion of it). Expand only from literal
        // assignments in the recipe; a command substitution or an unknown
        // variable still leaves the URL unsourced, never guessed.
        let Ok(url) = expand(url, text, recipe, "TERMUX_PKG_SRCURL") else {
            continue;
        };
        if !(url.starts_with("http://") || url.starts_with("https://")) || url.contains('$') {
            continue;
        }
        let hash = match expand(hash, text, recipe, "TERMUX_PKG_SHA256") {
            Ok(hash) => hash.to_ascii_lowercase(),
            Err(_) => continue,
        };
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        out.push(Source {
            url,
            sha256: hash,
        });
    }
    let mut seen = BTreeSet::new();
    out.retain(|source| seen.insert(source.url.clone()));
    out
}

/// The value of an assignment, quotes and a `( ... )` list included, so a
/// comma-separated list inside one quoted string is still visible.
fn raw_value(text: &str, key: &str) -> Option<String> {
    let mut out = String::new();
    let mut collecting = false;
    for raw in text.lines() {
        let line = raw.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        if collecting {
            if let Some(end) = line.find(')') {
                out.push(' ');
                out.push_str(&line[..end]);
                return Some(out);
            }
            out.push(' ');
            out.push_str(line);
            continue;
        }
        let Some(rest) = line.strip_prefix(key) else {
            continue;
        };
        let Some(value) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim();
        if let Some(inner) = value.strip_prefix('(') {
            match inner.split_once(')') {
                Some((inner, _)) => return Some(inner.to_string()),
                None => {
                    out.push_str(inner);
                    collecting = true;
                }
            }
        } else {
            return Some(value.to_string());
        }
    }
    collecting.then_some(out)
}

/// `foo, bar (>= 1.2), baz (aarch64)` -> `foo`, `bar`, `baz`; a comma inside
/// parentheses does not split.
fn split_dependencies(raw: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut current = String::new();
    let mut depth = 0usize;
    for c in raw.chars() {
        match c {
            '(' => {
                depth += 1;
                current.push(c);
            }
            ')' => {
                depth = depth.saturating_sub(1);
                current.push(c);
            }
            ',' if depth == 0 => {
                entries.push(current.trim().to_string());
                current.clear();
            }
            _ => current.push(c),
        }
    }
    entries.push(current.trim().to_string());
    entries
        .into_iter()
        .map(|entry| {
            entry
                .trim_matches(|c| c == '"' || c == '\'')
                .split(|c: char| c == '(' || c.is_whitespace())
                .next()
                .unwrap_or("")
                .trim_end_matches(')')
                .to_string()
        })
        .filter(|entry| !entry.is_empty())
        .collect()
}

/// The raw value of an assignment, whether scalar or a `( ... )` array
/// spread over lines. `+=` appends to the values collected so far.
fn assignment(text: &str, key: &str) -> Option<Vec<String>> {
    let mut values: Vec<String> = Vec::new();
    let mut seen = false;
    let mut collecting: Option<(bool, String)> = None;
    let apply = |append: bool, items: Vec<String>, values: &mut Vec<String>| {
        if !append {
            values.clear();
        }
        values.extend(items);
    };
    for raw in text.lines() {
        let line = raw.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        if let Some((append, mut current)) = collecting.take() {
            if let Some(end) = line.find(')') {
                current.push(' ');
                current.push_str(&line[..end]);
                apply(append, words(&current), &mut values);
                seen = true;
            } else {
                current.push(' ');
                current.push_str(line);
                collecting = Some((append, current));
            }
            continue;
        }
        let rest = match line.strip_prefix(key) {
            Some(rest)
                if !rest
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') =>
            {
                rest
            }
            _ => continue,
        };
        let rest = rest.trim_start();
        let (value, append) = if let Some(value) = rest.strip_prefix("+=") {
            (value, true)
        } else if let Some(value) = rest.strip_prefix('=') {
            (value, false)
        } else {
            continue;
        };
        let value = value.trim();
        if let Some(inner) = value.strip_prefix('(') {
            match inner.split_once(')') {
                Some((inner, _)) => {
                    apply(append, words(inner), &mut values);
                    seen = true;
                }
                None => collecting = Some((append, inner.to_string())),
            }
            continue;
        }
        apply(append, vec![unquote(value)], &mut values);
        seen = true;
    }
    if let Some((append, current)) = collecting {
        apply(append, words(&current), &mut values);
        seen = true;
    }
    seen.then_some(values)
}

/// The words of an array assignment, including a `( ... )` list spread over
/// lines; a scalar assignment is one value.
fn array_values(text: &str, key: &str) -> Vec<String> {
    assignment(text, key).unwrap_or_default()
}

/// Split shell-like words, honouring quotes and backslash escapes.
fn words(value: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    let mut has_content = false;
    for c in value.chars() {
        if escaped {
            current.push(c);
            escaped = false;
            has_content = true;
            continue;
        }
        if quote == Some('"') && c == '\\' {
            escaped = true;
            continue;
        }
        if c == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        if let Some(open) = quote {
            if c == open {
                quote = None;
            } else {
                current.push(c);
            }
            has_content = true;
            continue;
        }
        if c == '\'' || c == '"' {
            quote = Some(c);
            has_content = true;
            continue;
        }
        if c.is_whitespace() {
            if has_content {
                values.push(std::mem::take(&mut current));
                has_content = false;
            }
            continue;
        }
        current.push(c);
        has_content = true;
    }
    if has_content {
        values.push(current);
    }
    values
}


/// Every name in `TERMUX_PKG_DEPENDS` and `TERMUX_PKG_BUILDDEP`, in file
/// order; callers sort before putting them in a plan.
fn dependencies(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for key in [
        "TERMUX_PKG_DEPENDS",
        "TERMUX_PKG_BUILDDEP",
        "TERMUX_SUBPKG_DEPENDS",
    ] {
        // A Termux dependency is `name`, or `name (>= 1.2)` / `name (aarch64)`:
        // a version/arch qualifier is not part of the name the plan resolves.
        let Some(raw) = raw_value(text, key) else {
            continue;
        };
        for entry in split_dependencies(&raw) {
            if entry.is_empty() || entry.contains('$') || entry.contains('|') {
                continue;
            }
            out.push(entry);
        }
    }
    out
}

/// A literal shell assignment: the first assignment of `key`. An array value
/// is joined with spaces so callers that split a list still see every entry.
fn field(text: &str, key: &str) -> Option<String> {
    assignment(text, key).map(|values| {
        if values.len() == 1 {
            values[0].clone()
        } else {
            values.join(" ")
        }
    })
}

/// The first shell word of a value, with one level of quotes removed.
fn unquote(value: &str) -> String {
    if let Some(inner) = value.strip_prefix('\'') {
        if let Some(end) = inner.find('\'') {
            return inner[..end].to_string();
        }
    }
    if let Some(inner) = value.strip_prefix('"') {
        if let Some(end) = inner.find('"') {
            return inner[..end].to_string();
        }
    }
    value
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_string()
}

/// A value safe inside single quotes in a generated script.
fn escape(value: &str) -> String {
    value.replace('\'', "'\\''")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe(root: &Path, dir: &str, body: &str) {
        std::fs::create_dir_all(root.join(dir)).unwrap();
        std::fs::write(root.join(dir).join("build.sh"), body).unwrap();
    }

    fn fixture() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        recipe(
            root.path(),
            "libfoo",
            "TERMUX_PKG_NAME=libfoo\nTERMUX_PKG_VERSION=1.2.3\nTERMUX_PKG_DEPENDS=\"termux-tools\"\n",
        );
        recipe(
            root.path(),
            "app",
            "export TERMUX_PKG_NAME=app\n\
             TERMUX_PKG_VERSION='2.0'\n\
             TERMUX_PKG_REVISION=1\n\
             TERMUX_PKG_DEPENDS=\"libfoo (>= 1.2), termux-tools (aarch64), app-tools\"\n\
             termux_step_make() { make -j1; }\n",
        );
        std::fs::write(
            root.path().join("app").join("app-tools.subpackage.sh"),
            "TERMUX_SUBPKG_INCLUDE=\"bin/app\"\nTERMUX_SUBPKG_DEPENDS=libfoo\n",
        )
        .unwrap();
        root
    }

    /// The library is opt-in and comes before the recipe: unset,
    /// `AVM_TERMUX_SCRIPTDIR` leaves the script what it always was, and a
    /// recipe that defines its own step still wins over the inherited one.
    #[test]
    fn the_stage_script_sources_termux_steps_only_when_a_checkout_is_named() {
        let root = fixture();
        let one = translate(root.path()).unwrap();
        let app = one.derivations.iter().find(|d| d.name == "app").unwrap();
        assert!(
            app.script
                .contains("if [ -n \"${AVM_TERMUX_SCRIPTDIR:-}\" ]; then"),
            "{}",
            app.script
        );
        assert!(
            app.script
                .contains("scripts/build/configure/termux_step_configure.sh"),
            "{}",
            app.script
        );
        assert!(
            app.script
                .contains("scripts/build/termux_step_setup_variables.sh"),
            "{}",
            app.script
        );
        // The definitions are not the layout: the setup steps must be called
        // after the recipe, or no TERMUX_HOST_PLATFORM exists to configure with.
        for call in [
            "termux_step_setup_variables",
            "termux_step_start_build",
            "termux_step_setup_toolchain",
        ] {
            let at = app
                .script
                .find(&format!("    {call}\n"))
                .unwrap_or_else(|| panic!("{call} is not called: {}", app.script));
            let recipe = app
                .script
                .find(". \"$TERMUX_PKG_BUILDER_DIR/build.sh\"")
                .expect("the recipe is sourced");
            assert!(recipe < at, "{call} must run after the recipe is sourced");
        }
        assert!(
            app.script.contains("export TERMUX_PREFIX=\"$out\""),
            "the stage re-asserts its own prefix: {}",
            app.script
        );
        let library = app
            .script
            .find("termux_step_configure.sh")
            .expect("the library is named");
        let recipe = app
            .script
            .find(". \"$TERMUX_PKG_BUILDER_DIR/build.sh\"")
            .expect("the recipe is sourced");
        assert!(
            library < recipe,
            "the library must be sourced before the recipe, so a recipe's own step wins"
        );
    }

    #[test]
    fn translates_recipes_and_subpackages_deterministically() {
        let root = fixture();
        let one = translate(root.path()).unwrap();
        let two = translate(root.path()).unwrap();
        assert_eq!(one, two, "the same tree must translate byte-identically");
        assert_eq!(
            one.skipped_dependencies,
            BTreeSet::from(["termux-tools".to_string()])
        );

        let names: Vec<&str> = one
            .derivations
            .iter()
            .map(|derived| derived.name.as_str())
            .collect();
        assert_eq!(names, ["app", "app-tools", "libfoo"]);

        let app = one.derivations.iter().find(|d| d.name == "app").unwrap();
        assert_eq!(app.version, "2.0-1");
        assert_eq!(
            app.dependencies,
            vec!["libfoo".to_string()],
            "a qualifier is not part of the name, and a recipe's own subpackage\n             is provided by its projection, not a dependency edge"
        );
        assert!(app.script.contains(". \"$TERMUX_PKG_BUILDER_DIR/build.sh\""));
        assert!(app.script.contains("termux_step_make()"), "{}", app.script);
        assert!(
            app.script.contains("recipe dependencies with no derivation"),
            "{}",
            app.script
        );

        let sub = one
            .derivations
            .iter()
            .find(|d| d.name == "app-tools")
            .unwrap();
        assert_eq!(
            sub.dependencies,
            vec!["app".to_string(), "libfoo".to_string()]
        );
        assert!(sub.script.contains("AVM_APP_OUT"), "{}", sub.script);
        assert!(sub.script.contains("\"$parent\"/bin/app"), "{}", sub.script);
    }

    #[test]
    fn expands_literal_variables_and_pairs_source_urls() {
        let root = tempfile::tempdir().unwrap();
        let hash = "a".repeat(64);
        recipe(
            root.path(),
            "composed",
            &format!(
                "_MAJOR_VERSION=1.10\n\
                 TERMUX_PKG_VERSION=${{_MAJOR_VERSION}}.8\n\
                 TERMUX_PKG_REVISION=2\n\
                 TERMUX_PKG_SRCURL=(\n\
                 https://example.invalid/composed-1.10.8.tar.gz\n\
                 https://mirror.invalid/composed-1.10.8.tar.gz\n\
                 )\n\
                 TERMUX_PKG_SHA256=({hash} {hash})\n"
            ),
        );
        let translation = translate(root.path()).unwrap();
        let derived = &translation.derivations[0];
        assert_eq!(derived.name, "composed");
        assert_eq!(derived.version, "1.10.8-2");
        assert_eq!(derived.sources.len(), 2, "both mirrors are hydrated");
        assert!(derived
            .sources
            .iter()
            .all(|source| source.sha256 == hash));
        assert!(translation.unsourced_recipes.is_empty());

        let plan = translation.plan_json();
        let entry = &plan["derivations"][0];
        assert_eq!(entry["sources"], serde_json::json!([]));
        assert_eq!(entry["source_urls"].as_array().unwrap().len(), 2);

        // A git source has no sha256 to verify, so it is named as unsourced
        // rather than turned into a fetch the builder cannot check.
        let git = tempfile::tempdir().unwrap();
        recipe(
            git.path(),
            "fromgit",
            "TERMUX_PKG_VERSION=1\nTERMUX_PKG_SRCURL=git+https://example.invalid/x.git\n",
        );
        let translation = translate(git.path()).unwrap();
        assert!(translation.derivations[0].sources.is_empty());
        assert_eq!(translation.unsourced_recipes.len(), 1);
    }

    #[test]
    fn expands_recipe_variables_in_source_urls_and_skips_command_substitution() {
        let root = tempfile::tempdir().unwrap();
        let hash = "b".repeat(64);
        recipe(
            root.path(),
            "versioned",
            &format!(
                "TERMUX_PKG_VERSION=1.2.3\n\
                 TERMUX_PKG_SRCURL=\"https://example.invalid/app-${{TERMUX_PKG_VERSION%.*}}.tar.gz\"\n\
                 TERMUX_PKG_SHA256={hash}\n"
            ),
        );
        let translation = translate(root.path()).unwrap();
        let derived = &translation.derivations[0];
        assert_eq!(
            derived.sources,
            vec![Source {
                url: "https://example.invalid/app-1.2.tar.gz".to_string(),
                sha256: hash.clone(),
            }]
        );
        assert!(translation.unsourced_recipes.is_empty());

        let dynamic = tempfile::tempdir().unwrap();
        recipe(
            dynamic.path(),
            "dynamic",
            &format!(
                "TERMUX_PKG_VERSION=1\n\
                 TERMUX_PKG_SRCURL=https://example.invalid/$(date).tar.gz\n\
                 TERMUX_PKG_SHA256={hash}\n"
            ),
        );
        let translation = translate(dynamic.path()).unwrap();
        assert!(translation.derivations[0].sources.is_empty());
        assert_eq!(translation.unsourced_recipes.len(), 1);
    }

    #[test]
    fn writes_a_plan_and_one_script_per_derivation() {
        let root = fixture();
        let translation = translate(root.path()).unwrap();
        let out = tempfile::tempdir().unwrap();
        let plan = out.path().join("plan.json");
        let scripts = out.path().join("scripts");
        translation.write(&plan, &scripts).unwrap();

        let parsed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&plan).unwrap()).unwrap();
        let derivations = parsed["derivations"].as_array().unwrap();
        assert_eq!(derivations.len(), 3);
        assert_eq!(derivations[0]["name"], "app");
        assert_eq!(derivations[0]["builder_symbol"], "stdenv.build");
        assert_eq!(derivations[0]["dependencies"], serde_json::json!(["libfoo"]));
        for derived in &translation.derivations {
            let script = std::fs::read_to_string(scripts.join(format!("{}.sh", derived.name)));
            assert!(script.is_ok(), "{} has no stage script", derived.name);
        }

        // A plan this translator writes is one `avm-eval` can resolve.
        let entries: Vec<avm_eval::Derivation> =
            serde_json::from_value(parsed["derivations"].clone()).unwrap();
        let mut eval = avm_eval::Plan::new();
        for entry in entries {
            eval.insert(entry).unwrap();
        }
        let order = eval.resolve(None).unwrap().order;
        assert_eq!(order, ["libfoo", "app", "app-tools"]);
    }

    #[test]
    fn a_tier_selects_its_members_and_their_dependencies() {
        let root = fixture();
        let translation = translate(root.path()).unwrap();
        let manifest = TierManifest {
            schema: 1,
            arch: "aarch64".into(),
            tiers: vec![
                Tier {
                    tier: 0,
                    name: "bootstrap".into(),
                    max_bytes: 30_000_000,
                    members: vec!["app".into()],
                    remainder: false,
                },
                Tier {
                    tier: 1,
                    name: "rest".into(),
                    max_bytes: 150_000_000,
                    members: vec!["app".into(), "absent".into()],
                    remainder: false,
                },
                Tier {
                    tier: 2,
                    name: "optional-full".into(),
                    max_bytes: 1,
                    members: Vec::new(),
                    remainder: true,
                },
            ],
        };

        let tier0 = translation.select_tier(&manifest, 0).unwrap();
        let names: Vec<&str> = tier0
            .translation
            .derivations
            .iter()
            .map(|derived| derived.name.as_str())
            .collect();
        assert_eq!(names, ["app", "libfoo"], "a dependency comes with its member");
        assert!(tier0.missing.is_empty());

        let tier1 = translation.select_tier(&manifest, 1).unwrap();
        assert_eq!(tier1.missing, ["absent".to_string()]);
        assert_eq!(tier1.translation.derivations.len(), 2);

        assert_eq!(
            translation
                .select_tier(&manifest, 2)
                .unwrap()
                .translation,
            translation,
            "a remainder tier selects the whole set"
        );
        assert!(translation.select_tier(&manifest, 9).is_err());
    }

    #[test]
    fn the_committed_aarch64_tier_manifest_is_ordered_and_within_budget() {
        let manifest =
            TierManifest::parse(include_str!("../../termux/tiers/aarch64.json")).unwrap();
        assert_eq!(manifest.arch, "aarch64");
        let numbers: Vec<u32> = manifest.tiers.iter().map(|tier| tier.tier).collect();
        assert_eq!(numbers, [0, 1, 2, 3], "tiers run in build order");

        let mut budgets = Vec::new();
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        for tier in &manifest.tiers {
            budgets.push(tier.max_bytes);
            if tier.remainder {
                assert!(tier.members.is_empty(), "the remainder names no members");
            }
            for member in &tier.members {
                assert!(!member.is_empty());
                assert!(
                    seen.insert(member.as_str()),
                    "`{member}` is staged twice"
                );
            }
        }
        assert!(budgets.windows(2).all(|pair| pair[0] < pair[1]));

        let tier0 = manifest.tier(0).unwrap();
        assert_eq!(tier0.members.len(), 15);
        assert_eq!(tier0.max_bytes, 30_000_000);
        let tier1 = manifest.tier(1).unwrap();
        for name in [
            "foot",
            "libwayland",
            "libxkbcommon",
            "fontconfig",
            "git",
            "ripgrep",
            "curl",
        ] {
            assert!(tier1.members.iter().any(|member| member == name), "{name}");
        }
        let tier2 = manifest.tier(2).unwrap();
        for name in [
            "clang",
            "llvm",
            "rust",
            "rust-analyzer",
            "python",
            "cmake",
            "ninja",
            "nodejs",
            "make",
        ] {
            assert!(tier2.members.iter().any(|member| member == name), "{name}");
        }
        assert!(manifest.tier(3).unwrap().remainder);
    }

    #[test]
    fn parses_array_versions_and_indexed_source_urls() {
        let root = tempfile::tempdir().unwrap();
        let hash = "c".repeat(64);
        recipe(
            root.path(),
            "arrayed",
            &format!(
                "TERMUX_PKG_VERSION=()\n\
                 TERMUX_PKG_VERSION+=(29)\n\
                 TERMUX_PKG_VERSION+=(4)\n\
                 TERMUX_PKG_REVISION=1\n\
                 TERMUX_PKG_SRCURL=(https://example.invalid/v${{TERMUX_PKG_VERSION[0]}}.tar.gz\n\
                 https://example.invalid/w${{TERMUX_PKG_VERSION[1]}}.tar.gz)\n\
                 TERMUX_PKG_SHA256=({hash} {hash})\n"
            ),
        );
        let translation = translate(root.path()).unwrap();
        let derived = &translation.derivations[0];
        assert_eq!(derived.version, "29-1");
        assert_eq!(derived.sources.len(), 2);
        assert_eq!(
            derived.sources[0].url,
            "https://example.invalid/v29.tar.gz"
        );
        assert_eq!(
            derived.sources[1].url,
            "https://example.invalid/w4.tar.gz"
        );
        assert!(translation.unsourced_recipes.is_empty());
    }

    #[test]
    fn refuses_a_version_it_cannot_copy_without_a_shell() {
        let root = tempfile::tempdir().unwrap();
        recipe(
            root.path(),
            "dynamic",
            "TERMUX_PKG_VERSION=$(git describe)\n",
        );
        let error = translate(root.path()).unwrap_err().to_string();
        assert!(error.contains("TERMUX_PKG_VERSION"), "{error}");
        assert!(error.contains("not a literal"), "{error}");
    }
}
