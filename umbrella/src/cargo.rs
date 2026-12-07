//! U05: select the *exact* Cargo artifact the project asked for.
//!
//! The old selection took the first shared-library filename anywhere in
//! cargo's JSON stream. That is not an identity: a proc-macro is also a
//! `.so`, a dependency can emit a cdylib of its own, and two `cdylib`
//! targets in one workspace are both plausible. The fix is to state what
//! was wanted — package and target name, taken from `cargo metadata` for the
//! crate directory — and then refuse when the stream offers zero or several
//! matches instead of silently picking one.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The Cargo profile umbrella builds with. `Dev` is cargo's default profile,
/// `Release` is `--release`; the prototype hardcoded release, so it stays the
/// default when the flag is absent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Profile {
    Dev,
    #[default]
    Release,
}

impl Profile {
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Dev => "dev",
            Profile::Release => "release",
        }
    }

    pub fn parse(text: &str) -> Result<Profile, String> {
        match text {
            "dev" | "debug" => Ok(Profile::Dev),
            "release" => Ok(Profile::Release),
            other => Err(format!(
                "unknown profile `{other}`; the build profiles are `dev` and `release`"
            )),
        }
    }
}

/// Everything the build step is allowed to vary, stated explicitly rather
/// than read from the environment or hardcoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildRequest {
    pub crate_dir: PathBuf,
    /// `Some` selects one workspace member; `None` builds the crate directory's
    /// default members.
    pub package: Option<String>,
    pub target_dir: Option<PathBuf>,
    pub profile: Profile,
    pub features: Vec<String>,
    pub locked: bool,
    pub offline: bool,
}

impl BuildRequest {
    pub fn new(crate_dir: PathBuf) -> Self {
        BuildRequest {
            crate_dir,
            package: None,
            target_dir: None,
            profile: Profile::default(),
            features: Vec::new(),
            locked: false,
            offline: false,
        }
    }
}

/// The exact `cargo build` argv (after `cargo`) for `request`.
///
/// Arguments are kept as separate `OsString`s end to end: a feature list that
/// contains a space stays one argument, and no shell ever sees them.
pub fn build_args(request: &BuildRequest) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["build".into(), "--message-format=json".into()];
    if request.profile == Profile::Release {
        args.push("--release".into());
    }
    if let Some(dir) = &request.target_dir {
        args.push("--target-dir".into());
        args.push(dir.as_os_str().to_owned());
    }
    if let Some(package) = &request.package {
        args.push("--package".into());
        args.push(package.into());
    }
    for feature in &request.features {
        args.push("--features".into());
        args.push(feature.into());
    }
    if request.locked {
        args.push("--locked".into());
    }
    if request.offline {
        args.push("--offline".into());
    }
    args
}

/// Variables that change what `rustc` receives without appearing in umbrella's
/// argv. They are *recorded* so a build can be reproduced, and wrappers are
/// *refused*: a wrapper replaces the compiler, so the artifact no longer
/// corresponds to the toolchain the rest of the evidence names.
pub const BUILD_AFFECTING_VARS: &[&str] = &[
    "RUSTFLAGS",
    "CARGO_ENCODED_RUSTFLAGS",
    "CARGO_BUILD_TARGET",
    "RUSTC",
    "RUSTC_WRAPPER",
    "RUSTC_WORKSPACE_WRAPPER",
    "CARGO_BUILD_RUSTFLAGS",
];

/// Returns the recorded `(name, value)` pairs for the build-affecting
/// variables that are set, or refuses a compiler wrapper.
pub fn build_environment<'a, I>(vars: I) -> Result<Vec<(String, String)>, String>
where
    I: IntoIterator<Item = (&'a str, &'a str)>,
{
    let mut recorded = Vec::new();
    for (name, value) in vars {
        if !BUILD_AFFECTING_VARS.contains(&name) {
            continue;
        }
        if name == "RUSTC_WRAPPER" || name == "RUSTC_WORKSPACE_WRAPPER" {
            return Err(format!(
                "{name} is set to `{value}`; a compiler wrapper changes what the loaded \
                 artifact was built by, so umbrella refuses to build through one"
            ));
        }
        recorded.push((name.to_string(), value.to_string()));
    }
    recorded.sort();
    Ok(recorded)
}

/// PKG07: the strict build policy. Recording a build-affecting variable keys
/// the cache, but does not make the build reproducible against a named
/// toolchain: `RUSTFLAGS`, `CARGO_BUILD_TARGET` and `RUSTC` reach the compiler
/// through `process::isolate_env`'s allowlist, and a `.cargo/config{,.toml}`
/// changes the build without appearing in the environment at all. With
/// `--deny-build-overrides` the run refuses either one before cargo is spawned;
/// without it the values stay recorded and reported.
pub fn deny_build_overrides(
    recorded: &[(String, String)],
    configs: &[PathBuf],
) -> Result<(), String> {
    if let Some((name, value)) = recorded.first() {
        return Err(format!(
            "{name}={value} changes what rustc receives, and --deny-build-overrides \
             refuses a build whose compiler inputs come from the environment; unset it \
             (or drop the flag to record it instead)"
        ));
    }
    if let Some(config) = configs.first() {
        return Err(format!(
            "{} is a cargo config that can change the build, and \
             --deny-build-overrides refuses it; remove it (or drop the flag to record \
             it instead)",
            config.display()
        ));
    }
    Ok(())
}

/// Cargo config files that would silently change the build: every
/// `.cargo/config{,.toml}` from the crate directory up to the filesystem
/// root, nearest first. Cargo merges them, so all of them are reported.
pub fn cargo_config_files(crate_dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for dir in crate_dir.ancestors() {
        for name in ["config.toml", "config"] {
            let path = dir.join(".cargo").join(name);
            if path.is_file() {
                found.push(path);
            }
        }
    }
    found
}

/// The package and target umbrella intends to load.
///
/// `package_id` is compared verbatim: cargo's id for a path dependency can be
/// `path+file:///dir#0.1.0`, with no package name in it at all, so extracting
/// a name from the id is not an identity. `package` is only for messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub package_id: String,
    pub package: String,
    pub target: String,
}

fn is_shared_library(path: &str) -> bool {
    path.ends_with(".so") || path.ends_with(".dylib") || path.ends_with(".dll")
}

/// The platform an ELF artifact declares about itself, read from its header.
///
/// U27: the header carries four facts the loader depends on — pointer width
/// (`EI_CLASS`), byte order (`EI_DATA`), target machine (`e_machine`) and the
/// ABI it was linked for (`EI_OSABI`). They are checked *separately* because
/// each one fails on its own: a 64-bit host cannot run a 32-bit image and vice
/// versa, a big-endian image is not mappable on a little-endian host, and two
/// ELFs can share a machine while being built for different operating systems
/// (`x86_64` FreeBSD and `x86_64` Linux both say `e_machine` 62).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ElfPlatform {
    /// 32 or 64 — the width `EI_CLASS` names.
    pub pointer_bits: u8,
    pub little_endian: bool,
    pub machine: u16,
    /// The `EI_OSABI` byte, the ABI the image was linked against.
    pub osabi: u8,
}

impl ElfPlatform {
    /// A one-line rendering for the run's stderr, naming every checked fact.
    pub fn describe(&self) -> String {
        format!(
            "ELF{} {}, {}, ABI {} (e_machine {})",
            self.pointer_bits,
            if self.little_endian {
                "little-endian"
            } else {
                "big-endian"
            },
            elf_machine_name(self.machine),
            elf_osabi_name(self.osabi),
            self.machine
        )
    }
}

/// The ABI byte values a Linux loader admits: System V (0, what rustc emits)
/// and GNU/Linux (3). Every other value names another OS's userspace ABI.
fn linux_loadable_osabi(osabi: u8) -> bool {
    osabi == 0 || osabi == 3
}

fn elf_machine_name(machine: u16) -> &'static str {
    match machine {
        62 => "x86-64",
        183 => "AArch64",
        3 => "i386",
        40 => "ARM",
        243 => "RISC-V",
        _ => "unknown machine",
    }
}

fn elf_osabi_name(osabi: u8) -> &'static str {
    match osabi {
        0 => "System V",
        2 => "NetBSD",
        3 => "GNU/Linux",
        6 => "Solaris",
        9 => "FreeBSD",
        _ => "unknown ABI",
    }
}

/// U06b/BLD05/U27: refuse an artifact this host cannot map *before* `dlopen`.
///
/// The extension is not evidence — a `.so` could be a Mach-O, a PE, or an ELF
/// for another machine, pointer width, byte order or operating system. The
/// first bytes decide: an ELF header whose four platform facts match the host
/// is the only shape a Linux host can load. Other platforms get the same check
/// against their format's magic, so the refusal is not Linux-only.
///
/// The validated platform is returned (on Linux) so the run can record *what*
/// was checked instead of asserting a check happened.
pub fn validate_host_shared_library(path: &Path) -> Result<Option<ElfPlatform>, String> {
    let bytes = std::fs::read(path).map_err(|e| {
        format!(
            "cannot read selected artifact {} before mapping it: {e}",
            path.display()
        )
    })?;
    let prefix = bytes.get(..64).unwrap_or(&bytes);
    if cfg!(target_os = "linux") {
        if prefix.get(..4) != Some(b"\x7fELF") {
            return Err(format!(
                "selected artifact {} is not an ELF shared library; refusing to map it",
                path.display()
            ));
        }
        if prefix.len() < 20 {
            return Err(format!(
                "selected artifact {} is too short to hold an ELF header; refusing to map it",
                path.display()
            ));
        }
        let machine = host_elf_machine().ok_or_else(|| {
            format!(
                "this host architecture has no ELF machine check for {}; refusing \
                 to map an unverified artifact",
                path.display()
            )
        })?;
        let endian = prefix.get(5).copied().unwrap_or(0);
        if endian != 1 {
            return Err(format!(
                "selected artifact {} is not a little-endian ELF; refusing to map it",
                path.display()
            ));
        }
        let got = u16::from_le_bytes([prefix[18], prefix[19]]);
        if got != machine {
            return Err(format!(
                "selected artifact {} is built for ELF machine {}, this host is {} \
                 ({}); refusing to map a foreign-architecture library",
                path.display(),
                got,
                machine,
                std::env::consts::ARCH
            ));
        }
        let pointer_bits = match prefix[4] {
            1 => 32,
            2 => 64,
            other => {
                return Err(format!(
                    "selected artifact {} declares unknown ELF class {other} (EI_CLASS); \
                     refusing to map an image of unknown pointer width",
                    path.display()
                ));
            }
        };
        let host_bits: u8 = (std::mem::size_of::<usize>() * 8) as u8;
        if pointer_bits != host_bits {
            return Err(format!(
                "selected artifact {} is a {pointer_bits}-bit ELF, this host executes \
                 {host_bits}-bit code ({}); refusing to map it",
                path.display(),
                std::env::consts::ARCH
            ));
        }
        let osabi = prefix[7];
        if !linux_loadable_osabi(osabi) {
            return Err(format!(
                "selected artifact {} is an ELF for {} (EI_OSABI {osabi}), not a Linux \
                 image this host can link against; refusing to map it",
                path.display(),
                elf_osabi_name(osabi)
            ));
        }
        return Ok(Some(ElfPlatform {
            pointer_bits,
            little_endian: true,
            machine: got,
            osabi,
        }));
    } else if cfg!(target_os = "macos") {
        let magic = prefix.get(..4).unwrap_or(&[]);
        if magic != [0xcf, 0xfa, 0xed, 0xfe] && magic != [0xfe, 0xed, 0xfa, 0xcf] {
            return Err(format!(
                "selected artifact {} is not a Mach-O image; refusing to map it",
                path.display()
            ));
        }
    } else if cfg!(target_os = "windows") {
        if prefix.get(..2) != Some(b"MZ") {
            return Err(format!(
                "selected artifact {} is not a PE image; refusing to map it",
                path.display()
            ));
        }
    }
    Ok(None)
}

fn host_elf_machine() -> Option<u16> {
    match std::env::consts::ARCH {
        "x86_64" => Some(62),
        "aarch64" => Some(183),
        "x86" => Some(3),
        "arm" => Some(40),
        "riscv64" => Some(243),
        _ => None,
    }
}

/// Read the crate directory's own identity from `cargo metadata --no-deps`
/// output: exactly one package at that directory, and exactly one `cdylib`
/// target in it.
pub fn wanted_from_metadata(metadata: &str, package_dir: &Path) -> Result<Wanted, String> {
    wanted_from_metadata_for(metadata, package_dir, None)
}

/// Same, but `package` (from `--cargo-package`) selects the workspace member
/// by name instead of requiring exactly one package at the directory.
pub fn wanted_from_metadata_for(
    metadata: &str,
    package_dir: &Path,
    package: Option<&str>,
) -> Result<Wanted, String> {
    let v: serde_json::Value = serde_json::from_str(metadata)
        .map_err(|e| format!("cargo metadata is not valid JSON: {e}"))?;
    let packages = v["packages"]
        .as_array()
        .ok_or_else(|| "cargo metadata carries no `packages` array".to_string())?;
    let mut found: Vec<&serde_json::Value> = Vec::new();
    for candidate in packages {
        if let Some(name) = package {
            if candidate["name"].as_str() == Some(name) {
                found.push(candidate);
            }
            continue;
        }
        let Some(manifest) = candidate["manifest_path"].as_str() else {
            continue;
        };
        if Path::new(manifest).parent() == Some(package_dir) {
            found.push(candidate);
        }
    }
    let package = match found.as_slice() {
        [] => {
            return Err(match package {
                Some(name) => format!(
                    "cargo metadata names no package `{name}` for {}",
                    package_dir.display()
                ),
                None => format!(
                    "cargo metadata names no package at {}",
                    package_dir.display()
                ),
            })
        }
        [one] => *one,
        many => {
            return Err(format!(
                "cargo metadata names {} packages ({}); pass one explicitly",
                many.len(),
                many.iter()
                    .filter_map(|p| p["name"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))
        }
    };
    let package_name = package["name"]
        .as_str()
        .ok_or_else(|| "cargo metadata package has no name".to_string())?;
    let package_id = package["id"]
        .as_str()
        .ok_or_else(|| format!("cargo metadata package `{package_name}` has no id"))?;
    let targets = package["targets"]
        .as_array()
        .ok_or_else(|| format!("cargo metadata package `{package_name}` has no targets"))?;
    let cdylibs: Vec<&str> = targets
        .iter()
        .filter(|t| {
            t["kind"]
                .as_array()
                .map(|kinds| kinds.iter().any(|k| k == "cdylib"))
                .unwrap_or(false)
        })
        .filter_map(|t| t["name"].as_str())
        .collect();
    match cdylibs.as_slice() {
        [] => Err(format!(
            "cargo metadata package `{package_name}` declares no cdylib target; \
             umbrella can only load a shared library"
        )),
        [target] => Ok(Wanted {
            package_id: package_id.to_string(),
            package: package_name.to_string(),
            target: target.to_string(),
        }),
        many => Err(format!(
            "cargo metadata package `{package_name}` declares {} cdylib targets ({}); \
             which one umbrella should load is not stated",
            many.len(),
            many.join(", ")
        )),
    }
}

/// Select the shared-library artifact for `wanted`, or explain why the stream
/// does not identify exactly one. A dependency's cdylib, a proc-macro and a
/// second target in the same package are all *not* this artifact.
pub fn select_shared_artifact(stream: &str, wanted: &Wanted) -> Result<PathBuf, String> {
    let mut selected: Vec<PathBuf> = Vec::new();
    let mut matched_target_without_library = false;
    let mut seen: Vec<String> = Vec::new();
    let mut build_failed: Option<String> = None;
    for (index, line) in stream.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let v: serde_json::Value = serde_json::from_str(line).map_err(|e| {
            format!(
                "cargo stream line {} is not JSON ({e}); refusing to guess the artifact",
                index + 1
            )
        })?;
        if v["reason"] == "build-finished" {
            // U06b: a stream that says the build failed cannot be evidence of
            // an artifact, even if an artifact line appeared before it.
            if v["success"].as_bool() != Some(true) {
                build_failed = Some(format!(
                    "cargo reported build-finished success={} on line {}",
                    v["success"],
                    index + 1
                ));
            }
            continue;
        }
        if v["reason"] != "compiler-artifact" {
            continue;
        }
        let package_id = v["package_id"].as_str().unwrap_or("");
        let target = v["target"]["name"].as_str().unwrap_or("");
        if package_id != wanted.package_id || target != wanted.target {
            let entry = format!("{package_id}:{target}");
            if !seen.contains(&entry) {
                seen.push(entry);
            }
            continue;
        }
        let mut library: Option<PathBuf> = None;
        for filename in v["filenames"].as_array().into_iter().flatten() {
            if let Some(path) = filename.as_str() {
                if is_shared_library(path) {
                    library = Some(PathBuf::from(path));
                }
            }
        }
        match library {
            Some(path) => {
                // U06b/UR19: a shared-library filename is not enough — the
                // matched event must declare a `cdylib` target kind, or the
                // artifact is not the one umbrella may map.
                let is_cdylib = v["target"]["kind"]
                    .as_array()
                    .map(|kinds| kinds.iter().any(|k| k == "cdylib"))
                    .unwrap_or(false);
                if !is_cdylib {
                    return Err(format!(
                        "cargo's artifact for `{}`/`{}` names {} but does not declare a \
                         `cdylib` target kind; refusing to select it",
                        wanted.package,
                        wanted.target,
                        path.display()
                    ));
                }
                if !selected.contains(&path) {
                    selected.push(path);
                }
            }
            None => matched_target_without_library = true,
        }
    }
    if let Some(failure) = build_failed {
        return Err(format!(
            "cargo build did not finish successfully ({failure}); refusing to select an \
             artifact from that stream"
        ));
    }
    match selected.as_slice() {
        [one] => Ok(one.clone()),
        [] if matched_target_without_library => Err(format!(
            "cargo compiled `{}`/`{}` but reported no shared-library filename; \
             the target is not a cdylib umbrella can load",
            wanted.package, wanted.target
        )),
        [] => Err(format!(
            "cargo reported no artifact for `{}`/`{}`; artifacts seen: {}",
            wanted.package,
            wanted.target,
            if seen.is_empty() {
                "none".to_string()
            } else {
                seen.join(", ")
            }
        )),
        many => Err(format!(
            "cargo reported {} shared libraries for `{}`/`{}` ({}); \
             refusing to pick one",
            many.len(),
            wanted.package,
            wanted.target,
            many.iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artifact(package_id: &str, target: &str, filenames: &[&str]) -> String {
        serde_json::json!({
            "reason": "compiler-artifact",
            "package_id": package_id,
            "target": {"name": target, "kind": ["cdylib"]},
            "filenames": filenames,
        })
        .to_string()
    }

    fn wanted() -> Wanted {
        Wanted {
            package_id: "path+file:///w#rscrate@0.1.0".into(),
            package: "rscrate".into(),
            target: "rscrate".into(),
        }
    }

    #[test]
    fn selects_the_wanted_target_and_ignores_other_shared_libraries() {
        let stream = [
            // A proc-macro is a shared library too, and cargo lists it first.
            r#"{"reason":"compiler-artifact","package_id":"path+file:///w#procmacro@0.1.0","target":{"name":"procmacro","kind":["proc-macro"]},"filenames":["/w/target/release/libprocmacro.so"]}"#.to_string(),
            // A dependency's cdylib must not win either.
            artifact("path+file:///w#dep@0.1.0", "dep", &["/w/target/release/libdep.so"]),
            artifact("path+file:///w#rscrate@0.1.0", "rscrate", &["/w/target/release/librscrate.so"]),
            r#"{"reason":"build-finished","success":true}"#.to_string(),
        ]
        .join("\n");
        let path = select_shared_artifact(&stream, &wanted()).expect("one exact match");
        assert_eq!(path, PathBuf::from("/w/target/release/librscrate.so"));
    }

    #[test]
    fn refuses_when_the_wanted_target_is_absent() {
        let stream = artifact("path+file:///w#dep@0.1.0", "dep", &["/w/libdep.so"]);
        let err = select_shared_artifact(&stream, &wanted()).unwrap_err();
        assert!(err.contains("no artifact for `rscrate`/`rscrate`"), "{err}");
        assert!(
            err.contains("#dep@0.1.0:dep"),
            "the diagnostic must name what was seen: {err}"
        );
    }

    #[test]
    fn refuses_two_shared_libraries_for_one_target() {
        let stream = [
            artifact(
                "path+file:///w#rscrate@0.1.0",
                "rscrate",
                &["/a/librscrate.so"],
            ),
            artifact(
                "path+file:///w#rscrate@0.1.0",
                "rscrate",
                &["/b/librscrate.so"],
            ),
        ]
        .join("\n");
        let err = select_shared_artifact(&stream, &wanted()).unwrap_err();
        assert!(err.contains("2 shared libraries"), "{err}");
        assert!(
            err.contains("/a/librscrate.so") && err.contains("/b/librscrate.so"),
            "{err}"
        );
    }

    #[test]
    fn refuses_a_matching_artifact_that_is_not_shared() {
        let stream = artifact(
            "path+file:///w#rscrate@0.1.0",
            "rscrate",
            &["/w/librscrate.rlib"],
        );
        let err = select_shared_artifact(&stream, &wanted()).unwrap_err();
        assert!(err.contains("no shared-library filename"), "{err}");
    }

    #[test]
    fn refuses_a_stream_whose_build_finished_unsuccessfully() {
        let stream = [
            artifact(
                "path+file:///w#rscrate@0.1.0",
                "rscrate",
                &["/w/target/release/librscrate.so"],
            ),
            r#"{"reason":"build-finished","success":false}"#.to_string(),
        ]
        .join("\n");
        let err = select_shared_artifact(&stream, &wanted()).unwrap_err();
        assert!(err.contains("did not finish successfully"), "{err}");
    }

    #[test]
    fn refuses_a_matched_artifact_whose_target_kind_is_not_cdylib() {
        let stream = r#"{"reason":"compiler-artifact","package_id":"path+file:///w#rscrate@0.1.0","target":{"name":"rscrate","kind":["bin"]},"filenames":["/w/librscrate.so"]}"#;
        let err = select_shared_artifact(stream, &wanted()).unwrap_err();
        assert!(err.contains("does not declare a `cdylib` target kind"), "{err}");
    }

    #[test]
    fn a_non_elf_artifact_is_refused_before_mapping() {
        let path = std::env::temp_dir().join(format!(
            "umbrella-not-elf-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::write(&path, b"not an elf image at all").unwrap();
        let err = validate_host_shared_library(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(err.contains("not an ELF"), "{err}");
    }

    #[test]
    fn a_foreign_architecture_elf_is_refused_before_mapping() {
        if !cfg!(target_os = "linux") {
            return;
        }
        let path = std::env::temp_dir().join(format!(
            "umbrella-foreign-elf-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut header = vec![0u8; 64];
        header[..4].copy_from_slice(b"\x7fELF");
        header[5] = 1; // little-endian
        let foreign: u16 = if cfg!(target_arch = "x86_64") { 183 } else { 62 };
        header[18..20].copy_from_slice(&foreign.to_le_bytes());
        std::fs::write(&path, &header).unwrap();
        let err = validate_host_shared_library(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(err.contains("foreign-architecture"), "{err}");
    }

    /// U27: a header with the host's machine but a non-64-bit `EI_CLASS` is a
    /// 32-bit image, and a 64-bit host cannot execute it. The class is checked
    /// on its own because a same-machine ELF can still be the other width.
    #[test]
    fn a_thirty_two_bit_elf_is_refused_on_a_sixty_four_bit_host() {
        if !cfg!(target_os = "linux") || std::mem::size_of::<usize>() != 8 {
            return;
        }
        let path = write_elf_header("umbrella-elf32", host_elf_machine().unwrap(), 1, 1, 0);
        let err = validate_host_shared_library(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(err.contains("is a 32-bit ELF"), "{err}");
        assert!(err.contains("this host executes 64-bit code"), "{err}");
    }

    /// The same machine and width, another operating system: `e_machine` 62 is
    /// shared by x86-64 Linux and x86-64 FreeBSD, so only `EI_OSABI` says the
    /// image was linked for a userspace this host does not have.
    #[test]
    fn an_elf_linked_for_another_operating_system_is_refused() {
        if !cfg!(target_os = "linux") {
            return;
        }
        let path = write_elf_header("umbrella-elf-foreign-os", host_elf_machine().unwrap(), 2, 1, 9);
        let err = validate_host_shared_library(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(err.contains("is an ELF for FreeBSD"), "{err}");
        assert!(err.contains("EI_OSABI 9"), "{err}");
    }

    #[test]
    fn a_big_endian_elf_is_refused_on_a_little_endian_host() {
        if !cfg!(target_os = "linux") {
            return;
        }
        let path = write_elf_header("umbrella-elf-be", host_elf_machine().unwrap(), 2, 2, 0);
        let err = validate_host_shared_library(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(err.contains("not a little-endian ELF"), "{err}");
    }

    #[test]
    fn an_unknown_elf_class_is_refused_rather_than_guessed() {
        if !cfg!(target_os = "linux") {
            return;
        }
        let path = write_elf_header("umbrella-elf-class", host_elf_machine().unwrap(), 0, 1, 0);
        let err = validate_host_shared_library(&path).unwrap_err();
        let _ = std::fs::remove_file(&path);
        assert!(err.contains("unknown ELF class 0"), "{err}");
    }

    /// The control for the four refusals above: a header that is the host's
    /// shape is *accepted* and its platform is reported. Without this, a check
    /// that refused everything would still pass every refusal test.
    #[test]
    fn a_host_shaped_elf_is_accepted_and_its_platform_reported() {
        if !cfg!(target_os = "linux") {
            return;
        }
        let bits = if std::mem::size_of::<usize>() == 8 { 2 } else { 1 };
        let path = write_elf_header("umbrella-elf-host", host_elf_machine().unwrap(), bits, 1, 0);
        let platform = validate_host_shared_library(&path)
            .expect("a host-shaped header is accepted")
            .expect("Linux validation reports the parsed platform");
        let _ = std::fs::remove_file(&path);
        assert_eq!(platform.machine, host_elf_machine().unwrap());
        assert_eq!(platform.osabi, 0);
        assert!(platform.little_endian);
        let described = platform.describe();
        assert!(described.contains("AArch64") || described.contains("x86-64"), "{described}");
        assert!(described.contains("System V"), "{described}");
    }

    /// A minimal ELF header (only the fields the check reads) written to a
    /// fresh temp path. `class` is `EI_CLASS` (1 = 32-bit, 2 = 64-bit).
    fn write_elf_header(tag: &str, machine: u16, class: u8, endian: u8, osabi: u8) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut header = vec![0u8; 64];
        header[..4].copy_from_slice(b"\x7fELF");
        header[4] = class;
        header[5] = endian;
        header[7] = osabi;
        header[18..20].copy_from_slice(&machine.to_le_bytes());
        std::fs::write(&path, &header).unwrap();
        path
    }

    #[test]
    fn refuses_a_stream_it_cannot_parse() {
        let err = select_shared_artifact("not json\n", &wanted()).unwrap_err();
        assert!(err.contains("line 1 is not JSON"), "{err}");
    }

    /// A name-less id (`#0.1.0`) is the shape this cargo really emits for a
    /// path dependency, and it must still match: the id is compared verbatim.
    #[test]
    fn selects_by_id_when_the_id_carries_no_package_name() {
        let stream = artifact(
            "path+file:///w#0.1.0",
            "rscrate",
            &["/w/target/release/librscrate.so"],
        );
        let wanted = Wanted {
            package_id: "path+file:///w#0.1.0".into(),
            package: "rscrate".into(),
            target: "rscrate".into(),
        };
        assert_eq!(
            select_shared_artifact(&stream, &wanted).expect("exact id match"),
            PathBuf::from("/w/target/release/librscrate.so")
        );
    }

    fn request() -> BuildRequest {
        BuildRequest::new(PathBuf::from("/w/crate"))
    }

    #[test]
    fn the_default_build_request_is_the_old_hardcoded_invocation() {
        assert_eq!(
            build_args(&request()),
            vec![
                OsString::from("build"),
                OsString::from("--message-format=json"),
                OsString::from("--release")
            ]
        );
    }

    #[test]
    fn a_feature_list_stays_one_argument() {
        let mut req = request();
        req.features = vec!["a b".into(), "c".into()];
        let args = build_args(&req);
        assert_eq!(
            args,
            vec![
                OsString::from("build"),
                OsString::from("--message-format=json"),
                OsString::from("--release"),
                OsString::from("--features"),
                OsString::from("a b"),
                OsString::from("--features"),
                OsString::from("c"),
            ]
        );
    }

    #[test]
    fn every_explicit_field_reaches_the_argv() {
        let mut req = request();
        req.package = Some("app".into());
        req.target_dir = Some(PathBuf::from("/w/targets/custom"));
        req.profile = Profile::Dev;
        req.locked = true;
        req.offline = true;
        assert_eq!(
            build_args(&req),
            vec![
                OsString::from("build"),
                OsString::from("--message-format=json"),
                OsString::from("--target-dir"),
                OsString::from("/w/targets/custom"),
                OsString::from("--package"),
                OsString::from("app"),
                OsString::from("--locked"),
                OsString::from("--offline"),
            ],
            "dev is the absence of --release, not a --profile flag"
        );
    }

    #[test]
    fn a_compiler_wrapper_is_refused_and_flags_are_recorded() {
        let recorded = build_environment([
            ("RUSTFLAGS", "-Cdebuginfo=1"),
            ("UNRELATED", "x"),
            ("CARGO_BUILD_TARGET", "x86_64-unknown-linux-gnu"),
        ])
        .expect("no wrapper");
        assert_eq!(
            recorded,
            vec![
                (
                    "CARGO_BUILD_TARGET".to_string(),
                    "x86_64-unknown-linux-gnu".to_string()
                ),
                ("RUSTFLAGS".to_string(), "-Cdebuginfo=1".to_string()),
            ]
        );
        for wrapper in ["RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER"] {
            let err = build_environment([(wrapper, "sccache")]).unwrap_err();
            assert!(err.contains(wrapper) && err.contains("sccache"), "{err}");
        }
    }

    #[test]
    fn the_strict_build_policy_refuses_environment_and_cargo_config_overrides() {
        // Nothing to refuse: no build-affecting variable, no cargo config.
        deny_build_overrides(&[], &[]).expect("a clean build is accepted");

        for (name, value) in [
            ("RUSTFLAGS", "-Cdebuginfo=1"),
            ("CARGO_BUILD_TARGET", "x86_64-unknown-linux-gnu"),
            ("RUSTC", "/opt/rustc"),
        ] {
            let recorded = build_environment([(name, value)]).expect("no wrapper");
            let err = deny_build_overrides(&recorded, &[]).unwrap_err();
            assert!(
                err.contains(&format!("{name}={value}")),
                "{name} must be named with its value: {err}"
            );
            assert!(err.contains("--deny-build-overrides"), "{err}");
        }

        let config = PathBuf::from("/w/.cargo/config.toml");
        let err = deny_build_overrides(&[], std::slice::from_ref(&config)).unwrap_err();
        assert!(err.contains("/w/.cargo/config.toml"), "{err}");
        assert!(err.contains("--deny-build-overrides"), "{err}");

        // A wrapper is refused before the strict policy is even asked: it
        // replaces the compiler, so recording it would name the wrong one.
        assert!(build_environment([("RUSTC_WRAPPER", "sccache")]).is_err());
    }

    #[test]
    fn the_package_name_selects_a_workspace_member() {
        let meta = serde_json::json!({
            "packages": [
                {
                    "id": "path+file:///w#alpha@0.1.0",
                    "name": "alpha",
                    "manifest_path": "/w/alpha/Cargo.toml",
                    "targets": [{"name": "alpha", "kind": ["cdylib"]}]
                },
                {
                    "id": "path+file:///w#beta@0.1.0",
                    "name": "beta",
                    "manifest_path": "/w/beta/Cargo.toml",
                    "targets": [{"name": "beta", "kind": ["cdylib"]}]
                }
            ]
        })
        .to_string();
        let chosen =
            wanted_from_metadata_for(&meta, Path::new("/w"), Some("beta")).expect("by name");
        assert_eq!(chosen.package, "beta");
        assert_eq!(chosen.package_id, "path+file:///w#beta@0.1.0");
        // The directory alone sees no package when the members live below it.
        let err = wanted_from_metadata_for(&meta, Path::new("/w"), None).unwrap_err();
        assert!(err.contains("names no package at /w"), "{err}");
        let err = wanted_from_metadata_for(&meta, Path::new("/w"), Some("gamma")).unwrap_err();
        assert!(err.contains("no package `gamma`"), "{err}");
    }

    fn metadata(manifest: &str, name: &str, kinds: &[&[&str]]) -> String {
        let targets: Vec<serde_json::Value> = kinds
            .iter()
            .map(|kind| serde_json::json!({"name": name, "kind": kind}))
            .collect();
        serde_json::json!({
            "packages": [{
                "id": format!("path+file:///w#{name}@0.1.0"),
                "name": name,
                "manifest_path": manifest,
                "targets": targets,
            }]
        })
        .to_string()
    }

    #[test]
    fn reads_the_cdylib_target_for_the_crate_directory() {
        let meta = metadata("/w/crate/Cargo.toml", "rscrate", &[&["lib"], &["cdylib"]]);
        let wanted = wanted_from_metadata(&meta, Path::new("/w/crate")).expect("identity");
        assert_eq!(
            wanted,
            Wanted {
                package_id: "path+file:///w#rscrate@0.1.0".into(),
                package: "rscrate".into(),
                target: "rscrate".into()
            }
        );
    }

    #[test]
    fn refuses_a_package_without_a_cdylib_target() {
        let meta = metadata("/w/crate/Cargo.toml", "rscrate", &[&["lib"]]);
        let err = wanted_from_metadata(&meta, Path::new("/w/crate")).unwrap_err();
        assert!(err.contains("no cdylib target"), "{err}");
    }

    #[test]
    fn refuses_an_ambiguous_crate_directory() {
        let meta = metadata(
            "/w/crate/Cargo.toml",
            "rscrate",
            &[&["cdylib"], &["cdylib"]],
        );
        let err = wanted_from_metadata(&meta, Path::new("/w/crate")).unwrap_err();
        assert!(err.contains("2 cdylib targets"), "{err}");
    }
}
