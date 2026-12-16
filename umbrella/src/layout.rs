//! Where the installed pieces live (PLAN_umbrella_production U25, item 2).
//!
//! A checkout and an install prefix have different shapes. In a checkout the
//! front-end is `<root>/austral` beside `umbrella/`, and the bridge sits under
//! `safestos/cranelift/target/release`. In a prefix the executable is
//! `<prefix>/bin/umbrella`, the front-end `<prefix>/bin/austral`, and both
//! native libraries under `<prefix>/lib`. The old default resolution hardcoded
//! the checkout (`CARGO_MANIFEST_DIR/../austral`, compiled into the binary), so
//! a copied prefix still pointed at the build machine's tree.
//!
//! This module resolves both shapes from the running executable first, then
//! falls back to the checkout, and answers whether an on-disk artifact is older
//! than the sources it should have been built from.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The front-end to run.
///
/// Precedence: the explicit `--austral`, then `AUSTRAL_BIN`, then a sibling of
/// the executable (`<prefix>/bin/austral`), then the checkout's
/// `<manifest dir>/../austral`. A path named explicitly is returned even when
/// missing: refusing it with its path is the caller's job, and `doctor` must be
/// able to diagnose the exact path the run would try.
pub fn front_end(
    explicit: Option<&Path>,
    env: Option<&std::ffi::OsStr>,
    exe: &Path,
    manifest_dir: &Path,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }
    if let Some(value) = env {
        return PathBuf::from(value);
    }
    let sibling = exe
        .parent()
        .map(|dir| dir.join("austral"))
        .unwrap_or_else(|| PathBuf::from("austral"));
    if exists(&sibling) {
        return sibling;
    }
    manifest_dir.join("../austral")
}

/// The provider crate directory (`--cratedir`) when no flag is given.
///
/// Precedence: the project document's `rscrate` sibling, then the installed
/// prefix's `<prefix>/share/umbrella/rscrate`, then the checkout's
/// `<manifest dir>/modules/rscrate`. A prefix or a project tree therefore does
/// not need the build machine's checkout path for the default provider.
pub fn crate_dir(
    explicit: Option<&Path>,
    project_dir: Option<&Path>,
    exe: &Path,
    manifest_dir: &Path,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    if let Some(path) = explicit {
        return path.to_path_buf();
    }
    if let Some(dir) = project_dir {
        let candidate = dir.join("rscrate");
        if exists(&candidate) {
            return candidate;
        }
    }
    if let Some(bin) = exe.parent() {
        if bin.file_name().and_then(|name| name.to_str()) == Some("bin") {
            if let Some(prefix) = bin.parent() {
                let candidate = prefix.join("share/umbrella/rscrate");
                if exists(&candidate) {
                    return candidate;
                }
            }
        }
    }
    manifest_dir.join("modules/rscrate")
}

/// The directories a bridge shared library can live in, relative to the
/// front-end, nearest first: the prefix's `lib/`, the checkout's cargo
/// release directory, then beside the front-end itself.
pub fn bridge_candidates(austral: &Path) -> Vec<PathBuf> {
    let dir = austral.parent().unwrap_or_else(|| Path::new("."));
    // `<prefix>/bin/austral` → `<prefix>/lib`, without leaving `bin/../lib` in
    // a path a diagnostic prints.
    let prefix_lib = match dir.file_name().and_then(|name| name.to_str()) {
        Some("bin") => dir
            .parent()
            .map(|prefix| prefix.join("lib"))
            .unwrap_or_else(|| dir.join("lib")),
        _ => dir.join("../lib"),
    };
    vec![
        prefix_lib.join("libaustral_cranelift_bridge.so"),
        dir.join("safestos/cranelift/target/release/libaustral_cranelift_bridge.so"),
        dir.join("libaustral_cranelift_bridge.so"),
    ]
}

/// Every library directory the front-end's loader should search: the ones that
/// actually hold a bridge, so `LD_LIBRARY_PATH` is set only when it can help.
pub fn bridge_dirs(austral: &Path) -> Vec<PathBuf> {
    bridge_candidates(austral)
        .into_iter()
        .filter_map(|candidate| {
            if candidate.is_file() {
                candidate.parent().map(Path::to_path_buf)
            } else {
                None
            }
        })
        .collect()
}

/// Whether an artifact is older than the sources that should have produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Freshness {
    /// No checkout sources beside the artifact: an installed prefix. Nothing to
    /// compare, which is reported as such rather than as fresh.
    NoSources,
    /// The artifact is at least as new as every source.
    Fresh,
    /// A source is newer than the artifact, so the artifact predates it.
    Stale {
        source: PathBuf,
        modified: SystemTime,
    },
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The newest modification time under `path`, which may be a file or a
/// directory (walked recursively). Unreadable entries are skipped: a source
/// tree the check cannot read must not turn into a false "stale".
pub fn newest(path: &Path) -> Option<(PathBuf, SystemTime)> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.is_file() {
        return meta.modified().ok().map(|when| (path.to_path_buf(), when));
    }
    if !meta.is_dir() {
        return None;
    }
    let mut latest: Option<(PathBuf, SystemTime)> = None;
    let Ok(entries) = std::fs::read_dir(path) else {
        return None;
    };
    for entry in entries.filter_map(|entry| entry.ok()) {
        if let Some((found, when)) = newest(&entry.path()) {
            if latest.as_ref().map(|(_, seen)| when > *seen).unwrap_or(true) {
                latest = Some((found, when));
            }
        }
    }
    latest
}

/// Compare `artifact` against `sources` (files or directories). Only paths
/// that exist count; all absent is `NoSources`.
pub fn freshness(artifact: &Path, sources: &[PathBuf]) -> Freshness {
    let Some(artifact_time) = modified(artifact) else {
        return Freshness::NoSources;
    };
    let mut newest_source: Option<(PathBuf, SystemTime)> = None;
    let mut saw_source = false;
    for source in sources {
        if !source.exists() {
            continue;
        }
        saw_source = true;
        if let Some((path, when)) = newest(source) {
            if newest_source
                .as_ref()
                .map(|(_, seen)| when > *seen)
                .unwrap_or(true)
            {
                newest_source = Some((path, when));
            }
        }
    }
    if !saw_source {
        return Freshness::NoSources;
    }
    match newest_source {
        Some((source, when)) if when > artifact_time => Freshness::Stale {
            source,
            modified: when,
        },
        _ => Freshness::Fresh,
    }
}

/// The source paths a bridge `.so` should be no older than, when the artifact
/// lives in a checkout. `None` in an installed prefix.
pub fn bridge_sources(bridge: &Path) -> Option<Vec<PathBuf>> {
    let root = crate::elf::checkout_root(bridge)?;
    Some(vec![
        root.join("safestos/cranelift/src"),
        root.join("safestos/cranelift/Cargo.toml"),
        root.join("safestos/cranelift/Cargo.lock"),
    ])
}

/// The source paths an `avm-adapter-rt` rlib should be no older than, when the
/// artifact can be traced back to a checkout.
pub fn adapter_rt_sources(rlib: &Path) -> Option<Vec<PathBuf>> {
    // An rlib lives under `.../target/<profile>/deps`, so the checkout is a
    // few ancestors up; the same root search the bridge uses finds it.
    let root = crate::elf::checkout_root(rlib)?;
    Some(vec![
        root.join("safestos/adapter-rt/src"),
        root.join("safestos/adapter-rt/Cargo.toml"),
        root.join("safestos/adapter-rt/Cargo.lock"),
    ])
}

/// Render a duration-since-epoch timestamp the way the messages need it, so two
/// diagnostics about the same skew read the same.
pub fn display_time(when: SystemTime) -> String {
    match when.duration_since(UNIX_EPOCH) {
        Ok(elapsed) => format!("unix {}", elapsed.as_secs()),
        Err(_) => "before the Unix epoch".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    fn exists_none(_: &Path) -> bool {
        false
    }

    #[test]
    fn an_explicit_front_end_wins_over_every_default() {
        let chosen = front_end(
            Some(Path::new("/opt/austral")),
            Some(OsStr::new("/env/austral")),
            Path::new("/prefix/bin/umbrella"),
            Path::new("/work/umbrella"),
            |_| true,
        );
        assert_eq!(chosen, PathBuf::from("/opt/austral"));
    }

    #[test]
    fn the_environment_names_the_front_end_when_the_flag_does_not() {
        let chosen = front_end(
            None,
            Some(OsStr::new("/env/austral")),
            Path::new("/prefix/bin/umbrella"),
            Path::new("/work/umbrella"),
            |_| true,
        );
        assert_eq!(chosen, PathBuf::from("/env/austral"));
    }

    #[test]
    fn an_installed_prefix_finds_the_front_end_beside_the_executable() {
        let chosen = front_end(
            None,
            None,
            Path::new("/opt/avm/bin/umbrella"),
            Path::new("/build/australVM/umbrella"),
            |path| path == Path::new("/opt/avm/bin/austral"),
        );
        assert_eq!(chosen, PathBuf::from("/opt/avm/bin/austral"));
    }

    #[test]
    fn a_checkout_falls_back_to_the_manifest_directory() {
        let chosen = front_end(
            None,
            None,
            Path::new("/work/australVM/umbrella/target/release/umbrella"),
            Path::new("/work/australVM/umbrella"),
            exists_none,
        );
        assert_eq!(
            chosen,
            PathBuf::from("/work/australVM/umbrella/../austral")
        );
    }

    #[test]
    fn an_explicit_crate_dir_wins_over_every_default() {
        let chosen = crate_dir(
            Some(Path::new("/work/provider")),
            Some(Path::new("/work/project")),
            Path::new("/prefix/bin/umbrella"),
            Path::new("/work/umbrella"),
            |_| true,
        );
        assert_eq!(chosen, PathBuf::from("/work/provider"));
    }

    #[test]
    fn a_project_sibling_rscrate_is_the_default_provider() {
        let chosen = crate_dir(
            None,
            Some(Path::new("/work/project")),
            Path::new("/prefix/bin/umbrella"),
            Path::new("/work/umbrella"),
            |path| path == Path::new("/work/project/rscrate"),
        );
        assert_eq!(chosen, PathBuf::from("/work/project/rscrate"));
    }

    #[test]
    fn an_installed_prefix_finds_rscrate_in_share() {
        let chosen = crate_dir(
            None,
            None,
            Path::new("/opt/avm/bin/umbrella"),
            Path::new("/work/umbrella"),
            |path| path == Path::new("/opt/avm/share/umbrella/rscrate"),
        );
        assert_eq!(chosen, PathBuf::from("/opt/avm/share/umbrella/rscrate"));
    }

    #[test]
    fn a_checkout_crate_dir_falls_back_to_the_manifest_directory() {
        let chosen = crate_dir(
            None,
            None,
            Path::new("/work/australVM/umbrella/target/release/umbrella"),
            Path::new("/work/australVM/umbrella"),
            exists_none,
        );
        assert_eq!(chosen, PathBuf::from("/work/australVM/umbrella/modules/rscrate"));
    }

    #[test]
    fn the_prefix_bridge_is_preferred_to_the_checkout_path() {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-layout-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let bin = dir.join("bin");
        let lib = dir.join("lib");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::write(lib.join("libaustral_cranelift_bridge.so"), b"x").unwrap();
        let austral = bin.join("austral");
        std::fs::write(&austral, b"#!/bin/sh\n").unwrap();
        let dirs = bridge_dirs(&austral);
        assert_eq!(dirs, vec![lib.clone()]);
        assert!(bridge_candidates(&austral)[0].ends_with("lib/libaustral_cranelift_bridge.so"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_artifact_older_than_its_sources_is_stale_and_fresh_after() {
        let dir = std::env::temp_dir().join(format!(
            "umbrella-freshness-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let src = dir.join("src");
        std::fs::create_dir_all(&src).unwrap();
        let artifact = dir.join("libdemo.so");
        std::fs::write(&artifact, b"artifact").unwrap();
        let source = src.join("lib.rs");
        std::fs::write(&source, b"source").unwrap();

        // Force the artifact to predate the source deterministically.
        let old = SystemTime::now() - std::time::Duration::from_secs(60);
        let file = std::fs::File::options().write(true).open(&artifact).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(old))
            .unwrap();
        drop(file);

        match freshness(&artifact, &[src.clone()]) {
            Freshness::Stale { source: seen, .. } => assert_eq!(seen, source),
            other => panic!("expected stale, got {other:?}"),
        }

        // Touching the artifact now (its mtime is after the source) is fresh.
        std::fs::write(&artifact, b"artifact rebuilt").unwrap();
        assert_eq!(freshness(&artifact, &[src]), Freshness::Fresh);
        assert_eq!(
            freshness(&artifact, &[dir.join("absent")]),
            Freshness::NoSources
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
