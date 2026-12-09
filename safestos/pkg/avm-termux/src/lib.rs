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

/// One derivation the translator emits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Derived {
    pub name: String,
    pub version: String,
    /// Names of other derivations in the same plan, sorted.
    pub dependencies: Vec<String>,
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
    /// present, sorted by name, with an empty `sources` list (the recipe's
    /// downloads are not store digests) and the recipe's own environment left
    /// to the stage script.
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
            std::fs::write(path, format!("#!/bin/sh\n{}\n", derived.script))?;
        }
        Ok(())
    }
}

/// Translates every recipe directory under `recipes` (a directory holding
/// `<package>/build.sh`).
pub fn translate(recipes: &Path) -> Result<Translation, Error> {
    let mut package_dirs: Vec<PathBuf> = std::fs::read_dir(recipes)?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("build.sh").is_file())
        .collect();
    package_dirs.sort();

    let mut recipes_by_name: BTreeMap<String, (PathBuf, String)> = BTreeMap::new();
    let mut subpackages: Vec<(String, PathBuf, String)> = Vec::new();
    let mut translations: Vec<Derived> = Vec::new();
    let mut skipped: BTreeSet<String> = BTreeSet::new();

    // The set of names a plan can resolve: the recipe directory names and the
    // package names those recipes declare, plus subpackage names.
    let mut known: BTreeSet<String> = BTreeSet::new();
    let mut raw: Vec<(PathBuf, String, BTreeMap<String, String>)> = Vec::new();
    for dir in &package_dirs {
        let text = std::fs::read_to_string(dir.join("build.sh"))?;
        let name = field(&text, "TERMUX_PKG_NAME")
            .unwrap_or_else(|| dir.file_name().unwrap().to_string_lossy().into_owned());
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

    for (dir, name, _) in &raw {
        let text = std::fs::read_to_string(dir.join("build.sh"))?;
        let version = literal_version(&text, dir)?;
        let full = field(&text, "TERMUX_PKG_FULLVERSION").unwrap_or_else(|| version.clone());
        let mut wants = dependencies(&text);
        let mut deps = Vec::new();
        for dep in wants.drain(..) {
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
        let mut deps = vec![parent.clone()];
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
            script,
            recipe: file.clone(),
        });
    }

    translations.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Translation {
        derivations: translations,
        skipped_dependencies: skipped,
    })
}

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
         # Steps the recipe does not define default to `make` then\n\
         # `make install PREFIX=$TERMUX_PREFIX`; fetch/patch steps are the\n\
         # caller's job (the plan's `sources`).\n\
         set -eu\n\
         export TERMUX_ARCH=\"${{TERMUX_ARCH:-aarch64}}\"\n\
         export TERMUX_ANDROID_MIN_SDK_VERSION=\"${{TERMUX_ANDROID_MIN_SDK_VERSION:-26}}\"\n\
         export TERMUX_PREFIX=\"$out\"\n\
         export TERMUX_PKG_BUILDER_DIR='{}'\n\
         export TERMUX_PKG_BUILDDIR=\"$PWD\"\n\
         export TERMUX_PKG_SRCDIR=\"$PWD/src\"\n\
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
    out.push_str(
        "set -a\n\
         . \"$TERMUX_PKG_BUILDER_DIR/build.sh\"\n\
         set +a\n\
         command -v termux_step_make >/dev/null 2>&1 || termux_step_make() {\n\
             make -j\"${TERMUX_PKG_MAKE_PROCESSES:-1}\"\n\
         }\n\
         command -v termux_step_make_install >/dev/null 2>&1 || termux_step_make_install() {\n\
             make install PREFIX=\"$TERMUX_PREFIX\"\n\
         }\n\
         cd \"$TERMUX_PKG_SRCDIR\"\n\
         for step in termux_step_pre_configure termux_step_configure \\\n\
             termux_step_post_configure termux_step_pre_make termux_step_make \\\n\
             termux_step_make_install termux_step_post_make_install; do\n\
             if command -v \"$step\" >/dev/null 2>&1; then \"$step\"; fi\n\
         done\n",
    );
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
    let version = field(text, "TERMUX_PKG_VERSION").ok_or_else(|| Error::Field {
        recipe: recipe.to_path_buf(),
        field: "TERMUX_PKG_VERSION".into(),
        message: "missing (the translator reads a literal assignment)".into(),
    })?;
    if version.is_empty() || version.contains("$(") || version.starts_with('$') {
        return Err(Error::Field {
            recipe: recipe.to_path_buf(),
            field: "TERMUX_PKG_VERSION".into(),
            message: format!("`{version}` is not a literal to copy without evaluating the shell"),
        });
    }
    Ok(match field(text, "TERMUX_PKG_REVISION") {
        Some(revision) if !revision.is_empty() && revision != "0" => {
            format!("{version}-{revision}")
        }
        _ => version,
    })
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
        if let Some(value) = field(text, key) {
            out.extend(
                value
                    .split([',', ' ', '\n', '\t', '"'])
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(str::to_string),
            );
        }
    }
    out
}

/// A literal shell assignment: the first complete line that assigns `key`.
fn field(text: &str, key: &str) -> Option<String> {
    for raw in text.lines() {
        let line = raw.trim_start();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let rest = match line.strip_prefix(key) {
            Some(rest) => rest,
            None => continue,
        };
        let rest = rest.trim_start();
        let Some(value) = rest.strip_prefix('=') else {
            continue;
        };
        return Some(unquote(value.trim()));
    }
    None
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
             TERMUX_PKG_DEPENDS=\"libfoo, termux-tools\"\n\
             termux_step_make() { make -j1; }\n",
        );
        std::fs::write(
            root.path().join("app").join("app-tools.subpackage.sh"),
            "TERMUX_SUBPKG_INCLUDE=\"bin/app\"\nTERMUX_SUBPKG_DEPENDS=libfoo\n",
        )
        .unwrap();
        root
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
        assert_eq!(app.dependencies, vec!["libfoo".to_string()]);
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
            "wayland",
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
        ] {
            assert!(tier2.members.iter().any(|member| member == name), "{name}");
        }
        assert!(manifest.tier(3).unwrap().remainder);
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
