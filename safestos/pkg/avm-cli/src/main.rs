//! `avm-pkg` — the avm-pkg command line (PLAN_avm_pkg.md Sprint 4).
//!
//! Every spec subcommand is wired to its backing subsystem; a command whose
//! input cannot be produced honestly (an uncompilable CPS file, a remote
//! that does not answer) fails loudly instead of faking a result (spec §6:
//! honesty over coverage). Every command is exercised by the tests at the
//! bottom of this file.
//!
//! Environment: `AVM_PREFIX` (the install prefix, §11.1), `AVM_PROFILE`
//! (the target profile `--profile` selects; when it is unset an Android
//! build defaults to its own Android profile and every other build to
//! `posix-generic`), `AVM_PKG_STORE` (store dir,
//! default `<prefix>/store`), `AVM_HOT_DIR` (hydration scratch, default
//! system temp), `AVM_HOT_LIMIT` (hot-store budget, default `1G`, suffixes
//! K/M/G), `AVM_CPS2CELL` (bridge helper used by `build`, default `cps2cell`
//! on `PATH`), `AVM_AUSTRAL` (compiler used by `build` for Austral sources,
//! default `austral` on `PATH`).
//!
//! §11.1's precedence is `--prefix` > `AVM_PREFIX` > the plan's `"prefix"` >
//! the profile's default, resolved once in `run`; the store follows the
//! prefix unless `--store`/`AVM_PKG_STORE` names one.

#![deny(unsafe_op_in_unsafe_fn)]

use avm_cas::crypto::{sign_manifest, signing_key_from_seed};
use avm_cas::deploy::Deployment;
use avm_cas::engine::{hex, unhex};
use avm_cas::hot_store::{HotStats, HotStore};
use avm_cas::pack::{Pack, PackWriter};
use avm_cas::pack_repo::PackRepo;
use avm_cas::regional::RegionalProxy;
use avm_cas::remote::{block_on, Remote};
use avm_cas::{
    ChunkStore, Digest, LegacyAdapter, LegacyServer, Manifest, RegionalServer, RemoteTransport,
    StoreBackend,
};
use avm_eval::{ClosureIndex, Derivation, DerivationId, MemoTable, Plan, PlanLock, Presence};
use avm_exec::elf_audit::{self, Target};
use avm_exec::{build_cell, parse_avce, BuildCell, Runner};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

const USAGE: &str = "\
avm-pkg — content-addressed package engine for australVM

USAGE:
  avm-pkg [--store <dir>] [--prefix <dir>] [--profile <name>] <command> [args]

COMMANDS (implemented over the real subsystems):
  init                         create the store and prefix layout
  put <file> [--name N] [--version V] [--sign <seed-hex32>] [--drv <hex32>]
                               ingest a file as a cell; prints its manifest hash
  pack <tree> --name N [--version V] [--sign <seed-hex32>]
       [--dep-dir DIR]... [--hook NAME]... [--copyright RELPATH]
                               turn a tree built by another driver into the
                               canonical package archive `install` projects
                               into an isolated slot: every file's digest and
                               mode, the `prefix_mode` the content decides,
                               and the reserved .avm-pkg-meta.json inventory
                               travel with the bytes. Prints the manifest
                               hash, the slot directory and the signing
                               pubkey (`install` verifies the manifest).
  audit <path>... --profile <name> [--prefix DIR]
                               judge every ELF under each file or directory
                               against one profile, without installing it.
                               --prefix names where the tree will be
                               installed, so a payload whose text names that
                               prefix (a Termux build for an app installed
                               under the same id, say) is judged by what it
                               will see rather than refused for naming any
                               prefix at all:
                               a directory is walked, non-ELF files are
                               counted and skipped, and any refusal names the
                               file and exits 1. --report instead judges
                               every file and prints each ELF's alignment,
                               interpreter, and RPATH/RUNPATH. --profile is
                               required: an
                               Android payload accepted as `posix-generic`
                               would skip exactly the rules it needs.
  get <manifest-hex> [-o FILE] [--hot-limit SZ]
                               hydrate through the ephemeral hot store
  stat <manifest-hex>          manifest as JSON
  install <manifest-hex | name> [--name N] [--prefix <dir>] [--profile <name>]
        [--allow-signer KEY]... [--claim FILE --trust KEY...]
        [--remote LOCATOR [--plan FILE]]
                               project a cell into the prefix (§11.2): the
                               argument is either a manifest hash or a
                               package name, and a name resolves through
                               the repository's name index, so it needs
                               --remote and exactly one published
                               manifest. Then:
                               payload under lib/avm/, an ELF payload into
                               bin/<name> at mode 0700 (audited against the
                               target profile: PT_INTERP, non-zero entry,
                               p_align, no absolute RPATH), the manifest
                               under share/avm/, and a record in
                               etc/avm/installed.toml. A payload that the
                               profile would not start is refused before
                               anything is projected. A canonical package
                               archive installs isolated instead: unpacked
                               into <prefix>/s/<dir>/ (Android) or
                               <prefix>/pkg/<dir>/, verified against its
                               own .avm-pkg-meta.json inventory, with
                               @STORE_ROOT@/@SELF@ expanded on the copy and
                               profile/bin linked at it. A signed manifest
                               is always verified; --allow-signer also
                               demands one of the listed ML-DSA-65 keys,
                               and --claim runs the D24 gate (signature,
                               epoch, freshness, evidence coverage) before
                               anything is written. A package's `dep_dirs`
                               are resolved and installed first: a slot
                               already present satisfies its dependency,
                               a stored manifest names one, and --remote
                               resolves the rest through the repository
                               (the `index/<name>` a push publishes, or
                               the --plan that built the closure) before
                               it is projected. `profile` points at an
                               immutable generation switched with one
                               rename, so a reader keeps the old view.
  upgrade <manifest-hex> [same flags as install]
                               install a package over one already installed
                               under the same name: the new slot is
                               projected and linked, then the previous
                               slot and its profile/bin links are dropped
  remove <name>                drop a package's slot, its profile/bin links
                               and its record; a dependency slot nothing
                               else references is pruned with it, and the
                               store root and every other package are
                               untouched
  store-stats                  cold-store counters as JSON
  hot-stats                    hot-store budget, dir, and scratch usage
  hot-bench [<manifest-hex>] [--size SZ] [--acquire N] [--fault-ins R]
            [--require]
                               time the two §3 hot-store rows through the
                               real HotStore API: resident acquire (mean ns,
                               target < 1 µs) and evicted-cell fault-in
                               (median ms, target < 15 ms for 50 MiB). With
                               a manifest it measures that cell; without,
                               it synthesizes an incompressible cell in a
                               throwaway store (default 50 MiB). --require
                               makes a regressed row a failure (non-zero
                               exit, report attached) — the CI smoke.
  gc [--dry-run] [--keep-roots]
                               compact unreferenced chunks (v1: every
                               manifest is a root; --keep-roots is implicit)
  drv-hash <plan.json> [target]    derivation Merkle ids (deterministic)
  eval <plan.json> [target] [--remote URL] [--lock plan.lock]
                               memoized warm evaluation report (L1 + L2,
                               plus L3 when a remote cache is named, and
                               L0p pins when --lock names a plan.lock)
  lock <plan.json> [target] [--for NAME] [-o plan.lock]
                               write a plan.lock pinning (name, drv_hash,
                               manifest_id, closure) from the store; a pin
                               makes a later `eval --lock` skip the subtree
  build <source...> --sign <seed-hex32>
        [--drv <hex32> | --plan <plan.json> --for <name>]
        [--caps <cedar.json>] [--policy <cedar.txt>] [--name N] [--version V]
        [--austral <compiler>] [--cps2cell <helper>] [--no-totality]
        [-o cell.avm]
                               Austral sources (`mod.aum` or
                               `mod.aui,mod.aum`; the compiler runs with
                               --use-cps-jit --emit-cps --emit-derivations
                               --pkg-totality), or `.cps` IR, or an `.avce`
                               container -> signed `.avm` cell -> cold store.
                               The derivation identity (and closure, §4.2)
                               comes from --drv or from the plan's `--for`
                               derivation (default: --name / the source stem).
                               The report names what it wrote: `identity` (the
                               store manifest hash, i.e. the argument to `get`
                               / `stat`), the cell's `drv_hash`, and the
                               signing `pubkey` (what `load --key` verifies).
                               --policy names a Cedar policy set: the cell's
                               --caps table is then judged before anything
                               is spawned, and the compiler/cps2cell run
                               through avm-exec's runner (namespace
                               isolation as the host grants). A denied
                               build exits 1 with `EPERM: capability
                               denied for action Execute` and no tool
                               process ever existed.
  build-chain <plan.json> --scripts <dir> [--target NAME]
        [--work <dir>] [--policy <cedar.txt>] [--hermetic]
        [--sysroot <dir>] [--tool-path <dir>]... [--bind SRC[:DST]]...
        [--env KEY=VALUE]... [--audit-profile NAME]
                               run a plan dependency-first. Each stage's own
                               `sources` are fetched, and each dependency's
                               stored output archive is added as a source, so
                               `dependencies` is a real content-address edge,
                               not just an ordering hint. A derivation's
                               `source_urls` (a translated recipe's literal
                               TERMUX_PKG_SRCURL/SHA256 pairs) are downloaded
                               and refused unless they hash to the pin, then
                               ingested and fed in as `sources`, so a Termux
                               tree needs no manual checkout. A dependency's
                               output directory is bound at its built path
                               and exported as AVM_<NAME>_OUT.
                               The first dependency output carrying bin/sh
                               and bin/tar becomes the stage's shell and
                               unpacker: that is how stage 3's busybox
                               supplies `sh` and `tar` to stage 4, while
                               stages 1-3 use the host toolchain. The report
                               names the supplier per stage. A per-stage
                               merged dependency sysroot and cc/ld wrappers
                               emit relative `$ORIGIN` RUNPATH entries;
                               --audit-profile makes every produced ELF
                               fail-closed against that profile before its
                               output is stored.
  build-derivation <plan.json> --name <derivation> --script <file>
        [--work <dir>] [--policy <cedar.txt>] [--hermetic]
        [--sysroot <dir>] [--tool-path <dir>]...
                               run a `stdenv.build` derivation: fetch each
                               source by content address, unpack it, run the
                               script with `$out` naming a fresh output
                               directory and the derivation's env exported,
                               then content-address the output tree (canonical
                               ustar, BLAKE3) and store it. Prints the tree
                               digest and the store manifest digest; a
                               non-zero script exit is a non-zero `avm-pkg`
                               exit, with the output tree not stored.
                               --hermetic pivots when the host grants it;
                               the work tree, `--sysroot` and each
                               `--tool-path` directory are bound at their
                               own paths and the tool directories become
                               the child's PATH. A host that refuses the
                               pivot tier keeps the namespace runner and
                               the report says `hermetic: false`.
  load <cell.avm> --policy <cedar.txt> [--base <hex>] [--key <hex32>]
       [--provider <cell.avm>]... [--plan <plan.json> --for NAME]
       [--resolve SYM=HEX]... [--exec <program>]
       [--exec-arg <arg>]... [--exec-bind <dir>]...
                               gate the cell's own calls: `Execute`, then one
                               `Call:<symbol>` request per import it
                               declares, judged against the cell's *own*
                               capability table. A refusal exits 1 with
                               `EPERM: capability denied for action
                               \"Call:uk_…\"` before any relocation or
                               process. With --exec the linked image is
                               written to an anonymous memfd and handed to
                               the program as `--image /dev/fd/<n>` (no
                               file is staged); it runs through
                               avm-exec's runner (scrubbed env, granted
                               namespaces). --resolve supplies the
                               runtime symbol table the image links against
                               (the JIT's registered `uk_*` addresses).
                               --provider adds a cell whose exported symbols
                               the image may call; repeat for more.
                               --exec-arg appends one argument to the
                               executor's argv (after `--image`), and
                               --exec-bind mounts a directory into the
                               hermetic root at its own path (refusing `/`),
                               for a capability root the executor is meant
                               to open.
                               --plan/--for adds the owner's plan closure:
                               every derivation NAME depends on,
                               dependency-first, read from the *store* by the
                               derivation id the plan resolved (a cell's
                               manifest records it, so there is no filename
                               to substitute).
                               --key is the builder's Ed25519 public key;
                               providers are signature-checked against it
                               (and so is the owner), and --provider without
                               --key is refused. Providers
                               are gated by their own capability tables and
                               their text is relocated too, then each is
                               mapped at base + 0x01000000, +0x02000000, …
                               by the executor.
  push <manifest-hex> --remote LOCATOR [--pack-key <seed-hex32>] [--legacy]
                               upload only what the repository lacks. A pack
                               locator (fs:, http2:, h2c:, quic:, h3:,
                               https+quic:, or --packs) uploads one
                               immutable L0 pack of the missing chunks,
                               then the manifest; a plain http(s) URL uses
                               the Sprint 5/6 chunk protocol. --legacy runs
                               the v1 transfer logic unchanged from
                               avm-cas::LegacyAdapter (the RemoteTransport
                               seam) over that pack repository.
  pull <manifest-hex> --remote LOCATOR [-o FILE] [--legacy]
                               fetch only the packs (or chunks) the store
                               lacks, then the manifest (fail-closed order).
                               --legacy reads the chunks the plan names as
                               byte ranges through the same adapter instead
                               of downloading whole packs
  serve --origin LOCATOR --region NAME=LOCATOR [--region NAME=LOCATOR]...
        [--listen HOST:PORT] [--legacy-listen HOST:PORT] [--ca-file PEM]
        [--tls-cert PEM --tls-key PEM] [--token TOKEN]
                               answer the pack wire protocol over h2c from a
                               consistent-hashing ring of regional caches: a
                               client's `http2://` plan and `Range` fetches
                               are served by the owning region, and a cold
                               owner is filled from the origin. Read-only: a
                               PUT is refused, pushes go to the origin.
                               --tls-cert/--tls-key terminate TLS in front of
                               the same listener (ALPN h2), so an `https://`
                               client reaches the ring directly; both are
                               required together, and the certificate is a
                               PEM chain with its PEM private key.
                               every request is logged on stderr (method,
                               path, status, bytes, milliseconds), and
                               `GET /stats` answers the ring's hit rate and
                               both fronts' connection counts as JSON for a
                               scraper. A full pull (manifest, plan, packs)
                               goes through this front.
                               --token (or AVM_FRONT_TOKEN) closes both
                               fronts: every request must then carry
                               `Authorization: Bearer <token>`, and one
                               that does not is answered 401 before any
                               route — `GET /stats` included — so a
                               scraper needs the token too. Without it
                               the front authenticates nothing and needs
                               a network boundary in front of it.
                               --legacy-listen also answers the v1 REST
                               protocol over HTTP/1.1 on that port, so a
                               client binary from before the pack protocol
                               reads through the ring and writes (chunks,
                               manifests, derivations) through to the
                               origin. Prints each bound address, then
                               serves until interrupted.
  deploy <manifest-hex> --remote LOCATOR --root DIR [--ca-file PEM]
        [--allow-signer KEY]... [--require-signatures]
        [--bundle FILE --sign SEED --epoch N --claim-out FILE]
        [--claim FILE --trust KEY...] [--max-age S] [--clock-skew S]
        [--require FIELD=CLASS]... [--payload-out FILE] [--now T]
                               materialize the manifest's immutable packs
                               under DIR and atomically switch DIR/current.
                               The manifest's own signature is verified before
                               the switch (--allow-signer demands one of the
                               listed ML-DSA-65 keys); with --bundle/--sign it
                               signs the emitted bundle manifest into an
                               ML-DSA-65 claim; with --claim/--trust it refuses
                               a bad signature, stale/future claim, unknown
                               evidence class or a field the payload neither
                               claims nor names unbound, and a claim whose
                               signer is not the manifest's signer — before
                               anything is switched.
  claim sign --bundle FILE --sign SEED --epoch N --claim-out FILE
        [--issued-unix T]      sign a bundle payload into an ML-DSA-65 claim
  claim verify (--claim FILE | FILE) --trust KEY...
        [--epoch N] [--max-age S] [--clock-skew S] [--now T]
        [--require FIELD=CLASS]... [--payload-out FILE]
                               the D24 gate alone: signature, freshness and
                               the payload's own gate. A bundle payload
                               (`umbrella-bundle/2`) must classify every
                               measured field and list the unbound ones; a
                               channel payload (`suzuri-channel/1`) must
                               name its packs and its name index, sorted and
                               64-hex, and carries no evidence classes
  rollback --root DIR           switch DIR/current to the predecessor
  deployment-status --root DIR  the active deployment as JSON
";

/// Small shared context: where the store lives and which prefix a command
/// installs into. Both are resolved once, in `run` (§11.1).
struct Ctx {
    store_dir: PathBuf,
    prefix: PathBuf,
    /// Which rule chose the prefix (`flag`, `env`, `plan`, `profile`), so a
    /// report can say why a package landed where it did.
    prefix_source: &'static str,
    profile: Target,
}

impl Ctx {
    /// The shape the tests build: a store and a prefix side by side.
    #[cfg(test)]
    fn at(store_dir: PathBuf, prefix: PathBuf) -> Ctx {
        Ctx {
            store_dir,
            prefix,
            prefix_source: "flag",
            profile: Target::PosixGeneric,
        }
    }
}

/// §11.2's directories, created by `init` and by `install`.
const LAYOUT_DIRS: &[&str] = &[
    "bin", "lib", "libexec", "include", "share", "etc", "var", "tmp", "home",
];

/// `--prefix` > `AVM_PREFIX` > the plan's `"prefix"` > the profile default.
fn resolve_prefix(
    cli: Option<PathBuf>,
    env: Option<PathBuf>,
    plan: Option<PathBuf>,
    profile: Target,
) -> (PathBuf, &'static str) {
    if let Some(path) = cli {
        return (path, "flag");
    }
    if let Some(path) = env {
        return (path, "env");
    }
    if let Some(path) = plan {
        return (path, "plan");
    }
    (PathBuf::from(profile.default_prefix()), "profile")
}

/// `--store`/`AVM_PKG_STORE` win; otherwise the chunk store is
/// `<prefix>/store` (§11.1), so no command's result depends on the shell's
/// cwd. Package slots live beside it in the profile's own directory (§3.2),
/// which is [`Target::store_root_for`] and deliberately not this path.
fn resolve_store(explicit: Option<PathBuf>, prefix: &Path, _profile: Target) -> PathBuf {
    explicit.unwrap_or_else(|| prefix.join("store"))
}

/// A `"prefix"` at the top of the plan a command was given. Only the commands
/// that take a plan are consulted: a `put` of a JSON payload is a file to
/// store, not a deployment description.
fn plan_prefix(cmd: &str, args: &[String]) -> Option<PathBuf> {
    if !matches!(cmd, "eval" | "lock" | "drv-hash" | "build") {
        return None;
    }
    let path = flag(args, "--plan").map(str::to_string).or_else(|| {
        positionals(args)
            .into_iter()
            .find(|p| p.ends_with(".json"))
            .map(str::to_string)
    })?;
    let text = std::fs::read_to_string(&path).ok()?;
    let plan: serde_json::Value = serde_json::from_str(&text).ok()?;
    plan.get("prefix")
        .and_then(|v| v.as_str())
        .map(PathBuf::from)
}

/// The profile a build is for, used when neither `--profile` nor `AVM_PROFILE`
/// names one. An Android build must not fall back to `posix-generic`: that
/// profile pins no loader and accepts a 4 KiB-aligned image, so it would skip
/// the rules the device build exists to enforce. A host build keeps
/// `posix-generic`, which pins no loader either.
fn default_profile() -> Target {
    if !cfg!(target_os = "android") {
        return Target::PosixGeneric;
    }
    if cfg!(target_arch = "x86_64") {
        Target::AndroidX86_64
    } else {
        Target::AndroidAarch64
    }
}

/// Reads the value of a global `--flag value` or `--flag=value` option and
/// advances `i` past it.
fn global_value(argv: &[String], i: &mut usize) -> Option<String> {
    if let Some((_, value)) = argv[*i].split_once('=') {
        *i += 1;
        return Some(value.to_string());
    }
    let value = argv.get(*i + 1)?.clone();
    *i += 2;
    Some(value)
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    match run(&argv) {
        Ok(Some(text)) => println!("{text}"),
        Ok(None) => {}
        Err(code) => std::process::exit(code),
    }
}

/// Command dispatcher. `Ok(Some(text))` = print; `Ok(None)` = command
/// already wrote what it needed; `Err(code)` = message already printed.
fn run(argv: &[String]) -> Result<Option<String>, i32> {
    // Global: [--store DIR] [--prefix DIR] [--profile NAME]. These accept
    // both `--flag value` and `--flag=value`; per-command flags keep the
    // older single spelling.
    let mut store: Option<PathBuf> = std::env::var_os("AVM_PKG_STORE").map(PathBuf::from);
    let mut prefix_env: Option<PathBuf> = std::env::var_os("AVM_PREFIX").map(PathBuf::from);
    let mut prefix_flag: Option<PathBuf> = None;
    let mut profile = match std::env::var("AVM_PROFILE") {
        Ok(name) => match Target::parse(&name) {
            Some(target) => target,
            None => {
                eprintln!("avm-pkg: unknown AVM_PROFILE `{name}`");
                return Err(2);
            }
        },
        Err(_) => default_profile(),
    };
    let mut i = 0;
    while i < argv.len() {
        let name = argv[i].split('=').next().unwrap_or("");
        match name {
            "--store" => match global_value(argv, &mut i) {
                Some(dir) => store = Some(PathBuf::from(dir)),
                None => {
                    eprintln!("avm-pkg: --store needs a directory");
                    return Err(2);
                }
            },
            "--prefix" => match global_value(argv, &mut i) {
                Some(dir) => prefix_flag = Some(PathBuf::from(dir)),
                None => {
                    eprintln!("avm-pkg: --prefix needs a directory");
                    return Err(2);
                }
            },
            "--profile" => match global_value(argv, &mut i) {
                Some(name) => match Target::parse(&name) {
                    Some(target) => profile = target,
                    None => {
                        eprintln!("avm-pkg: unknown --profile `{name}`");
                        return Err(2);
                    }
                },
                None => {
                    eprintln!("avm-pkg: --profile needs a name");
                    return Err(2);
                }
            },
            _ => break,
        }
    }
    let rest = &argv[i..];
    let Some(cmd) = rest.first() else {
        eprint!("{USAGE}");
        return Err(2);
    };
    let args = &rest[1..];
    let (prefix, prefix_source) = resolve_prefix(
        prefix_flag,
        prefix_env.take(),
        plan_prefix(cmd, args),
        profile,
    );
    let store_dir = resolve_store(store, &prefix, profile);
    let ctx = Ctx {
        store_dir,
        prefix,
        prefix_source,
        profile,
    };

    let result = match cmd.as_str() {
        "init" => cmd_init(&ctx),
        "put" => cmd_put(&ctx, args),
        "pack" => cmd_pack(&ctx, args),
        "audit" => cmd_audit(&ctx, args),
        "stat" => cmd_stat(&ctx, args),
        "install" => cmd_install(&ctx, args),
        "upgrade" => cmd_upgrade(&ctx, args),
        "remove" => cmd_remove(&ctx, args),
        "store-stats" => cmd_store_stats(&ctx),
        "hot-stats" => cmd_hot_stats(&ctx, args),
        "hot-bench" => cmd_hot_bench(&ctx, args),
        "gc" => cmd_gc(&ctx, args),
        "drv-hash" => cmd_drv_hash(&ctx, args),
        "eval" => cmd_eval(&ctx, args),
        "lock" => cmd_lock(&ctx, args),
        "get" => cmd_get(&ctx, args),
        "build" => cmd_build(&ctx, args),
        "build-derivation" => cmd_build_derivation(&ctx, args),
        "build-chain" => cmd_build_chain(&ctx, args),
        "load" => cmd_load(&ctx, args),
        "push" => cmd_push(&ctx, args),
        "pull" => cmd_pull(&ctx, args),
        "serve" => cmd_serve(&ctx, args),
        "deploy" => cmd_deploy(&ctx, args),
        "claim" => cmd_claim(&ctx, args),
        "rollback" => cmd_rollback(&ctx, args),
        "deployment-status" => cmd_deployment_status(&ctx, args),
        "help" | "--help" | "-h" => {
            print!("{USAGE}");
            return Ok(None);
        }
        other => {
            eprintln!("avm-pkg: unknown command `{other}`\n");
            eprint!("{USAGE}");
            return Err(2);
        }
    };

    match result {
        Ok(text) => Ok(Some(text)),
        Err(e) => {
            eprintln!("avm-pkg: {e}");
            Err(1)
        }
    }
}

fn open_store(ctx: &Ctx) -> Result<ChunkStore, String> {
    ChunkStore::open(&ctx.store_dir).map_err(|e| format!("cannot open store: {e}"))
}

/// Writes the assembled cell to `-o`, if the caller asked for a file.
fn write_out(
    store: &ChunkStore,
    manifest: &Manifest,
    args: &[String],
) -> Result<Option<String>, String> {
    let Some(out) = flag(args, "-o") else {
        return Ok(None);
    };
    let bytes = store.read_assembled(manifest).map_err(|e| e.to_string())?;
    std::fs::write(out, &bytes).map_err(|e| format!("write {out}: {e}"))?;
    Ok(Some(out.to_string()))
}

/// Size suffix parsing for budgets: `4096`, `256K`, `64M`, `1G` (binary units).
fn parse_size(s: &str) -> Result<u64, String> {
    let s = s.trim();
    let (num, mult) = match s.chars().last().unwrap_or('0') {
        'K' | 'k' => (&s[..s.len() - 1], 1024u64),
        'M' | 'm' => (&s[..s.len() - 1], 1024 * 1024),
        'G' | 'g' => (&s[..s.len() - 1], 1024 * 1024 * 1024),
        _ => (s, 1),
    };
    let n: u64 = num
        .trim()
        .parse()
        .map_err(|_| format!("bad size `{s}` (want e.g. 4096, 256K, 1G)"))?;
    Ok(n * mult)
}

fn hot_limit_from_env() -> Result<u64, String> {
    match std::env::var("AVM_HOT_LIMIT") {
        Ok(v) => parse_size(&v),
        Err(_) => Ok(1024 * 1024 * 1024),
    }
}

fn hot_dir_from_env() -> PathBuf {
    std::env::var_os("AVM_HOT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("avm-hot"))
}

// ── commands ─────────────────────────────────────────────────────────

fn cmd_init(ctx: &Ctx) -> Result<String, String> {
    ensure_layout(&ctx.prefix)?;
    ChunkStore::open(&ctx.store_dir).map_err(|e| e.to_string())?;
    Ok(format!(
        "initialized store at {} (prefix {}, profile {}, prefix from {})",
        ctx.store_dir.display(),
        ctx.prefix.display(),
        ctx.profile.name(),
        ctx.prefix_source
    ))
}

/// Creates §11.2's directories. Idempotent: `init` and every `install` call it.
///
/// The default prefix is the profile's (`/usr/local` for `posix-generic`), which
/// an unprivileged user cannot create — so a failure names the prefix and the
/// flag that moves it, rather than the first directory `create_dir_all` reached.
fn ensure_layout(prefix: &Path) -> Result<(), String> {
    for dir in LAYOUT_DIRS {
        let path = prefix.join(dir);
        std::fs::create_dir_all(&path).map_err(|e| {
            format!(
                "cannot create the prefix layout under {} ({e}); pass --prefix DIR \
                 or set AVM_PREFIX to a writable prefix",
                prefix.display()
            )
        })?;
    }
    Ok(())
}

/// `install`: project a stored cell into the prefix (§11.2).
///
/// The payload lands under `lib/avm/<name>-<version>`; an ELF payload that
/// the target profile accepts is linked into `bin/<name>` at mode `0700`
/// (Android executes only from the app's own directory, and only with the
/// exec bit set); the manifest goes under `share/avm/<name>/manifest.json`; and
/// the record under `etc/avm/installed.toml` names the identity, so a prefix
/// can be audited against the store it came from. A payload the profile would
/// refuse is refused before anything is written.
fn cmd_install(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    run_install(ctx, args, false)
}

/// `upgrade <manifest-hex>`: install a package over one already recorded under
/// the same name. The new slot is projected and linked first, so a refused
/// upgrade leaves the installed version working; only then is the previous
/// slot — and the `profile/bin` links that pointed into it — dropped.
fn cmd_upgrade(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    run_install(ctx, args, true)
}

fn run_install(ctx: &Ctx, args: &[String], upgrade: bool) -> Result<String, String> {
    let target = *positionals(args)
        .first()
        .ok_or_else(|| "install needs a manifest hash or a package name".to_string())?;
    let prefix = flag(args, "--prefix")
        .map(PathBuf::from)
        .unwrap_or_else(|| ctx.prefix.clone());
    let profile = match flag(args, "--profile") {
        Some(name) => Target::parse(name).ok_or_else(|| format!("unknown --profile `{name}`"))?,
        None => ctx.profile,
    };
    let store = open_store(ctx)?;

    // §G5: a signature the manifest carries is always verified, and the
    // signer/D24 policy is applied before anything is read out of the store
    // or written into the prefix — a refused upgrade must leave the installed
    // version exactly as it was.
    let trust = trust_from(args)?;
    let (claim_report, claim_signer) = match flag(args, "--claim") {
        Some(path) => {
            let report = verify_bundle_claim(args, path)?;
            let signer = report["signer"].as_str().map(str::to_string);
            (Some(report), signer)
        }
        None => (None, None),
    };
    // §3.2: a package archive names the slots its `$ORIGIN` hops reach in its
    // own `dep_dirs`. With a repository (and the plan that built the closure)
    // those slots are resolved and pulled before anything is projected.
    let remote = match flag(args, "--remote") {
        Some(_) => Some(pack_repo_from(args)?),
        None => None,
    };
    if flag(args, "--plan").is_some() && remote.is_none() {
        return Err(
            "--plan resolves dependency slots through the repository, so it needs --remote"
                .to_string(),
        );
    }
    // A manifest id names one artifact; a package name names the list the
    // repository's name index holds, which only a repository can answer.
    let id = if is_manifest_hex(target) {
        unhex(target).map_err(|e| e.to_string())?
    } else {
        match remote.as_ref() {
            Some(repo) => resolve_package_name(repo, target)?,
            None => {
                return Err(format!(
                    "`{target}` is not a manifest hash, and a package name resolves through the \
                     repository, which needs --remote <locator>"
                ))
            }
        }
    };
    let manifest = match store.get_manifest(&id) {
        Ok(manifest) => manifest,
        Err(error) => match remote.as_ref() {
            Some(repo) => hydrate_manifest(&store, repo, &id, &trust)?,
            None => return Err(error.to_string()),
        },
    };
    check_manifest_trust(&manifest, &trust)?;
    bind_claim_to_manifest(&manifest, claim_signer.as_deref())?;
    let name = flag(args, "--name")
        .map(str::to_string)
        .unwrap_or_else(|| manifest.name.clone());

    // `upgrade` replaces what is recorded under this name, so the previous
    // record is read before the install rewrites it.
    let previous = if upgrade {
        let current = std::fs::read_to_string(records_path(&prefix)).unwrap_or_default();
        match installed_package(&current, &name) {
            Some(found) => Some(found),
            None => {
                return Err(format!(
                    "{name} is not installed here (installed: {}); use `install` for a first \
                     installation",
                    installed_names(&current)
                ))
            }
        }
    } else {
        None
    };

    let payload = store.read_assembled(&manifest).map_err(|e| e.to_string())?;
    if let Some(report) = &claim_report {
        bind_claim_to_artifact(report, &payload)?;
    }

    // A canonical package archive installs into its own isolated slot under
    // the store root (§3.2). A bare payload keeps the single-file projection
    // below, so cells staged before the package format still install.
    if let Ok(meta) = avm_exec::builder::read_package_meta(&payload) {
        let directory = single_component(&meta.store_dirname)?;
        // Dependencies first: the package links into `profile/bin` and its
        // `$ORIGIN` hops must already resolve when it lands.
        let plan = flag(args, "--plan").map(load_plan).transpose()?;
        let dependencies = install_dependencies(
            &prefix,
            profile,
            &store,
            remote.as_ref(),
            plan.as_ref(),
            &trust,
            &meta,
        )?;
        // The named package is what the user asked for: an explicit install.
        let report = install_package(&prefix, profile, &manifest, &name, &payload, &meta, true)?;
        let mut out: serde_json::Value =
            serde_json::from_str(&report).map_err(|e| format!("{name}: install report: {e}"))?;
        out["upgraded"] = serde_json::json!(upgrade);
        out["dependencies"] = serde_json::Value::Array(dependencies);
        if let Some((previous_dir, previous_root)) = previous {
            if previous_dir != directory {
                let (previous_slot, unlinked) =
                    remove_projection(&prefix, profile, &previous_dir, Path::new(&previous_root))?;
                out["previous"] = serde_json::json!({
                    "store_dir": previous_slot.display().to_string(),
                    "bin": unlinked,
                });
            } else {
                // Same slot: the install replaced it in place.
                out["previous"] = serde_json::Value::Null;
            }
        } else {
            out["previous"] = serde_json::Value::Null;
        }
        // The old version's dependency closure is not the new one's: a slot
        // only it referenced is pruned the same way `remove` prunes it.
        if upgrade {
            out["pruned"] = serde_json::Value::Array(prune_dependency_slots(&prefix, profile)?);
        }
        if let Some(claim) = claim_report {
            out["claim"] = claim;
        }
        return Ok(out.to_string());
    }
    if upgrade {
        return Err(format!(
            "{name}: `upgrade` replaces an isolated package slot, and this cell is a single-file \
             payload — install it instead"
        ));
    }

    // Audit before writing: a refused image must not leave a half-installed
    // package behind. The role comes from the image itself, so a package that
    // ships a `.so` is judged as a library rather than refused for having no
    // entry point.
    let audit = if payload.starts_with(b"\x7fELF") {
        Some(
            elf_audit::check_auto_in(&payload, profile, &prefix)
                .map_err(|e| format!("{name}: {e}"))?,
        )
    } else {
        None
    };

    ensure_layout(&prefix)?;
    let lib_rel = Path::new("lib")
        .join("avm")
        .join(format!("{}-{}", name, manifest.version));
    let lib_path = prefix.join(&lib_rel);
    if let Some(parent) = lib_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    std::fs::write(&lib_path, &payload)
        .map_err(|e| format!("write {}: {e}", lib_path.display()))?;

    let mut bin_rel: Option<PathBuf> = None;
    if audit.is_some() {
        // §11.4: the executable is mode 0700 inside the app directory.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&lib_path, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| format!("chmod {}: {e}", lib_path.display()))?;
        }
        let bin_path = prefix.join("bin").join(&name);
        if bin_path.symlink_metadata().is_ok() {
            std::fs::remove_file(&bin_path)
                .map_err(|e| format!("replace {}: {e}", bin_path.display()))?;
        }
        // Relative, so the prefix can move (§11.3 rule 2).
        let target = Path::new("..").join(&lib_rel);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&target, &bin_path)
            .map_err(|e| format!("link {}: {e}", bin_path.display()))?;
        bin_rel = Some(Path::new("bin").join(&name));
    }

    let share_rel = Path::new("share")
        .join("avm")
        .join(&name)
        .join("manifest.json");
    let share_path = prefix.join(&share_rel);
    if let Some(parent) = share_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    std::fs::write(&share_path, manifest.to_json())
        .map_err(|e| format!("write {}: {e}", share_path.display()))?;

    record_install(
        &prefix,
        &name,
        &manifest,
        &lib_rel,
        bin_rel.as_deref(),
        &share_rel,
    )?;

    let mut out = serde_json::json!({
        "prefix": prefix.display().to_string(),
        "profile": profile.name(),
        "name": name,
        "version": manifest.version,
        "identity": hex(&manifest.identity_digest()),
        "lib": lib_rel.display().to_string(),
        "bin": bin_rel.as_ref().map(|p| p.display().to_string()),
        "share": share_rel.display().to_string(),
        "elf": audit.map(|a| serde_json::json!({
            "class": a.class,
            "entry": a.entry,
            "interp": a.interp,
            "page_align": a.page_align,
        })),
    });
    if let Some(claim) = claim_report {
        out["claim"] = claim;
    }
    Ok(out.to_string())
}

/// Rewrites `<prefix>/etc/avm/installed.toml`, replacing a record with the
/// same identity. A plain `[[installed]]` block per projection keeps the
/// file readable without a TOML dependency (every value is a string).
fn record_install(
    prefix: &Path,
    name: &str,
    manifest: &Manifest,
    lib_rel: &Path,
    bin_rel: Option<&Path>,
    share_rel: &Path,
) -> Result<(), String> {
    let identity = hex(&manifest.identity_digest());
    let mut record = Record::new("installed");
    record.set_str("name", name);
    record.set_str("version", &manifest.version);
    record.set_str("identity", &identity);
    record.set_str("lib", &lib_rel.display().to_string());
    if let Some(bin) = bin_rel {
        record.set_str("bin", &bin.display().to_string());
    }
    record.set_str("share", &share_rel.display().to_string());
    rewrite_records(prefix, |current| {
        let mut records = parse_records(current);
        records.retain(|existing| {
            !(existing.kind == "installed"
                && existing.text("identity").as_deref() == Some(identity.as_str()))
        });
        records.push(record);
        recompute_refcounts(&mut records);
        Ok((render_records(&records), ()))
    })
}

/// One path component, or a refusal: a `store_dirname` comes from a package's
/// metadata, which is remote input, so it can never name a parent or a path.
fn single_component(name: &str) -> Result<String, String> {
    use std::path::Component;
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(part)), None) => Ok(part.to_string_lossy().into_owned()),
        _ => Err(format!(
            "store directory `{name}` is not a single path component"
        )),
    }
}

/// Every `/data/data/<application id>` root named in a file's bytes.
fn named_app_private_roots(bytes: &[u8]) -> Vec<String> {
    const NEEDLE: &[u8] = b"/data/data/";
    let mut roots = Vec::new();
    let mut cursor = 0usize;
    while cursor + NEEDLE.len() <= bytes.len() {
        let Some(offset) = bytes[cursor..]
            .windows(NEEDLE.len())
            .position(|window| window == NEEDLE)
        else {
            break;
        };
        let root_start = cursor + offset;
        let id_start = root_start + NEEDLE.len();
        let id_end = bytes[id_start..]
            .iter()
            .position(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'.'))
            .map(|length| id_start + length)
            .unwrap_or(bytes.len());
        if id_end > id_start {
            roots.push(String::from_utf8_lossy(&bytes[root_start..id_end]).into_owned());
        }
        cursor = id_end.max(root_start + 1);
    }
    roots.sort();
    roots.dedup();
    roots
}

fn check_pinned_prefix(
    name: &str,
    prefix: &Path,
    prefix_mode: &str,
    roots: &[String],
) -> Result<(), String> {
    if roots.is_empty() {
        if prefix_mode == "pinned" {
            return Err(format!(
                "{name}: prefix_mode is pinned, but the package names no /data/data/<id> root"
            ));
        }
        return Ok(());
    }
    let Some(install_root) = elf_audit::app_private_root(prefix) else {
        return Err(format!(
            "{name}: pinned package names `{}`, which install prefix `{}` cannot reach",
            roots[0],
            prefix.display()
        ));
    };
    for root in roots {
        if install_root.as_path() != Path::new(root) {
            return Err(format!(
                "{name}: pinned package names `{root}`, which does not match install root `{}`",
                install_root.display()
            ));
        }
    }
    Ok(())
}

/// `install` for a canonical package archive (§3.2): unpack into a staging
/// slot beside its destination, verify the archive's own inventory, audit the
/// ELF images for the profile, expand the placeholders on the projected copy,
/// then swap the slot into place and point `profile/bin` at it.
fn install_package(
    prefix: &Path,
    profile: Target,
    manifest: &Manifest,
    name: &str,
    payload: &[u8],
    meta: &avm_exec::builder::PkgMeta,
    explicit: bool,
) -> Result<String, String> {
    use avm_exec::builder::{expand_placeholders, extract_canonical, PkgMeta};

    let directory = single_component(&meta.store_dirname)?;
    let store_root = profile.store_root_for(prefix);
    let slot = store_root.join(&directory);
    let staging = store_root.join(format!(".{directory}.staging"));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)
            .map_err(|e| format!("clear {}: {e}", staging.display()))?;
    }
    std::fs::create_dir_all(&staging).map_err(|e| format!("create {}: {e}", staging.display()))?;

    let extracted = extract_canonical(&mut &payload[..], &staging)
        .map_err(|e| format!("{name}: cannot unpack the package: {e}"))?;
    let stored: &PkgMeta = extracted.meta.as_ref().unwrap_or(meta);
    if stored.store_dirname != meta.store_dirname {
        return Err(format!(
            "{name}: the archive's own metadata names `{}`, the manifest's names `{}`",
            stored.store_dirname, meta.store_dirname
        ));
    }

    // The archive's inventory is the authority: a file that does not match
    // its recorded digest is a corrupt or substituted package, and the
    // staging directory is discarded rather than projected.
    let mut pinned_roots = Vec::new();
    for file in &stored.files {
        let path = staging.join(&file.path);
        let bytes = std::fs::read(&path).map_err(|e| {
            format!(
                "{name}: {} is in the inventory but not the archive: {e}",
                file.path
            )
        })?;
        if bytes.len() as u64 != file.size {
            return Err(format!(
                "{name}: {} is {} bytes, the inventory records {}",
                file.path,
                bytes.len(),
                file.size
            ));
        }
        let digest = blake3::hash(&bytes).to_hex().to_string();
        if digest != file.blake3 {
            return Err(format!(
                "{name}: {} does not hash to the inventory's digest",
                file.path
            ));
        }
        pinned_roots.extend(named_app_private_roots(&bytes));
    }
    pinned_roots.sort();
    pinned_roots.dedup();
    check_pinned_prefix(name, prefix, &stored.prefix_mode, &pinned_roots)?;

    // Every image must satisfy the profile for the role it actually has, so
    // a package shipping a 4 KiB-aligned arm64 binary is refused here rather
    // than by the device's loader.
    let mut audited = 0usize;
    for file in &stored.files {
        let path = staging.join(&file.path);
        let mut magic = [0u8; 4];
        let Ok(mut handle) = std::fs::File::open(&path) else {
            continue;
        };
        if std::io::Read::read_exact(&mut handle, &mut magic).is_err() || magic != *b"\x7fELF" {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{name}: {}: {e}", file.path))?;
        elf_audit::check_auto_in(&bytes, profile, prefix)
            .map_err(|e| format!("{name}: {}: {e}", file.path))?;
        audited += 1;
    }

    // The stored bytes keep `@STORE_ROOT@`/`@SELF@`; the projected copy names
    // the resolved root, which is what lets one artifact serve two prefixes.
    let expanded = expand_placeholders(&staging, &store_root, &slot)
        .map_err(|e| format!("{name}: cannot expand placeholders: {e}"))?;

    if slot.exists() {
        std::fs::remove_dir_all(&slot).map_err(|e| format!("replace {}: {e}", slot.display()))?;
    }
    if let Some(parent) = slot.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    std::fs::rename(&staging, &slot)
        .map_err(|e| format!("move {} into place: {e}", staging.display()))?;

    // `profile/bin` is the one flat directory a user (and a `#!` line) sees;
    // every entry is a relative symlink into the package's own slot. The links
    // live in an immutable generation that `profile` points at, so an install
    // changes what `profile/bin` resolves to with one rename of a symlink.
    let linked = update_profile_generation(prefix, |links| {
        let mut linked = Vec::new();
        for file in &stored.files {
            if !file.path.starts_with("bin/") || file.mode & 0o111 == 0 {
                continue;
            }
            let leaf = file.path.trim_start_matches("bin/");
            if leaf.is_empty() || leaf.contains('/') {
                continue;
            }
            // From `<prefix>/profile.generations/<n>/bin` the store root is
            // three levels up, beside `profile.generations`.
            let target = Path::new("..")
                .join("..")
                .join("..")
                .join(profile.store_dirname())
                .join(&directory)
                .join(&file.path);
            links.insert(leaf.to_string(), target);
            linked.push(leaf.to_string());
        }
        linked
    })?;

    record_package_install(
        prefix,
        name,
        manifest,
        stored,
        &directory,
        &store_root,
        &expanded,
        explicit,
    )?;

    Ok(serde_json::json!({
        "prefix": prefix.display().to_string(),
        "profile": profile.name(),
        "name": name,
        "version": manifest.version,
        "identity": hex(&manifest.identity_digest()),
        "layout": "isolated",
        "store_dir": slot.display().to_string(),
        "prefix_mode": stored.prefix_mode,
        "files": stored.files.len(),
        "expanded": expanded,
        "audited": audited,
        "bin": linked,
    })
    .to_string())
}

/// The `<name>` half of a canonical `<26-char-b32>-<name>` slot directory.
/// The hash is base32, whose alphabet has no `-`, so the first `-` separates
/// the two halves even when the package name itself has dashes.
fn dep_name(dir: &str) -> Result<&str, String> {
    match dir.split_once('-') {
        Some((hash, name)) if !hash.is_empty() && !name.is_empty() && !name.contains('/') => {
            Ok(name)
        }
        _ => Err(format!(
            "dependency directory `{dir}` is not `<hash>-<name>`"
        )),
    }
}

/// A manifest id is 32 bytes of hex; anything else on the command line is read
/// as a package name.
fn is_manifest_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Resolve a package name through the repository's name index, the list `push`
/// publishes under the package's own name.
/// The index keeps every version ever published, so more than one entry is a
/// refusal: picking one would install a version the caller did not ask for.
fn resolve_package_name(repo: &PackRepo, name: &str) -> Result<Digest, String> {
    let candidates = block_on(repo.lookup_name(name)).map_err(|e| e.to_string())?;
    match candidates.as_slice() {
        [only] => Ok(*only),
        [] => Err(format!(
            "the repository has no package named `{name}`; publish it with \
             `push <manifest> --remote <locator>` or install it by its manifest hash"
        )),
        several => Err(format!(
            "the repository publishes {} manifests under `{name}` ({}); install one by its \
             manifest hash",
            several.len(),
            several.iter().map(|id| hex(id)).collect::<Vec<_>>().join(", ")
        )),
    }
}

/// Fetch one manifest and every chunk it needs from `repo` into the local
/// store: the same missing-only walk `pull` makes, without the report.
fn hydrate_manifest(
    store: &ChunkStore,
    repo: &PackRepo,
    id: &Digest,
    trust: &TrustOpts,
) -> Result<Manifest, String> {
    let bytes = block_on(repo.get_manifest(id)).map_err(|e| e.to_string())?;
    let manifest =
        Manifest::from_bytes(&bytes).map_err(|e| format!("remote manifest {}: {e}", hex(id)))?;
    if manifest.identity_digest() != *id {
        return Err(format!(
            "remote manifest {} does not hash to its identity",
            hex(id)
        ));
    }
    // Trust is decided before a byte is fetched.
    check_manifest_trust(&manifest, trust)?;
    let lookup = block_on(repo.lookup(&manifest.chunks)).map_err(|e| e.to_string())?;
    if !lookup.missing.is_empty() {
        return Err(format!(
            "{} chunk(s) of manifest {} are in no repository pack (first {})",
            lookup.missing.len(),
            hex(id),
            hex(&lookup.missing[0])
        ));
    }
    let want: std::collections::HashSet<Digest> = manifest.chunks.iter().copied().collect();
    let mut raws: Vec<Vec<u8>> = Vec::new();
    for pack_id in &lookup.packs {
        let pack_bytes = block_on(repo.get_pack(pack_id)).map_err(|e| e.to_string())?;
        let pack = Pack::open(&pack_bytes).map_err(|e| e.to_string())?;
        for hash in pack.hashes() {
            if !want.contains(&hash) || store.has_chunk(&hash) {
                continue;
            }
            let chunk = pack
                .chunk(&hash)
                .ok_or_else(|| format!("pack {} lost chunk {}", hex(pack_id), hex(&hash)))?;
            raws.push(chunk.to_vec());
        }
    }
    store.put_chunks(raws).map_err(|e| e.to_string())?;
    store.put_manifest(&manifest).map_err(|e| e.to_string())?;
    Ok(manifest)
}

/// Resolve `deps` — a package's `dep_dirs` — to stored manifests, pulling each
/// missing one from `repo`, and recurse into their own `dep_dirs`. The result
/// is dependency-first, so installing it in order never projects a package
/// before the slots its `$ORIGIN` hops name.
///
/// A directory already present under `slot_root` is satisfied and not walked:
/// the name encodes the derivation, so its closure was resolved when it was
/// installed. A directory that is neither installed nor resolvable is a
/// refusal that names the plan and the repository, never a silent skip.
#[allow(clippy::too_many_arguments)]
fn resolve_dependencies(
    store: &ChunkStore,
    repo: Option<&PackRepo>,
    plan: Option<&Plan>,
    slot_root: &Path,
    trust: &TrustOpts,
    deps: &[String],
    seen: &mut std::collections::BTreeSet<String>,
    out: &mut Vec<(Manifest, avm_exec::builder::PkgMeta)>,
) -> Result<(), String> {
    for dir in deps {
        let dir = single_component(dir)?;
        if slot_root.join(&dir).is_dir() {
            seen.insert(dir);
            continue;
        }
        if !seen.insert(dir.clone()) {
            continue;
        }
        let name = dep_name(&dir)?.to_string();
        let id = match plan {
            Some(plan) => {
                let repo = repo.ok_or_else(|| {
                    format!("{dir}: a plan resolves dependencies through the repository, which needs --remote")
                })?;
                let graph = plan.resolve(None).map_err(|e| e.to_string())?;
                let drv = *graph.ids.get(&name).ok_or_else(|| {
                    format!(
                        "{dir} names derivation `{name}`, which the plan does not have \
                         (available: {})",
                        plan.all_names().join(", ")
                    )
                })?;
                let found = block_on(repo.lookup_derivations(&[drv])).map_err(|e| e.to_string())?;
                match found.get(&drv).and_then(|found| *found) {
                    Some(id) => id,
                    None => {
                        return Err(format!(
                            "{dir}: the repository has no manifest for derivation `{name}` ({})",
                            hex(&drv)
                        ))
                    }
                }
            }
            None => match stored_slot(store, &name, &dir)? {
                // A stored manifest is evidence that needs no round trip.
                Some(id) => id,
                None => match repo {
                    // No plan needed: the repository's name index says which
                    // manifests were published under this package name.
                    Some(repo) => resolve_indexed(store, repo, trust, &name, &dir)?,
                    None => {
                        return Err(format!(
                            "{dir} is not installed and no stored manifest names it; pass \
                             --remote <locator> (its name index resolves the slot) or \
                             --plan <plan.json>"
                        ))
                    }
                },
            },
        };
        let manifest = match store.get_manifest(&id) {
            Ok(stored) => stored,
            Err(_) => match repo {
                Some(repo) => hydrate_manifest(store, repo, &id, trust)?,
                None => {
                    return Err(format!(
                        "{dir}: manifest {} is not in this store, and no --remote names a \
                         repository to pull it from",
                        hex(&id)
                    ))
                }
            },
        };
        let payload = store.read_assembled(&manifest).map_err(|e| e.to_string())?;
        let meta = avm_exec::builder::read_package_meta(&payload).map_err(|e| {
            format!(
                "{dir}: manifest {} is not a canonical package: {e}",
                hex(&id)
            )
        })?;
        if meta.store_dirname != dir {
            return Err(format!(
                "{dir}: manifest {} is package `{}`, not the slot this package needs",
                hex(&id),
                meta.store_dirname
            ));
        }
        resolve_dependencies(
            store,
            repo,
            plan,
            slot_root,
            trust,
            &meta.dep_dirs,
            seen,
            out,
        )?;
        out.push((manifest, meta));
    }
    Ok(())
}

/// Which stored manifest owns the slot `dir`, if one is in the local store.
/// The archive's own metadata is the evidence, so two manifests claiming the
/// same slot is a refusal rather than a pick.
fn stored_slot(store: &ChunkStore, name: &str, dir: &str) -> Result<Option<Digest>, String> {
    let mut hits = Vec::new();
    for candidate in store.list_manifests().map_err(|e| e.to_string())? {
        let stored = store.get_manifest(&candidate).map_err(|e| e.to_string())?;
        if stored.name != name {
            continue;
        }
        let Ok(payload) = store.read_assembled(&stored) else {
            continue;
        };
        let Ok(meta) = avm_exec::builder::read_package_meta(&payload) else {
            continue;
        };
        if meta.store_dirname == dir {
            hits.push(candidate);
        }
    }
    match hits.as_slice() {
        [] => Ok(None),
        [id] => Ok(Some(*id)),
        many => Err(format!(
            "{} stored manifests claim {dir} — refusing an ambiguous dependency",
            many.len()
        )),
    }
}

/// Resolve one `dep_dirs` entry through the repository's name index: every
/// manifest published under the package name, narrowed to the one whose own
/// archive names the slot this package reaches.
fn resolve_indexed(
    store: &ChunkStore,
    repo: &PackRepo,
    trust: &TrustOpts,
    name: &str,
    dir: &str,
) -> Result<Digest, String> {
    let candidates = block_on(repo.lookup_name(name)).map_err(|e| e.to_string())?;
    if candidates.is_empty() {
        return Err(format!(
            "{dir}: the repository's name index has no manifest for `{name}`; publish it with \
             `push <manifest> --remote <locator>` or pass --plan <plan.json>"
        ));
    }
    let published = candidates.len();
    let mut hits = Vec::new();
    for candidate in candidates {
        let manifest = match store.get_manifest(&candidate) {
            Ok(stored) => stored,
            Err(_) => hydrate_manifest(store, repo, &candidate, trust)?,
        };
        let payload = store.read_assembled(&manifest).map_err(|e| e.to_string())?;
        let Ok(meta) = avm_exec::builder::read_package_meta(&payload) else {
            continue;
        };
        if meta.store_dirname == dir {
            hits.push(candidate);
        }
    }
    match hits.as_slice() {
        [id] => Ok(*id),
        [] => Err(format!(
            "{dir}: the repository publishes {published} manifest(s) for `{name}`, none of them \
             naming this slot"
        )),
        many => Err(format!(
            "{} published manifests claim {dir} — refusing an ambiguous dependency",
            many.len()
        )),
    }
}

/// Project a package's dependency closure into its own slots, dependency-first.
/// Each dependency is a package in the profile, so it is installed the same way
/// the named package is (its own record and `profile/bin` links included).
fn install_dependencies(
    prefix: &Path,
    profile: Target,
    store: &ChunkStore,
    repo: Option<&PackRepo>,
    plan: Option<&Plan>,
    trust: &TrustOpts,
    meta: &avm_exec::builder::PkgMeta,
) -> Result<Vec<serde_json::Value>, String> {
    if meta.dep_dirs.is_empty() {
        return Ok(Vec::new());
    }
    let slot_root = profile.store_root_for(prefix);
    let mut seen = std::collections::BTreeSet::new();
    let mut resolved = Vec::new();
    resolve_dependencies(
        store,
        repo,
        plan,
        &slot_root,
        trust,
        &meta.dep_dirs,
        &mut seen,
        &mut resolved,
    )?;
    let mut reports = Vec::new();
    for (manifest, meta) in resolved {
        let payload = store.read_assembled(&manifest).map_err(|e| e.to_string())?;
        let report = install_package(
            prefix,
            profile,
            &manifest,
            &manifest.name,
            &payload,
            &meta,
            false,
        )?;
        reports.push(
            serde_json::from_str(&report)
                .map_err(|e| format!("{}: install report: {e}", manifest.name))?,
        );
    }
    Ok(reports)
}

/// One `[[section]]` of `installed.toml`: its kind and fields in the order
/// they were written. Values are kept as the file spells them (a quoted
/// string, a number, a one-line array), so a rewrite does not re-encode what
/// another tool wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Record {
    kind: String,
    fields: Vec<(String, String)>,
}

impl Record {
    fn new(kind: &str) -> Record {
        Record {
            kind: kind.to_string(),
            fields: Vec::new(),
        }
    }

    /// The field as data: a quoted string is unquoted, anything else (a
    /// number, an array) is its own text.
    fn text(&self, key: &str) -> Option<String> {
        let raw = self
            .fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())?;
        Some(
            match raw.strip_prefix('"').and_then(|rest| rest.rsplit_once('"')) {
                Some((value, "")) => value.to_string(),
                _ => raw.to_string(),
            },
        )
    }

    fn set_str(&mut self, key: &str, value: &str) {
        self.set_raw(key, format!("\"{value}\""));
    }

    fn set_raw(&mut self, key: &str, value: String) {
        match self.fields.iter_mut().find(|(name, _)| name == key) {
            Some(field) => field.1 = value,
            None => self.fields.push((key.to_string(), value)),
        }
    }

    fn set_list(&mut self, key: &str, values: &[String]) {
        let rendered: Vec<String> = values.iter().map(|value| format!("\"{value}\"")).collect();
        self.set_raw(key, format!("[{}]", rendered.join(", ")));
    }

    fn list(&self, key: &str) -> Vec<String> {
        let Some(raw) = self
            .fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
        else {
            return Vec::new();
        };
        raw.trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(|item| item.trim_matches('"').to_string())
            .collect()
    }

    fn set_bool(&mut self, key: &str, value: bool) {
        self.set_raw(key, value.to_string());
    }

    fn boolean(&self, key: &str) -> Option<bool> {
        match self.text(key)?.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        }
    }

    fn count(&self, key: &str) -> Option<usize> {
        self.text(key)?.parse().ok()
    }
}

fn parse_records(text: &str) -> Vec<Record> {
    let mut out: Vec<Record> = Vec::new();
    let mut current: Option<Record> = None;
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(kind) = line
            .strip_prefix("[[")
            .and_then(|rest| rest.strip_suffix("]]"))
        {
            if let Some(record) = current.take() {
                out.push(record);
            }
            current = Some(Record::new(kind.trim()));
            continue;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            continue;
        };
        if let Some(record) = current.as_mut() {
            record.set_raw(key.trim(), value.trim().to_string());
        }
    }
    if let Some(record) = current {
        out.push(record);
    }
    out
}

fn render_records(records: &[Record]) -> String {
    let mut out = String::from(HEADER);
    for record in records {
        out.push_str(&format!("[[{}]]\n", record.kind));
        for (key, value) in &record.fields {
            out.push_str(key);
            out.push_str(" = ");
            out.push_str(value);
            out.push('\n');
        }
    }
    out
}

/// Recomputes `refcount` on every `[[package]]` record: the packages whose
/// `deps` name its slot, plus one when it was installed explicitly. A record
/// written before refcounts existed had to be explicit (only a dependency
/// install writes `explicit = false`), so a legacy prefix is never pruned.
fn recompute_refcounts(records: &mut [Record]) {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for record in records.iter().filter(|record| record.kind == "package") {
        if record.boolean("explicit").unwrap_or(true) {
            if let Some(dir) = record.text("store_dir") {
                *counts.entry(dir).or_default() += 1;
            }
        }
        for dep in record.list("deps") {
            *counts.entry(dep).or_default() += 1;
        }
    }
    for record in records.iter_mut().filter(|record| record.kind == "package") {
        let count = record
            .text("store_dir")
            .and_then(|dir| counts.get(&dir).copied())
            .unwrap_or(0);
        record.set_raw("refcount", count.to_string());
    }
}

/// Drops the `[[package]]` records nothing references any more, in place, and
/// returns them in the order they went: a dependency that was never installed
/// by name and that no surviving package names.
fn prune_unreferenced(records: &mut Vec<Record>) -> Vec<Record> {
    let mut pruned = Vec::new();
    loop {
        recompute_refcounts(records);
        let Some(index) = records.iter().position(|record| {
            record.kind == "package"
                && record.boolean("explicit") == Some(false)
                && record.count("refcount") == Some(0)
        }) else {
            break;
        };
        pruned.push(records.remove(index));
    }
    pruned
}

/// Drops the slots of every package nothing references any more, then forgets
/// their records. The records are rewritten only after the slots are gone, so
/// a failed removal leaves the prefix describing what it still has.
fn prune_dependency_slots(
    prefix: &Path,
    profile: Target,
) -> Result<Vec<serde_json::Value>, String> {
    let pruned = rewrite_records(prefix, |current| {
        let mut records = parse_records(current);
        let pruned = prune_unreferenced(&mut records);
        // Nothing is rewritten on this pass: records are dropped only after
        // the slots are gone.
        Ok((current.to_string(), pruned))
    })?;
    if pruned.is_empty() {
        return Ok(Vec::new());
    }

    let mut report = Vec::new();
    for record in &pruned {
        let (Some(directory), Some(store_root)) =
            (record.text("store_dir"), record.text("store_root"))
        else {
            continue;
        };
        let (slot, links) =
            remove_projection(prefix, profile, &directory, Path::new(&store_root))?;
        report.push(serde_json::json!({
            "name": record.text("name"),
            "store_dir": slot.display().to_string(),
            "bin": links,
        }));
    }

    let pruned_dirs: std::collections::HashSet<String> = pruned
        .iter()
        .filter_map(|record| record.text("store_dir"))
        .collect();
    rewrite_records(prefix, |current| {
        let mut records = parse_records(current);
        records.retain(|record| {
            !(record.kind == "package"
                && record
                    .text("store_dir")
                    .is_some_and(|dir| pruned_dirs.contains(&dir)))
        });
        recompute_refcounts(&mut records);
        Ok((render_records(&records), ()))
    })?;
    Ok(report)
}

/// `etc/avm/installed.toml` beside the packages it records.
fn records_path(prefix: &Path) -> PathBuf {
    prefix.join("etc").join("avm").join("installed.toml")
}

/// Reads and rewrites the record file while holding `flock` on it, then
/// replaces it atomically: two installs racing in one prefix must not lose
/// each other's record, and a crash must not leave half a file.
fn rewrite_records<T>(
    prefix: &Path,
    edit: impl FnOnce(&str) -> Result<(String, T), String>,
) -> Result<T, String> {
    use std::io::{Read as _, Seek, SeekFrom, Write as _};

    let path = records_path(prefix);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|e| format!("open {}: {e}", path.display()))?;
    file.lock()
        .map_err(|e| format!("lock {}: {e}", path.display()))?;
    let mut current = String::new();
    file.read_to_string(&mut current)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    let (updated, value) = edit(&current)?;
    if updated != current {
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, updated.as_bytes())
            .map_err(|e| format!("write {}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("replace {}: {e}", path.display()))?;
        file.seek(SeekFrom::Start(0)).ok();
        let _ = file.flush();
    }
    let _ = file.unlock();
    Ok(value)
}

/// Adds (or replaces) one `[[package]]` record: the slot it owns, the root it
/// was projected under, and the files whose placeholders were expanded.
#[allow(clippy::too_many_arguments)]
fn record_package_install(
    prefix: &Path,
    name: &str,
    manifest: &Manifest,
    meta: &avm_exec::builder::PkgMeta,
    directory: &str,
    store_root: &Path,
    expanded: &[String],
    explicit: bool,
) -> Result<(), String> {
    let mut record = Record::new("package");
    record.set_str("name", name);
    record.set_str("version", &manifest.version);
    record.set_str("identity", &hex(&manifest.identity_digest()));
    record.set_str("store_dir", directory);
    record.set_str("store_root", &store_root.display().to_string());
    record.set_str("prefix_mode", &meta.prefix_mode);
    record.set_raw("files", meta.files.len().to_string());
    record.set_raw("expanded", expanded.len().to_string());
    // The slots this package's `$ORIGIN` hops reach, and whether it was asked
    // for by name: the two facts a refcount is computed from.
    record.set_list("deps", &meta.dep_dirs);
    record.set_bool("explicit", explicit);
    rewrite_records(prefix, |current| {
        let mut records = parse_records(current);
        // A dependency installed over an explicit install stays explicit: the
        // prefix still holds it because someone asked for it.
        if records.iter().any(|existing| {
            existing.kind == "package"
                && existing.text("name").as_deref() == Some(name)
                && existing.boolean("explicit") == Some(true)
        }) {
            record.set_bool("explicit", true);
        }
        records.retain(|existing| {
            !(existing.kind == "package" && existing.text("name").as_deref() == Some(name))
        });
        records.push(record);
        recompute_refcounts(&mut records);
        Ok((render_records(&records), ()))
    })
}

const HEADER: &str = "# written by `avm-pkg install` (PLAN_avm_pkg.md §11.2)\n";

/// The `[[package]]` record for `name`, as `(store_dir, store_root)`.
fn installed_package(current: &str, name: &str) -> Option<(String, String)> {
    parse_records(current)
        .into_iter()
        .filter(|record| record.kind == "package" && record.text("name").as_deref() == Some(name))
        .find_map(|record| Some((record.text("store_dir")?, record.text("store_root")?)))
}

/// The installed names, for a refusal that says what the prefix does hold.
fn installed_names(current: &str) -> String {
    let names: Vec<String> = parse_records(current)
        .into_iter()
        .filter(|record| record.kind == "package")
        .filter_map(|record| record.text("name"))
        .collect();
    if names.is_empty() {
        "none".to_string()
    } else {
        names.join(", ")
    }
}

/// Points `<prefix>/profile` at a new generation holding the active one's
/// `bin` links after `edit`, written into a fresh directory and switched into
/// place with one rename: a reader sees the old generation or the new one,
/// never a half-written `bin`. A generation is immutable once current, which
/// is what lets `install` and `remove` change `profile/bin` under a shell
/// that already resolved the old tree.
fn update_profile_generation<T>(
    prefix: &Path,
    edit: impl FnOnce(&mut std::collections::BTreeMap<String, PathBuf>) -> T,
) -> Result<T, String> {
    let generations = prefix.join("profile.generations");
    std::fs::create_dir_all(&generations)
        .map_err(|e| format!("create {}: {e}", generations.display()))?;
    let mut links: std::collections::BTreeMap<String, PathBuf> = std::collections::BTreeMap::new();
    if let Some((active, migrated)) = active_profile_dir(prefix, &generations)? {
        if let Ok(entries) = std::fs::read_dir(active.join("bin")) {
            for entry in entries.flatten() {
                let leaf = entry.file_name().to_string_lossy().into_owned();
                let Ok(target) = std::fs::read_link(entry.path()) else {
                    continue;
                };
                // A migrated plain directory sits one level closer to the
                // store, so its links need one more `..` to mean the same.
                let target = if migrated {
                    Path::new("..").join(target)
                } else {
                    target
                };
                links.insert(leaf, target);
            }
        }
    }
    let before = links.clone();
    let value = edit(&mut links);
    if links == before {
        return Ok(value);
    }
    let generation = unique_generation(&generations)?;
    let staging = generations.join(format!(".{generation}.staging"));
    let _ = std::fs::remove_dir_all(&staging);
    let build = (|| -> Result<(), String> {
        std::fs::create_dir_all(staging.join("bin"))
            .map_err(|e| format!("create {}: {e}", staging.display()))?;
        for (leaf, target) in &links {
            let link = staging.join("bin").join(leaf);
            #[cfg(unix)]
            std::os::unix::fs::symlink(target, &link)
                .map_err(|e| format!("link {}: {e}", link.display()))?;
        }
        std::fs::rename(&staging, generations.join(&generation))
            .map_err(|e| format!("move {} into place: {e}", staging.display()))
    })();
    if let Err(error) = build {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(error);
    }
    avm_cas::deploy::switch_symlink(
        prefix,
        "profile",
        &Path::new("profile.generations").join(&generation),
    )
    .map_err(|e| e.to_string())?;
    prune_generations(&generations);
    Ok(value)
}

/// The `profile` directory in force, migrating a plain directory into a
/// generation once: a prefix installed by an older version has `profile/bin`
/// as a real directory whose links sit one level closer to the store.
fn active_profile_dir(
    prefix: &Path,
    generations: &Path,
) -> Result<Option<(PathBuf, bool)>, String> {
    let profile = prefix.join("profile");
    let meta = match std::fs::symlink_metadata(&profile) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("read {}: {e}", profile.display())),
    };
    if meta.is_dir() {
        let generation = unique_generation(generations)?;
        let destination = generations.join(&generation);
        std::fs::rename(&profile, &destination)
            .map_err(|e| format!("move {} into place: {e}", profile.display()))?;
        avm_cas::deploy::switch_symlink(
            prefix,
            "profile",
            &Path::new("profile.generations").join(&generation),
        )
        .map_err(|e| e.to_string())?;
        return Ok(Some((destination, true)));
    }
    if !meta.file_type().is_symlink() {
        return Err(format!(
            "{} is neither a directory nor a symlink; refusing to replace it",
            profile.display()
        ));
    }
    let target =
        std::fs::read_link(&profile).map_err(|e| format!("read {}: {e}", profile.display()))?;
    let resolved = if target.is_absolute() {
        target.clone()
    } else {
        prefix.join(&target)
    };
    // Only a generation this module built is ours to replace: a foreign
    // `profile` symlink keeps its links at a depth this layout cannot copy.
    let inside = std::fs::canonicalize(&resolved)
        .ok()
        .zip(std::fs::canonicalize(generations).ok())
        .is_some_and(|(target, root)| target.parent() == Some(root.as_path()));
    if !inside {
        return Err(format!(
            "{} points at {} (not a profile generation); refusing to replace it",
            profile.display(),
            target.display()
        ));
    }
    Ok(Some((resolved, false)))
}

/// The next unused generation number under `<prefix>/profile.generations`.
fn unique_generation(generations: &Path) -> Result<String, String> {
    let mut highest = 0u32;
    if let Ok(entries) = std::fs::read_dir(generations) {
        for entry in entries.flatten() {
            if let Ok(number) = entry.file_name().to_string_lossy().parse::<u32>() {
                highest = highest.max(number);
            }
        }
    }
    Ok((highest + 1).to_string())
}

/// Keeps the current generation and the one before it: enough for a reader
/// that already resolved the old path, without growing without bound.
fn prune_generations(generations: &Path) {
    let mut numbers: Vec<u32> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(generations) {
        for entry in entries.flatten() {
            if let Ok(number) = entry.file_name().to_string_lossy().parse::<u32>() {
                numbers.push(number);
            }
        }
    }
    numbers.sort_unstable();
    for number in numbers.into_iter().rev().skip(2) {
        let _ = std::fs::remove_dir_all(generations.join(number.to_string()));
    }
}

/// Drops one package's slot and the `profile/bin` links that point into it.
/// Shared by `remove` and by `upgrade`, which drops the slot the previous
/// version owned once the new one is in place. The links are dropped by
/// switching to a generation without them, never by editing the active one.
fn remove_projection(
    prefix: &Path,
    profile: Target,
    directory: &str,
    store_root: &Path,
) -> Result<(PathBuf, Vec<String>), String> {
    let slot = store_root.join(single_component(directory)?);
    if slot.exists() {
        std::fs::remove_dir_all(&slot).map_err(|e| format!("remove {}: {e}", slot.display()))?;
    }
    // A `profile/bin` entry is ours to drop when its (relative) target names
    // this slot; anything else belongs to another package or the user. Both
    // components are matched, so a same-named binary in another slot stays.
    let marker = format!("/{}/{directory}/", profile.store_dirname());
    let unlinked = update_profile_generation(prefix, |links| {
        let before: Vec<String> = links.keys().cloned().collect();
        links.retain(|_, target| !target.to_string_lossy().contains(&marker));
        before
            .into_iter()
            .filter(|leaf| !links.contains_key(leaf))
            .collect::<Vec<String>>()
    })?;
    Ok((slot, unlinked))
}

/// `remove <name>`: drops the package's slot and its `profile/bin` links, and
/// forgets its record. The store root and any other package are untouched.
fn cmd_remove(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let name = *positionals(args)
        .first()
        .ok_or_else(|| "remove needs a package name".to_string())?;
    let prefix = flag(args, "--prefix")
        .map(PathBuf::from)
        .unwrap_or_else(|| ctx.prefix.clone());
    let profile = match flag(args, "--profile") {
        Some(name) => Target::parse(name).ok_or_else(|| format!("unknown --profile `{name}`"))?,
        None => ctx.profile,
    };

    // The record is read under the lock, and what the removal will drop is
    // decided from it; the slots and links go first, so a failed removal
    // leaves the prefix describing what it has.
    let (directory, store_root) = rewrite_records(&prefix, |current| {
        let mut records = parse_records(current);
        let Some(index) = records.iter().position(|record| {
            record.kind == "package" && record.text("name").as_deref() == Some(name)
        }) else {
            return Err(format!(
                "{name} is not installed here (installed: {})",
                installed_names(current)
            ));
        };
        let removed = records.remove(index);
        let directory = removed
            .text("store_dir")
            .ok_or_else(|| format!("{name}: record names no store directory"))?;
        let store_root = removed
            .text("store_root")
            .ok_or_else(|| format!("{name}: record names no store root"))?;
        // Nothing is rewritten on this pass: records are dropped only after
        // the slots are gone.
        Ok((current.to_string(), (directory, store_root)))
    })?;

    let (slot, unlinked) = remove_projection(&prefix, profile, &directory, Path::new(&store_root))?;

    // Only now is the record dropped: the prefix never claims a package whose
    // files are still there. A dependency that no surviving package names goes
    // with the package that pulled it, transitively.
    rewrite_records(&prefix, |current| {
        let mut records = parse_records(current);
        records.retain(|record| {
            !(record.kind == "package" && record.text("name").as_deref() == Some(name))
        });
        recompute_refcounts(&mut records);
        Ok((render_records(&records), ()))
    })?;
    let pruned_report = prune_dependency_slots(&prefix, profile)?;

    Ok(serde_json::json!({
        "prefix": prefix.display().to_string(),
        "name": name,
        "removed": slot.display().to_string(),
        "bin": unlinked,
        "pruned": pruned_report,
    })
    .to_string())
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(|s| s.as_str())
}

/// Every value of `name` that is a loader flag, not the value of an earlier
/// value-consuming flag. `--exec-arg --cap-read --exec-arg ADDR` forwards two
/// executor tokens; only a bare `--cap-read ADDR` asks the loader to resolve
/// the import itself.
fn top_level<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if VALUE_FLAGS.contains(&args[i].as_str()) {
            if args[i] == name {
                if let Some(value) = args.get(i + 1) {
                    out.push(value.as_str());
                }
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

/// Every value given for a repeatable flag, in argv order.
fn repeated<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] == name {
            if let Some(value) = args.get(i + 1) {
                out.push(value.as_str());
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

/// Flags that consume the following argument. `--flag=value` spellings are
/// not used by this CLI, so a value is always the next argv element.
const VALUE_FLAGS: &[&str] = &[
    "--store",
    "--prefix",
    "--profile",
    "--audit-profile",
    "--name",
    "--version",
    "--sign",
    "--drv",
    "--dep-dir",
    "--hook",
    "--copyright",
    "--plan",
    "--for",
    "--caps",
    "--austral",
    "--cps2cell",
    "--policy",
    "--base",
    "--key",
    "--resolve",
    "--provider",
    "--exec",
    "--exec-arg",
    "--exec-bind",
    "--cap-root",
    "--cap-rights",
    "--cap-read",
    "--cap-write",
    "--cap-list",
    "--cap-stat",
    "--cap-delete",
    "--cap-rename",
    "--cap-net-dial",
    "--cap-net-read",
    "--cap-net-write",
    "--cap-net-shutdown",
    "--cap-net-unsupported",
    "--cap-net-endpoint",
    "--cap-net-range",
    "--cap-net-timeout",
    "--cap-net-ca",
    "--cap-net-client-cert",
    "--cap-net-client-key",
    "--cap-name",
    "--remote",
    "--token",
    "--jobs",
    "--ca-file",
    "--root",
    "--listen",
    "--legacy-listen",
    "--origin",
    "--region",
    "--pack-key",
    "--allow-signer",
    "--claim",
    "--trust",
    "--hot-limit",
    "--size",
    "--acquire",
    "--fault-ins",
    "--lock",
    "--script",
    "--work",
    "--sysroot",
    "--tool-path",
    "-o",
];

/// Positional (operand) arguments, with flag *values* excluded — including
/// `-o`'s, which the old `--`-prefix heuristic mistook for an operand.
fn positionals<'a>(args: &'a [String]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if VALUE_FLAGS.contains(&a) {
            i += 2;
            continue;
        }
        if a.starts_with('-') && a.len() > 1 {
            i += 1;
            continue;
        }
        out.push(a);
        i += 1;
    }
    out
}

/// The `cps2cell` helper: flag, env, or `PATH`.
fn cps_helper(args: &[String]) -> PathBuf {
    flag(args, "--cps2cell")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("AVM_CPS2CELL").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("cps2cell"))
}

/// `audit <path>... --profile NAME [--report]` — judge every ELF under the
/// given paths against one profile, without installing anything. The same
/// fail-closed rule `install` and `build-chain` use, exposed on its own so a
/// tree built by another driver (a Termux `build-package.sh` tree, a `.deb`
/// payload) can be judged before it is published.
///
/// `--report` judges every file instead of stopping at the first refusal and
/// prints the facts each verdict was reached from. Gate G2 asks for the
/// alignment, interpreter, and runpath of every ELF in a tier, and a
/// fail-closed walk only ever names the first one that is wrong.
fn cmd_audit(_ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let paths = positionals(args);
    if paths.is_empty() {
        return Err("audit needs at least one file or directory".to_string());
    }
    let profile = match flag(args, "--profile") {
        Some(name) => {
            Target::parse(name).ok_or_else(|| format!("unknown --profile `{name}`"))?
        }
        None => {
            return Err("audit needs --profile NAME, the profile the ELFs must satisfy"
                .to_string())
        }
    };
    let mut files = Vec::new();
    for path in paths {
        collect_files(Path::new(path), &mut files)?;
    }
    files.sort();
    // The same rule `install` applies, but judged without installing: a
    // package whose bytes name the prefix they will land in passes here, so a
    // tree can be audited on the host before it is published or pushed.
    let install_prefix = flag(args, "--prefix").map(Path::new);
    let report = args.iter().any(|arg| arg == "--report");
    let mut audited = 0usize;
    let mut refused = 0usize;
    let mut skipped = 0usize;
    let mut rows = Vec::new();
    for path in &files {
        let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        if !bytes.starts_with(b"\x7fELF") {
            skipped += 1;
            continue;
        }
        let verdict = match install_prefix {
            Some(prefix) => elf_audit::check_auto_in(&bytes, profile, prefix),
            None => elf_audit::check_auto(&bytes, profile),
        };
        if !report {
            verdict.map_err(|e| format!("{}: {e}", path.display()))?;
            audited += 1;
            continue;
        }

        let mut row = serde_json::json!({
            "path": path.display().to_string(),
        });
        match elf_audit::audit(&bytes) {
            Ok(facts) => {
                row["role"] = serde_json::json!(match elf_audit::role_of(&facts) {
                    elf_audit::ElfRole::Executable => "executable",
                    elf_audit::ElfRole::SharedLibrary => "shared_library",
                });
                row["class"] = serde_json::json!(facts.class);
                row["e_type"] = serde_json::json!(facts.e_type);
                row["entry"] = serde_json::json!(facts.entry);
                row["interp"] = serde_json::json!(facts.interp);
                row["page_align"] = serde_json::json!(facts.page_align);
                row["rpath"] = serde_json::json!(facts.rpath);
                row["runpath"] = serde_json::json!(facts.runpath);
                row["prefix_mode"] = serde_json::json!(match facts.prefix_mode {
                    elf_audit::PrefixMode::Relocatable => "relocatable",
                    elf_audit::PrefixMode::Pinned => "pinned",
                });
            }
            Err(error) => {
                row["facts"] = serde_json::json!(error.to_string());
            }
        }
        match verdict {
            Ok(_) => {
                audited += 1;
                row["verdict"] = serde_json::json!("ok");
            }
            Err(error) => {
                refused += 1;
                row["verdict"] = serde_json::json!("refused");
                row["error"] = serde_json::json!(error.to_string());
            }
        }
        rows.push(row);
    }
    let mut out = serde_json::json!({
        "profile": profile.name(),
        "audited": audited,
        "skipped": skipped,
    });
    if report {
        out["refused"] = serde_json::json!(refused);
        out["files"] = serde_json::json!(rows);
    }
    Ok(out.to_string())
}

/// Every regular file under `path`, in a stable order. A symlink is followed
/// when it names a file: a package tree links its own binaries.
///
/// A *dangling* link is skipped rather than refused. Termux's packages ship
/// `share/doc/<pkg>/copyright -> ../../LICENSES/<id>.txt`, and the LICENSES
/// tree is not in the package, so a payload of a built tier is full of links
/// that name nothing; following them with `metadata` made `audit` fail on the
/// first one (`read …: No such file or directory`) and took the tier-0 job
/// down with it. A link that names nothing cannot be an ELF, so there is
/// nothing to judge.
fn collect_files(path: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let link_meta = std::fs::symlink_metadata(path)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let meta = if link_meta.file_type().is_symlink() {
        match std::fs::metadata(path) {
            Ok(meta) => meta,
            Err(_) => return Ok(()),
        }
    } else {
        link_meta
    };
    if meta.is_dir() {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(path)
            .map_err(|e| format!("{}: {e}", path.display()))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("{}: {e}", path.display()))?
            .into_iter()
            .map(|entry| entry.path())
            .collect();
        entries.sort();
        for entry in entries {
            collect_files(&entry, out)?;
        }
    } else if meta.is_file() {
        out.push(path.to_path_buf());
    }
    Ok(())
}

fn cmd_put(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let path = *positionals(args)
        .first()
        .ok_or_else(|| "put needs a file path".to_string())?;
    let name = flag(args, "--name").map(str::to_string).unwrap_or_else(|| {
        Path::new(path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "cell".to_string())
    });
    let version = flag(args, "--version").unwrap_or("0.0.0").to_string();
    let drv = match flag(args, "--drv") {
        Some(h) => Some(unhex(h).map_err(|e| e.to_string())?),
        None => None,
    };
    // Streamed, not `fs::read`: ingesting a 2 GiB cell must not need 2 GiB
    // of RAM (Sprint 6.4, §7.2 item 3). Chunk boundaries are identical to
    // the buffered path (see `ChunkStore::put_reader`).
    let file = std::fs::File::open(path).map_err(|e| format!("read {path}: {e}"))?;
    let store = open_store(ctx)?;
    let mut manifest = store
        .put_reader(&name, &version, std::io::BufReader::new(file), drv, None)
        .map_err(|e| e.to_string())?
        .0;
    if let Some(seed_hex) = flag(args, "--sign") {
        let seed_bytes = unhex(seed_hex).map_err(|e| format!("bad --sign seed: {e}"))?;
        let key = signing_key_from_seed(&seed_bytes);
        sign_manifest(&mut manifest, &key).map_err(|e| e.to_string())?;
        store.put_manifest(&manifest).map_err(|e| e.to_string())?;
    }
    let id = manifest.identity_digest();
    Ok(format!(
        "{}  {} {}  ({} bytes, {} chunks{} )",
        hex(&id),
        manifest.name,
        manifest.version,
        manifest.total_size,
        manifest.chunks.len(),
        if manifest.signature.is_some() {
            ", signed"
        } else {
            ""
        }
    ))
}

/// `pack <tree> --name N` — turn a tree built by another driver into the
/// canonical package archive `install` projects into an isolated slot.
///
/// The inventory is measured from the tree, so the archive describes exactly
/// the bytes it carries: every digest, every mode, and the `prefix_mode` the
/// content itself decides (`pinned` when it names an app-private root). A
/// tree that names the prefix it will be installed at is judged by
/// `install`'s prefix-aware audit, not refused for naming any prefix at all.
fn cmd_pack(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    use avm_exec::builder::{canonical_package, PkgMeta};

    let root = *positionals(args)
        .first()
        .ok_or_else(|| "pack needs a directory to package".to_string())?;
    let root_path = Path::new(root);
    if !root_path.is_dir() {
        return Err(format!("{root} is not a directory"));
    }
    let name = flag(args, "--name")
        .ok_or_else(|| "pack needs --name, the package's own name".to_string())?
        .to_string();
    let version = flag(args, "--version").unwrap_or("0.0.0").to_string();
    let meta = PkgMeta::measure(
        root_path,
        PkgMeta {
            schema: 1,
            upstream_pkg: name.clone(),
            upstream_ver: version.clone(),
            prefix_mode: String::new(),
            store_dirname: String::new(),
            dep_dirs: repeated(args, "--dep-dir")
                .into_iter()
                .map(str::to_string)
                .collect(),
            hooks: repeated(args, "--hook")
                .into_iter()
                .map(str::to_string)
                .collect(),
            copyright_relpath: flag(args, "--copyright").map(str::to_string),
            files: Vec::new(),
        },
    )
    .map_err(|e| e.to_string())?;
    let (archive, files, bytes) = canonical_package(root_path, &meta).map_err(|e| e.to_string())?;

    let store = open_store(ctx)?;
    let mut manifest = store
        .put_reader(
            &name,
            &version,
            std::io::BufReader::new(std::io::Cursor::new(archive)),
            None,
            None,
        )
        .map_err(|e| e.to_string())?
        .0;
    let pubkey = match flag(args, "--sign") {
        Some(seed_hex) => {
            let seed_bytes = unhex(seed_hex).map_err(|e| format!("bad --sign seed: {e}"))?;
            let key = signing_key_from_seed(&seed_bytes);
            sign_manifest(&mut manifest, &key).map_err(|e| e.to_string())?;
            store.put_manifest(&manifest).map_err(|e| e.to_string())?;
            Some(hex(&avm_manifest::verifying_key_bytes(&key)))
        }
        None => None,
    };
    let id = manifest.identity_digest();
    Ok(serde_json::json!({
        "identity": hex(&id),
        "name": manifest.name,
        "version": manifest.version,
        "store_dirname": meta.store_dirname,
        "prefix_mode": meta.prefix_mode,
        "files": files,
        "bytes": bytes,
        "pubkey": pubkey,
    })
    .to_string())
}

fn cmd_stat(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let id_hex = *positionals(args)
        .first()
        .ok_or_else(|| "stat needs a manifest hash".to_string())?;
    let id = unhex(id_hex).map_err(|e| e.to_string())?;
    let store = open_store(ctx)?;
    let m = store.get_manifest(&id).map_err(|e| e.to_string())?;
    Ok(m.to_json())
}

fn cmd_store_stats(ctx: &Ctx) -> Result<String, String> {
    let store = open_store(ctx)?;
    let s = store.stats().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "chunks": s.chunks,
        "packs": s.packs,
        "pack_bytes": s.pack_bytes,
        "manifests": s.manifests,
        "root": store.root().display().to_string(),
    })
    .to_string())
}

fn cmd_hot_stats(_ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let limit = match flag(args, "--hot-limit") {
        Some(v) => parse_size(v)?,
        None => hot_limit_from_env()?,
    };
    let hot_dir = hot_dir_from_env();
    // Scratch accounting: bytes sitting in the hot dir right now. Resident
    // cell mappings are per-process by design (the CLI hydrates and exits);
    // live residency belongs to the runtime integration of Sprint 3, and
    // this says so rather than inventing a number.
    let mut scratch_bytes = 0u64;
    let mut scratch_files = 0u64;
    if let Ok(rd) = std::fs::read_dir(&hot_dir) {
        for e in rd.flatten() {
            if let Ok(md) = e.metadata() {
                if md.is_file() {
                    scratch_bytes += md.len();
                    scratch_files += 1;
                }
            }
        }
    }
    Ok(serde_json::json!({
        "budget_bytes": limit,
        "hot_dir": hot_dir.display().to_string(),
        "scratch_files": scratch_files,
        "scratch_bytes": scratch_bytes,
        "note": "resident cell mappings are per-process; live hot-store \
                 residency is reported by the runtime (Sprint 3), not a CLI \
                 that hydrates and exits",
    })
    .to_string())
}

/// Incompressible bytes for the synthetic probe cell: splitmix64, so the
/// cold store takes the STORE codec path on a real payload shape instead of
/// timing LZ4 against zeros.
fn incompressible(len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(len + 8);
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    while out.len() < len {
        x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = x;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        out.extend_from_slice(&z.to_le_bytes());
    }
    out.truncate(len);
    out
}

/// The two hot-store latency rows of the plan's §3 acceptance table,
/// measured through the API the runtime actually uses. A named manifest is
/// measured in place; with no argument the probe builds an incompressible
/// `--size` cell (default 50 MiB) in a throwaway store, so it is runnable on
/// a fresh machine and never writes into the configured store.
fn cmd_hot_bench(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let acquire_n: u32 = match flag(args, "--acquire") {
        Some(v) => v
            .parse()
            .map_err(|_| format!("bad --acquire `{v}` (want a count)"))?,
        None => 100_000,
    };
    let fault_ins: usize = match flag(args, "--fault-ins") {
        Some(v) => v
            .parse()
            .map_err(|_| format!("bad --fault-ins `{v}` (want a count)"))?,
        None => 5,
    };
    if acquire_n == 0 || fault_ins == 0 {
        return Err("--acquire and --fault-ins must be at least 1".into());
    }
    let size = match flag(args, "--size") {
        Some(v) => parse_size(v)? as usize,
        None => 50 * 1024 * 1024,
    };

    // `scratch` keeps the throwaway store's directory alive for the whole
    // measurement; a named cell lives in the configured store instead.
    let _scratch;
    let (store, id, size, mode) = match args.first() {
        Some(id_hex) if !id_hex.starts_with('-') => {
            let id = unhex(id_hex).map_err(|e| e.to_string())?;
            let store = Arc::new(open_store(ctx)?);
            let manifest = store.get_manifest(&id).map_err(|e| e.to_string())?;
            (store, id, manifest.total_size as usize, "cell")
        }
        _ => {
            let dir = tempfile::tempdir().map_err(|e| format!("tempdir: {e}"))?;
            let store =
                Arc::new(ChunkStore::open(dir.path().join("store")).map_err(|e| e.to_string())?);
            let data = incompressible(size);
            let m = store
                .put_buffer("hot-bench", "1", &data, None)
                .map_err(|e| e.to_string())?;
            let id = m.identity_digest();
            _scratch = dir;
            (store, id, size, "synthetic")
        }
    };
    let capacity = (size as u64).saturating_mul(2).max(64 * 1024 * 1024);
    let hot = HotStore::new(store.clone(), capacity, hot_dir_from_env(), false)
        .map_err(|e| e.to_string())?;

    // Prime once: the timed acquire loop must hit the resident fast path.
    let primed = hot.acquire(&id).map_err(|e| e.to_string())?;
    if primed.len() != size {
        return Err(format!(
            "cell hydrated to {} bytes, manifest says {size}",
            primed.len()
        ));
    }
    drop(primed);
    let evictions_before = hot.stats().evictions;
    let t0 = Instant::now();
    for _ in 0..acquire_n {
        let map = hot.acquire(&id).map_err(|e| e.to_string())?;
        std::hint::black_box(&map);
    }
    let acquire_mean_ns = t0.elapsed().as_nanos() as f64 / f64::from(acquire_n);
    let acquire_evictions = hot.stats().evictions - evictions_before;

    // Fault-in: evict explicitly, then time the hydrate (cold pages stay
    // warm — the row measures hydration, not disk first-touch).
    let mut samples = Vec::with_capacity(fault_ins);
    for _ in 0..fault_ins {
        hot.release(&id);
        let t = Instant::now();
        let map = hot.acquire(&id).map_err(|e| e.to_string())?;
        samples.push(t.elapsed());
        if map.len() != size {
            return Err(format!(
                "fault-in hydrated {} bytes, manifest says {size}",
                map.len()
            ));
        }
    }
    samples.sort();
    let ms = |d: std::time::Duration| d.as_secs_f64() * 1e3;
    let median_ms = ms(samples[samples.len() / 2]);
    let fifty = size == 50 * 1024 * 1024;

    let report = serde_json::json!({
        "mode": mode,
        "manifest": hex(&id),
        "size_bytes": size,
        "acquire_n": acquire_n,
        "acquire_mean_ns": acquire_mean_ns,
        "acquire_evictions": acquire_evictions,
        "acquire_under_1us": acquire_mean_ns < 1_000.0,
        "fault_in_n": fault_ins,
        "fault_in_median_ms": median_ms,
        "fault_in_min_ms": ms(samples[0]),
        "fault_in_max_ms": ms(samples[samples.len() - 1]),
        "fault_in_row_applies": fifty,
        "fault_in_under_15ms": if fifty { Some(median_ms < 15.0) } else { None },
    });
    if args.iter().any(|a| a == "--require") {
        if let Some(why) = latency_regression(&report) {
            return Err(format!("{why}; report: {report}"));
        }
    }
    Ok(report.to_string())
}

/// The `--require` predicate: which §3 latency row regressed, if any. Split
/// out from the timing loop so the failure branch is testable without
/// needing a machine slow enough to miss a row.
fn latency_regression(report: &serde_json::Value) -> Option<String> {
    if report["acquire_under_1us"] != serde_json::json!(true) {
        return Some(format!(
            "hot-store acquire regressed: mean {} ns (row: < 1 µs)",
            report["acquire_mean_ns"]
        ));
    }
    if report["fault_in_row_applies"] == serde_json::json!(true)
        && report["fault_in_under_15ms"] != serde_json::json!(true)
    {
        return Some(format!(
            "50 MiB fault-in regressed: median {} ms (row: < 15 ms)",
            report["fault_in_median_ms"]
        ));
    }
    None
}

fn cmd_gc(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let store = open_store(ctx)?;
    if args.iter().any(|a| a == "--dry-run") {
        // Count live vs dead without touching a packfile: roots = manifests.
        let mut live: HashSet<[u8; 32]> = HashSet::new();
        let manifests = store.list_manifests().map_err(|e| e.to_string())?;
        for id in &manifests {
            let m = store.get_manifest(id).map_err(|e| e.to_string())?;
            for c in &m.chunks {
                live.insert(*c);
            }
        }
        let total = store.stats().map_err(|e| e.to_string())?.chunks;
        let dead = total.saturating_sub(live.len());
        return Ok(serde_json::json!({
            "dry_run": true,
            "roots": manifests.len(),
            "live_chunks": live.len(),
            "dead_chunks": dead,
            "note": "v1: every manifest is a root (--keep-roots is implicit)",
        })
        .to_string());
    }
    let report = store.gc().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "live_chunks": report.live_chunks,
        "dead_chunks": report.dead_chunks,
        "packs_before": report.packs_before,
        "packs_after": report.packs_after,
        "bytes_reclaimed": report.bytes_reclaimed,
    })
    .to_string())
}

fn load_plan(path: &str) -> Result<Plan, String> {
    #[derive(serde::Deserialize)]
    struct PlanFile {
        derivations: Vec<Derivation>,
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?;
    let file: PlanFile = serde_json::from_str(&text).map_err(|e| format!("parse {path}: {e}"))?;
    let mut plan = Plan::new();
    for d in file.derivations {
        plan.insert(d).map_err(|e| e.to_string())?;
    }
    Ok(plan)
}

fn cmd_drv_hash(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let _ = ctx; // store-independent: pure derivation hashing
    let path = args
        .first()
        .ok_or_else(|| "drv-hash needs <plan.json>".to_string())?;
    let target = args.get(1).map(|s| s.as_str());
    let plan = load_plan(path)?;
    let graph = plan.resolve(target).map_err(|e| e.to_string())?;
    let ids: std::collections::BTreeMap<&str, String> = graph
        .ids
        .iter()
        .map(|(k, v)| (k.as_str(), hex(v)))
        .collect();
    Ok(serde_json::json!({
        "target": target.and_then(|t| graph.ids.get(t)).map(|h| hex(h)),
        "resolved": ids,
        "order": graph.order,
    })
    .to_string())
}

fn cmd_eval(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let pos = positionals(args);
    let path = *pos
        .first()
        .ok_or_else(|| "eval needs <plan.json>".to_string())?;
    let target = pos.get(1).copied();
    let plan = load_plan(path)?;

    // L2 oracle: every manifest in the store that records a drv_hash.
    // L0 oracle: the (name -> drv_hash, closure) records the `build`
    // command writes; a format-1 manifest has no closure and can never
    // serve as an L0 hit. Every record is kept per name (Sprint 6.5): a
    // store with two versions of one package must still serve L0 for both.
    let mut closures: std::collections::HashMap<String, Vec<(DerivationId, DerivationId)>> =
        std::collections::HashMap::new();
    let presence: Option<Arc<dyn Presence>> = if let Ok(store) = open_store(ctx) {
        let mut ids = HashSet::new();
        if let Ok(list) = store.list_manifests() {
            for id in list {
                if let Ok(m) = store.get_manifest(&id) {
                    if let Some(d) = m.drv_hash {
                        ids.insert(d);
                    }
                    if let (Some(d), Some(c)) = (m.drv_hash, m.closure) {
                        closures.entry(m.name.clone()).or_default().push((d, c));
                    }
                }
            }
        }
        Some(Arc::new(StorePresence(ids)))
    } else {
        None
    };

    // L3 oracle (Sprint 6.1): ask the cache's *derivation index*, not its
    // manifests. A manifest is addressed by its identity digest, while a
    // plan resolves derivation hashes — the two are different keys, so the
    // old `HEAD /manifests/<drv_hash>` probe could never answer. One
    // batched lookup covers the whole plan on the shared runtime, and a
    // node whose derivation the cache knows is a hit.
    let remote: Option<Arc<dyn Presence>> = match flag(args, "--remote") {
        Some(url) => {
            let graph = plan.resolve(None).map_err(|e| e.to_string())?;
            let drvs: Vec<[u8; 32]> = graph.ids.values().copied().collect();
            let answers = if is_pack_locator(url, args) {
                let repo = pack_repo_from(args)?;
                block_on(repo.lookup_derivations(&drvs)).map_err(|e| e.to_string())?
            } else {
                let mut r = Remote::new(url);
                if let Some(tok) = flag(args, "--token") {
                    r = r.with_token(tok);
                }
                block_on(r.lookup_derivations(&drvs)).map_err(|e| e.to_string())?
            };
            let ids: HashSet<[u8; 32]> = answers
                .into_iter()
                .filter(|(_, manifest)| manifest.is_some())
                .map(|(drv, _)| drv)
                .collect();
            Some(Arc::new(StorePresence(ids)))
        }
        None => None,
    };

    // L0p oracle: a `plan.lock` pin (Sprint 6.5). Consulted before the
    // closure tier, and it answers without hashing anything.
    let lock: Option<Arc<PlanLock>> = match flag(args, "--lock") {
        Some(path) => Some(Arc::new(PlanLock::read(Path::new(path))?)),
        None => None,
    };
    let mut memo = MemoTable::with_remote(presence, remote)
        .with_closure_index(Arc::new(StoreClosures(closures)));
    if let Some(lock) = lock {
        memo = memo.with_pinned_index(lock);
    }
    let start = Instant::now();
    let report = memo.evaluate(&plan, target).map_err(|e| e.to_string())?;
    let dt = start.elapsed();
    Ok(serde_json::json!({
        "target": hex(&report.target_id),
        "resolved": report.resolved.len(),
        "order": report.order,
        "visited": report.visited,
        "session_hits": report.session_hits,
        "store_hits": report.store_hits,
        "remote_hits": report.remote_hits,
        "closure_hits": report.closure_hits,
        "lock_hits": report.lock_hits,
        "eval_us": dt.as_micros() as u64,
        "note": "closure_hits adopt a store build whose recorded input closure matches the plan; store_hits/remote_hits are id-keyed build skips (see PLAN_avm_pkg.md)",
    })
    .to_string())
}

// ── Sprint 3/4: `.avm` cell build ────────────────────────────────────

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "cell".to_string())
}

/// Run the Cranelift bridge helper (`cps2cell`, a separate process by
/// spec §6.2 workspace separation) to turn CPS binary IR into an AVCE
/// container, and return its bytes.
/// Resolve a path against the caller's cwd. Build tools run with the
/// *staging* directory as their cwd once a runner is in play (and the
/// runner's working directory is not the caller's), so every file the
/// compiler sees has to be named absolutely.
fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Spawn one build tool. With no policy the command runs exactly as it
/// always has (inherited environment, caller's cwd). Under a policy it
/// goes through `avm-exec`'s runner: Cedar authorizes first, then the
/// child runs in whichever namespaces the host actually grants, with a
/// scrubbed environment — `LD_LIBRARY_PATH` is the one thing carried
/// through, because the compiler's shared library sits outside its
/// loader's default search path.
fn run_tool(
    runner: Option<&Runner>,
    program: &Path,
    args: &[std::ffi::OsString],
    hint: &str,
) -> Result<std::process::Output, String> {
    match runner {
        None => {
            // A caller can write a tool and run it immediately (the CLI tests
            // build fake `austral`/`cps2cell` scripts this way). In a parallel
            // test process another thread may fork between the write and this
            // exec, and the child briefly holds the write fd, which makes the
            // exec fail with `ETXTBSY`. That is transient: retry instead of
            // reporting "text file busy" as a build failure.
            let mut attempts = 0;
            loop {
                match Command::new(program).args(args).output() {
                    Err(e)
                        if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 20 =>
                    {
                        attempts += 1;
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    other => {
                        return other.map_err(|e| {
                            format!("cannot run `{}` ({e}); {hint}", program.display())
                        });
                    }
                }
            }
        }
        Some(runner) => {
            let env: Vec<(String, String)> = std::env::var("LD_LIBRARY_PATH")
                .map(|v| vec![("LD_LIBRARY_PATH".to_string(), v)])
                .unwrap_or_default();
            let mut attempts = 0;
            loop {
                match runner.run_with_env("Execute", program, args, &[], &env) {
                    Err(avm_exec::RunnerError::Io(e))
                        if e.kind() == std::io::ErrorKind::ExecutableFileBusy && attempts < 20 =>
                    {
                        attempts += 1;
                        std::thread::sleep(std::time::Duration::from_millis(10));
                    }
                    Err(e) => {
                        return Err(match e {
                            // A refusal keeps its own `EPERM: …` text:
                            // wrapping it as "cannot run …" would bury the
                            // errno class.
                            avm_exec::RunnerError::Denied(_) => e.to_string(),
                            _ => format!("cannot run `{}` ({e}); {hint}", program.display()),
                        });
                    }
                    Ok(output) => return Ok(output),
                }
            }
        }
    }
}

fn cps_to_avce(input: &Path, helper: &Path, runner: Option<&Runner>) -> Result<Vec<u8>, String> {
    // A private temp file per invocation: concurrent builds in one process
    // must not share an output path, and the helper is free to overwrite
    // the empty file the tempfile creates.
    let out = tempfile::Builder::new()
        .prefix("avm-pkg-avce-")
        .suffix(".avce")
        .tempfile()
        .map_err(|e| format!("tempfile: {e}"))?;
    let out_path = out.path().to_path_buf();
    // `--allow-all` is for the capture compile only: `cps2cell` emits code
    // bytes and never executes a module, so a cell that calls a gated symbol
    // (a kernel/adapter call) can still be packaged. Execution grants stay
    // with the host that later loads the cell and checks its policy.
    let status = run_tool(
        runner,
        helper,
        &[
            "--allow-all".into(),
            absolute(input).into(),
            out_path.clone().into_os_string(),
        ],
        "build the bridge (`make bridge`) or pass --cps2cell",
    )?
    .status;
    if !status.success() {
        return Err(format!(
            "cps2cell `{}` failed on {} ({status})",
            helper.display(),
            input.display()
        ));
    }
    let bytes =
        std::fs::read(&out_path).map_err(|e| format!("read {}: {e}", out_path.display()))?;
    drop(out);
    Ok(bytes)
}

// ── Sprint 3: cell loader (a cell's own calls) ──────────────────────

/// `load <cell.avm> --policy <cedar.txt> [--base HEX] [--key HEX32]
/// [--provider CELL]… [--plan PLAN --for NAME --cells DIR] [--resolve SYM=HEX]…
/// [--exec PROG] [--cap-root DIR]… [--cap-rights RIGHTS]… [--cap-read HEX]
/// [--cap-write HEX] [--cap-list HEX] [--cap-stat HEX] [--cap-delete HEX]
/// [--cap-rename HEX] [--cap-net-dial HEX] [--cap-net-read HEX]
/// [--cap-net-write HEX] [--cap-net-shutdown HEX]
/// [--cap-net-unsupported HEX] [--cap-net-endpoint HOST:PORT]…
/// [--cap-net-range CIDR]… [--cap-net-timeout MS] [--cap-net-ca FILE]
/// [--cap-net-client-cert FILE] [--cap-net-client-key FILE]
/// [--cap-name TEXT]…` —
/// the load-time half of the capability row.
///
/// `--cap-read`/`--cap-write`/`--cap-list`/`--cap-stat`/`--cap-delete`/
/// `--cap-rename`/`--cap-net-dial`/`--cap-net-read`/`--cap-net-write`/
/// `--cap-net-shutdown`/`--cap-net-unsupported` are the import
/// resolvers for a cell object's capability verbs: each records
/// `au_cap_<verb>` at `HEX` in the runtime symbol table and forwards the same
/// option to the executor, so one option binds the cell's undefined import to
/// the host thunk that redeems a capability handle. `--cap-net-endpoint`,
/// `--cap-net-range`, `--cap-net-timeout`, `--cap-net-ca` and the mTLS
/// client identity `--cap-net-client-cert`/`--cap-net-client-key` describe the
/// executor's network policy and are forwarded to it; a CA or identity file
/// must be reachable inside the hermetic root (`--exec-bind`). `--cap-root` binds the
/// directory into the hermetic root and forwards it as the executor's root
/// (the entry receives its index); `--cap-rights` forwards the rights for the
/// matching `--cap-root` (default `read,list`); `--cap-name` forwards a
/// host-allocated name argument. All of them are meaningful only with `--exec`.
/// Giving `--cap-read` together with `--resolve au_cap_read=…` is refused: two
/// different addresses for one import is an ambiguity, not a preference.
///
/// Unlike `build`, there is no ungated mode: loading a cell *is* the moment
/// its calls become reachable, so a missing policy is a usage error rather
/// than an implicit allow.
/// `lock` — write `plan.lock`: for every derivation the plan resolves (or
/// just the `--for` subtree) record the id, the manifest that holds its
/// build, and the closure it came from. Evaluation with `--lock` then adopts
/// ids in O(1) without walking the plan (Sprint 6.5, §7.2 item 2).
fn cmd_lock(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let pos = positionals(args);
    let plan_path = *pos
        .first()
        .ok_or_else(|| "lock needs <plan.json>".to_string())?;
    let target = flag(args, "--for").or_else(|| pos.get(1).copied());
    let plan = load_plan(plan_path)?;
    let graph = plan.resolve(target).map_err(|e| e.to_string())?;
    let store = open_store(ctx)?;

    // Manifest lookup by the derivation id the plan resolved; more than one
    // is ambiguous and refused rather than picked by directory order.
    let mut by_drv: std::collections::HashMap<[u8; 32], Vec<(Digest, Option<Digest>)>> =
        std::collections::HashMap::new();
    for id in store.list_manifests().map_err(|e| e.to_string())? {
        let m = store.get_manifest(&id).map_err(|e| e.to_string())?;
        if let Some(d) = m.drv_hash {
            by_drv.entry(d).or_default().push((id, m.closure));
        }
    }

    let mut lock = PlanLock::new();
    let mut missing = Vec::new();
    for name in &graph.order {
        let Some(drv) = graph.ids.get(name) else {
            continue;
        };
        match by_drv.get(drv).map(Vec::as_slice) {
            None => missing.push(name.clone()),
            Some([(manifest, closure)]) => {
                lock.insert(name, drv, manifest, closure.as_ref());
            }
            Some(hits) => {
                return Err(format!(
                    "the store holds {} cells for derivation `{name}` ({}) — refusing an \
                     ambiguous lock entry",
                    hits.len(),
                    hex(drv)
                ))
            }
        }
    }
    let out = flag(args, "-o").unwrap_or("plan.lock");
    lock.write(Path::new(out))?;
    Ok(serde_json::json!({
        "lock": out,
        "target": target,
        "entries": lock.len(),
        "names": lock.names(),
        "missing": missing,
        "note": "a lock pins ids; regenerate it when inputs change (eval --lock trusts the pin)",
    })
    .to_string())
}

fn cmd_load(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let pos = positionals(args);
    let input = *pos
        .first()
        .ok_or_else(|| "load needs a `.avm` cell".to_string())?;
    if pos.len() > 1 {
        return Err(format!("load takes one cell, got {}", pos.len()));
    }
    let policy_path = flag(args, "--policy").ok_or_else(|| {
        "load needs --policy <cedar.txt>: a cell's calls are judged against a policy set, \
         and there is no default grant"
            .to_string()
    })?;
    let policy =
        std::fs::read_to_string(policy_path).map_err(|e| format!("read {policy_path}: {e}"))?;

    let base = match flag(args, "--base") {
        Some(h) => u64::from_str_radix(h.trim_start_matches("0x"), 16)
            .map_err(|e| format!("bad --base {h:?}: {e}"))?,
        None => 0,
    };

    // The runtime symbol table (`--resolve uk_version=0x7f…`), repeated. It
    // is what a JIT loader hands the linker: addresses, not names.
    let mut externs: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    // Each capability verb is one import the executor installs a thunk for.
    // `--cap-<verb> HEX` both resolves the import in the link and forwards the
    // same address to the executor; `--resolve au_cap_<verb>=…` is the other
    // spelling, and giving both is refused below.
    const CAP_VERBS: [(&str, &str); 11] = [
        ("--cap-read", "au_cap_read"),
        ("--cap-write", "au_cap_write"),
        ("--cap-list", "au_cap_list"),
        ("--cap-stat", "au_cap_stat"),
        ("--cap-delete", "au_cap_delete"),
        ("--cap-rename", "au_cap_rename"),
        ("--cap-net-dial", "au_cap_net_dial"),
        ("--cap-net-read", "au_cap_net_read"),
        ("--cap-net-write", "au_cap_net_write"),
        ("--cap-net-shutdown", "au_cap_net_shutdown"),
        ("--cap-net-unsupported", "au_cap_net_unsupported"),
    ];
    let mut cap_addrs: std::collections::BTreeMap<&'static str, u64> =
        std::collections::BTreeMap::new();
    for (flag, symbol) in CAP_VERBS {
        if let Some(raw) = top_level(args, flag).into_iter().next() {
            let addr = u64::from_str_radix(raw.trim_start_matches("0x"), 16)
                .map_err(|e| format!("bad {flag} address {raw:?}: {e}"))?;
            cap_addrs.insert(flag, addr);
            externs.insert(symbol.to_string(), addr);
        }
    }
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--resolve" {
            let spec = args.get(i + 1).ok_or_else(|| {
                "--resolve needs SYM=HEX (e.g. uk_version=0x7f00_0000)".to_string()
            })?;
            let (sym, addr) = spec
                .split_once('=')
                .ok_or_else(|| format!("--resolve {spec:?} is not SYM=HEX"))?;
            let addr = u64::from_str_radix(addr.trim_start_matches("0x"), 16)
                .map_err(|e| format!("bad --resolve address in {spec:?}: {e}"))?;
            if sym.is_empty() {
                return Err(format!("--resolve {spec:?} names no symbol"));
            }
            if let Some((flag, _)) = CAP_VERBS.iter().find(|(_, s)| *s == sym) {
                if cap_addrs.contains_key(flag) {
                    return Err(format!(
                        "{flag} and --resolve {sym}=… both name the capability \
                         import; give one address"
                    ));
                }
            }
            externs.insert(sym.to_string(), addr);
            i += 2;
        } else {
            i += 1;
        }
    }

    // Provider cells: their exported symbols resolve the owner's imports, and
    // their own text is relocated against the same table. Bases are assigned
    // deterministically so the executor can map each image at the address it
    // was linked for: one 16 MiB slot per provider above the owner.
    //
    // Explicit `--provider` cells come first (their order fixes their bases),
    // then the plan closure: `--plan … --for NAME` adds every derivation NAME
    // depends on, dependency-first. Those are looked up in the **store by the
    // derivation id the plan resolved** — a cell's manifest records the id it
    // was built for, so the id is the key and there is no filename to
    // substitute. An explicit cell whose file stem names the same derivation
    // wins, so the caller can override one provider without dropping the rest.
    const PROVIDER_STRIDE: u64 = 0x0100_0000;
    enum Source {
        File(String),
        Store { name: String, drv: [u8; 32] },
    }
    let mut sources: Vec<Source> = Vec::new();
    // `--for` names the derivation the positional cell is: the plan resolved
    // an id for it, and a cell that records a different one is not that
    // derivation, so it is refused instead of being linked under the name.
    let mut expected_owner: Option<(&str, [u8; 32])> = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--provider" {
            let p = args
                .get(i + 1)
                .ok_or_else(|| "--provider needs a `.avm` cell path".to_string())?;
            let known = sources
                .iter()
                .any(|s| matches!(s, Source::File(q) if q == p));
            if !known {
                sources.push(Source::File(p.clone()));
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    match (flag(args, "--plan"), flag(args, "--for")) {
        (None, None) => {}
        (Some(plan_path), Some(target)) => {
            let plan = load_plan(plan_path)?;
            let graph = plan.resolve(Some(target)).map_err(|e| e.to_string())?;
            expected_owner = graph.ids.get(target).map(|id| (target, *id));
            for name in &graph.order {
                // The owner is the cell being loaded, not one of its providers.
                if name == target {
                    continue;
                }
                let supplied = sources.iter().any(|s| {
                    matches!(s, Source::File(p)
                        if Path::new(p).file_stem().and_then(|s| s.to_str()) == Some(name.as_str()))
                });
                if supplied {
                    continue;
                }
                let drv = *graph
                    .ids
                    .get(name)
                    .ok_or_else(|| format!("the plan resolved no id for dependency `{name}`"))?;
                sources.push(Source::Store {
                    name: name.clone(),
                    drv,
                });
            }
        }
        _ => {
            return Err(
                "--plan and --for go together: the plan names the closure and --for its root \
                 (provider cells are then found in the store by derivation id)"
                    .to_string(),
            )
        }
    }

    // A provider contributes executable text, so its layout is not enough:
    // every provider is checked against its builder's ML-DSA-65 public key
    // (`--key`), and so is the owner when a key is supplied. A provider with
    // no key is refused rather than trusted by structure alone.
    let key: Option<Vec<u8>> = match flag(args, "--key") {
        Some(h) => {
            let raw = unhex_bytes(h).map_err(|e| format!("bad --key: {e}"))?;
            if raw.len() != avm_exec::cell_builder::ML_DSA_65_VERIFYING_KEY_LEN {
                return Err(format!(
                    "--key must be a hex-encoded ML-DSA-65 verifying key ({} bytes, {} hex chars), got {}",
                    avm_exec::cell_builder::ML_DSA_65_VERIFYING_KEY_LEN,
                    avm_exec::cell_builder::ML_DSA_65_VERIFYING_KEY_LEN * 2,
                    raw.len()
                ));
            }
            Some(raw)
        }
        None => None,
    };
    if !sources.is_empty() && key.is_none() {
        return Err(
            "providers need --key <ml-dsa-65-pubkey-hex>: a provider contributes \
             executable text, so it is signature-checked, never trusted by layout alone"
                .to_string(),
        );
    }
    // Sprint 6.3: `load` honours the same signer policy as `get`/`pull`,
    // single-cell case included — the owner is no longer unverified just
    // because no provider was passed.
    let trust = trust_from(args)?;
    if trust.require && key.is_none() && trust.signers.is_empty() {
        return Err(
            "--require-signatures needs --key or --allow-signer on `load`: there is no \
             key to check the cell against"
                .to_string(),
        );
    }

    let mut providers: Vec<(Vec<u8>, u64)> = Vec::with_capacity(sources.len());
    let mut provider_labels: Vec<String> = Vec::with_capacity(sources.len());
    for (n, src) in sources.iter().enumerate() {
        let (bytes, label) = match src {
            Source::File(path) => {
                let bytes = std::fs::read(path).map_err(|e| format!("read {path}: {e}"))?;
                (bytes, path.clone())
            }
            Source::Store { name, drv } => {
                let bytes = store_cell_by_derivation(ctx, name, drv)?;
                (bytes, format!("store:{name}"))
            }
        };
        if key.is_some() || !trust.signers.is_empty() {
            let view =
                avm_exec::CellView::parse(&bytes).map_err(|e| format!("provider {label}: {e}"))?;
            if let Some(k) = &key {
                view.verify_signature(k)
                    .map_err(|e| format!("provider {label}: {e}"))?;
            }
            if !trust.signers.is_empty() {
                view.verify_signature_any(&trust.signers)
                    .map_err(|e| format!("provider {label}: {e}"))?;
            }
        }
        let pbase = base
            .checked_add((n as u64 + 1).saturating_mul(PROVIDER_STRIDE))
            .ok_or_else(|| format!("provider base for {label} overflows"))?;
        providers.push((bytes, pbase));
        provider_labels.push(label);
    }

    let bytes = std::fs::read(input).map_err(|e| format!("read {input}: {e}"))?;
    if key.is_some() || !trust.signers.is_empty() {
        let view = avm_exec::CellView::parse(&bytes).map_err(|e| format!("{input}: {e}"))?;
        if let Some(k) = &key {
            view.verify_signature(k)
                .map_err(|e| format!("{input}: {e}"))?;
        }
        if !trust.signers.is_empty() {
            view.verify_signature_any(&trust.signers)
                .map_err(|e| format!("{input}: {e}"))?;
        }
    }
    if let Some((name, want)) = expected_owner {
        let view = avm_exec::CellView::parse(&bytes).map_err(|e| format!("{input}: {e}"))?;
        if view.drv_hash != want {
            return Err(format!(
                "{input} records derivation {} but the plan's `{name}` resolves {} — \
                 refusing to load a different derivation under that name",
                hex(&view.drv_hash),
                hex(&want)
            ));
        }
    }
    let refs: Vec<(&[u8], u64)> = providers
        .iter()
        .map(|(b, base)| (b.as_slice(), *base))
        .collect();
    let loaded =
        avm_exec::load_with(&bytes, &refs, &policy, base, &externs).map_err(|e| e.to_string())?;
    let drv = hex(&loaded.drv_hash);
    let exec = flag(args, "--exec");
    if exec.is_none()
        && (!cap_addrs.is_empty()
            || !top_level(args, "--cap-root").is_empty()
            || !top_level(args, "--cap-rights").is_empty()
            || !top_level(args, "--cap-name").is_empty()
            || !top_level(args, "--cap-net-endpoint").is_empty()
            || !top_level(args, "--cap-net-range").is_empty()
            || flag(args, "--cap-net-timeout").is_some()
            || flag(args, "--cap-net-ca").is_some()
            || flag(args, "--cap-net-client-cert").is_some()
            || flag(args, "--cap-net-client-key").is_some())
    {
        return Err(
            "--cap-root/--cap-rights/--cap-read/--cap-write/--cap-list/--cap-stat/--cap-delete/\
             --cap-rename/--cap-net-dial/--cap-net-read/--cap-net-write/--cap-net-shutdown/\
             --cap-net-unsupported/--cap-net-endpoint/--cap-net-range/--cap-net-timeout/\
             --cap-net-ca/--cap-net-client-cert/--cap-net-client-key/--cap-name \
             need --exec: they describe host calls the executor installs"
                .to_string(),
        );
    }
    let mut report = serde_json::json!({
        "cell": input,
        "drv_hash": drv,
        "base": format!("{:#x}", loaded.base),
        "calls": loaded.calls,
        "symbols": loaded.image.symbols.len(),
        "text_bytes": loaded.image.text.len(),
        "providers": provider_labels
            .iter()
            .zip(loaded.providers.iter())
            .map(|(p, loaded)| {
                // Each provider's origin and recorded derivation, the imports
                // it declares, the calls the gate judged, and the address each
                // call resolved to in the shared table (null when the cell
                // declares a call but no reloc/definition put it there — the
                // import is still gated).
                serde_json::json!({
                    "path": p,
                    "source": if p.starts_with("store:") { "store" } else { "file" },
                    "derivation": hex(&loaded.drv_hash),
                    "base": format!("{:#x}", loaded.base),
                    "imports": loaded.imports,
                    "calls": loaded.calls,
                    "resolved": loaded
                        .calls
                        .iter()
                        .map(|s| serde_json::json!({
                            "symbol": s,
                            "address": loaded.image.symbols.get(s).map(|a| format!("{a:#x}")),
                        }))
                        .collect::<Vec<_>>(),
                })
            })
            .collect::<Vec<_>>(),
        "spawned": exec.is_some(),
    });

    if let Some(prog) = exec {
        // The runner stages the image and runs with the staging dir as cwd,
        // so the executor is named absolutely for the same reason the
        // gated build's tools are. `--exec-arg` is forwarded verbatim after
        // `--image`; `--exec-bind` makes a named host directory visible in
        // the hermetic root without staging a copy of it.
        let mut exec_args: Vec<std::ffi::OsString> = repeated(args, "--exec-arg")
            .into_iter()
            .map(Into::into)
            .collect();
        let mut exec_binds: Vec<std::path::PathBuf> = repeated(args, "--exec-bind")
            .into_iter()
            .map(std::path::PathBuf::from)
            .collect();
        // A capability root is both a bind (the executor must see the path
        // inside its hermetic root) and an executor argument (the host opens
        // it once and the entry receives the index). `--cap-read` forwards the
        // same address the import was resolved to above; `--cap-name` passes a
        // host-allocated (pointer, length) pair.
        for root in top_level(args, "--cap-root") {
            exec_args.push("--cap-root".into());
            exec_args.push(root.into());
            exec_binds.push(std::path::PathBuf::from(root));
        }
        for rights in top_level(args, "--cap-rights") {
            exec_args.push("--cap-rights".into());
            exec_args.push(rights.into());
        }
        for (flag, _) in CAP_VERBS {
            if let Some(addr) = cap_addrs.get(flag) {
                exec_args.push((*flag).into());
                exec_args.push(format!("{addr:#x}").into());
            }
        }
        for endpoint in top_level(args, "--cap-net-endpoint") {
            exec_args.push("--cap-net-endpoint".into());
            exec_args.push(endpoint.into());
        }
        for range in top_level(args, "--cap-net-range") {
            exec_args.push("--cap-net-range".into());
            exec_args.push(range.into());
        }
        for extra in [
            "--cap-net-timeout",
            "--cap-net-ca",
            "--cap-net-client-cert",
            "--cap-net-client-key",
        ] {
            if let Some(value) = flag(args, extra) {
                exec_args.push(extra.into());
                exec_args.push(value.into());
            }
        }
        for name in top_level(args, "--cap-name") {
            exec_args.push("--cap-name".into());
            exec_args.push(name.into());
        }
        let out = avm_exec::run_image(
            &absolute(Path::new(prog)),
            &policy,
            &loaded,
            &exec_args,
            &exec_binds,
        )
        .map_err(|e| e.to_string())?;
        let obj = report.as_object_mut().expect("report is an object");
        obj.insert("exit".into(), serde_json::json!(out.status.code()));
        obj.insert(
            "stdout".into(),
            serde_json::json!(String::from_utf8_lossy(&out.stdout)),
        );
        obj.insert(
            "stderr".into(),
            serde_json::json!(String::from_utf8_lossy(&out.stderr)),
        );
        if !out.status.success() {
            // The executor's own stderr is the only account of why a spawned
            // run failed; dropping it leaves a bare status to diagnose.
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stderr = stderr.trim();
            return Err(if stderr.is_empty() {
                format!("executor `{prog}` failed ({})", out.status)
            } else {
                format!("executor `{prog}` failed ({}): {stderr}", out.status)
            });
        }
    }

    Ok(report.to_string())
}

fn cmd_build(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let pos = positionals(args);
    let input = *pos
        .first()
        .ok_or_else(|| "build needs a source (.aum, .aui,.aum, .cps, or .avce)".to_string())?;
    let input_path = Path::new(input);
    let name = flag(args, "--name")
        .map(str::to_string)
        .unwrap_or_else(|| file_stem(input_path));
    let version = flag(args, "--version").unwrap_or("0.0.0").to_string();
    let seed_hex = flag(args, "--sign").ok_or_else(|| {
        "build needs --sign <seed-hex32>: a cell carries a mandatory Ed25519 signature".to_string()
    })?;
    let seed = unhex(seed_hex).map_err(|e| format!("bad --sign: {e}"))?;
    let no_totality = args.iter().any(|a| a == "--no-totality");

    let caps: serde_json::Value = match flag(args, "--caps") {
        Some(p) => {
            let text = std::fs::read_to_string(p).map_err(|e| format!("read {p}: {e}"))?;
            serde_json::from_str(&text).map_err(|e| format!("parse caps {p}: {e}"))?
        }
        None => serde_json::json!([]),
    };
    if !(caps.is_array() || caps.is_object()) {
        return Err("capability table must serialize to a JSON array or object".into());
    }

    // The live capability gate (spec §3.1's runtime half). With a policy
    // named, the build's own capability table is judged by Cedar *before*
    // any tool is spawned, and the tools then run through `avm-exec`'s
    // runner — so the refusal is the same `EPERM` class the OS raises, and
    // it happens while no builder process exists. Without a policy nothing
    // is declared and no gate applies; that is stated in PLAN_avm_pkg.md,
    // never assumed.
    let runner = match flag(args, "--policy") {
        Some(p) => {
            let text = std::fs::read_to_string(p).map_err(|e| format!("read {p}: {e}"))?;
            let sandbox =
                avm_exec::Sandbox::new(caps.clone(), &text).map_err(|e| format!("cedar: {e}"))?;
            let runner = Runner::new(sandbox);
            // "No capability ⇒ no phase": refuse before reading a source
            // or spawning anything.
            runner.authorize("Execute").map_err(|e| e.to_string())?;
            Some(runner)
        }
        None => None,
    };

    // Produce the AVCE container. An Austral source goes through the
    // compiler (`--use-cps-jit --emit-cps --emit-derivations`, and the
    // totality pass unless disabled), which is also where the plan comes
    // from; `.cps` is the compiler's IR and `.avce` the bridge container.
    let helper = cps_helper(args);
    let (avce_bytes, emitted_plan, totality) = if input.ends_with(".avce") {
        if pos.len() > 1 {
            return Err(format!("build takes one .avce file, got {}", pos.len()));
        }
        (
            std::fs::read(input_path).map_err(|e| format!("read {input}: {e}"))?,
            None,
            None,
        )
    } else if input.ends_with(".cps") {
        if pos.len() > 1 {
            return Err(format!("build takes one .cps file, got {}", pos.len()));
        }
        (
            cps_to_avce(input_path, &helper, runner.as_ref())?,
            None,
            None,
        )
    } else {
        let austral = flag(args, "--austral")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("AVM_AUSTRAL").map(PathBuf::from))
            .unwrap_or_else(|| PathBuf::from("austral"));
        let (avce, plan) = compile_austral(&pos, &austral, &helper, !no_totality, runner.as_ref())?;
        (
            avce,
            plan,
            Some(if no_totality { "unproven" } else { "proven" }),
        )
    };

    // Derivation identity: explicit, or recomputed from a plan (the same
    // Merkle calculus `drv-hash` prints), never fabricated. A plan also
    // supplies the freshness-carrying input closure, which is what a later
    // warm evaluation uses to adopt this build under its name.
    let explicit_plan: Option<Plan> = match flag(args, "--plan") {
        Some(p) => Some(load_plan(p)?),
        None => None,
    };
    let target = flag(args, "--for").unwrap_or(&name).to_string();
    let plan_for_identity: Option<Plan> = match explicit_plan {
        Some(p) => Some(p),
        // An emitted plan only applies when it actually describes the
        // derivation being built; a module with no `Derivation` constants
        // must not turn `--drv` into an error.
        None => match emitted_plan {
            Some(p) if p.get(&target).is_some() => Some(p),
            Some(p) if flag(args, "--drv").is_none() => {
                return Err(format!(
                    "the compiled plan has no derivation `{target}` (available: {}); \
                     pass --for <name> or --drv <hex32>",
                    p.all_names().join(", ")
                ))
            }
            _ => None,
        },
    };
    let plan_id = match &plan_for_identity {
        Some(plan) => {
            let graph = plan.resolve(Some(&target)).map_err(|e| e.to_string())?;
            Some(
                *graph
                    .ids
                    .get(&target)
                    .ok_or_else(|| format!("plan has no derivation `{target}`"))?,
            )
        }
        None => None,
    };
    let drv = match flag(args, "--drv") {
        Some(h) => {
            let explicit = unhex(h).map_err(|e| format!("bad --drv: {e}"))?;
            if let Some(resolved) = plan_id {
                if resolved != explicit {
                    return Err(format!(
                        "--drv {} disagrees with the plan's `{target}` ({}) — refusing \
                         to record a closure for a different derivation",
                        hex(&explicit),
                        hex(&resolved)
                    ));
                }
            }
            explicit
        }
        None => plan_id.ok_or_else(|| {
            format!(
                "build needs --drv <hex32> or a plan with derivation `{target}` \
                 (--plan … --for <name>, or an Austral module that declares one)"
            )
        })?,
    };
    let closure = match &plan_for_identity {
        Some(plan) => Some(plan.closure_digest(&target).map_err(|e| e.to_string())?),
        None => None,
    };

    let doc = parse_avce(&avce_bytes).map_err(|e| e.to_string())?;
    let cell = build_cell(&BuildCell {
        drv_hash: drv,
        capability_table: &caps,
        avce: &doc,
        signing_seed: &seed,
    })
    .map_err(|e| e.to_string())?;

    let store = open_store(ctx)?;
    let mut manifest = store
        .put_buffer_with_closure(&name, &version, &cell, Some(drv), closure)
        .map_err(|e| e.to_string())?;
    let signing = signing_key_from_seed(&seed);
    sign_manifest(&mut manifest, &signing).map_err(|e| e.to_string())?;
    let id = store.put_manifest(&manifest).map_err(|e| e.to_string())?;

    let wrote = match flag(args, "-o") {
        Some(out) => {
            std::fs::write(out, &cell).map_err(|e| format!("write {out}: {e}"))?;
            Some(out.to_string())
        }
        None => None,
    };
    let relocs: usize = doc.functions.iter().map(|f| f.relocs.len()).sum();
    Ok(serde_json::json!({
        "identity": hex(&id),
        "drv_hash": hex(&drv),
        "closure": closure.map(|c| hex(&c)),
        "name": name,
        "version": version,
        "sources": pos,
        "totality": totality,
        "cell_bytes": cell.len(),
        "pubkey": hex(&avm_cas::crypto::verifying_key_bytes(&signing)),
        "arch": doc.arch,
        "functions": doc.functions.len(),
        "imports": doc.imports.len(),
        "relocations": relocs,
        "wrote": wrote,
    })
    .to_string())
}

/// `stdenv.build`: the one command that runs a derivation's stage script.
/// The derivation record comes from a plan JSON; its sources are read from
/// the store by content address. The output is a canonical tar of `$out`,
/// addressed by BLAKE3 and stored as a new manifest. Without `--policy` the
/// Cedar gate is permissive, matching `build`'s documented stance; the
/// namespace tier still applies as the host grants it.
fn cmd_build_derivation(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let pos = positionals(args);
    let plan_path = *pos
        .first()
        .ok_or_else(|| "build-derivation needs a plan JSON".to_string())?;
    let name = flag(args, "--name")
        .ok_or_else(|| "build-derivation needs --name <derivation>".to_string())?;
    let script_path = flag(args, "--script")
        .ok_or_else(|| "build-derivation needs --script <file>".to_string())?;
    let text = std::fs::read_to_string(plan_path).map_err(|e| format!("read {plan_path}: {e}"))?;
    let plan: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("parse {plan_path}: {e}"))?;
    let derivations = plan
        .get("derivations")
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("{plan_path} has no `derivations` array"))?;
    let derivation = derivations
        .iter()
        .find(|d| d.get("name").and_then(|n| n.as_str()) == Some(name))
        .ok_or_else(|| format!("{plan_path} has no derivation `{name}`"))?;
    let script =
        std::fs::read_to_string(script_path).map_err(|e| format!("read {script_path}: {e}"))?;
    let spec = avm_exec::BuildSpec::from_json(derivation, script).map_err(|e| e.to_string())?;

    let policy = match flag(args, "--policy") {
        Some(path) => std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?,
        None => "permit(principal, action, resource);".to_string(),
    };
    let sandbox = avm_exec::Sandbox::new(serde_json::json!([]), &policy)
        .map_err(|e| format!("cedar: {e}"))?;
    let hermetic = args.iter().any(|a| a == "--hermetic");
    let runner = Runner::new(sandbox).hermetic(hermetic);
    let store = open_store(ctx)?;
    let work = absolute_work(flag(args, "--work").unwrap_or("target/avm-build"))?;
    let mut builder = avm_exec::Builder::new(&runner, &store, work);
    let tool_paths: Vec<PathBuf> = args
        .iter()
        .enumerate()
        .filter(|(_, a)| a.as_str() == "--tool-path")
        .filter_map(|(i, _)| args.get(i + 1))
        .map(PathBuf::from)
        .collect();
    let sysroot = flag(args, "--sysroot").map(PathBuf::from);
    if sysroot.is_some() || !tool_paths.is_empty() {
        builder = builder.with_host_toolchain(avm_exec::HostToolchain {
            sysroot,
            path: tool_paths,
            binds: Vec::new(),
        });
    }
    let outcome = builder.build(&spec).map_err(|e| e.to_string())?;
    let report = serde_json::json!({
        "derivation": name,
        "version": spec.version,
        "builder_symbol": spec.builder_symbol,
        "sources": spec.sources.len(),
        "tree_digest": outcome.tree_digest,
        "stored_digest": outcome.stored_digest,
        "files": outcome.files,
        "bytes": outcome.bytes,
        "status": if outcome.succeeded() {
            "success".to_string()
        } else {
            format!("{}", outcome.status)
        },
        "hermetic": runner.hermetic_active(),
    })
    .to_string();
    if outcome.succeeded() {
        Ok(report)
    } else {
        Err(format!(
            "build of `{name}` failed ({})\n{report}\nstderr:\n{}",
            outcome.status, outcome.stderr
        ))
    }
}

/// One stage's outcome. A built stage keeps the [`avm_exec::BuildOutcome`]
/// alive because its output tree lives in the outcome's work directory; a
/// cached stage's tree was materialized under the chain's work directory and
/// outlives the stage on its own.
enum StageResult {
    Built(avm_exec::BuildOutcome),
    Cached {
        manifest: String,
        out_dir: PathBuf,
        tree_digest: String,
        files: usize,
        bytes: u64,
    },
}

impl StageResult {
    fn stored_digest(&self) -> Option<&str> {
        match self {
            StageResult::Built(outcome) => outcome.stored_digest.as_deref(),
            StageResult::Cached { manifest, .. } => Some(manifest),
        }
    }

    fn out_dir(&self) -> &Path {
        match self {
            StageResult::Built(outcome) => &outcome.out_dir,
            StageResult::Cached { out_dir, .. } => out_dir,
        }
    }

    fn succeeded(&self) -> bool {
        match self {
            StageResult::Built(outcome) => outcome.succeeded(),
            StageResult::Cached { .. } => true,
        }
    }

    fn tree_digest(&self) -> &str {
        match self {
            StageResult::Built(outcome) => &outcome.tree_digest,
            StageResult::Cached { tree_digest, .. } => tree_digest,
        }
    }

    fn files(&self) -> usize {
        match self {
            StageResult::Built(outcome) => outcome.files,
            StageResult::Cached { files, .. } => *files,
        }
    }

    fn bytes(&self) -> u64 {
        match self {
            StageResult::Built(outcome) => outcome.bytes,
            StageResult::Cached { bytes, .. } => *bytes,
        }
    }

    fn cached(&self) -> bool {
        matches!(self, StageResult::Cached { .. })
    }

    fn stdout_tail(&self) -> String {
        match self {
            StageResult::Built(outcome) => {
                let chars: Vec<char> = outcome.stdout.chars().rev().take(1500).collect();
                chars.into_iter().rev().collect()
            }
            StageResult::Cached { manifest, .. } => format!(
                "cached: output manifest {manifest} is already in the store; \
                 the stage script did not run"
            ),
        }
    }

    fn status(&self) -> String {
        match self {
            StageResult::Built(outcome) if outcome.succeeded() => "success".to_string(),
            StageResult::Built(outcome) => format!("{}", outcome.status),
            StageResult::Cached { .. } => "success".to_string(),
        }
    }

    fn stderr(&self) -> &str {
        match self {
            StageResult::Built(outcome) => &outcome.stderr,
            StageResult::Cached { .. } => "",
        }
    }
}

/// Regular files and their total bytes under `root`, matching how a build
/// counts its output tree (directories and symlinks are entries, not files).
fn tree_size(root: &Path) -> Result<(usize, u64), String> {
    fn walk(dir: &Path, files: &mut usize, bytes: &mut u64) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| format!("read {}: {e}", dir.display()))? {
            let entry = entry.map_err(|e| format!("read {}: {e}", dir.display()))?;
            let kind = entry
                .file_type()
                .map_err(|e| format!("stat {}: {e}", entry.path().display()))?;
            if kind.is_dir() {
                walk(&entry.path(), files, bytes)?;
            } else if kind.is_file() {
                *files += 1;
                *bytes += entry
                    .metadata()
                    .map_err(|e| format!("stat {}: {e}", entry.path().display()))?
                    .len();
            }
        }
        Ok(())
    }
    let mut files = 0;
    let mut bytes = 0;
    walk(root, &mut files, &mut bytes)?;
    Ok((files, bytes))
}

/// The build root as an absolute, existing path. A relative `--work` is
/// composed into paths *inside* the hermetic root, where it resolves against
/// the pivot root and names nothing (measured: `--work target/x` reached
/// `mount` as `<tmpdir>target/x`). The root is also part of the derivation
/// hash, so the caller's spelling must not decide a stage's identity.
fn absolute_work(path: &str) -> Result<PathBuf, String> {
    let work = PathBuf::from(path);
    std::fs::create_dir_all(&work).map_err(|e| format!("create {}: {e}", work.display()))?;
    std::fs::canonicalize(&work).map_err(|e| format!("resolve {}: {e}", work.display()))
}

/// Digest of the stage-support files in `--scripts`: every regular file that
/// is not a stage script (`<name>.sh`). A stage script calls these through
/// `$AVM_STAGE_DIR` (`complex-census`, `libm-conformance`, `va-abi-test`),
/// copies them into the build tree (`tcc-va.h`) or applies them
/// (`tcc-static-plt.patch`), so they are inputs of every stage that can reach
/// them. Folding them into each derivation's hash is what keeps a cached
/// output from outliving a stricter helper: otherwise editing a check would
/// leave a stored "success" for a build that check never ran on.
/// Clone one recipe's `git+` source at the branch the plan names, flatten the
/// checkout (and its submodules) into a deterministic tar archive with one top
/// directory, then ingest it so the stage reads it by content address.
fn hydrate_git_source(
    store: &avm_cas::ChunkStore,
    name: &str,
    version: &str,
    url: &str,
    branch: &str,
) -> Result<String, String> {
    let repo = url.strip_prefix("git+").unwrap_or(url);
    let temp = tempfile::Builder::new()
        .prefix("avm-git-source-")
        .tempdir()
        .map_err(|e| format!("source {url}: {e}"))?;
    let checkout = temp.path().join("source");
    let clone = Command::new("git")
        .args(["clone", "--depth", "1", "--branch", branch, "--", repo])
        .arg(&checkout)
        .output()
        .map_err(|e| format!("source {url}: git clone: {e}"))?;
    if !clone.status.success() {
        return Err(format!(
            "source {url}: git clone of branch `{branch}` failed: {}",
            String::from_utf8_lossy(&clone.stderr).trim()
        ));
    }
    let submodules = Command::new("git")
        .arg("-C")
        .arg(&checkout)
        .args(["submodule", "update", "--init", "--recursive", "--depth", "1"])
        .output()
        .map_err(|e| format!("source {url}: git submodule: {e}"))?;
    if !submodules.status.success() {
        return Err(format!(
            "source {url}: git submodule update failed: {}",
            String::from_utf8_lossy(&submodules.stderr).trim()
        ));
    }
    // Pack the checkout itself rather than `git archive` so initialized
    // submodule content is included. GNU tar normalizes order, mtimes and
    // ownership so the same revision produces the same source digest.
    let archive = Command::new("tar")
        .args([
            "--sort=name",
            "--mtime=@0",
            "--owner=0",
            "--group=0",
            "--numeric-owner",
            "--exclude=.git",
            "-cf",
            "-",
            "-C",
        ])
        .arg(temp.path())
        .arg("source")
        .output()
        .map_err(|e| format!("source {url}: tar: {e}"))?;
    if !archive.status.success() {
        return Err(format!(
            "source {url}: packing checkout failed: {}",
            String::from_utf8_lossy(&archive.stderr).trim()
        ));
    }
    let (manifest, _) = store
        .put_reader(
            name,
            version,
            std::io::Cursor::new(&archive.stdout[..]),
            None,
            None,
        )
        .map_err(|e| format!("source {url}: {e}"))?;
    Ok(hex(&manifest.identity_digest()))
}

/// Download one recipe source, refuse it unless it hashes to the plan's
/// sha256, then ingest it so the stage can read it by content address.
fn hydrate_source(
    store: &avm_cas::ChunkStore,
    name: &str,
    version: &str,
    url: &str,
    want: &str,
) -> Result<String, String> {
    use sha2::Digest;
    // Some recipe hosts (kernel.org) reject a request with no User-Agent, and
    // fossies.org rejects generic agents but accepts curl's, which Termux uses.
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(600))
        .user_agent("curl/8.5.0")
        .build()
        .map_err(|e| format!("source {url}: {e}"))?;
    let response = client
        .get(url)
        .send()
        .map_err(|e| format!("source {url}: {e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("source {url}: HTTP {status}"));
    }
    let bytes = response
        .bytes()
        .map_err(|e| format!("source {url}: {e}"))?;
    let got = sha2::Sha256::digest(&bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    if got != want {
        return Err(format!(
            "source {url}: sha256 {got}, but the plan pins {want}"
        ));
    }
    let (manifest, _) = store
        .put_reader(name, version, std::io::Cursor::new(&bytes[..]), None, None)
        .map_err(|e| format!("source {url}: {e}"))?;
    Ok(hex(&manifest.identity_digest()))
}

fn stage_support_digest(dir: &Path) -> Result<String, String> {
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|e| format!("read {}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| format!("read {}: {e}", dir.display()))?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(".sh") {
            continue;
        }
        let path = entry.path();
        let meta = std::fs::symlink_metadata(&path)
            .map_err(|e| format!("stat {}: {e}", path.display()))?;
        if !meta.file_type().is_file() {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
        files.push((name, bytes));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut hasher = blake3::Hasher::new();
    for (name, bytes) in &files {
        hasher.update(&(name.len() as u64).to_le_bytes());
        hasher.update(name.as_bytes());
        hasher.update(&(bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// `build-chain <plan.json> --scripts DIR [--target NAME] ...` — run the
/// plan's derivations dependency-first, threading each stage's stored output
/// into its dependents.
///
/// A derivation's `sources` are its own content addresses; its `dependencies`
/// are other derivations in the same plan, and each dependent additionally
/// receives the dependency's *output* archive (the manifest digest the stage
/// just stored), so the chain is content-addressed end to end rather than a
/// sequence of builds that happen to share a work directory. A dependency's
/// output directory is also bound at its built path (musl's `musl-gcc` bakes
/// its prefix into the generated specs, so relocating the tree would break
/// it) and named by an `AVM_<NAME>_OUT` variable.
///
/// The first dependency output that carries `bin/sh` and `bin/tar` becomes the
/// stage's shell and unpacker (`BuildRuntime`). That is the bootstrap's own
/// userland rule: stages 1–3 run on the declared host closure, stage 3 builds
/// busybox, and stage 4 is the first stage unpacked and run by a tool it did
/// not inherit. The report names which stage supplied each program.
fn cmd_build_chain(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let pos = positionals(args);
    let plan_path = *pos
        .first()
        .ok_or_else(|| "build-chain needs a plan JSON".to_string())?;
    let scripts = flag(args, "--scripts").ok_or_else(|| {
        "build-chain needs --scripts <dir> (one <name>.sh per derivation)".to_string()
    })?;
    let scripts_dir =
        std::fs::canonicalize(scripts).map_err(|e| format!("scripts dir {scripts}: {e}"))?;
    let support_digest = stage_support_digest(&scripts_dir)?;
    let text = std::fs::read_to_string(plan_path).map_err(|e| format!("read {plan_path}: {e}"))?;
    let doc: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("parse {plan_path}: {e}"))?;
    let derivations = doc
        .get("derivations")
        .and_then(|v| v.as_array())
        .ok_or_else(|| format!("{plan_path} has no `derivations` array"))?;
    let plan = load_plan(plan_path)?;
    let graph = plan
        .resolve(flag(args, "--target"))
        .map_err(|e| e.to_string())?;
    let audit_target = match flag(args, "--audit-profile") {
        Some(name) => Some(
            Target::parse(name).ok_or_else(|| format!("unknown --audit-profile `{name}`"))?,
        ),
        None => None,
    };

    let policy = match flag(args, "--policy") {
        Some(path) => std::fs::read_to_string(path).map_err(|e| format!("read {path}: {e}"))?,
        None => "permit(principal, action, resource);".to_string(),
    };
    let sandbox = avm_exec::Sandbox::new(serde_json::json!([]), &policy)
        .map_err(|e| format!("cedar: {e}"))?;
    let hermetic = args.iter().any(|a| a == "--hermetic");
    let runner = Runner::new(sandbox).hermetic(hermetic);
    let store = open_store(ctx)?;
    let work = absolute_work(flag(args, "--work").unwrap_or("target/avm-build"))?;
    // The pair every stage report names: the host directory the build ran in
    // and the path its child saw. Only a hermetic run binds a guest root, so a
    // degraded run reports `null` there rather than a path nothing mounted.
    let guest_work_root = runner
        .hermetic_active()
        .then(|| PathBuf::from(avm_exec::HERMETIC_WORK_ROOT));
    let mut toolchain = avm_exec::HostToolchain {
        sysroot: flag(args, "--sysroot").map(PathBuf::from),
        path: args
            .iter()
            .enumerate()
            .filter(|(_, a)| a.as_str() == "--tool-path")
            .filter_map(|(i, _)| args.get(i + 1))
            .map(PathBuf::from)
            .collect(),
        binds: args
            .iter()
            .enumerate()
            .filter(|(_, a)| a.as_str() == "--bind")
            .filter_map(|(i, _)| args.get(i + 1))
            .map(|value| match value.split_once(':') {
                Some((source, target)) => (PathBuf::from(source), PathBuf::from(target)),
                None => (PathBuf::from(value), PathBuf::from(value)),
            })
            .collect(),
    };
    // A declared toolchain narrows PATH to the closure the caller named. A
    // non-hermetic run that names nothing keeps the host environment, the same
    // way `build-derivation` does; otherwise `sh` alone would be unreachable.
    let declares_toolchain = hermetic
        || toolchain.sysroot.is_some()
        || !toolchain.path.is_empty()
        || !toolchain.binds.is_empty();
    // The stage scripts and their support files (the tcc patch) are read by
    // the scripts themselves; a hermetic root has no copy otherwise.
    toolchain.path.push(scripts_dir.clone());

    let mut common_env: Vec<(String, String)> = vec![(
        "AVM_STAGE_DIR".to_string(),
        scripts_dir.display().to_string(),
    )];
    if let Some(sysroot) = &toolchain.sysroot {
        common_env.push(("AVM_SYSROOT".to_string(), sysroot.display().to_string()));
    }
    for value in args
        .iter()
        .enumerate()
        .filter(|(_, a)| a.as_str() == "--env")
        .filter_map(|(i, _)| args.get(i + 1))
    {
        let (key, val) = value
            .split_once('=')
            .ok_or_else(|| format!("--env wants KEY=VALUE, got `{value}`"))?;
        common_env.push((key.to_string(), val.to_string()));
    }
    let termux_plan = common_env
        .iter()
        .any(|(key, _)| key == "AVM_TERMUX_SCRIPTDIR");

    let mut built: Vec<(String, StageResult)> = Vec::new();
    let mut report: Vec<serde_json::Value> = Vec::new();
    // sha256 -> stored manifest digest, so a source shared by many stages is
    // downloaded once and every stage gets the same content address.
    let mut hydrated: std::collections::BTreeMap<String, String> =
        std::collections::BTreeMap::new();
    // §11.9: the run names the prefix it resolved beside its work root, so a
    // report checker can hold two runs to the profile's one prefix. The
    // reported spelling is the absolute one the caller passed, because that is
    // what `--prefix` named and what both chain runs must agree on.
    let prefix = absolute(&ctx.prefix);
    let envelope = |stages: &[serde_json::Value]| {
        serde_json::json!({
            "work_root": work.display().to_string(),
            "guest_work_root": guest_work_root.as_ref().map(|p| p.display().to_string()),
            "prefix": prefix.display().to_string(),
            "prefix_source": ctx.prefix_source,
            "profile": ctx.profile.name(),
            "stages": stages,
        })
    };
    for name in &graph.order {
        let value = derivations
            .iter()
            .find(|d| d.get("name").and_then(|n| n.as_str()) == Some(name.as_str()))
            .ok_or_else(|| format!("plan JSON has no entry for `{name}`"))?;
        let dependencies: Vec<String> = value
            .get("dependencies")
            .map(|d| {
                d.as_array()
                    .ok_or_else(|| format!("`{name}`: dependencies must be an array"))
                    .and_then(|items| {
                        items
                            .iter()
                            .map(|v| {
                                v.as_str().map(str::to_string).ok_or_else(|| {
                                    format!("`{name}`: dependencies must be strings")
                                })
                            })
                            .collect::<Result<_, _>>()
                    })
            })
            .transpose()?
            .unwrap_or_default();
        let script_path = scripts_dir.join(format!("{name}.sh"));
        let script = std::fs::read_to_string(&script_path)
            .map_err(|e| format!("read {}: {e}", script_path.display()))?;
        let mut spec = avm_exec::BuildSpec::from_json(value, script).map_err(|e| e.to_string())?;
        spec.support_digest = Some(support_digest.clone());
        spec.strip_first_source = termux_plan;
        // A translated recipe names its downloads by URL and sha256; hydrate
        // each into the store and hand the stage the content address, so a
        // `termux2avm` plan builds with no manual source checkout.
        let mut hydrated_here = 0usize;
        if let Some(entries) = value.get("source_urls") {
            let entries = entries.as_array().ok_or_else(|| {
                format!("`{name}`: source_urls must be an array")
            })?;
            for entry in entries {
                let url = entry
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| format!("`{name}`: source_urls needs a `url`"))?;
                let version = value
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("0");
                let digest = if url.starts_with("git+") {
                    let branch = entry
                        .get("git_branch")
                        .and_then(|v| v.as_str())
                        .filter(|branch| !branch.is_empty())
                        .ok_or_else(|| {
                            format!("`{name}`: git source_urls needs a `git_branch`")
                        })?;
                    let key = format!("git:{url}@{branch}");
                    match hydrated.get(&key) {
                        Some(digest) => digest.clone(),
                        None => {
                            let digest =
                                hydrate_git_source(&store, name, version, url, branch)?;
                            hydrated.insert(key, digest.clone());
                            hydrated_here += 1;
                            digest
                        }
                    }
                } else {
                    let sha256 = entry
                        .get("sha256")
                        .and_then(|v| v.as_str())
                        .ok_or_else(|| format!("`{name}`: source_urls needs a `sha256`"))?;
                    match hydrated.get(sha256) {
                        Some(digest) => digest.clone(),
                        None => {
                            let digest =
                                hydrate_source(&store, name, version, url, sha256)?;
                            hydrated.insert(sha256.to_string(), digest.clone());
                            hydrated_here += 1;
                            digest
                        }
                    }
                };
                spec.sources.push(digest);
            }
        }

        // Dependency digests feed the derivation hash, not the source tree;
        // dependencies reach the stage through their output directories, the
        // merged sysroot and the compiler wrappers.
        let mut dependency_outputs = Vec::with_capacity(dependencies.len());
        let mut dep_outputs: Vec<(String, PathBuf)> = Vec::new();
        let mut runtime = avm_exec::BuildRuntime::default();
        let mut runtime_supplier: Option<String> = None;
        let mut dependency_env: Vec<(String, String)> = Vec::new();
        for dependency in &dependencies {
            let outcome = built
                .iter()
                .find(|(built_name, _)| built_name == dependency)
                .map(|(_, outcome)| outcome)
                .ok_or_else(|| {
                    format!("`{name}` depends on `{dependency}`, which the chain has not built")
                })?;
            let digest = outcome.stored_digest().map(str::to_string).ok_or_else(|| {
                format!("`{dependency}` finished without a stored output to give `{name}`")
            })?;
            dependency_outputs.push(digest);
            // In a hermetic run the child reaches the dependency through the
            // fixed guest root, and this value is part of the derivation's
            // hashed environment: naming the guest path keeps the key the
            // same at every `--work` root (so a second root hydrates the
            // first root's output instead of rebuilding it).
            let dependency_out = if runner.hermetic_active() {
                avm_exec::hermetic_path(&work, &outcome.out_dir())
            } else {
                outcome.out_dir().to_path_buf()
            };
            dependency_env.push((
                format!(
                    "AVM_{}_OUT",
                    dependency.to_uppercase().replace(['-', '.'], "_")
                ),
                dependency_out.display().to_string(),
            ));
            toolchain.path.push(outcome.out_dir().to_path_buf());
            // §3.2's relative slot name for the `$ORIGIN` hop this build's
            // wrapper emits: derived from the dependency's own tree digest, so
            // the same output always points at the same install slot.
            let slot = avm_exec::slot_dirname(outcome.tree_digest(), dependency)
                .map_err(|e| format!("`{dependency}`: {e}"))?;
            dep_outputs.push((slot, outcome.out_dir().to_path_buf()));
            if runtime_supplier.is_none()
                && outcome.out_dir().join("bin/sh").exists()
                && outcome.out_dir().join("bin/tar").exists()
            {
                runtime.sh = Some(PathBuf::from("bin/sh"));
                runtime.tar = Some(PathBuf::from("bin/tar"));
                runtime_supplier = Some(dependency.clone());
            }
        }
        spec.dependency_outputs = dependency_outputs;

        // Task 2.2: a per-package merged sysroot of exactly the declared
        // dependencies, plus compiler/linker wrappers that turn `-L`/`-l`
        // resolution into relative `$ORIGIN` RUNPATH entries. The sysroot is
        // built outside the stage directory because a rebuild clears it.
        let merged_sysroot = if dep_outputs.is_empty() {
            None
        } else {
            let dest = work.join("sysroots").join(name);
            let outs: Vec<PathBuf> = dep_outputs.iter().map(|(_, out)| out.clone()).collect();
            merge_dependency_sysroot(&dest, &outs)?;
            Some(dest)
        };
        let stage_dir = work.join("stages").join(name);
        let wrapper_dir = {
            let dir = work.join("wrappers").join(name);
            write_dependency_wrappers(
                &dir,
                merged_sysroot.as_deref(),
                &stage_dir.join("out"),
                &dep_outputs,
                &toolchain.path,
            )?;
            Some(dir)
        };
        if let Some(sysroot) = &merged_sysroot {
            // `env_vars` is part of the derivation's hashed key. A hermetic
            // child reaches the sysroot through the fixed guest root, so the
            // guest path is what the key must name: keying on the host path
            // made every dependency-bearing stage differ per `--work` root,
            // so a second root rebuilt instead of hydrating.
            let named = if runner.hermetic_active() {
                avm_exec::hermetic_path(&work, sysroot)
            } else {
                sysroot.clone()
            };
            spec.env_vars
                .push(("AVM_DEP_SYSROOT".to_string(), named.display().to_string()));
        }
        spec.env_vars.extend(common_env.iter().cloned());
        spec.env_vars.extend(dependency_env);

        // Nested scripts reach their own interpreter through the shebang at
        // `/bin/sh`; a hermetic root has neither. Before a userland exists the
        // shell the host `PATH` names is bound there — a distribution's
        // `/bin/sh` is a `dash` whose loader is not in the root, so binding that
        // binary alone fails the shebang with "bad interpreter" — and once a
        // dependency supplies a shell, that shell's binary is bound instead.
        let mut stage_toolchain = toolchain.clone();
        let host_shell = match &runtime_supplier {
            Some(supplier) => built
                .iter()
                .find(|(built_name, _)| built_name == supplier)
                .map(|(_, outcome)| outcome.out_dir().join("bin/sh")),
            None => None,
        };
        let shell = match host_shell {
            Some(shell) => std::fs::canonicalize(&shell).map_err(|e| {
                format!(
                    "`{name}`: {} supplies bin/sh but it cannot be resolved: {e}",
                    runtime_supplier.as_deref().unwrap_or("the stage")
                )
            })?,
            None => avm_exec::host_shell()
                .ok_or_else(|| format!("`{name}`: no shell to bind at /bin/sh"))?,
        };
        stage_toolchain
            .binds
            .push((shell, PathBuf::from("/bin/sh")));
        if let Some(dir) = &wrapper_dir {
            if declares_toolchain {
                stage_toolchain.path.insert(0, dir.clone());
                if let Some(sysroot) = &merged_sysroot {
                    stage_toolchain
                        .binds
                        .push((sysroot.clone(), sysroot.clone()));
                }
            } else {
                // A build that did not declare a toolchain keeps the host
                // PATH; the wrappers go in front of it instead of replacing it.
                let host = std::env::var("PATH").unwrap_or_default();
                spec.env_vars.push((
                    "PATH".to_string(),
                    format!("{}:{host}", dir.display()),
                ));
            }
        }
        // A stage builds in a stable directory, not a fresh tempdir: a cached
        // output is materialized at the path it was built at, and a tool that
        // bakes its own prefix into generated files (musl-gcc's specs) then
        // still resolves through the dependency's `out`.
        let stage_root = stage_dir.display().to_string();
        let guest_stage_root = guest_work_root.as_ref().map(|_| {
            avm_exec::hermetic_path(&work, &stage_dir)
                .display()
                .to_string()
        });
        let builder = avm_exec::Builder::new(&runner, &store, work.clone())
            .with_runtime(runtime.clone())
            .with_work_dir(stage_dir.clone());
        let builder = if declares_toolchain {
            builder.with_host_toolchain(stage_toolchain)
        } else {
            builder
        };
        let builder = match audit_target {
            Some(target) => builder.with_elf_audit(target),
            None => builder,
        };
        let mut placeholder_rewrites = vec![(
            stage_dir.join("out"),
            "@SELF@".to_string(),
        )];
        for (slot, out) in &dep_outputs {
            placeholder_rewrites.push((out.clone(), format!("@STORE_ROOT@/{slot}")));
        }
        let builder = builder.with_placeholder_rewrites(placeholder_rewrites);
        // The derivation's input hash decides its output, so a manifest
        // stored under the same hash is this stage already built: hydrate it
        // instead of running the script. The hash covers the sources (a
        // dependency's stored output is one), the env, the stage script and
        // the support files that script can call, so editing any of them
        // rebuilds.
        let drv_hash = spec.derivation_hash();
        let found = avm_exec::BuildStore::find_output(&store, &spec.name, &spec.version, &drv_hash)
            .map_err(|e| format!("`{name}`: {e}"))?;
        let outcome = match found {
            Some((manifest, archive)) => {
                let out_dir = stage_dir.join("out");
                // A previous run may have materialized a different output
                // under the same stage name; the archive is the whole truth.
                let _ = std::fs::remove_dir_all(&out_dir);
                std::fs::create_dir_all(&out_dir)
                    .map_err(|e| format!("`{name}`: create {}: {e}", out_dir.display()))?;
                builder
                    .materialize(&manifest, &out_dir, &work)
                    .map_err(|e| format!("`{name}`: {e}"))?;
                let (files, bytes) = tree_size(&out_dir)?;
                StageResult::Cached {
                    manifest,
                    out_dir,
                    tree_digest: avm_exec::archive_digest(&archive),
                    files,
                    bytes,
                }
            }
            None => StageResult::Built(builder.build(&spec).map_err(|e| format!("`{name}`: {e}"))?),
        };
        let entry = serde_json::json!({
            "derivation": name,
            "version": spec.version,
            "dependencies": dependencies,
            "status": outcome.status(),
            "cached": outcome.cached(),
            "tree_digest": outcome.tree_digest(),
            "stored_digest": outcome.stored_digest(),
            // The digest this stage's hash folded in, so a reader of the
            // report can tell an unchanged input from a cache that was not
            // consulted (the hashed value is what a mismatch is compared to).
            "support_digest": spec.support_digest,
            "work_root": stage_root,
            "guest_work_root": guest_stage_root,
            "files": outcome.files(),
            "bytes": outcome.bytes(),
            "sh": runtime_supplier.clone().unwrap_or_else(|| "host".to_string()),
            "tar": runtime_supplier.unwrap_or_else(|| "host".to_string()),
            "stdout_tail": outcome.stdout_tail(),
            "hermetic": runner.hermetic_active(),
            "audited": audit_target.is_some(),
            "sources_hydrated": hydrated_here,
        });
        report.push(entry);
        if !outcome.succeeded() {
            return Err(format!(
                "stage `{name}` failed ({})\n{}\nstderr:\n{}",
                outcome.status(),
                envelope(&report),
                outcome.stderr()
            ));
        }
        built.push((name.clone(), outcome));
    }
    Ok(envelope(&report).to_string())
}

/// §3.2's temporary per-package sysroot: the union of the declared
/// dependencies' output trees, so a recipe's `#include`/`-l` probes find the
/// headers and libraries of exactly the packages it declared. Files are
/// symlinks to the dependency's output, which keeps the merge O(deps) instead
/// of copying every tree for every package.
fn merge_dependency_sysroot(dest: &Path, outs: &[PathBuf]) -> Result<(), String> {
    if dest.exists() {
        std::fs::remove_dir_all(dest)
            .map_err(|e| format!("clear {}: {e}", dest.display()))?;
    }
    std::fs::create_dir_all(dest).map_err(|e| format!("create {}: {e}", dest.display()))?;
    for out in outs {
        merge_tree(out, dest)?;
    }
    Ok(())
}

fn merge_tree(src: &Path, dest: &Path) -> Result<(), String> {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(src)
        .map_err(|e| format!("read {}: {e}", src.display()))?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for entry in entries {
        let name = entry
            .file_name()
            .ok_or_else(|| format!("{} has no file name", entry.display()))?;
        let target = dest.join(name);
        let meta = std::fs::metadata(&entry)
            .map_err(|e| format!("read {}: {e}", entry.display()))?;
        if meta.is_dir() {
            std::fs::create_dir_all(&target)
                .map_err(|e| format!("create {}: {e}", target.display()))?;
            merge_tree(&entry, &target)?;
        } else {
            let _ = std::fs::remove_file(&target);
            #[cfg(unix)]
            std::os::unix::fs::symlink(&entry, &target)
                .map_err(|e| format!("link {}: {e}", target.display()))?;
        }
    }
    Ok(())
}

/// Compiler and linker wrappers for one stage: each tool is invoked with the
/// merged sysroot on its search path and with a relative `DT_RUNPATH` naming
/// the package's own `lib` and every declared dependency's slot (Task 2.2).
/// The merge is a set of dependency outputs, not a complete sysroot, so it is
/// added with `-isystem`/`-L` after the caller's own flags: `--sysroot` would
/// replace the toolchain's headers and crt objects with a tree that holds only
/// the declared dependencies, which fails on a stock compiler the moment a
/// recipe includes a system header (measured 2026-12-09 on Ubuntu 24.04/gcc 13:
/// `stdio.h: No such file or directory`).
/// `--enable-new-dtags` is what makes that entry `RUNPATH` rather than
/// `RPATH`, the tag Android's linker honours.
fn write_dependency_wrappers(
    dir: &Path,
    sysroot: Option<&Path>,
    self_out: &Path,
    deps: &[(String, PathBuf)],
    toolchain_path: &[PathBuf],
) -> Result<(), String> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| format!("clear {}: {e}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;

    let mut slots: Vec<&str> = deps.iter().map(|(slot, _)| slot.as_str()).collect();
    slots.sort_unstable();
    slots.dedup();
    let mut rpath = String::from("$ORIGIN/../lib");
    for slot in slots {
        rpath.push_str(&format!(":$ORIGIN/../../{slot}/lib"));
    }
    let compile_search = match sysroot {
        Some(path) => {
            let include = path.join("include");
            let mut flags = format!("-isystem '{}'", include.display());
            // Some Termux recipes install headers under `include/<name>/` and
            // tell consumers to add `-I$TERMUX_PREFIX/include/<name>`. Adding
            // the merged sysroot's own include subdirectories keeps those
            // `#include <name/...>` probes working while dependencies live in
            // the isolated sysroot instead of the shared prefix.
            let mut dirs: Vec<PathBuf> = std::fs::read_dir(&include)
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|entry| entry.is_dir())
                .collect();
            dirs.sort();
            for dir in dirs {
                flags.push_str(&format!(" -isystem '{}'", dir.display()));
            }
            flags
        }
        None => String::new(),
    };
    let link_search = match sysroot {
        Some(path) => format!("-L'{}' ", path.join("lib").display()),
        None => String::new(),
    };
    let compile_flags = format!(
        "{compile_search} {link_search}-Wl,--enable-new-dtags -Wl,-z,max-page-size=16384 \
         -Wl,-rpath,'{rpath}'"
    );
    let link_flags = format!(
        "{link_search}--enable-new-dtags -z max-page-size=16384 -rpath '{rpath}'"
    );
    let mut rpath_cases = String::new();
    rpath_cases.push_str(&format!(
        "          '{}') _rpath_entry='$ORIGIN/../lib' ;;\n",
        shell_single_quote(&self_out.join("lib").display().to_string())
    ));
    for (slot, out) in deps {
        rpath_cases.push_str(&format!(
            "          '{}') _rpath_entry='$ORIGIN/../../{slot}/lib' ;;\n",
            shell_single_quote(&out.join("lib").display().to_string())
        ));
    }
    let preamble = format!(
        "#!/bin/sh\n\
         # generated by `avm-pkg build-chain` (PLAN_termux_avm_pkg.md §3.2)\n\
         self=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\n\
         oldifs=$IFS\n\
         IFS=:\n\
         rest=\n\
         for d in $PATH; do\n\
         \x20   [ \"$d\" = \"$self\" ] || rest=\"${{rest:+$rest:}}$d\"\n\
         done\n\
         IFS=$oldifs\n\
         PATH=$rest\n\
         export PATH\n\
         rewrite_rpath() {{\n\
         \x20   _rpath_value=$1\n\
         \x20   _rpath_out=\n\
         \x20   _old_ifs=$IFS\n\
         \x20   IFS=:\n\
         \x20   set -f\n\
         \x20   for _rpath_entry in $_rpath_value; do\n\
         \x20       case \"$_rpath_entry\" in\n\
         \x20           '') ;;\n\
         \x20           /*)\n\
         \x20               case \"$_rpath_entry\" in\n\
         {rpath_cases}\
\
         \x20                   *) _rpath_entry= ;;\n\
         \x20               esac\n\
         \x20               ;;\n\
         \x20       esac\n\
         \x20       if [ -n \"$_rpath_entry\" ]; then\n\
         \x20           if [ -n \"$_rpath_out\" ]; then\n\
         \x20               _rpath_out=\"$_rpath_out:$_rpath_entry\"\n\
         \x20           else\n\
         \x20               _rpath_out=$_rpath_entry\n\
         \x20           fi\n\
         \x20       fi\n\
         \x20   done\n\
         \x20   IFS=$_old_ifs\n\
         \x20   set +f\n\
         }}\n\
         compile_only=\n\
         for arg in \"$@\"; do\n\
         \x20   case \"$arg\" in\n\
         \x20       -c|-S|-E|-M|-MM|-fsyntax-only|--version|-dumpversion|-dumpmachine|-print-*)\n\
         \x20           compile_only=1 ;;\n\
         \x20   esac\n\
         done\n\
         n=$#\n\
         while [ \"$n\" -gt 0 ]; do\n\
         \x20   arg=$1\n\
         \x20   shift\n\
         \x20   n=$((n - 1))\n\
         \x20   case \"$arg\" in\n\
         \x20       -Wl,-rpath,*)\n\
         \x20           rewrite_rpath \"${{arg#-Wl,-rpath,}}\"\n\
         \x20           if [ -n \"$_rpath_out\" ]; then set -- \"$@\" \"-Wl,-rpath,$_rpath_out\"; fi\n\
         \x20           ;;\n\
         \x20       -Wl,-rpath=*)\n\
         \x20           rewrite_rpath \"${{arg#-Wl,-rpath=}}\"\n\
         \x20           if [ -n \"$_rpath_out\" ]; then set -- \"$@\" \"-Wl,-rpath=$_rpath_out\"; fi\n\
         \x20           ;;\n\
         \x20       -Wl,--rpath,*)\n\
         \x20           rewrite_rpath \"${{arg#-Wl,--rpath,}}\"\n\
         \x20           if [ -n \"$_rpath_out\" ]; then set -- \"$@\" \"-Wl,--rpath,$_rpath_out\"; fi\n\
         \x20           ;;\n\
         \x20       -Wl,--rpath=*)\n\
         \x20           rewrite_rpath \"${{arg#-Wl,--rpath=}}\"\n\
         \x20           if [ -n \"$_rpath_out\" ]; then set -- \"$@\" \"-Wl,--rpath=$_rpath_out\"; fi\n\
         \x20           ;;\n\
         \x20       -Wl,-R,*)\n\
         \x20           rewrite_rpath \"${{arg#-Wl,-R,}}\"\n\
         \x20           if [ -n \"$_rpath_out\" ]; then set -- \"$@\" \"-Wl,-R,$_rpath_out\"; fi\n\
         \x20           ;;\n\
         \x20       -Wl,-R=*)\n\
         \x20           rewrite_rpath \"${{arg#-Wl,-R=}}\"\n\
         \x20           if [ -n \"$_rpath_out\" ]; then set -- \"$@\" \"-Wl,-R=$_rpath_out\"; fi\n\
         \x20           ;;\n\
         \x20       -rpath=*)\n\
         \x20           rewrite_rpath \"${{arg#-rpath=}}\"\n\
         \x20           if [ -n \"$_rpath_out\" ]; then set -- \"$@\" \"-rpath=$_rpath_out\"; fi\n\
         \x20           ;;\n\
         \x20       --rpath=*)\n\
         \x20           rewrite_rpath \"${{arg#--rpath=}}\"\n\
         \x20           if [ -n \"$_rpath_out\" ]; then set -- \"$@\" \"--rpath=$_rpath_out\"; fi\n\
         \x20           ;;\n\
         \x20       -R?*)\n\
         \x20           rewrite_rpath \"${{arg#-R}}\"\n\
         \x20           if [ -n \"$_rpath_out\" ]; then set -- \"$@\" \"-R$_rpath_out\"; fi\n\
         \x20           ;;\n\
         \x20       -Wl,-rpath|-Wl,--rpath|-Wl,-R|-rpath|--rpath|-R)\n\
         \x20           if [ \"$n\" -gt 0 ]; then\n\
         \x20               next=$1\n\
         \x20               shift\n\
         \x20               n=$((n - 1))\n\
         \x20               case \"$next\" in\n\
         \x20                   -Wl,*) next_prefix='-Wl,'; next_value=${{next#-Wl,}} ;;\n\
         \x20                   *) next_prefix=; next_value=$next ;;\n\
         \x20               esac\n\
         \x20               rewrite_rpath \"$next_value\"\n\
         \x20               if [ -n \"$_rpath_out\" ]; then\n\
         \x20                   set -- \"$@\" \"$arg\" \"$next_prefix$_rpath_out\"\n\
         \x20               fi\n\
         \x20           fi\n\
         \x20           ;;\n\
         \x20       *)\n\
         \x20           set -- \"$@\" \"$arg\"\n\
         \x20           ;;\n\
         \x20   esac\n\
         done\n\
         "
    );
    let (compilers, linkers) = dependency_tool_names(toolchain_path);
    for tool in compilers {
        write_wrapper(
            dir,
            &tool,
            &format!(
                "{preamble}if [ -n \"$compile_only\" ]; then\n\
                 \x20   exec {tool} {compile_search} \"$@\"\n\
                 fi\n\
                 exec {tool} {compile_flags} \"$@\"\n"
            ),
        )?;
    }
    for tool in linkers {
        write_wrapper(
            dir,
            &tool,
            &format!("{preamble}exec {tool} {link_flags} \"$@\"\n"),
        )?;
    }
    Ok(())
}

fn shell_single_quote(value: &str) -> String {
    value.replace('\'', "'\\''")
}

/// The compiler and linker names a build can invoke. A cross toolchain suffixes
/// a target triple (`aarch64-linux-android26-clang`), so wrapping only `clang`
/// would let every recipe that uses `$CC` bypass the `$ORIGIN` wrapper. Names
/// from the toolchain directories are added to the portable base set.
fn dependency_tool_names(search_paths: &[PathBuf]) -> (Vec<String>, Vec<String>) {
    let mut compilers: std::collections::BTreeSet<String> =
        ["cc", "gcc", "g++", "c++", "clang", "clang++", "cpp"]
            .into_iter()
            .map(String::from)
            .collect();
    let mut linkers: std::collections::BTreeSet<String> = ["ld", "ld.lld", "lld", "gold"]
        .into_iter()
        .map(String::from)
        .collect();
    for path in search_paths {
        let Ok(entries) = std::fs::read_dir(path) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let is_compiler = ["-cc", "-gcc", "-g++", "-c++", "-clang", "-clang++", "-cpp"]
                .iter()
                .any(|suffix| name.ends_with(suffix));
            let is_linker = ["-ld", "-ld.lld", "-lld"]
                .iter()
                .any(|suffix| name.ends_with(suffix));
            if is_compiler {
                compilers.insert(name);
            } else if is_linker {
                linkers.insert(name);
            }
        }
    }
    (
        compilers.into_iter().collect(),
        linkers.into_iter().collect(),
    )
}

fn write_wrapper(dir: &Path, tool: &str, body: &str) -> Result<(), String> {
    let path = dir.join(tool);
    std::fs::write(&path, body).map_err(|e| format!("write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("chmod {}: {e}", path.display()))?;
    }
    Ok(())
}

/// Compile Austral source modules to an AVCE container, returning the
/// container bytes and the plan the compiler exported (if any). Runs in a
/// private temp dir, so a failed build leaves nothing behind.
fn compile_austral(
    sources: &[&str],
    austral: &Path,
    helper: &Path,
    totality: bool,
    runner: Option<&Runner>,
) -> Result<(Vec<u8>, Option<Plan>), String> {
    let dir = tempfile::Builder::new()
        .prefix("avm-pkg-build-")
        .tempdir()
        .map_err(|e| format!("tempdir: {e}"))?;
    let cps = dir.path().join("cell.cps");
    let plan_path = dir.path().join("plan.json");
    let c_out = dir.path().join("cell.c");

    let mut argv: Vec<std::ffi::OsString> = vec!["compile".into()];
    for s in sources {
        // One positional may name an interface/body pair (`mod.aui,mod.aum`)
        // — the compiler splits on the comma, so each half has to be made
        // absolute separately.
        let parts: Vec<String> = s
            .split(',')
            .map(|p| absolute(Path::new(p)).display().to_string())
            .collect();
        argv.push(parts.join(",").into());
    }
    argv.push("--target-type=c".into());
    argv.push("--no-entrypoint".into());
    argv.push(format!("--output={}", c_out.display()).into());
    argv.push("--use-cps-jit".into());
    argv.push("--allow-all".into());
    argv.push(format!("--emit-cps={}", cps.display()).into());
    argv.push(format!("--emit-derivations={}", plan_path.display()).into());
    if totality {
        argv.push("--pkg-totality=true".into());
    }
    let out = run_tool(
        runner,
        austral,
        &argv,
        "build the compiler (`make all`) or pass --austral <path>",
    )?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail: String = stderr
            .chars()
            .rev()
            .take(2000)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return Err(format!(
            "austral compile failed ({}):\n{}",
            out.status,
            tail.trim_end()
        ));
    }
    if !cps.is_file() {
        return Err(
            "austral compile produced no CPS IR: the module defines no functions \
             (the CPS path emits function bodies only)"
                .into(),
        );
    }
    let avce = cps_to_avce(&cps, helper, runner)?;
    let plan = if plan_path.is_file() {
        Some(load_plan(&plan_path.display().to_string())?)
    } else {
        None
    };
    Ok((avce, plan))
}

// ── Sprint 5.1: remote binary cache ──────────────────────────────────

fn remote_from(args: &[String]) -> Result<Remote, String> {
    let url =
        flag(args, "--remote").ok_or_else(|| "a --remote <base-url> is required".to_string())?;
    let mut remote = Remote::new(url);
    // The bearer token never enters the URL (Sprint 6.4): a URL credential
    // leaks through reports, proxies and shell history.
    if let Some(tok) = flag(args, "--token")
        .map(str::to_string)
        .or_else(|| std::env::var("AVM_REMOTE_TOKEN").ok())
    {
        remote = remote.with_token(tok);
    }
    if let Some(jobs) = flag(args, "--jobs") {
        let n: usize = jobs
            .parse()
            .map_err(|_| format!("bad --jobs `{jobs}` (want a positive integer)"))?;
        remote = remote.with_concurrency(n);
    }
    Ok(remote)
}

// ── Sprint 7.3: the pack repository (`UpdateRepo` locators) ──────────

/// Locators whose path is a pack repository rather than the Sprint 5/6
/// chunk REST cache. A bare `http(s)://` URL keeps the chunk protocol (the
/// deployed edge caches still speak it); `--packs` opts a bare URL in.
/// `--legacy` runs the v1 transfer logic through
/// [`avm_cas::LegacyAdapter`] instead of the pack-native path, so the same
/// `RemoteTransport` calls those v1 caches drive are exercised against packs.
fn legacy_flag(args: &[String]) -> bool {
    args.iter().any(|argument| argument == "--legacy")
}

const LEGACY_NEEDS_PACKS: &str = "--legacy is the v1 transport over a pack \
repository: give a pack locator (fs:, http2:, h2c:, quic:, h3:, https+quic:) \
with --remote, not a plain http(s) chunk-cache URL";

fn is_pack_locator(spec: &str, args: &[String]) -> bool {
    args.iter().any(|a| a == "--packs")
        || spec.starts_with("fs:")
        || spec.starts_with("s3:")
        || spec.starts_with("http2:")
        || spec.starts_with("h2c:")
        || spec.starts_with("quic:")
        || spec.starts_with("h3:")
        || spec.starts_with("https+quic:")
}

fn pack_repo_from(args: &[String]) -> Result<PackRepo, String> {
    let spec =
        flag(args, "--remote").ok_or_else(|| "a --remote <locator> is required".to_string())?;
    let mut repo = PackRepo::open_with_ca(spec, flag(args, "--ca-file").map(Path::new))
        .map_err(|e| e.to_string())?;
    if let Some(tok) = flag(args, "--token")
        .map(str::to_string)
        .or_else(|| std::env::var("AVM_REMOTE_TOKEN").ok())
    {
        repo = repo.with_token(tok);
    }
    Ok(repo)
}

fn cmd_push(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let id_hex = positionals(args)
        .first()
        .copied()
        .ok_or_else(|| "push needs a manifest hash".to_string())?;
    let id = unhex(id_hex).map_err(|e| e.to_string())?;
    let spec =
        flag(args, "--remote").ok_or_else(|| "a --remote <locator> is required".to_string())?;
    if is_pack_locator(spec, args) {
        return push_packs(ctx, args, &id);
    }
    if legacy_flag(args) {
        return Err(LEGACY_NEEDS_PACKS.to_string());
    }
    let remote = remote_from(args)?;
    let store = open_store(ctx)?;
    let manifest = store.get_manifest(&id).map_err(|e| e.to_string())?;
    let sent = block_on(remote.push_chunks(&store, &manifest.chunks)).map_err(|e| e.to_string())?;
    block_on(remote.push_manifest(&store, &id)).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "manifest": hex(&id),
        "name": manifest.name,
        "version": manifest.version,
        "bytes": manifest.total_size,
        "chunks_total": manifest.chunks.len(),
        "chunks_sent": sent,
        "remote": remote.base(),
        "note": "only chunks the remote lacked travelled (one missing-list round-trip)",
    })
    .to_string())
}

/// Push through a pack repository: one immutable L0 pack of the chunks no
/// pack covers, then the manifest and its derivation index entry. Nothing
/// is re-chunked or copied out of the store.
fn push_packs(ctx: &Ctx, args: &[String], id: &Digest) -> Result<String, String> {
    let repo = pack_repo_from(args)?;
    let store = open_store(ctx)?;
    let manifest = store.get_manifest(id).map_err(|e| e.to_string())?;
    if legacy_flag(args) {
        return push_legacy(repo, &store, id, &manifest, args);
    }
    let lookup = block_on(repo.lookup(&manifest.chunks)).map_err(|e| e.to_string())?;
    let mut writer = PackWriter::new();
    for chunk in &lookup.missing {
        let bytes = store.get_chunk(chunk).map_err(|e| e.to_string())?;
        writer.add(&bytes);
    }
    let signer = match flag(args, "--pack-key") {
        Some(seed) => {
            let raw = unhex(seed).map_err(|e| format!("bad --pack-key: {e}"))?;
            let seed: [u8; 32] = raw
                .try_into()
                .map_err(|_| "--pack-key needs a 32-byte seed (64 hex chars)".to_string())?;
            // Pack signatures are still Ed25519; only manifests and `.avm`
            // cells moved to ML-DSA-65.
            Some(avm_cas::pack::signing_key(&seed))
        }
        None => None,
    };
    let pack_id = if writer.is_empty() {
        None
    } else {
        let bytes = writer.finish(signer.as_ref());
        Some(block_on(repo.put_pack(&bytes)).map_err(|e| e.to_string())?)
    };
    let manifest_bytes = manifest.to_bytes();
    block_on(repo.put_manifest(id, &manifest_bytes)).map_err(|e| e.to_string())?;
    if let Some(drv) = manifest.drv_hash {
        block_on(repo.put_derivation(&drv, id)).map_err(|e| e.to_string())?;
    }
    // The name index is what lets an `install` resolve a package's `dep_dirs`
    // without the build plan that produced them.
    block_on(repo.put_name_index(&manifest.name, id)).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "manifest": hex(id),
        "name": manifest.name,
        "version": manifest.version,
        "bytes": manifest.total_size,
        "chunks_total": manifest.chunks.len(),
        "chunks_sent": lookup.missing.len(),
        "pack": pack_id.map(|p| hex(&p)),
        "remote": repo.label(),
        "signed": signer.is_some(),
        "index": manifest.name,
        "note": "one immutable L0 pack of the chunks no pack covered; no store copy, no re-chunking",
    })
    .to_string())
}

fn cmd_pull(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let id_hex = positionals(args)
        .first()
        .copied()
        .ok_or_else(|| "pull needs a manifest hash".to_string())?;
    let id = unhex(id_hex).map_err(|e| e.to_string())?;
    let spec =
        flag(args, "--remote").ok_or_else(|| "a --remote <locator> is required".to_string())?;
    if is_pack_locator(spec, args) {
        return pull_packs(ctx, args, &id);
    }
    if legacy_flag(args) {
        return Err(LEGACY_NEEDS_PACKS.to_string());
    }
    let remote = remote_from(args)?;
    let store = open_store(ctx)?;
    // The manifest is fetched (not persisted) first: its chunk list is what
    // the missing-only fetch asks for. `put_manifest` then refuses if any
    // referenced chunk is still absent — fail-closed, chunks first.
    let manifest = block_on(remote.fetch_manifest(&id)).map_err(|e| e.to_string())?;
    // Trust is decided before a byte is fetched: an untrusted manifest must
    // not cause chunk downloads, and it never reaches the store.
    check_manifest_trust(&manifest, &trust_from(args)?)?;
    let fetched =
        block_on(remote.pull_chunks(&store, &manifest.chunks)).map_err(|e| e.to_string())?;
    store.put_manifest(&manifest).map_err(|e| e.to_string())?;
    let wrote = write_out(&store, &manifest, args)?;
    Ok(serde_json::json!({
        "manifest": hex(&id),
        "name": manifest.name,
        "version": manifest.version,
        "bytes": manifest.total_size,
        "chunks_total": manifest.chunks.len(),
        "chunks_fetched": fetched,
        "remote": remote.base(),
        "wrote": wrote,
        "note": "only chunks the local store lacked were requested",
    })
    .to_string())
}

/// The same push through [`avm_cas::LegacyAdapter`]: one pack of the chunks
/// no pack covers plus the manifest and its derivation entry, written by the
/// v1 transport calls rather than the pack-native ones.
fn push_legacy(
    repo: PackRepo,
    store: &ChunkStore,
    id: &Digest,
    manifest: &Manifest,
    args: &[String],
) -> Result<String, String> {
    if flag(args, "--pack-key").is_some() {
        return Err("--legacy writes an unsigned pack; drop --pack-key".to_string());
    }
    let adapter = LegacyAdapter::new(repo);
    let (sent, pack) = block_on(adapter.push_chunks_reporting(store, &manifest.chunks))
        .map_err(|e| e.to_string())?;
    block_on(adapter.push_manifest(store, id)).map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "manifest": hex(id),
        "name": manifest.name,
        "version": manifest.version,
        "bytes": manifest.total_size,
        "chunks_total": manifest.chunks.len(),
        "chunks_sent": sent,
        "pack": pack.map(|pack| hex(&pack)),
        "remote": adapter.repo().label(),
        "signed": false,
        "via": "legacy-adapter",
        "note": "one immutable L0 pack written by avm-cas::LegacyAdapter (the v1 RemoteTransport over packs); every chunk re-checked against its digest on the way out",
    })
    .to_string())
}

/// Pull through a pack repository: ask which packs cover the manifest's
/// chunks, download only those, extract the chunks the store lacks, and
/// persist the manifest last (fail-closed).
fn pull_packs(ctx: &Ctx, args: &[String], id: &Digest) -> Result<String, String> {
    let repo = pack_repo_from(args)?;
    let store = open_store(ctx)?;
    if legacy_flag(args) {
        return pull_legacy(repo, &store, id, args);
    }
    let bytes = block_on(repo.get_manifest(id)).map_err(|e| e.to_string())?;
    let manifest =
        Manifest::from_bytes(&bytes).map_err(|e| format!("remote manifest undecodable: {e}"))?;
    if manifest.identity_digest() != *id {
        return Err(format!(
            "remote manifest {} does not hash to its identity",
            hex(id)
        ));
    }
    // Trust is decided before a byte is fetched.
    check_manifest_trust(&manifest, &trust_from(args)?)?;
    let lookup = block_on(repo.lookup(&manifest.chunks)).map_err(|e| e.to_string())?;
    if !lookup.missing.is_empty() {
        return Err(format!(
            "{} chunk(s) of manifest {} are in no repository pack (first {})",
            lookup.missing.len(),
            hex(id),
            hex(&lookup.missing[0])
        ));
    }
    let want: std::collections::HashSet<Digest> = manifest.chunks.iter().copied().collect();
    let mut fetched = 0usize;
    let mut raws: Vec<Vec<u8>> = Vec::new();
    for pack_id in &lookup.packs {
        let pack_bytes = block_on(repo.get_pack(pack_id)).map_err(|e| e.to_string())?;
        let pack = Pack::open(&pack_bytes).map_err(|e| e.to_string())?;
        for hash in pack.hashes() {
            if !want.contains(&hash) || store.has_chunk(&hash) {
                continue;
            }
            let chunk = pack
                .chunk(&hash)
                .ok_or_else(|| format!("pack {} lost chunk {}", hex(pack_id), hex(&hash)))?;
            raws.push(chunk.to_vec());
            fetched += 1;
        }
    }
    store.put_chunks(raws).map_err(|e| e.to_string())?;
    store.put_manifest(&manifest).map_err(|e| e.to_string())?;
    let wrote = write_out(&store, &manifest, args)?;
    Ok(serde_json::json!({
        "manifest": hex(id),
        "name": manifest.name,
        "version": manifest.version,
        "bytes": manifest.total_size,
        "chunks_total": manifest.chunks.len(),
        "chunks_fetched": fetched,
        "packs_fetched": lookup.packs.len(),
        "remote": repo.label(),
        "wrote": wrote,
        "note": "only packs covering the wanted chunks were fetched; only chunks the store lacked were extracted",
    })
    .to_string())
}

/// The same pull through [`avm_cas::LegacyAdapter`]: the adapter verifies the
/// manifest's identity, and the chunks come back as the byte ranges the plan
/// named — no whole pack is downloaded for a few wanted chunks.
fn pull_legacy(
    repo: PackRepo,
    store: &ChunkStore,
    id: &Digest,
    args: &[String],
) -> Result<String, String> {
    let adapter = LegacyAdapter::new(repo);
    let manifest = block_on(adapter.fetch_manifest(id)).map_err(|e| e.to_string())?;
    // Trust is decided before a byte is fetched, as on the v1 path: an
    // untrusted manifest must not cause chunk downloads.
    check_manifest_trust(&manifest, &trust_from(args)?)?;
    let fetched =
        block_on(adapter.pull_chunks(store, &manifest.chunks)).map_err(|e| e.to_string())?;
    store.put_manifest(&manifest).map_err(|e| e.to_string())?;
    let wrote = write_out(store, &manifest, args)?;
    Ok(serde_json::json!({
        "manifest": hex(id),
        "name": manifest.name,
        "version": manifest.version,
        "bytes": manifest.total_size,
        "chunks_total": manifest.chunks.len(),
        "chunks_fetched": fetched,
        "packs_fetched": serde_json::Value::Null,
        "remote": adapter.repo().label(),
        "wrote": wrote,
        "via": "legacy-adapter",
        "note": "chunks fetched as the byte ranges the plan named, through avm-cas::LegacyAdapter; no whole pack was downloaded, and only chunks the store lacked were requested",
    })
    .to_string())
}

// ── Sprint 7.3: atomic deployment over immutable packs ──────────────

fn deployment_root(args: &[String]) -> Result<PathBuf, String> {
    flag(args, "--root")
        .map(PathBuf::from)
        .ok_or_else(|| "a --root <dir> is required".to_string())
}

/// `serve`: answer the pack wire protocol from a regional ring.
///
/// The plan and every byte range are the same calls a client makes
/// (`POST /packs/plan`, ranges out of `packs/` and `covers/`), but the bytes
/// come from the region the ring picks, so a repeated pull is a region hit.
fn cmd_serve(_ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let listen = flag(args, "--listen").unwrap_or("127.0.0.1:8080");
    let origin_spec =
        flag(args, "--origin").ok_or_else(|| "serve needs --origin <locator>".to_string())?;
    let ca_file = flag(args, "--ca-file").map(PathBuf::from);
    let open = |spec: &str| match &ca_file {
        Some(ca) => PackRepo::open_with_ca(spec, Some(ca)),
        None => PackRepo::open(spec),
    };

    let mut regions: Vec<(String, PackRepo)> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        if args[i] != "--region" {
            i += 1;
            continue;
        }
        let spec = args
            .get(i + 1)
            .ok_or_else(|| "--region needs NAME=LOCATOR".to_string())?;
        let (name, locator) = spec
            .split_once('=')
            .filter(|(name, locator)| !name.is_empty() && !locator.is_empty())
            .ok_or_else(|| format!("--region {spec}: want NAME=LOCATOR"))?;
        let repo = open(locator).map_err(|e| format!("region {name}: {e}"))?;
        regions.push((name.to_string(), repo));
        i += 2;
    }
    if regions.is_empty() {
        return Err("serve needs at least one --region NAME=LOCATOR".to_string());
    }
    let origin = open(origin_spec).map_err(|e| format!("origin: {e}"))?;
    let names: Vec<String> = regions.iter().map(|(name, _)| name.clone()).collect();

    let proxy = Arc::new(RegionalProxy::new(regions, origin).map_err(|e| e.to_string())?);
    // The credential a client must present, read from the flag or the
    // environment so a token need not be visible in `ps`.
    let token = flag(args, "--token")
        .map(str::to_string)
        .or_else(|| std::env::var("AVM_FRONT_TOKEN").ok());
    let (tls_cert, tls_key) = (
        flag(args, "--tls-cert").map(PathBuf::from),
        flag(args, "--tls-key").map(PathBuf::from),
    );
    let (mut server, addr) = match (tls_cert.as_deref(), tls_key.as_deref()) {
        (Some(cert), Some(key)) => RegionalServer::bind_tls(listen, proxy.clone(), cert, key),
        (None, None) => RegionalServer::bind(listen, proxy.clone()),
        // Half a pair is not a front: refuse before a port is bound, so a
        // missing file cannot look like a successful start on cleartext.
        (Some(_), None) => return Err("--tls-cert needs --tls-key".to_string()),
        (None, Some(_)) => return Err("--tls-key needs --tls-cert".to_string()),
    }
    .map_err(|e| e.to_string())?;
    if let Some(token) = &token {
        server.require_token(token.clone());
    }
    // Printed before serving, so the address is readable while the process
    // runs; stdout is flushed by `println!`'s newline only when buffered, so
    // stderr is used deliberately for a line that must appear promptly.
    eprintln!(
        "avm-pkg: serving packs on {}://{addr} (origin: {origin_spec}; regions: {}; auth: {})",
        server.scheme(),
        names.join(", "),
        if token.is_some() {
            "bearer token required"
        } else {
            "open"
        }
    );
    // Bound before the status line is set up, so the v1 front's connections
    // are part of the same report.
    let v1 = match flag(args, "--legacy-listen") {
        Some(listen) => {
            let (mut server, addr) =
                LegacyServer::bind(listen, proxy.clone()).map_err(|e| e.to_string())?;
            if let Some(token) = &token {
                server.require_token(token.clone());
            }
            eprintln!("avm-pkg: serving the v1 protocol on http://{addr}");
            Some(server)
        }
        None => None,
    };
    // The v1 front's counters join the pack front's on `GET /stats`, so one
    // scrape of this listener reports both protocols; per-request traffic is
    // logged by the listeners themselves.
    if let Some(v1) = &v1 {
        server.watch_v1(v1.stats());
    }
    if let Some(v1) = v1 {
        std::thread::spawn(move || {
            if let Err(error) = block_on(v1.serve()) {
                eprintln!("avm-pkg: v1 front stopped: {error}");
            }
        });
    }
    block_on(server.serve()).map_err(|e| format!("serve {addr}: {e}"))?;
    Ok(String::new())
}

/// Sign an emitted bundle payload (`umbrella --emit-bundle-manifest`) into a
/// D24 ML-DSA-65 envelope. Shared by `deploy --bundle/--sign` and `claim sign`.
fn sign_bundle_claim(args: &[String]) -> Result<serde_json::Value, String> {
    let path =
        flag(args, "--bundle").ok_or_else(|| "--sign needs --bundle <payload>".to_string())?;
    let seed_hex =
        flag(args, "--sign").ok_or_else(|| "--bundle needs --sign <seed-hex32>".to_string())?;
    let payload = std::fs::read(path).map_err(|e| format!("read bundle {path}: {e}"))?;
    let seed = unhex(seed_hex).map_err(|e| format!("bad --sign seed: {e}"))?;
    let key = avm_manifest::claim::signing_key_from_seed(&seed)
        .map_err(|e| format!("bad --sign seed: {e}"))?;
    let epoch = parse_claim_u64(args, "--epoch")?
        .ok_or_else(|| "--sign needs --epoch (the policy epoch goes into the claim)".to_string())?;
    let issued_unix = parse_claim_u64(args, "--issued-unix")?.unwrap_or_else(now_unix);
    let out = flag(args, "--claim-out")
        .ok_or_else(|| "--sign needs --claim-out <file> for the signed envelope".to_string())?;
    let frame = avm_manifest::claim::sign_claim(&payload, epoch, issued_unix, &key);
    std::fs::write(out, &frame).map_err(|e| format!("write claim {out}: {e}"))?;
    Ok(serde_json::json!({
        "signed": out,
        "pubkey": avm_cas::engine::hex(&avm_manifest::verifying_key_bytes(&key)),
        "claim_sha256": avm_cas::engine::hex(blake3::hash(&frame).as_bytes()),
        "payload_sha256": avm_cas::engine::hex(blake3::hash(&payload).as_bytes()),
        "epoch": epoch,
        "issued_unix": issued_unix,
        "algorithm": "ml-dsa-65",
    }))
}

/// Verify one claim: signature, trust set, epoch, freshness, then the payload's
/// evidence classes and `unbound` coverage. Shared by `deploy --claim` and
/// `claim verify`.
fn verify_bundle_claim(args: &[String], path: &str) -> Result<serde_json::Value, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read claim {path}: {e}"))?;
    let trusted = all_flags(args, "--trust")
        .into_iter()
        .map(|h| unhex_bytes(h).map_err(|e| format!("bad --trust key: {e}")))
        .collect::<Result<Vec<Vec<u8>>, String>>()?;
    if trusted.is_empty() {
        return Err(
            "--claim needs at least one --trust <ml-dsa-65-pubkey-hex>: an empty trust set \
             trusts nothing (a key embedded in the claim never vouches for itself)"
                .to_string(),
        );
    }
    let requirements = avm_manifest::claim::ClaimRequirements {
        trusted_keys: &trusted,
        required_epoch: parse_claim_u64(args, "--epoch")?,
        max_age_secs: parse_claim_u64(args, "--max-age")?,
        now_unix: parse_claim_u64(args, "--now")?.unwrap_or_else(now_unix),
        clock_skew_secs: parse_claim_u64(args, "--clock-skew")?.unwrap_or(0),
    };
    let envelope = avm_manifest::claim::verify_claim(&bytes, &requirements)
        .map_err(|e| format!("claim refused: {e}"))?;

    let required: Vec<(String, avm_manifest::evidence::EvidenceClass)> =
        all_flags(args, "--require")
            .into_iter()
            .map(|spec| {
                let (field, class) = spec.split_once('=').ok_or_else(|| {
                    "--require needs FIELD=CLASS (e.g. cps=symbolic-invariant-proved)".to_string()
                })?;
                let class = avm_manifest::evidence::EvidenceClass::parse(class)
                    .ok_or_else(|| format!("--require names unknown class `{class}`"))?;
                Ok((field.to_string(), class))
            })
            .collect::<Result<_, String>>()?;
    let required_refs: Vec<(&str, avm_manifest::evidence::EvidenceClass)> = required
        .iter()
        .map(|(field, class)| (field.as_str(), *class))
        .collect();
    let summary = avm_manifest::evidence::verify_payload(
        envelope.payload,
        &avm_manifest::evidence::PayloadRequirements::at_least(&required_refs),
    )
    .map_err(|e| format!("claim refused: {e}"))?;

    if let Some(out) = flag(args, "--payload-out") {
        std::fs::write(out, envelope.payload).map_err(|e| format!("write payload {out}: {e}"))?;
    }
    Ok(serde_json::json!({
        "verified": path,
        "signer": avm_cas::engine::hex(envelope.verifying_key),
        "claim_sha256": avm_cas::engine::hex(blake3::hash(&bytes).as_bytes()),
        "payload_sha256": avm_cas::engine::hex(blake3::hash(envelope.payload).as_bytes()),
        "payload_bytes": envelope.payload.len(),
        "epoch": envelope.epoch,
        "issued_unix": envelope.issued_unix,
        "claims": summary.claims.iter().map(|c| serde_json::json!({
            "field": c.field,
            "class": c.class.as_str(),
        })).collect::<Vec<_>>(),
        "unbound": summary.unbound,
        "cps_sha256": summary.cps_sha256,
        "channel": summary.channel.map(|channel| serde_json::json!({
            "name": channel.channel,
            "packs": channel.packs.len(),
            "packages": channel.packages.iter().map(|package| serde_json::json!({
                "name": package.name,
                "manifests": package.manifests.len(),
            })).collect::<Vec<_>>(),
        })),
    }))
}

/// A D24 claim must be signed by the same key that signed the artifact it
/// gates. The manifest signature (when present) is already checked by the
/// caller; here an unsigned manifest is refused when a claim is supplied,
/// because there is no signer for the claim to bind to.
fn bind_claim_to_manifest(manifest: &Manifest, claim_signer: Option<&str>) -> Result<(), String> {
    let Some(signer) = claim_signer else {
        return Ok(());
    };
    match &manifest.pubkey {
        Some(pk) if hex(pk) == signer => Ok(()),
        Some(pk) => Err(format!(
            "claim signer {signer} does not match manifest signer {}: \
             the claim was not signed for this artifact",
            hex(pk)
        )),
        None => Err(format!(
            "claim signer {signer} names an unsigned manifest {}: \
             the claim cannot bind an unsigned artifact",
            hex(&manifest.identity_digest())
        )),
    }
}

/// D24 payload-digest-to-artifact binding: the deployed bytes must be the
/// `.avm` cell the signed bundle claim measured. The cell's derivation hash
/// carries the bundle's `cps.sha256` digest, and the cell trailer must verify
/// under the claim signer, so a claim cannot authorize another artifact even
/// when the same signer signs both.
fn bind_claim_to_artifact(
    claim: &serde_json::Value,
    artifact: &[u8],
) -> Result<(), String> {
    let signer = claim["signer"]
        .as_str()
        .ok_or_else(|| "claim report has no signer to bind the artifact".to_string())?;
    let claimed_cps = claim["cps_sha256"]
        .as_str()
        .ok_or_else(|| {
            "claim carries no bundle CPS digest (a channel claim is not a deployment bundle claim): \
             cannot bind the deployed artifact"
                .to_string()
        })?;
    let expected = unhex(claimed_cps).map_err(|e| format!("claim cps.sha256: {e}"))?;
    if expected.len() != 32 {
        return Err(format!(
            "claim cps.sha256 `{claimed_cps}` is not a 32-byte digest"
        ));
    }
    let view = avm_manifest::cell_builder::CellView::parse(artifact).map_err(|e| {
        format!(
            "claim binds a deployed .avm cell, but the artifact is not a readable cell: {e}"
        )
    })?;
    let actual = hex(&view.drv_hash);
    if actual != claimed_cps {
        return Err(format!(
            "claim cps.sha256 {claimed_cps} does not match the deployed cell derivation {actual}: \
             the claim was not signed for this artifact"
        ));
    }
    let verifying_key = unhex_bytes(signer).map_err(|e| format!("claim signer: {e}"))?;
    view.verify_signature(&verifying_key).map_err(|e| {
        format!(
            "deployed cell signature does not verify under the claim signer {signer}: {e}"
        )
    })?;
    Ok(())
}

/// `claim sign|verify` — the same gate `deploy` runs, without a deployment.
/// This is what the D24 claim-manifest CI job and an operator's review use.
fn cmd_claim(_ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let Some(sub) = args.first() else {
        return Err("claim needs `sign` or `verify`".to_string());
    };
    let rest = &args[1..];
    let report = match sub.as_str() {
        "sign" => sign_bundle_claim(rest)?,
        "verify" => {
            let path = flag(rest, "--claim")
                .or_else(|| positionals(rest).first().copied())
                .ok_or_else(|| "claim verify needs an envelope (`--claim FILE`)".to_string())?;
            verify_bundle_claim(rest, path)?
        }
        other => return Err(format!("claim subcommand `{other}` is not sign or verify")),
    };
    Ok(report.to_string())
}

/// `deploy` — the deployment gate.
///
/// Besides switching `current` to a manifest's packs, this is where a D24
/// claim is signed or checked, and both happen *before* the switch:
///
/// * `--bundle FILE --sign SEED --epoch N` signs the emitted bundle manifest
///   (`umbrella --emit-bundle-manifest`) into an ML-DSA-65 envelope, written
///   to `--claim-out`;
/// * `--claim FILE --trust KEY...` verifies an envelope: signature by a
///   trusted key, policy epoch, age (stale) and future skew, then the
///   payload's evidence classes and `unbound` coverage.
///
/// A refusal exits non-zero with the reason and leaves the deployment root
/// untouched, so a stale or untrusted claim cannot become `current`.
fn cmd_deploy(_ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let id_hex = positionals(args)
        .first()
        .copied()
        .ok_or_else(|| "deploy needs a manifest hash".to_string())?;
    let id = unhex(id_hex).map_err(|e| e.to_string())?;

    let mut claim_report: Option<serde_json::Value> = None;
    let mut verified_claim: Option<serde_json::Value> = None;
    let mut claim_signer: Option<String> = None;

    // 1. Sign an emitted payload, if asked. The signer's clock and epoch are
    //    inside the signed message, so the verifier's freshness decision is
    //    the signer's and cannot be edited afterwards.
    match (flag(args, "--bundle"), flag(args, "--sign")) {
        (Some(_), Some(_)) => claim_report = Some(sign_bundle_claim(args)?),
        (None, None) => {}
        _ => return Err("--bundle and --sign must be given together".to_string()),
    }

    // 2. Verify a claim, if asked. Nothing about the deployment moves until
    //    the signature, freshness and the payload's evidence all pass.
    if let Some(path) = flag(args, "--claim") {
        let report = verify_bundle_claim(args, path)?;
        claim_signer = report["signer"].as_str().map(str::to_string);
        verified_claim = Some(report.clone());
        claim_report = Some(report);
    }

    let repo = pack_repo_from(args)?;
    // The manifest's own signature is checked before the gate, and a claim
    // must be signed by the manifest's signer: a claim for one artifact cannot
    // authorize another (or an unsigned one). Nothing in the root moves until
    // both pass.
    let manifest_bytes = block_on(repo.get_manifest(&id)).map_err(|e| e.to_string())?;
    let manifest = Manifest::from_bytes(&manifest_bytes)
        .map_err(|e| format!("manifest {}: {e}", hex(&id)))?;
    if manifest.identity_digest() != id {
        return Err(format!(
            "manifest {} does not hash to its identity",
            hex(&id)
        ));
    }
    let trust = trust_from(args)?;
    check_manifest_trust(&manifest, &trust)?;
    bind_claim_to_manifest(&manifest, claim_signer.as_deref())?;
    let deployment = Deployment::open(deployment_root(args)?);
    if let Some(report) = &verified_claim {
        let artifact = block_on(deployment.assemble_payload(&repo, &id))
            .map_err(|e| e.to_string())?;
        bind_claim_to_artifact(report, &artifact)?;
    }
    let report = block_on(deployment.deploy(&repo, &id)).map_err(|e| e.to_string())?;
    let mut out = serde_json::json!({
        "deployment": report.deployment,
        "manifest": hex(&report.manifest),
        "name": report.name,
        "version": report.version,
        "chunks": report.chunks,
        "packs": report.packs,
        "packs_fetched": report.packs_fetched,
        "previous": report.previous,
        "reused": report.reused,
        "remote": repo.label(),
        "note": "immutable packs are fetched once and shared; current is switched by one rename",
    });
    if let Some(claim) = claim_report {
        out["claim"] = claim;
    }
    Ok(out.to_string())
}

/// Every value of a repeatable flag, in argv order.
fn all_flags<'a>(args: &'a [String], name: &str) -> Vec<&'a str> {
    args.iter()
        .enumerate()
        .filter(|(_, a)| a.as_str() == name)
        .filter_map(|(i, _)| args.get(i + 1).map(String::as_str))
        .collect()
}

fn parse_claim_u64(args: &[String], name: &str) -> Result<Option<u64>, String> {
    match flag(args, name) {
        Some(value) => value
            .parse::<u64>()
            .map(Some)
            .map_err(|e| format!("{name} must be an unsigned integer: {e}")),
        None => Ok(None),
    }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cmd_rollback(_ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let deployment = Deployment::open(deployment_root(args)?);
    let report = deployment.rollback().map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "from": report.from,
        "to": report.to,
        "note": "current was switched by one rename to the predecessor deployment",
    })
    .to_string())
}

fn cmd_deployment_status(_ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let deployment = Deployment::open(deployment_root(args)?);
    let status = deployment.status().map_err(|e| e.to_string())?;
    Ok(match status {
        Some(info) => serde_json::json!({
            "current": info.id,
            "manifest": hex(&info.manifest),
            "name": info.name,
            "version": info.version,
            "packs": info.packs,
            "previous": info.previous,
        })
        .to_string(),
        None => serde_json::json!({ "current": serde_json::Value::Null }).to_string(),
    })
}

/// Store-derived presence: built-cell ids recorded by manifests.
struct StorePresence(HashSet<[u8; 32]>);
impl Presence for StorePresence {
    fn contains_id(&self, id: &[u8; 32]) -> bool {
        self.0.contains(id)
    }
}

/// Store-derived freshness records: `name -> (drv_hash, closure)` from
/// manifests that carry both. The memo adopts a record only when the
/// plan-side closure matches, so a stale record is inert.
struct StoreClosures(std::collections::HashMap<String, Vec<(DerivationId, DerivationId)>>);
impl ClosureIndex for StoreClosures {
    fn lookup(&self, name: &str) -> Vec<(DerivationId, DerivationId)> {
        self.0.get(name).cloned().unwrap_or_default()
    }
}

/// Hydrate a cell through the hot store; returns payload + stats for the
/// caller (main prints, tests assert).
/// A provider cell from the store, found by the derivation id the plan
/// resolved. A manifest records the derivation it was built for, so the id is
/// the lookup key — there is no filename that could be substituted. More than
/// one manifest for the same derivation is refused as ambiguous rather than
/// picked by directory order.
fn store_cell_by_derivation(ctx: &Ctx, name: &str, drv: &[u8; 32]) -> Result<Vec<u8>, String> {
    let store = open_store(ctx)?;
    let mut hits = Vec::new();
    for id in store.list_manifests().map_err(|e| e.to_string())? {
        let m = store.get_manifest(&id).map_err(|e| e.to_string())?;
        if m.drv_hash.as_ref() == Some(drv) {
            hits.push(id);
        }
    }
    match hits.len() {
        0 => Err(format!(
            "the store has no cell for derivation `{name}` ({}) — build it first",
            hex(drv)
        )),
        1 => {
            let limit = hot_limit_from_env()?;
            hydrate_get(ctx, &hex(&hits[0]), limit, &TrustOpts::default())
                .map(|(bytes, _, _)| bytes)
        }
        n => Err(format!(
            "the store holds {n} cells for derivation `{name}` ({}) — refusing an \
             ambiguous provider",
            hex(drv)
        )),
    }
}

/// Signature trust a command was asked to enforce (Sprint 6.3). `require`
/// demands a valid signature; `signers` additionally demands that a listed
/// ML-DSA-65 key signed it. Empty + false is the legacy permissive mode.
#[derive(Debug, Default, Clone)]
struct TrustOpts {
    require: bool,
    signers: Vec<Vec<u8>>,
}

impl TrustOpts {
    fn is_enforced(&self) -> bool {
        self.require || !self.signers.is_empty()
    }
}

/// Decode a hex string of any even length. `engine::unhex` is the 32-byte
/// digest decoder; an ML-DSA-65 verifying key is 1952 bytes, so key flags
/// need their own reader.
fn unhex_bytes(s: &str) -> Result<Vec<u8>, String> {
    if s.len() % 2 != 0 {
        return Err(format!("hex string has an odd length ({})", s.len()));
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = (pair[0] as char)
            .to_digit(16)
            .ok_or_else(|| "non-hex character".to_string())? as u8;
        let lo = (pair[1] as char)
            .to_digit(16)
            .ok_or_else(|| "non-hex character".to_string())? as u8;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn trust_from(args: &[String]) -> Result<TrustOpts, String> {
    let mut trust = TrustOpts {
        require: args.iter().any(|a| a == "--require-signatures"),
        signers: Vec::new(),
    };
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--allow-signer" {
            let h = args.get(i + 1).ok_or_else(|| {
                "--allow-signer needs a hex-encoded ML-DSA-65 verifying key".to_string()
            })?;
            let raw = unhex_bytes(h).map_err(|e| format!("bad --allow-signer: {e}"))?;
            if raw.len() != avm_exec::cell_builder::ML_DSA_65_VERIFYING_KEY_LEN {
                return Err(format!(
                    "--allow-signer must be {} bytes of hex ({} hex chars), got {}",
                    avm_exec::cell_builder::ML_DSA_65_VERIFYING_KEY_LEN,
                    avm_exec::cell_builder::ML_DSA_65_VERIFYING_KEY_LEN * 2,
                    raw.len()
                ));
            }
            trust.signers.push(raw);
            i += 2;
        } else {
            i += 1;
        }
    }
    Ok(trust)
}

/// Apply a signature policy to a manifest *before* it may be stored or
/// mapped locally (a pull and a provider lookup both pass through here).
fn check_manifest_trust(manifest: &Manifest, trust: &TrustOpts) -> Result<(), String> {
    match (&manifest.pubkey, &manifest.signature) {
        (Some(_), Some(_)) => {
            avm_cas::crypto::verify_manifest(manifest).map_err(|e| e.to_string())?;
        }
        (None, None) if !trust.is_enforced() => return Ok(()),
        _ => {
            return Err(format!(
                "manifest {} is unsigned and a trusted signer is required",
                hex(&manifest.identity_digest())
            ))
        }
    }
    if !trust.signers.is_empty() {
        let pk = manifest
            .pubkey
            .as_ref()
            .expect("signed manifest carries its key");
        if !trust.signers.iter().any(|trusted| trusted == pk) {
            return Err(format!(
                "manifest {} is signed by untrusted key {}",
                hex(&manifest.identity_digest()),
                hex(&pk)
            ));
        }
    }
    Ok(())
}

fn hydrate_get(
    ctx: &Ctx,
    id_hex: &str,
    limit: u64,
    trust: &TrustOpts,
) -> Result<(Vec<u8>, HotStats, Manifest), String> {
    let id = unhex(id_hex).map_err(|e| e.to_string())?;
    let store = Arc::new(open_store(ctx)?);
    let manifest = store.get_manifest(&id).map_err(|e| e.to_string())?;
    // The store enforces the same policy; checking here as well names the
    // failure before any mapping is reserved.
    check_manifest_trust(&manifest, trust)?;
    let hot = HotStore::new(
        store.clone(),
        limit,
        hot_dir_from_env(),
        trust.require || !trust.signers.is_empty(),
    )
    .map_err(|e| e.to_string())?
    .with_allowed_signers(trust.signers.clone());
    let bytes = hot.read_cell(&id).map_err(|e| e.to_string())?;
    Ok((bytes, hot.stats(), manifest))
}

fn cmd_get(ctx: &Ctx, args: &[String]) -> Result<String, String> {
    let id_hex = *positionals(args)
        .first()
        .ok_or_else(|| "get needs a manifest hash".to_string())?;
    let limit = match flag(args, "--hot-limit") {
        Some(v) => parse_size(v)?,
        None => hot_limit_from_env()?,
    };
    let trust = trust_from(args)?;
    let (bytes, stats, manifest) = hydrate_get(ctx, id_hex, limit, &trust)?;
    match flag(args, "-o") {
        Some(out) => {
            std::fs::write(out, &bytes).map_err(|e| format!("write {out}: {e}"))?;
            Ok(serde_json::json!({
                "wrote": out.to_string(),
                "bytes": bytes.len(),
                "name": manifest.name,
                "hot_usage_bytes": stats.usage,
                "hot_cells": stats.cells,
            })
            .to_string())
        }
        None => {
            use std::io::Write;
            std::io::stdout()
                .write_all(&bytes)
                .map_err(|e| format!("stdout: {e}"))?;
            Ok(format!(
                "{} bytes hydrated (hot usage {} / {})",
                bytes.len(),
                stats.usage,
                stats.capacity
            ))
        }
    }
}

// ── tests (each exercises a real command path) ───────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    struct TempStore {
        _dir: tempfile::TempDir,
        ctx: Ctx,
    }
    // tempfile is a dev-dep of avm-cas only; re-create the need here.
    impl TempStore {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("tempdir");
            let ctx = Ctx::at(dir.path().join("store"), dir.path().join("prefix"));
            TempStore { _dir: dir, ctx }
        }
    }

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).unwrap();
    }

    /// `serve` is checked for what it refuses before it binds: the serving
    /// itself is measured in `avm-cas`'s `pack_serve.rs`, against a real
    /// `http2://` client, so a CLI test here would only re-assert the port.
    #[test]
    fn serve_refuses_a_missing_origin_or_region() {
        let ts = TempStore::new();
        let origin = ts._dir.path().join("origin");
        let origin = format!("fs:{}", origin.display());

        let error = cmd_serve(&ts.ctx, &[]).unwrap_err();
        assert!(error.contains("--origin"), "{error}");

        let error = cmd_serve(&ts.ctx, &["--origin".to_string(), origin.clone()]).unwrap_err();
        assert!(error.contains("--region"), "{error}");

        let error = cmd_serve(
            &ts.ctx,
            &[
                "--origin".to_string(),
                origin,
                "--region".to_string(),
                "nope".to_string(),
            ],
        )
        .unwrap_err();
        assert!(error.contains("NAME=LOCATOR"), "{error}");
    }

    /// A full pull through `avm-pkg serve`: the manifest, the lookup and the
    /// pack all come from the regional front, which is what makes the front a
    /// replacement for the origin rather than a byte cache beside it.
    #[test]
    fn a_full_pull_is_answered_through_the_served_ring() {
        let ts = TempStore::new();
        let root = ts._dir.path();
        let origin = root.join("origin");
        std::fs::create_dir_all(&origin).unwrap();
        let region = root.join("region-a");
        std::fs::create_dir_all(&region).unwrap();

        let chunks: Vec<Vec<u8>> = (0..3)
            .map(|index| format!("chunk-{index}:").repeat(64).into_bytes())
            .collect();
        let mut writer = PackWriter::new();
        for chunk in &chunks {
            writer.add(chunk);
        }
        let pack = writer.finish(None);
        let origin_repo = PackRepo::open(&format!("fs:{}", origin.display())).unwrap();
        block_on(origin_repo.put_pack(&pack)).unwrap();

        let mut manifest = Manifest::new("demo", "1.0.0");
        for chunk in &chunks {
            manifest.chunks.push(*blake3::hash(chunk).as_bytes());
        }
        manifest.total_size = chunks.iter().map(|chunk| chunk.len() as u64).sum();
        let id = manifest.identity_digest();
        block_on(origin_repo.put_manifest(&id, &manifest.to_bytes())).unwrap();

        let proxy = Arc::new(
            RegionalProxy::new(
                vec![(
                    "a".to_string(),
                    PackRepo::open(&format!("fs:{}", region.display())).unwrap(),
                )],
                origin_repo,
            )
            .unwrap(),
        );
        let (server, addr) = RegionalServer::bind("127.0.0.1:0", proxy).unwrap();
        std::thread::spawn(move || {
            let _ = block_on(server.serve());
        });

        let out = cmd_pull(
            &ts.ctx,
            &[hex(&id), "--remote".into(), format!("http2://{addr}")],
        )
        .expect("the regional front answers a full pull");
        let report: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(report["chunks_fetched"], 3, "{out}");
        assert_eq!(report["packs_fetched"], 1, "{out}");

        let store = open_store(&ts.ctx).unwrap();
        for chunk in &chunks {
            assert!(
                store.has_chunk(blake3::hash(chunk).as_bytes()),
                "a chunk of the manifest is missing from the store"
            );
        }
    }

    /// `--legacy` is the shipped caller for `avm_cas::LegacyAdapter`: the same
    /// push and pull as the pack-native path, driven through the v1
    /// `RemoteTransport` calls, over a real `fs:` pack repository.
    #[test]
    fn legacy_flag_runs_the_v1_transport_over_a_pack_repository() {
        let ts = TempStore::new();
        let payload = vec![0x5Au8; 300 * 1024];
        let file = ts._dir.path().join("cell.bin");
        write(&file, &payload);
        let put_out = cmd_put(
            &ts.ctx,
            &[file.display().to_string(), "--name".into(), "legacy".into()],
        )
        .unwrap();
        let id = put_out.split_whitespace().next().unwrap().to_string();

        let repo = ts._dir.path().join("repo");
        let remote = format!("fs:{}", repo.display());
        let push = cmd_push(
            &ts.ctx,
            &[
                id.clone(),
                "--remote".into(),
                remote.clone(),
                "--legacy".into(),
            ],
        )
        .unwrap();
        assert!(push.contains("\"via\":\"legacy-adapter\""), "{push}");
        assert!(
            push.contains("\"pack\":\"") && !push.contains("\"pack\":null"),
            "the adapter reports the pack it wrote: {push}"
        );
        let packs: Vec<_> = std::fs::read_dir(repo.join("packs"))
            .unwrap()
            .filter_map(|entry| Some(entry.ok()?.file_name()))
            .collect();
        assert_eq!(packs.len(), 1, "one pack for the whole cell: {packs:?}");

        // The repository now holds every chunk, so a second push travels
        // nothing — the adapter asks before it reads.
        let again = cmd_push(
            &ts.ctx,
            &[
                id.clone(),
                "--remote".into(),
                remote.clone(),
                "--legacy".into(),
            ],
        )
        .unwrap();
        assert!(again.contains("\"chunks_sent\":0"), "{again}");

        // Read-through into a fresh store: the chunks come back as the ranges
        // the plan named, and the manifest is persisted last (fail-closed).
        let dst = Ctx::at(ts._dir.path().join("dst"), ts._dir.path().join("prefix"));
        let out = ts._dir.path().join("out.bin");
        let pull = cmd_pull(
            &dst,
            &[
                id.clone(),
                "--remote".into(),
                remote.clone(),
                "--legacy".into(),
                "-o".into(),
                out.display().to_string(),
            ],
        )
        .unwrap();
        assert!(pull.contains("\"via\":\"legacy-adapter\""), "{pull}");
        assert_eq!(
            std::fs::read(&out).unwrap(),
            payload,
            "bytes must roundtrip"
        );

        // Pulling again into the same store lacks nothing.
        let again = cmd_pull(&dst, &[id, "--remote".into(), remote, "--legacy".into()]).unwrap();
        assert!(again.contains("\"chunks_fetched\":0"), "{again}");
    }

    #[test]
    fn legacy_flag_refuses_a_chunk_cache_url_and_pack_signing() {
        let ts = TempStore::new();
        let error = cmd_push(
            &ts.ctx,
            &[
                hex(&[1u8; 32]),
                "--remote".into(),
                "http://127.0.0.1:9".into(),
                "--legacy".into(),
            ],
        )
        .unwrap_err();
        assert!(error.contains("pack locator"), "{error}");

        let file = ts._dir.path().join("cell.bin");
        write(&file, b"a cell to push");
        let put_out = cmd_put(&ts.ctx, &[file.display().to_string()]).unwrap();
        let id = put_out.split_whitespace().next().unwrap().to_string();
        let repo = ts._dir.path().join("repo");
        let error = cmd_push(
            &ts.ctx,
            &[
                id,
                "--remote".into(),
                format!("fs:{}", repo.display()),
                "--legacy".into(),
                "--pack-key".into(),
                hex(&[2u8; 32]),
            ],
        )
        .unwrap_err();
        assert!(error.contains("unsigned"), "{error}");
    }

    /// The TLS pair is all-or-nothing and is read before the port is bound:
    /// half a pair, or a pair that does not load, must not look like a
    /// successful start on cleartext. The front itself is measured against a
    /// real `https://` client in `avm-cas`'s `pack_serve.rs`.
    #[test]
    fn serve_refuses_half_a_tls_pair_and_an_unreadable_certificate() {
        let ts = TempStore::new();
        let origin = format!("fs:{}", ts._dir.path().join("origin").display());
        let region = format!("a={origin}");

        let error = cmd_serve(
            &ts.ctx,
            &[
                "--origin".into(),
                origin.clone(),
                "--region".into(),
                region.clone(),
                "--tls-cert".into(),
                "/tmp/cert.pem".into(),
            ],
        )
        .unwrap_err();
        assert!(error.contains("--tls-key"), "{error}");

        let error = cmd_serve(
            &ts.ctx,
            &[
                "--origin".into(),
                origin,
                "--region".into(),
                region,
                "--tls-key".into(),
                "/tmp/key.pem".into(),
            ],
        )
        .unwrap_err();
        assert!(error.contains("--tls-cert"), "{error}");

        let missing = ts._dir.path().join("absent.pem");
        let error = cmd_serve(
            &ts.ctx,
            &[
                "--origin".into(),
                format!("fs:{}", ts._dir.path().join("origin").display()),
                "--region".into(),
                "a=fs:unused".into(),
                "--listen".into(),
                "127.0.0.1:0".into(),
                "--tls-cert".into(),
                missing.display().to_string(),
                "--tls-key".into(),
                missing.display().to_string(),
            ],
        )
        .unwrap_err();
        assert!(
            error.contains(&missing.display().to_string()),
            "an unreadable certificate was not named: {error}"
        );
    }

    #[test]
    fn put_get_stat_roundtrip_through_commands() {
        let ts = TempStore::new();
        let payload = vec![0xABu8; 300 * 1024];
        let f = ts._dir.path().join("cell.bin");
        write(&f, &payload);

        let out = cmd_init(&ts.ctx).unwrap();
        assert!(out.contains("initialized"));

        let put_out = cmd_put(
            &ts.ctx,
            &[
                f.display().to_string(),
                "--name".into(),
                "demo".into(),
                "--version".into(),
                "1.2.3".into(),
                "--drv".into(),
                hex(&[7u8; 32]),
            ],
        )
        .unwrap();
        let id_hex: String = put_out.split_whitespace().next().unwrap().to_string();
        assert_eq!(id_hex.len(), 64);

        let stat = cmd_stat(&ts.ctx, std::slice::from_ref(&id_hex)).unwrap();
        assert!(stat.contains("\"name\":\"demo\""), "{stat}");
        assert!(stat.contains("\"version\":\"1.2.3\""), "{stat}");
        assert!(
            stat.contains(&format!("\"drv_hash\":\"{}\"", hex(&[7u8; 32]))),
            "{stat}"
        );

        let out_file = ts._dir.path().join("out.bin");
        let get_out = cmd_get(
            &ts.ctx,
            &[id_hex.clone(), "-o".into(), out_file.display().to_string()],
        )
        .unwrap();
        assert!(get_out.contains(&format!("\"bytes\":{}", payload.len())));
        assert_eq!(
            std::fs::read(&out_file).unwrap(),
            payload,
            "bytes must roundtrip"
        );
    }

    #[test]
    fn signed_put_verifies() {
        let ts = TempStore::new();
        let f = ts._dir.path().join("s.bin");
        write(&f, b"signed payload");
        let seed = hex(&[42u8; 32]);
        let put_out = cmd_put(
            &ts.ctx,
            &[f.display().to_string(), "--sign".into(), seed.clone()],
        )
        .unwrap();
        assert!(put_out.contains("signed"), "{put_out}");
        let id_hex = put_out.split_whitespace().next().unwrap();
        let store = open_store(&ts.ctx).unwrap();
        let m = store.get_manifest(&unhex(id_hex).unwrap()).unwrap();
        avm_cas::crypto::verify_manifest(&m).expect("command-signed manifest verifies");
    }

    #[test]
    fn gc_dry_run_counts_without_mutation() {
        let ts = TempStore::new();
        let a = ts._dir.path().join("a.bin");
        let b = ts._dir.path().join("b.bin");
        write(&a, &[1u8; 1024 * 1024]);
        write(&b, &[2u8; 1024 * 1024]);
        cmd_put(&ts.ctx, &[a.display().to_string()]).unwrap();
        let put_b = cmd_put(&ts.ctx, &[b.display().to_string()]).unwrap();
        let id_b = put_b.split_whitespace().next().unwrap().to_string();

        let dry = cmd_gc(&ts.ctx, &["--dry-run".into()]).unwrap();
        assert!(dry.contains("\"dead_chunks\":0"), "both live: {dry}");

        // Drop one root (store-level operation; CLI `rm` is not a spec'd
        // command), then dry-run shows dead chunks and gc reclaims them.
        let store = open_store(&ts.ctx).unwrap();
        store.drop_manifest(&unhex(&id_b).unwrap()).unwrap();
        let dry2 = cmd_gc(&ts.ctx, &["--dry-run".into()]).unwrap();
        assert!(dry2.contains("\"dead_chunks\":"), "{dry2}");
        let dead: u64 = serde_json::from_str::<serde_json::Value>(&dry2).unwrap()["dead_chunks"]
            .as_u64()
            .unwrap();
        assert!(dead > 0);

        let report = cmd_gc(&ts.ctx, &[]).unwrap();
        assert!(report.contains("\"dead_chunks\":"), "{report}");
        // Live file still readable after compaction.
        let live = store.list_manifests().unwrap();
        assert_eq!(live.len(), 1);
    }

    #[test]
    fn drv_hash_and_eval_are_deterministic_and_report_store_tier() {
        let ts = TempStore::new();
        let plan_path = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan_path,
            r#"{"derivations":[
                {"name":"base","version":"1","builder_symbol":"stdenv.build","dependencies":[],"sources":["aa"],"env_vars":[]},
                {"name":"mid","version":"1","builder_symbol":"stdenv.build","dependencies":["base"],"sources":[],"env_vars":[["K","V"]]},
                {"name":"app","version":"1","builder_symbol":"stdenv.build","dependencies":["mid"],"sources":[],"env_vars":[]}
            ]}"#,
        )
        .unwrap();

        let h1 = cmd_drv_hash(&ts.ctx, &[plan_path.display().to_string()]).unwrap();
        let h2 = cmd_drv_hash(&ts.ctx, &[plan_path.display().to_string()]).unwrap();
        assert_eq!(h1, h2, "drv-hash must be byte-stable");
        assert!(h1.contains("\"app\""));

        // First eval: nothing in the store -> no store_hits.
        let e1 = cmd_eval(&ts.ctx, &[plan_path.display().to_string()]).unwrap();
        assert!(e1.contains("\"store_hits\":[]"), "{e1}");

        // Record mid's built cell with its drv_hash (as the builder will),
        // re-eval: store tier reports mid, ids unchanged.
        let mid_id = {
            let v: serde_json::Value = serde_json::from_str(&h1).unwrap();
            unhex(v["resolved"]["mid"].as_str().unwrap()).unwrap()
        };
        let store = open_store(&ts.ctx).unwrap();
        let mut m = store
            .put_buffer("mid", "1", b"built-mid", Some(mid_id))
            .unwrap();
        avm_cas::crypto::sign_manifest(&mut m, &signing_key_from_seed(&[1u8; 32])).unwrap();
        store.put_manifest(&m).unwrap();

        let e2 = cmd_eval(&ts.ctx, &[plan_path.display().to_string()]).unwrap();
        assert!(e2.contains("\"store_hits\":[\"mid\"]"), "{e2}");
        let t1: serde_json::Value = serde_json::from_str(&e1).unwrap();
        let t2: serde_json::Value = serde_json::from_str(&e2).unwrap();
        assert_eq!(t1["target"], t2["target"], "store tier may not move ids");
    }

    // ── build / push / pull ──────────────────────────────────────────

    /// Minimal `AVCE` container: one function, no relocs, no imports.
    fn avce_bytes() -> Vec<u8> {
        fn put_str(b: &mut Vec<u8>, s: &str) {
            b.extend_from_slice(&(s.len() as u32).to_le_bytes());
            b.extend_from_slice(s.as_bytes());
        }
        let body = [0xB8u8, 0x07, 0x00, 0x00, 0x00, 0xC3];
        let mut b = Vec::new();
        b.extend_from_slice(&0x4156_4345u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        put_str(&mut b, "x86_64");
        b.extend_from_slice(&1u32.to_le_bytes());
        put_str(&mut b, "run");
        b.extend_from_slice(&(body.len() as u32).to_le_bytes());
        b.extend_from_slice(&body);
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b
    }

    /// `stdenv.build` end to end: a source ingested through `put`, a stage
    /// script that reads it and writes `$out`, and an output addressed by a
    /// digest that a second run reproduces and the store can serve back.
    #[test]
    fn build_derivation_unpacks_runs_and_stores_the_output() {
        let ts = TempStore::new();
        cmd_init(&ts.ctx).unwrap();

        // A real source archive, written by the executor's canonical writer.
        let src_dir = ts._dir.path().join("src-tree");
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(src_dir.join("hello.txt"), b"hello from a source").unwrap();
        let (tar, _, _) = avm_exec::canonical_archive(&src_dir).unwrap();
        let tar_path = ts._dir.path().join("src.tar");
        write(&tar_path, &tar);
        let put = cmd_put(
            &ts.ctx,
            &[
                tar_path.display().to_string(),
                "--name".into(),
                "src".into(),
                "--version".into(),
                "1".into(),
            ],
        )
        .unwrap();
        let source_digest = put.split_whitespace().next().unwrap().to_string();

        let plan = ts._dir.path().join("plan.json");
        let plan_json = serde_json::json!({
            "derivations": [{
                "name": "demo",
                "version": "1",
                "builder_symbol": "stdenv.build",
                "dependencies": [],
                "sources": [source_digest],
                "env_vars": [["GREETING", "hi"]],
            }]
        });
        std::fs::write(&plan, plan_json.to_string()).unwrap();
        let script = ts._dir.path().join("build.sh");
        write(
            &script,
            b"mkdir -p \"$out/sub\"\ncat hello.txt > \"$out/hello\"\nprintf '%s' \"$GREETING\" > \"$out/sub/greeting\"\n",
        );
        let work = ts._dir.path().join("work");
        let build = || {
            let json = cmd_build_derivation(
                &ts.ctx,
                &[
                    plan.display().to_string(),
                    "--name".into(),
                    "demo".into(),
                    "--script".into(),
                    script.display().to_string(),
                    "--work".into(),
                    work.display().to_string(),
                ],
            )
            .unwrap();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()
        };
        let first = build();
        assert_eq!(first["status"], "success");
        assert_eq!(first["files"], 2);
        assert_eq!(first["tree_digest"].as_str().unwrap().len(), 64);

        // The output archive is in the store under the reported manifest.
        let stored = first["stored_digest"].as_str().expect("stored output");
        let store = open_store(&ts.ctx).unwrap();
        let manifest = store.get_manifest(&unhex(stored).unwrap()).unwrap();
        let archive = store.read_assembled(&manifest).unwrap();
        assert_eq!(manifest.total_size as usize, archive.len());
        assert!(
            String::from_utf8_lossy(&archive).contains("sub/greeting"),
            "the stored archive holds the output tree"
        );

        // A second build of the same stage produces the same address.
        assert_eq!(first["tree_digest"], build()["tree_digest"]);
    }

    /// `build-chain` reuses an unchanged stage's stored output and rebuilds the
    /// stage whose script changed, without disturbing its dependency.
    #[test]
    fn build_chain_rebuilds_only_the_stage_whose_script_changed() {
        let ts = TempStore::new();
        cmd_init(&ts.ctx).unwrap();
        let scripts = ts._dir.path().join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        write(
            &scripts.join("alpha.sh"),
            b"mkdir -p \"$out\"\nprintf 'a1' > \"$out/value\"\n",
        );
        let beta = scripts.join("beta.sh");
        write(
            &beta,
            b"mkdir -p \"$out\"\ncat \"$AVM_ALPHA_OUT/value\" > \"$out/copy\"\nprintf 'b1' > \"$out/marker\"\n",
        );
        let plan = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan,
            serde_json::json!({
                "derivations": [
                    {"name": "alpha", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": [], "sources": [], "env_vars": []},
                    {"name": "beta", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": ["alpha"], "sources": [], "env_vars": []},
                ]
            })
            .to_string(),
        )
        .unwrap();
        let work = ts._dir.path().join("work");
        let run = || {
            let json = cmd_build_chain(
                &ts.ctx,
                &[
                    plan.display().to_string(),
                    "--scripts".into(),
                    scripts.display().to_string(),
                    "--work".into(),
                    work.display().to_string(),
                ],
            )
            .unwrap();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()
        };
        let stage = |report: &serde_json::Value, name: &str| {
            report["stages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["derivation"] == name)
                .unwrap()
                .clone()
        };

        let first = run();
        assert_eq!(first["guest_work_root"], serde_json::Value::Null);
        assert_eq!(
            stage(&first, "alpha")["guest_work_root"],
            serde_json::Value::Null,
            "a degraded run has no guest root to name"
        );
        assert_eq!(
            stage(&first, "alpha")["work_root"],
            work.join("stages/alpha").display().to_string(),
            "each stage names the host directory it ran in"
        );
        assert_eq!(stage(&first, "alpha")["cached"], false);
        assert_eq!(stage(&first, "beta")["status"], "success");
        assert_eq!(stage(&first, "beta")["cached"], false);

        let second = run();
        assert_eq!(stage(&second, "alpha")["cached"], true);
        assert_eq!(stage(&second, "beta")["cached"], true);
        assert_eq!(
            stage(&second, "beta")["stored_digest"],
            stage(&first, "beta")["stored_digest"],
            "an unchanged stage resolves to the same stored output"
        );

        // Editing only beta's script must rebuild beta and leave alpha cached.
        write(
            &beta,
            b"mkdir -p \"$out\"\ncat \"$AVM_ALPHA_OUT/value\" > \"$out/copy\"\nprintf 'b2' > \"$out/marker\"\n",
        );
        let third = run();
        assert_eq!(
            stage(&third, "alpha")["cached"],
            true,
            "alpha's script and inputs did not change"
        );
        assert_eq!(
            stage(&third, "beta")["cached"],
            false,
            "editing beta.sh must invalidate beta's stored output"
        );
        assert_ne!(
            stage(&third, "beta")["stored_digest"],
            stage(&second, "beta")["stored_digest"],
            "the rebuilt stage has a new stored output"
        );
        assert_eq!(
            std::fs::read_to_string(work.join("stages/beta/out/marker")).unwrap(),
            "b2",
            "the rebuilt stage ran the edited script"
        );
    }

    /// A stage's support files are inputs of its derivation: editing one
    /// rebuilds the stage even though its script text did not change, so a
    /// cached output cannot outlive the check that produced it.
    #[test]
    fn build_chain_rebuilds_when_a_stage_support_file_changes() {
        let ts = TempStore::new();
        cmd_init(&ts.ctx).unwrap();
        let scripts = ts._dir.path().join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        write(
            &scripts.join("alpha.sh"),
            b"mkdir -p \"$out\"\ncat \"$AVM_STAGE_DIR/helper\" > \"$out/helper\"\n",
        );
        let helper = scripts.join("helper");
        write(&helper, b"first\n");
        let plan = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan,
            serde_json::json!({
                "derivations": [
                    {"name": "alpha", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": [], "sources": [], "env_vars": []},
                ]
            })
            .to_string(),
        )
        .unwrap();
        let work = ts._dir.path().join("work");
        let run = || {
            let json = cmd_build_chain(
                &ts.ctx,
                &[
                    plan.display().to_string(),
                    "--scripts".into(),
                    scripts.display().to_string(),
                    "--work".into(),
                    work.display().to_string(),
                ],
            )
            .unwrap();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()
        };

        let support = stage_support_digest(&scripts).unwrap();
        let first = run();
        assert_eq!(first["stages"][0]["cached"], false);
        assert_eq!(
            first["stages"][0]["support_digest"], support,
            "the report names the digest the stage's hash folded in"
        );
        assert_eq!(
            std::fs::read_to_string(work.join("stages/alpha/out/helper")).unwrap(),
            "first\n"
        );

        // Unchanged inputs, including the support file, are a cache hit.
        let second = run();
        assert_eq!(second["stages"][0]["cached"], true);
        assert_eq!(second["stages"][0]["support_digest"], support);

        write(&helper, b"second\n");
        let changed = stage_support_digest(&scripts).unwrap();
        assert_ne!(
            changed, support,
            "editing the helper must change the digest"
        );
        let third = run();
        assert_eq!(
            third["stages"][0]["cached"], false,
            "editing a support file must invalidate the stage that calls it"
        );
        assert_eq!(
            third["stages"][0]["support_digest"], changed,
            "the miss reports the digest that replaced the cached one"
        );
        assert_eq!(
            std::fs::read_to_string(work.join("stages/alpha/out/helper")).unwrap(),
            "second\n",
            "the rebuilt stage reads the edited support file"
        );
    }

    /// The invalidation rule holds inside the hermetic root too: cached stages
    /// are hydrated from the store by the runner's `tar`, an unchanged stage is
    /// not re-run, and editing one script rebuilds only that stage. The stage
    /// scripts use shell builtins only, since a hermetic root has no `cat` or
    /// `mkdir` on its `PATH`; on a host that grants no pivot tier the
    /// degradation is recorded instead of asserted away.
    #[test]
    fn build_chain_rebuilds_only_the_changed_stage_inside_the_hermetic_root() {
        let probe = avm_exec::Runner::new(
            avm_exec::Sandbox::new(
                serde_json::json!([]),
                "permit(principal, action, resource);",
            )
            .unwrap(),
        )
        .hermetic(true);
        if !probe.hermetic_active() {
            eprintln!(
                "host grants no pivot tier ({:?}); hermetic chain reuse not demonstrated here",
                probe.isolation()
            );
            return;
        }
        let ts = TempStore::new();
        cmd_init(&ts.ctx).unwrap();
        let scripts = ts._dir.path().join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        write(&scripts.join("alpha.sh"), b"printf 'a1' > \"$out/value\"\n");
        let beta = scripts.join("beta.sh");
        write(
            &beta,
            b"read -r v < \"$AVM_ALPHA_OUT/value\"\nprintf '%s' \"$v\" > \"$out/copy\"\nprintf 'b1' > \"$out/marker\"\n",
        );
        let plan = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan,
            serde_json::json!({
                "derivations": [
                    {"name": "alpha", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": [], "sources": [], "env_vars": []},
                    {"name": "beta", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": ["alpha"], "sources": [], "env_vars": []},
                ]
            })
            .to_string(),
        )
        .unwrap();
        let work = ts._dir.path().join("work");
        let run = || {
            let json = cmd_build_chain(
                &ts.ctx,
                &[
                    plan.display().to_string(),
                    "--scripts".into(),
                    scripts.display().to_string(),
                    "--work".into(),
                    work.display().to_string(),
                    "--hermetic".into(),
                ],
            )
            .unwrap();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()
        };
        let stage = |report: &serde_json::Value, name: &str| {
            report["stages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["derivation"] == name)
                .unwrap()
                .clone()
        };

        let first = run();
        assert_eq!(first["guest_work_root"], avm_exec::HERMETIC_WORK_ROOT);
        assert_eq!(
            stage(&first, "alpha")["guest_work_root"],
            format!("{}/stages/alpha", avm_exec::HERMETIC_WORK_ROOT),
            "the stage names the path its child saw, not the caller's --work"
        );
        assert_eq!(stage(&first, "alpha")["hermetic"], true);
        assert_eq!(stage(&first, "alpha")["cached"], false);
        assert_eq!(stage(&first, "beta")["status"], "success");
        assert_eq!(stage(&first, "beta")["cached"], false);
        assert_eq!(
            std::fs::read_to_string(work.join("stages/beta/out/copy")).unwrap(),
            "a1",
            "the dependent read its dependency's bound output inside the root"
        );

        let second = run();
        assert_eq!(stage(&second, "alpha")["cached"], true);
        assert_eq!(stage(&second, "beta")["cached"], true);
        assert_eq!(
            stage(&second, "beta")["stored_digest"],
            stage(&first, "beta")["stored_digest"],
            "a hydrated stage keeps the stored output it was built as"
        );

        write(
            &beta,
            b"read -r v < \"$AVM_ALPHA_OUT/value\"\nprintf '%s' \"$v\" > \"$out/copy\"\nprintf 'b2' > \"$out/marker\"\n",
        );
        let third = run();
        assert_eq!(
            stage(&third, "alpha")["cached"],
            true,
            "alpha's script and inputs did not change"
        );
        assert_eq!(
            stage(&third, "beta")["cached"],
            false,
            "editing beta.sh inside the root must invalidate beta's stored output"
        );
        assert_ne!(
            stage(&third, "beta")["stored_digest"],
            stage(&second, "beta")["stored_digest"],
            "the rebuilt stage has a new stored output"
        );
        assert_eq!(
            std::fs::read_to_string(work.join("stages/beta/out/marker")).unwrap(),
            "b2",
            "the rebuilt stage ran the edited script inside the root"
        );
    }

    /// A host program by name, for tests that need a real compiler.
    fn find_on_host_path(program: &str) -> Option<PathBuf> {
        let path = std::env::var_os("PATH")?;
        std::env::split_paths(&path)
            .map(|dir| dir.join(program))
            .find(|candidate| candidate.is_file())
    }

    /// One-shot loopback HTTP server for a source download.
    fn serve_source(body: Vec<u8>) -> String {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut socket) = stream else { continue };
                let mut head = [0u8; 2048];
                let _ = socket.read(&mut head);
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes());
                let _ = socket.write_all(&body);
                let _ = socket.flush();
            }
        });
        base
    }

    /// A translated plan's `source_urls` are hydrated by `build-chain` itself:
    /// the stage receives the verified bytes as a content-addressed source,
    /// and a mismatched sha256 refuses before the stage runs.
    #[test]
    fn build_chain_hydrates_a_plan_source_url() {
        use sha2::Digest;
        let ts = TempStore::new();
        cmd_init(&ts.ctx).unwrap();
        let body = b"from the mirror\n";
        let sha = sha2::Sha256::digest(body)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let base = serve_source(body.to_vec());
        let scripts = ts._dir.path().join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        write(
            &scripts.join("demo.sh"),
            b"cat source-0 > \"$out/copied\"\n",
        );
        let plan = ts._dir.path().join("plan.json");
        let entry = |sha: &str| {
            serde_json::json!({
                "derivations": [
                    {"name": "demo", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": [], "sources": [],
                     "source_urls": [{"url": format!("{base}/demo.tar.gz"), "sha256": sha}],
                     "env_vars": []},
                ]
            })
        };
        std::fs::write(&plan, entry(&sha).to_string()).unwrap();
        let args = vec![
            plan.display().to_string(),
            "--scripts".into(),
            scripts.display().to_string(),
            "--work".into(),
            ts._dir.path().join("work").display().to_string(),
        ];
        let report: serde_json::Value =
            serde_json::from_str(&cmd_build_chain(&ts.ctx, &args).unwrap()).unwrap();
        assert_eq!(report["stages"][0]["sources_hydrated"], 1);
        assert_eq!(
            std::fs::read_to_string(ts._dir.path().join("work/stages/demo/out/copied")).unwrap(),
            "from the mirror\n"
        );

        // A different pin refuses the bytes the server served, before any
        // stage script runs.
        std::fs::write(&plan, entry(&"0".repeat(64)).to_string()).unwrap();
        let error = cmd_build_chain(
            &ts.ctx,
            &[
                plan.display().to_string(),
                "--scripts".into(),
                scripts.display().to_string(),
                "--work".into(),
                ts._dir.path().join("refused").display().to_string(),
            ],
        )
        .unwrap_err();
        assert!(error.contains("plan pins"), "{error}");
        assert!(
            !ts._dir.path().join("refused/stages/demo/out/copied").exists(),
            "a refused source must not run the stage"
        );
    }

    /// Task 2.2 end to end: `build-chain` compiles a dependency through the
    /// merged sysroot, links the dependent with the wrapper's relative
    /// `$ORIGIN` RUNPATH, and the result runs once the two slots sit beside
    /// each other as they will after install.
    #[test]
    fn build_chain_links_a_dependency_through_the_merged_sysroot() {
        if find_on_host_path("cc").is_none() && find_on_host_path("gcc").is_none() {
            eprintln!("SKIP (explained gap, not a pass): no `cc`/`gcc` on the host PATH");
            return;
        }
        let ts = TempStore::new();
        cmd_init(&ts.ctx).unwrap();
        let scripts = ts._dir.path().join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        write(
            &scripts.join("base.sh"),
            b"mkdir -p \"$out/share\"\nprintf 'base\n' > \"$out/share/base\"\n",
        );
        write(
            &scripts.join("libfoo.sh"),
            b"mkdir -p \"$out/lib\" \"$out/include\"\n\
              cat > foo.h <<'EOF'\n\
              int foo(void);\n\
              EOF\n\
              cat > foo.c <<'EOF'\n\
              int foo(void) { return 7; }\n\
              EOF\n\
              cc -fPIC -shared -o \"$out/lib/libfoo.so\" foo.c\n\
              cp foo.h \"$out/include/foo.h\"\n",
        );
        write(
            &scripts.join("app.sh"),
            b"mkdir -p \"$out/bin\"\n\
              cat > app.c <<'EOF'\n\
              #include <foo.h>\n\
              #include <stdio.h>\n\
              int main(void) { printf(\"%d\\n\", foo()); return 0; }\n\
              EOF\n\
              cc app.c -lfoo -o \"$out/bin/app\"\n",
        );
        let plan = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan,
            serde_json::json!({
                "derivations": [
                    {"name": "base", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": [], "sources": [], "env_vars": []},
                    {"name": "libfoo", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": ["base"], "sources": [], "env_vars": []},
                    {"name": "app", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": ["libfoo"], "sources": [], "env_vars": []},
                ]
            })
            .to_string(),
        )
        .unwrap();
        let work = ts._dir.path().join("work");
        let text = cmd_build_chain(
            &ts.ctx,
            &[
                plan.display().to_string(),
                "--scripts".into(),
                scripts.display().to_string(),
                "--work".into(),
                work.display().to_string(),
            ],
        )
        .unwrap();
        let report: serde_json::Value = serde_json::from_str(&text).unwrap();
        let stage = |name: &str| -> &serde_json::Value {
            report["stages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["derivation"] == name)
                .unwrap_or_else(|| panic!("no stage {name} in {text}"))
        };

        let app = work.join("stages/app/out/bin/app");
        let bytes = std::fs::read(&app).unwrap();
        let facts = avm_exec::audit(&bytes).unwrap();
        let lib_slot =
            avm_exec::slot_dirname(stage("libfoo")["tree_digest"].as_str().unwrap(), "libfoo")
                .unwrap();
        assert!(
            facts.rpath.is_empty(),
            "--enable-new-dtags must produce RUNPATH, not RPATH: {:?}",
            facts.rpath
        );
        assert_eq!(
            facts.runpath[..2],
            [
                "$ORIGIN/../lib".to_string(),
                format!("$ORIGIN/../../{lib_slot}/lib"),
            ],
            "the wrapper must name its own lib and the dependency's slot: {:?}",
            facts.runpath
        );

        assert!(
            !work.join("stages/app/src/include/foo.h").exists(),
            "a dependency output must not be unpacked into the stage source tree"
        );

        // The install layout: app and its dependency in sibling slots. The
        // merged sysroot is removed first, so only the relative hop can resolve
        // the library (the host cc records its own absolute search dirs in
        // RUNPATH, and that tree must not be what makes this pass).
        std::fs::remove_dir_all(work.join("sysroots/app")).unwrap();
        let install = tempfile::tempdir().unwrap();
        let app_slot = avm_exec::slot_dirname(
            stage("app")["tree_digest"].as_str().unwrap(),
            "app",
        )
        .unwrap();
        std::fs::create_dir_all(install.path().join(&app_slot).join("bin")).unwrap();
        std::fs::create_dir_all(install.path().join(&lib_slot).join("lib")).unwrap();
        std::fs::copy(&app, install.path().join(&app_slot).join("bin/app")).unwrap();
        std::fs::copy(
            work.join("stages/libfoo/out/lib/libfoo.so"),
            install.path().join(&lib_slot).join("lib/libfoo.so"),
        )
        .unwrap();
        let run = Command::new(install.path().join(app_slot).join("bin/app"))
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "the dependency did not resolve at $ORIGIN: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&run.stdout), "7\n");
    }

    /// Task 2.2: built text files store `@SELF@` instead of the staging
    /// prefix, and dependency paths become `@STORE_ROOT@/<slot>`, so the
    /// stored package is independent of where the stage ran.
    #[test]
    fn build_chain_rewrites_staging_paths_to_placeholders() {
        let ts = TempStore::new();
        cmd_init(&ts.ctx).unwrap();
        let scripts = ts._dir.path().join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        write(
            &scripts.join("base.sh"),
            b"mkdir -p \"$out/share\"\nprintf 'prefix=%s\\n' \"$out\" > \"$out/share/base.conf\"\n",
        );
        write(
            &scripts.join("app.sh"),
            b"mkdir -p \"$out/share\"\nprintf 'dep=%s\\napp=%s\\n' \"${AVM_BASE_OUT:?}\" \"$out\" > \"$out/share/app.conf\"\n",
        );
        let plan = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan,
            serde_json::json!({
                "derivations": [
                    {"name": "base", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": [], "sources": [], "env_vars": []},
                    {"name": "app", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": ["base"], "sources": [], "env_vars": []},
                ]
            })
            .to_string(),
        )
        .unwrap();
        let work = ts._dir.path().join("work");
        let text = cmd_build_chain(
            &ts.ctx,
            &[
                plan.display().to_string(),
                "--scripts".into(),
                scripts.display().to_string(),
                "--work".into(),
                work.display().to_string(),
            ],
        )
        .unwrap();
        let report: serde_json::Value = serde_json::from_str(&text).unwrap();
        let base_digest = report["stages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["derivation"] == "base")
            .and_then(|entry| entry["tree_digest"].as_str())
            .unwrap();
        let slot = avm_exec::slot_dirname(base_digest, "base").unwrap();
        let base_conf =
            std::fs::read_to_string(work.join("stages/base/out/share/base.conf")).unwrap();
        assert_eq!(base_conf, "prefix=@SELF@\n");
        let app_conf =
            std::fs::read_to_string(work.join("stages/app/out/share/app.conf")).unwrap();
        assert_eq!(
            app_conf,
            format!("dep=@STORE_ROOT@/{slot}\napp=@SELF@\n")
        );
    }

    /// `--audit-profile` is fail-closed: a produced ELF the profile refuses
    /// makes the stage fail before its output is stored; without the flag the
    /// same stage builds.
    #[test]
    fn build_chain_audit_profile_fails_closed() {
        let ts = TempStore::new();
        cmd_init(&ts.ctx).unwrap();
        let scripts = ts._dir.path().join("scripts");
        std::fs::create_dir_all(&scripts).unwrap();
        write(
            &scripts.join("bad.sh"),
            b"mkdir -p \"$out/bin\"\nprintf '\\177ELFnot-an-elf' > \"$out/bin/bad\"\n",
        );
        let plan = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan,
            serde_json::json!({
                "derivations": [
                    {"name": "bad", "version": "1", "builder_symbol": "stdenv.build",
                     "dependencies": [], "sources": [], "env_vars": []},
                ]
            })
            .to_string(),
        )
        .unwrap();
        let run = |work: &std::path::Path, extra: &[String]| {
            let mut args = vec![
                plan.display().to_string(),
                "--scripts".into(),
                scripts.display().to_string(),
                "--work".into(),
                work.display().to_string(),
            ];
            args.extend_from_slice(extra);
            cmd_build_chain(&ts.ctx, &args)
        };

        let error = run(
            &ts._dir.path().join("audited"),
            &["--audit-profile".into(), "posix-generic".into()],
        )
        .unwrap_err();
        assert!(error.contains("bin/bad"), "{error}");
        assert!(error.contains("target audit"), "{error}");

        let report: serde_json::Value =
            serde_json::from_str(&run(&ts._dir.path().join("plain"), &[]).unwrap()).unwrap();
        assert_eq!(report["stages"][0]["audited"], false);
        assert_eq!(report["stages"][0]["status"], "success");
    }

    /// `audit` is the profile rule without the install: a malformed ELF is
    /// refused by the name of the file that carries it, a tree of plain files
    /// is counted and skipped, and a missing `--profile` is a usage error
    /// rather than a default.
    #[test]
    fn audit_refuses_a_malformed_elf_and_skips_plain_files() {
        let ts = TempStore::new();
        let tree = ts._dir.path().join("payload");
        std::fs::create_dir_all(tree.join("bin")).unwrap();
        write(&tree.join("README"), b"not an elf\n");
        write(&tree.join("bin/broken"), b"\x7fELFjunk");

        let error = cmd_audit(
            &ts.ctx,
            &[
                tree.display().to_string(),
                "--profile".into(),
                "android-aarch64".into(),
            ],
        )
        .unwrap_err();
        assert!(error.contains("bin/broken"), "{error}");

        std::fs::remove_file(tree.join("bin/broken")).unwrap();
        let report: serde_json::Value = serde_json::from_str(
            &cmd_audit(
                &ts.ctx,
                &[
                    tree.display().to_string(),
                    "--profile".into(),
                    "android-aarch64".into(),
                ],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(report["audited"], 0);
        assert_eq!(report["skipped"], 1);

        // A link that names nothing is skipped, not a failure: every Termux
        // package's doc `copyright` points at a LICENSES tree it does not
        // ship, and the tier-0 audit runs over the whole payload.
        std::os::unix::fs::symlink(
            "../../LICENSES/GPL-2.0.txt",
            tree.join("bin/copyright"),
        )
        .unwrap();
        let report: serde_json::Value = serde_json::from_str(
            &cmd_audit(
                &ts.ctx,
                &[
                    tree.display().to_string(),
                    "--profile".into(),
                    "android-aarch64".into(),
                ],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(report["audited"], 0);
        assert_eq!(report["skipped"], 1);

        let error = cmd_audit(&ts.ctx, &[tree.display().to_string()]).unwrap_err();
        assert!(error.contains("--profile"), "{error}");
    }

    #[test]
    fn build_serializes_a_signed_cell_and_records_its_derivation() {
        let ts = TempStore::new();
        let avce = ts._dir.path().join("cell.avce");
        write(&avce, &avce_bytes());
        let out = ts._dir.path().join("cell.avm");
        let seed = [9u8; 32];
        let drv = [5u8; 32];

        let json = cmd_build(
            &ts.ctx,
            &[
                avce.display().to_string(),
                "--name".into(),
                "demo".into(),
                "--version".into(),
                "2.0.0".into(),
                "--drv".into(),
                hex(&drv),
                "--sign".into(),
                hex(&seed),
                "--caps".into(),
                write_caps(&ts._dir.path().join("caps.json")),
                "-o".into(),
                out.display().to_string(),
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["functions"], 1);
        assert_eq!(v["arch"], "x86_64");
        assert_eq!(v["drv_hash"], hex(&drv));

        let cell = std::fs::read(&out).unwrap();
        assert_eq!(v["cell_bytes"].as_u64().unwrap() as usize, cell.len());
        let view = avm_exec::CellView::parse(&cell).unwrap();
        assert_eq!(view.drv_hash, drv, "the cell must record its derivation");
        assert_eq!(view.arch_str().unwrap(), "x86_64");
        assert_eq!(view.symdef("run").unwrap().len as usize, 6);
        assert_eq!(view.capability_table, serde_json::json!(["net"]));
        let key = avm_cas::crypto::signing_key_from_seed(&seed);
        let verifying = avm_cas::crypto::verifying_key_bytes(&key);
        view.verify_signature(&verifying)
            .expect("cell signature must verify against the builder key");
        assert_eq!(
            v["pubkey"],
            hex(&verifying),
            "the report names the public half, so a loader can verify"
        );

        // The same bytes landed in the cold store, under the derivation.
        let id = unhex(v["identity"].as_str().unwrap()).unwrap();
        let m = open_store(&ts.ctx).unwrap().get_manifest(&id).unwrap();
        assert_eq!(m.drv_hash, Some(drv));
        assert_eq!(m.name, "demo");
        assert!(m.signature.is_some(), "manifest is signed too");
        avm_cas::crypto::verify_manifest(&m).unwrap();
    }

    fn write_caps(path: &Path) -> String {
        std::fs::write(path, r#"["net"]"#).unwrap();
        path.display().to_string()
    }

    #[test]
    fn build_can_derive_the_identity_from_a_plan() {
        let ts = TempStore::new();
        let avce = ts._dir.path().join("p.avce");
        write(&avce, &avce_bytes());
        let plan = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan,
            r#"{"derivations":[{"name":"base","version":"1","builder_symbol":"stdenv.build","dependencies":[],"sources":["aa"],"env_vars":[]}]}"#,
        )
        .unwrap();

        let json = cmd_build(
            &ts.ctx,
            &[
                avce.display().to_string(),
                "--plan".into(),
                plan.display().to_string(),
                "--for".into(),
                "base".into(),
                "--sign".into(),
                hex(&[3u8; 32]),
            ],
        )
        .unwrap();
        let built: serde_json::Value = serde_json::from_str(&json).unwrap();
        let resolved: serde_json::Value =
            serde_json::from_str(&cmd_drv_hash(&ts.ctx, &[plan.display().to_string()]).unwrap())
                .unwrap();
        assert_eq!(built["drv_hash"], resolved["resolved"]["base"]);

        // The build recorded the plan-side input closure beside its
        // derivation, so a later warm evaluation can guard a name lookup.
        let plan_obj = load_plan(&plan.display().to_string()).unwrap();
        let expected = plan_obj.closure_digest("base").unwrap();
        assert_eq!(built["closure"], hex(&expected));
        let id = unhex(built["identity"].as_str().unwrap()).unwrap();
        let m = open_store(&ts.ctx).unwrap().get_manifest(&id).unwrap();
        assert_eq!(m.closure, Some(expected));
    }

    /// The freshness-carrying manifest pays off end to end: `build` records
    /// the closure, `eval` adopts the build under its name, and a patched
    /// plan falls back to hashing because the recorded closure no longer
    /// matches.
    #[test]
    fn eval_adopts_a_closure_matching_build_and_rejects_a_stale_one() {
        let ts = TempStore::new();
        let avce = ts._dir.path().join("b.avce");
        write(&avce, &avce_bytes());
        let plan = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan,
            r#"{"derivations":[
                {"name":"base","version":"1","builder_symbol":"stdenv.build","dependencies":[],"sources":["aa"],"env_vars":[]},
                {"name":"app","version":"1","builder_symbol":"stdenv.build","dependencies":["base"],"sources":[],"env_vars":[]}
            ]}"#,
        )
        .unwrap();
        cmd_build(
            &ts.ctx,
            &[
                avce.display().to_string(),
                "--name".into(),
                "base".into(),
                "--plan".into(),
                plan.display().to_string(),
                "--for".into(),
                "base".into(),
                "--sign".into(),
                hex(&[4u8; 32]),
            ],
        )
        .unwrap();

        let warm: serde_json::Value =
            serde_json::from_str(&cmd_eval(&ts.ctx, &[plan.display().to_string()]).unwrap())
                .unwrap();
        assert_eq!(warm["closure_hits"], serde_json::json!(["base"]));
        assert_eq!(
            warm["visited"],
            serde_json::json!(["app"]),
            "the adopted subtree must not be re-hashed"
        );
        assert_eq!(warm["resolved"], 2);

        // Patch the source `base` was built from: the record is stale and
        // must not be adopted, and the resolved id must be the new one.
        let cold_before = warm["target"].as_str().unwrap().to_string();
        let patched = ts._dir.path().join("patched.json");
        std::fs::write(
            &patched,
            r#"{"derivations":[
                {"name":"base","version":"1","builder_symbol":"stdenv.build","dependencies":[],"sources":["cc"],"env_vars":[]},
                {"name":"app","version":"1","builder_symbol":"stdenv.build","dependencies":["base"],"sources":[],"env_vars":[]}
            ]}"#,
        )
        .unwrap();
        let stale: serde_json::Value =
            serde_json::from_str(&cmd_eval(&ts.ctx, &[patched.display().to_string()]).unwrap())
                .unwrap();
        assert_eq!(stale["closure_hits"], serde_json::json!([]));
        assert_eq!(stale["visited"], serde_json::json!(["base", "app"]));
        assert_ne!(
            stale["target"].as_str().unwrap(),
            cold_before,
            "the patch must move the derivation id"
        );
    }

    #[test]
    fn build_refuses_without_a_signature_or_derivation() {
        let ts = TempStore::new();
        let avce = ts._dir.path().join("c.avce");
        write(&avce, &avce_bytes());
        let no_sig = cmd_build(&ts.ctx, &[avce.display().to_string()]);
        assert!(no_sig.unwrap_err().contains("--sign"));
        let no_drv = cmd_build(
            &ts.ctx,
            &[avce.display().to_string(), "--sign".into(), hex(&[1u8; 32])],
        );
        let msg = no_drv.unwrap_err();
        assert!(msg.contains("--drv") && msg.contains("--plan"), "{msg}");
    }

    // ── end-to-end `build` from Austral source ───────────────────────

    #[cfg(unix)]
    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        let mut perms = std::fs::metadata(&p).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&p, perms).unwrap();
        p
    }

    /// ETXTBSY is what a script exec sees while the file is still open for
    /// writing; the CLI's fake tools are written and run immediately, so a
    /// fork between the two is enough to hit it. This forces the window
    /// instead of hoping a parallel run lands in it: the inode stays open for
    /// writing past the first exec, and `run_tool` must retry until it closes.
    #[cfg(target_os = "linux")]
    #[test]
    fn run_tool_retries_a_script_open_for_writing() {
        let dir = tempfile::tempdir().unwrap();
        let tool = script(dir.path(), "busy-script", "#!/bin/sh\nexit 0\n");
        // Opening for write is enough: execve refuses an inode with a live
        // writer, even one held by this same process.
        let held = std::fs::OpenOptions::new().write(true).open(&tool).unwrap();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            drop(held);
        });
        let started = std::time::Instant::now();
        let output = run_tool(None, &tool, &[], "run the fake tool")
            .expect("the exec must succeed once the writer closes");
        writer.join().unwrap();
        assert!(output.status.success());
        assert!(
            started.elapsed() >= std::time::Duration::from_millis(50),
            "the first exec did not see the open write fd, so the ETXTBSY path was not exercised"
        );
    }

    /// A real `.avm` cell with its own capability table and declared calls —
    /// the loader's input. Nine bytes of text so an `Abs8` slot at offset 1
    /// fits.
    fn cell_with_imports(imports: &[&str], relocs: Vec<avm_exec::AvceReloc>) -> Vec<u8> {
        cell_with_imports_drv(imports, relocs, [0x33u8; 32])
    }

    /// [`cell_with_imports`] with an explicit derivation hash, for plan-bound
    /// cells (the loader checks the owner's and provider's recorded ids).
    fn cell_with_imports_drv(
        imports: &[&str],
        relocs: Vec<avm_exec::AvceReloc>,
        drv: [u8; 32],
    ) -> Vec<u8> {
        let caps = serde_json::json!([
            { "uid": { "type": "ExecCap", "id": "exec" }, "attrs": {}, "parents": [] }
        ]);
        let doc = avm_exec::AvceDoc {
            arch: "x86_64".into(),
            data: vec![],
            functions: vec![avm_exec::AvceFn {
                name: "run".into(),
                body: vec![0xB8, 0x07, 0x00, 0x00, 0x00, 0xC3, 0x90, 0x90, 0x90],
                relocs,
            }],
            imports: imports.iter().map(|s| s.to_string()).collect(),
        };
        avm_exec::build_cell(&avm_exec::BuildCell {
            drv_hash: drv,
            capability_table: &caps,
            avce: &doc,
            signing_seed: &[9u8; 32],
        })
        .unwrap()
    }

    /// Put a cell in the store under the derivation it records, the way
    /// `build` does (payload + manifest with `drv_hash`), so a plan-derived
    /// provider can be found by id.
    fn put_cell_in_store(ctx: &Ctx, name: &str, drv: [u8; 32], bytes: &[u8]) {
        let store = open_store(ctx).unwrap();
        let m = store
            .put_buffer_with_closure(name, "1", bytes, Some(drv), None)
            .unwrap();
        store.put_manifest(&m).unwrap();
    }

    /// A provider cell that *defines* `sym` (one function) and records `drv`
    /// as the derivation it was built for.
    fn cell_defining(sym: &str, drv: [u8; 32], imports: &[&str]) -> Vec<u8> {
        let caps = serde_json::json!([
            { "uid": { "type": "ExecCap", "id": "exec" }, "attrs": {}, "parents": [] }
        ]);
        let doc = avm_exec::AvceDoc {
            arch: "x86_64".into(),
            data: vec![],
            functions: vec![avm_exec::AvceFn {
                name: sym.into(),
                body: vec![0xB8, 0x07, 0x00, 0x00, 0x00, 0xC3, 0x90, 0x90, 0x90],
                relocs: vec![],
            }],
            imports: imports.iter().map(|s| s.to_string()).collect(),
        };
        avm_exec::build_cell(&avm_exec::BuildCell {
            drv_hash: drv,
            capability_table: &caps,
            avce: &doc,
            signing_seed: &[9u8; 32],
        })
        .unwrap()
    }

    const FAKE_PLAN: &str = r#"{"derivations":[
        {"name":"demo","version":"1","builder_symbol":"stdenv.build","dependencies":[],"sources":["aa"],"env_vars":[],"totality":"proven"}
    ]}"#;

    /// A stand-in for `austral compile`: it records its argv, then writes a
    /// dummy CPS file, the plan fixture, and the C output at the paths the
    /// real compiler is asked for. The `cps2cell` stand-in copies a fixed
    /// AVCE container. This exercises the *plumbing* — argument shape,
    /// emitted plan, identity + closure, store write — not the OCaml
    /// compiler, which is covered by its own suite.
    #[cfg(unix)]
    fn fake_toolchain(dir: &Path) -> (PathBuf, PathBuf, PathBuf, PathBuf, PathBuf) {
        let avce_fixture = dir.join("fixture.avce");
        write(&avce_fixture, &avce_bytes());
        let plan_fixture = dir.join("fixture-plan.json");
        write(&plan_fixture, FAKE_PLAN.as_bytes());
        let argv_out = dir.join("austral-argv.txt");

        let helper = script(
            dir,
            "fake-cps2cell",
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > '{argv}'\nif [ \"$1\" = --allow-all ]; then shift; fi\ncp '{}' \"$2\"\n",
                avce_fixture.display(),
                argv = dir.join("cps2cell-argv.txt").display()
            ),
        );
        let austral = script(
            dir,
            "fake-austral",
            &format!(
                r#"#!/bin/sh
printf '%s\n' "$@" > '{argv}'
CPS=""; PLAN=""; OUT=""; TGT=""; JIT=""; ALLOW=""
for a in "$@"; do
  case "$a" in
    --emit-cps=*) CPS="${{a#--emit-cps=}}" ;;
    --emit-derivations=*) PLAN="${{a#--emit-derivations=}}" ;;
    --output=*) OUT="${{a#--output=}}" ;;
    --target-type=c) TGT=1 ;;
    --use-cps-jit) JIT=1 ;;
    --allow-all) ALLOW=1 ;;
  esac
done
[ -n "$CPS" ] && [ -n "$PLAN" ] && [ -n "$OUT" ] && [ -n "$TGT" ] && [ -n "$JIT" ] && [ -n "$ALLOW" ] || exit 2
printf 'ir' > "$CPS"
cp '{plan}' "$PLAN"
: > "$OUT"
"#,
                argv = argv_out.display(),
                plan = plan_fixture.display()
            ),
        );
        (austral, helper, avce_fixture, plan_fixture, argv_out)
    }

    #[cfg(unix)]
    #[test]
    fn build_compiles_an_austral_source_through_plan_and_cps() {
        let ts = TempStore::new();
        let (austral, helper, _avce, plan_fixture, argv_out) = fake_toolchain(ts._dir.path());
        let src = ts._dir.path().join("demo.aum");
        write(&src, b"module body Demo is end module body.\n");
        let out = ts._dir.path().join("demo.avm");

        let json = cmd_build(
            &ts.ctx,
            &[
                src.display().to_string(),
                "--for".into(),
                "demo".into(),
                "--version".into(),
                "1".into(),
                "--sign".into(),
                hex(&[6u8; 32]),
                "--austral".into(),
                austral.display().to_string(),
                "--cps2cell".into(),
                helper.display().to_string(),
                "-o".into(),
                out.display().to_string(),
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["sources"], serde_json::json!([src.display().to_string()]));
        assert_eq!(v["totality"], "proven");
        assert_eq!(v["arch"], "x86_64");

        // The helper is given the capture-only grant and receives the input
        // and output positions after it.
        let helper_argv =
            std::fs::read_to_string(ts._dir.path().join("cps2cell-argv.txt")).unwrap();
        assert!(
            helper_argv.lines().next() == Some("--allow-all"),
            "cps2cell must be called with --allow-all first: {helper_argv:?}"
        );
        assert_eq!(helper_argv.lines().count(), 3, "{helper_argv:?}");

        // The compiler was driven with the CPS/plan/totality flags.
        let argv = std::fs::read_to_string(&argv_out).unwrap();
        for flag in [
            "compile",
            "--target-type=c",
            "--no-entrypoint",
            "--use-cps-jit",
            "--allow-all",
            "--pkg-totality=true",
        ] {
            assert!(
                argv.lines().any(|l| l == flag),
                "missing {flag} in:\n{argv}"
            );
        }
        assert!(argv.lines().any(|l| l.starts_with("--emit-cps=")), "{argv}");
        assert!(
            argv.lines().any(|l| l.starts_with("--emit-derivations=")),
            "{argv}"
        );

        // Identity and closure come from the *emitted* plan.
        let plan = load_plan(&plan_fixture.display().to_string()).unwrap();
        let drv = plan.resolve(Some("demo")).unwrap().ids["demo"];
        assert_eq!(v["drv_hash"], hex(&drv));
        assert_eq!(v["closure"], hex(&plan.closure_digest("demo").unwrap()));

        // The signed cell is in the store and on disk.
        let id = unhex(v["identity"].as_str().unwrap()).unwrap();
        let m = open_store(&ts.ctx).unwrap().get_manifest(&id).unwrap();
        assert_eq!(m.drv_hash, Some(drv));
        assert_eq!(m.closure, Some(plan.closure_digest("demo").unwrap()));
        let cell = std::fs::read(&out).unwrap();
        let view = avm_exec::CellView::parse(&cell).unwrap();
        assert_eq!(view.drv_hash, drv);
    }

    #[cfg(unix)]
    #[test]
    fn build_can_skip_the_totality_pass_and_reports_it() {
        let ts = TempStore::new();
        let (austral, helper, _avce, _plan, argv_out) = fake_toolchain(ts._dir.path());
        let src = ts._dir.path().join("demo.aum");
        write(&src, b"module body Demo is end module body.\n");
        let json = cmd_build(
            &ts.ctx,
            &[
                src.display().to_string(),
                "--for".into(),
                "demo".into(),
                "--sign".into(),
                hex(&[7u8; 32]),
                "--austral".into(),
                austral.display().to_string(),
                "--cps2cell".into(),
                helper.display().to_string(),
                "--no-totality".into(),
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["totality"], "unproven");
        let argv = std::fs::read_to_string(&argv_out).unwrap();
        assert!(
            !argv.lines().any(|l| l == "--pkg-totality=true"),
            "--no-totality must not pass the pass flag:\n{argv}"
        );
    }

    /// The documented fixtures under `safestos/pkg/policies/` are the ones
    /// the plan's deny/allow example copies, so they are pinned here: each
    /// must parse, and each must decide exactly what its comment claims.
    /// A fixture that drifts from its prose turns this test red instead of
    /// sending a reader down a broken example.
    #[test]
    fn shipped_policy_fixtures_parse_and_decide_what_they_say() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../policies");
        let caps: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("caps-exec.json")).unwrap())
                .expect("caps-exec.json is Cedar entities JSON");
        let allows = |file: &str, action: &str| -> bool {
            let text = std::fs::read_to_string(dir.join(file))
                .unwrap_or_else(|e| panic!("read {file}: {e}"));
            avm_exec::Sandbox::new(caps.clone(), &text)
                .unwrap_or_else(|e| panic!("{file} must parse: {e}"))
                .check(action)
        };

        assert!(allows("allow.cedar", "Execute"));
        assert!(allows("allow.cedar", "Call:au_alloc"));
        assert!(!allows("deny-execute.cedar", "Execute"));
        // The per-call fixture permits running and every other call, and
        // refuses exactly one symbol.
        assert!(allows("deny-call-au-alloc.cedar", "Execute"));
        assert!(!allows("deny-call-au-alloc.cedar", "Call:au_alloc"));
        assert!(allows("deny-call-au-alloc.cedar", "Call:uk_version"));
    }

    /// The plan closure is the provider set: `--plan … --for … --cells` turns
    /// every dependency into `<dir>/NAME.avm`, verifies each against the
    /// builder key, and links it; a provider with no key, a wrong key, or an
    /// incomplete closure is refused rather than trusted.
    #[test]
    fn load_resolves_the_plan_closure_as_verified_providers() {
        let ts = TempStore::new();
        let plan = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan,
            r#"{"derivations":[
                {"name":"lib","version":"1","builder_symbol":"t","dependencies":[],"sources":[],"env_vars":[]},
                {"name":"app","version":"1","builder_symbol":"t","dependencies":["lib"],"sources":[],"env_vars":[]}
            ]}"#,
        )
        .unwrap();
        let graph = load_plan(&plan.display().to_string())
            .unwrap()
            .resolve(Some("app"))
            .unwrap();
        let lib_drv = *graph.ids.get("lib").unwrap();
        let app_drv = *graph.ids.get("app").unwrap();
        // The provider lives in the store under the derivation the plan
        // resolved: load finds it by that id, not a filename. It also declares
        // a call back into the owner (`run`), so its report entry has imports,
        // gated calls, and a resolved address.
        put_cell_in_store(
            &ts.ctx,
            "lib",
            lib_drv,
            &cell_defining("double", lib_drv, &["run"]),
        );
        let owner = ts._dir.path().join("app.avm");
        write(
            &owner,
            &cell_with_imports_drv(
                &["double"],
                vec![avm_exec::AvceReloc {
                    offset: 1,
                    addend: 0,
                    kind: "Abs8".into(),
                    symbol: "double".into(),
                }],
                app_drv,
            ),
        );
        let allow = ts._dir.path().join("allow.cedar");
        write(&allow, b"permit(principal, action, resource);\n");
        let key = hex(&avm_cas::crypto::verifying_key_bytes(
            &avm_cas::crypto::signing_key_from_seed(&[9u8; 32]),
        ));
        let base = [
            owner.display().to_string(),
            "--policy".into(),
            allow.display().to_string(),
            "--plan".into(),
            plan.display().to_string(),
            "--for".into(),
            "app".into(),
            "--key".into(),
            key.clone(),
        ]
        .to_vec();
        let out = cmd_load(&ts.ctx, &base).unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["calls"], serde_json::json!(["double"]));
        assert_eq!(v["providers"].as_array().unwrap().len(), 1, "{out}");
        assert_eq!(v["providers"][0]["path"], "store:lib");
        assert_eq!(v["providers"][0]["source"], "store");
        assert_eq!(v["providers"][0]["derivation"], hex(&lib_drv));
        assert_eq!(v["providers"][0]["base"], "0x1000000");
        assert_eq!(v["providers"][0]["imports"], serde_json::json!(["run"]));
        assert_eq!(v["providers"][0]["calls"], serde_json::json!(["run"]));
        assert_eq!(
            v["providers"][0]["resolved"],
            serde_json::json!([{ "symbol": "run", "address": "0x0" }]),
            "a provider's declared call names the address it resolved to"
        );

        // No key: a provider is executable text, so it is refused.
        let mut no_key = base.clone();
        no_key.truncate(no_key.len() - 2);
        let err = cmd_load(&ts.ctx, &no_key).unwrap_err();
        assert!(err.contains("--key"), "got: {err}");

        // Wrong key: the signature, not the layout, refuses it.
        let mut wrong = base.clone();
        *wrong.last_mut().unwrap() = hex(&avm_cas::crypto::verifying_key_bytes(
            &avm_cas::crypto::signing_key_from_seed(&[7u8; 32]),
        ));
        let err = cmd_load(&ts.ctx, &wrong).unwrap_err();
        assert!(
            err.contains("store:lib") && err.contains("signature"),
            "{err}"
        );

        // The positional cell is the derivation `--for` names: a different
        // recorded id is refused even with a valid provider and signature.
        write(
            &owner,
            &cell_with_imports_drv(
                &["double"],
                vec![avm_exec::AvceReloc {
                    offset: 1,
                    addend: 0,
                    kind: "Abs8".into(),
                    symbol: "double".into(),
                }],
                [0x55u8; 32],
            ),
        );
        let err = cmd_load(&ts.ctx, &base).unwrap_err();
        assert!(
            err.contains("records derivation") && err.contains("`app`"),
            "{err}"
        );
        write(
            &owner,
            &cell_with_imports_drv(
                &["double"],
                vec![avm_exec::AvceReloc {
                    offset: 1,
                    addend: 0,
                    kind: "Abs8".into(),
                    symbol: "double".into(),
                }],
                app_drv,
            ),
        );

        // A dependency the store cannot supply is named instead of linking a
        // smaller image.
        let missing_plan = ts._dir.path().join("missing.json");
        std::fs::write(
            &missing_plan,
            r#"{"derivations":[
                {"name":"absent","version":"1","builder_symbol":"t","dependencies":[],"sources":[],"env_vars":[]},
                {"name":"app","version":"1","builder_symbol":"t","dependencies":["absent"],"sources":[],"env_vars":[]}
            ]}"#,
        )
        .unwrap();
        let err = cmd_load(
            &ts.ctx,
            &[
                owner.display().to_string(),
                "--policy".into(),
                allow.display().to_string(),
                "--plan".into(),
                missing_plan.display().to_string(),
                "--for".into(),
                "app".into(),
                "--key".into(),
                key.clone(),
            ],
        )
        .unwrap_err();
        assert!(err.contains("`absent`") && err.contains("no cell"), "{err}");

        // Half a plan spec is a usage error, not a silent partial closure.
        let err = cmd_load(
            &ts.ctx,
            &[
                owner.display().to_string(),
                "--policy".into(),
                allow.display().to_string(),
                "--plan".into(),
                plan.display().to_string(),
            ],
        )
        .unwrap_err();
        assert!(err.contains("--for"), "{err}");
    }

    /// A cell that may not call one of its declared symbols is refused *by
    /// that call*, at load, before any relocation or process — and a cell
    /// with no policy supplied is refused as a usage error rather than run
    /// ungated.
    #[cfg(unix)]
    #[test]
    fn load_refuses_a_denied_call_by_name() {
        let ts = TempStore::new();
        let cell = ts._dir.path().join("k.auvm");
        write(
            &cell,
            &cell_with_imports(&["uk_version", "uk_net_connect"], vec![]),
        );
        let deny_call = ts._dir.path().join("deny-call.cedar");
        write(
            &deny_call,
            b"permit(principal, action, resource);\n\
              forbid(principal, action == Action::\"Call:uk_net_connect\", resource);\n",
        );
        let path = cell.display().to_string();
        let err = cmd_load(
            &ts.ctx,
            &[
                path.clone(),
                "--policy".into(),
                deny_call.display().to_string(),
            ],
        )
        .unwrap_err();
        assert_eq!(
            err, "EPERM: capability denied for action \"Call:uk_net_connect\"",
            "the refusal names the call, not the cell"
        );

        // Same cell, policy permitting every call: the load proceeds.
        let allow = ts._dir.path().join("allow.cedar");
        write(&allow, b"permit(principal, action, resource);\n");
        let ok = cmd_load(
            &ts.ctx,
            &[
                path.clone(),
                "--policy".into(),
                allow.display().to_string(),
                "--resolve".into(),
                "uk_version=0x1000".into(),
                "--resolve".into(),
                "uk_net_connect=0x2000".into(),
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&ok).unwrap();
        assert_eq!(
            v["calls"],
            serde_json::json!(["uk_net_connect", "uk_version"])
        );
        assert_eq!(v["spawned"], false, "no --exec means no process");

        // No policy at all is a usage error: loading is when calls become
        // reachable, so there is no implicit allow.
        let err = cmd_load(&ts.ctx, &[path.clone()]).unwrap_err();
        assert!(err.contains("--policy"), "got: {err}");

        // Sprint 6.3: the *owner* is signature-checked even with no
        // provider. `cell_with_imports` is signed with seed 9; a different
        // allowlist entry must be refused, and the real signer accepted.
        let wrong = hex(&avm_cas::crypto::verifying_key_bytes(
            &avm_cas::crypto::signing_key_from_seed(&[8u8; 32]),
        ));
        let err = cmd_load(
            &ts.ctx,
            &[
                path.clone(),
                "--policy".into(),
                allow.display().to_string(),
                "--allow-signer".into(),
                wrong,
            ],
        )
        .unwrap_err();
        assert!(
            err.contains("signature"),
            "untrusted owner must be refused: {err}"
        );
        let right = hex(&avm_cas::crypto::verifying_key_bytes(
            &avm_cas::crypto::signing_key_from_seed(&[9u8; 32]),
        ));
        cmd_load(
            &ts.ctx,
            &[
                path.clone(),
                "--policy".into(),
                allow.display().to_string(),
                "--allow-signer".into(),
                right,
            ],
        )
        .expect("the recorded signer must be accepted");
    }

    /// The image is linked against the runtime table and the executor runs
    /// it through the runner: an inherited `memfd` descriptor, resolved
    /// address in the text, derivation hash in the child's environment.
    /// `top_level` asks "is this a loader flag?", not "does this string
    /// appear in argv?". A capability flag that is the *value* of
    /// `--exec-arg` is an executor token, so the loader must not act on it —
    /// that is what keeps the older `--exec-arg --cap-read …` spelling
    /// working after `--cap-read` became a loader flag.
    #[test]
    fn top_level_ignores_loader_lookalikes_inside_executor_tokens() {
        let args: Vec<String> = [
            "--exec-arg",
            "--cap-read",
            "--exec-arg",
            "0x1000",
            "--cap-read",
            "0x2000",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            top_level(&args, "--cap-read"),
            vec!["0x2000"],
            "only the bare loader flag counts"
        );

        // Every value of a repeatable flag, in argv order.
        let roots: Vec<String> = [
            "--cap-root",
            "/a",
            "--exec-arg",
            "--cap-root",
            "--cap-root",
            "/b",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(top_level(&roots, "--cap-root"), vec!["/a", "/b"]);

        // A flag with no value yields nothing rather than a phantom entry.
        let dangling: Vec<String> = vec!["--cap-name".to_string()];
        assert!(top_level(&dangling, "--cap-name").is_empty());
    }

    /// `--cap-read` and `--resolve au_cap_read=…` are two ways to name the
    /// same import. Both is a usage error: one address per symbol, and the
    /// refusal names both flags instead of silently letting one win.
    #[test]
    fn load_refuses_cap_read_together_with_resolve_for_the_same_symbol() {
        let ts = TempStore::new();
        let cell = ts._dir.path().join("k.avm");
        write(&cell, &cell_with_imports(&[], vec![]));
        let allow = ts._dir.path().join("allow.cedar");
        write(&allow, b"permit(principal, action, resource);\n");

        let err = cmd_load(
            &ts.ctx,
            &[
                cell.display().to_string(),
                "--policy".into(),
                allow.display().to_string(),
                "--cap-read".into(),
                "0x10400000".into(),
                "--resolve".into(),
                "au_cap_read=0x10400000".into(),
            ],
        )
        .unwrap_err();
        assert!(err.contains("--cap-read"), "{err}");
        assert!(err.contains("--resolve au_cap_read"), "{err}");
        assert!(err.contains("give one address"), "{err}");

        // Control: a different symbol through `--resolve` is not a conflict;
        // the run stops later, at `--exec` being absent for `--cap-read`.
        let control = cmd_load(
            &ts.ctx,
            &[
                cell.display().to_string(),
                "--policy".into(),
                allow.display().to_string(),
                "--cap-read".into(),
                "0x10400000".into(),
                "--resolve".into(),
                "uk_version=0x2000".into(),
            ],
        )
        .unwrap_err();
        assert!(control.contains("--exec"), "{control}");
        assert!(!control.contains("give one address"), "{control}");
    }

    /// The host-call flags describe calls the executor installs, so a load
    /// that asks for one but names no executor is refused rather than
    /// silently dropping the flag.
    #[test]
    fn load_refuses_capability_flags_without_an_executor() {
        let ts = TempStore::new();
        let cell = ts._dir.path().join("k.avm");
        write(&cell, &cell_with_imports(&[], vec![]));
        let allow = ts._dir.path().join("allow.cedar");
        write(&allow, b"permit(principal, action, resource);\n");

        for flag in [
            vec!["--cap-read", "0x10400000"],
            vec!["--cap-write", "0x10400010"],
            vec!["--cap-list", "0x10400020"],
            vec!["--cap-stat", "0x10400030"],
            vec!["--cap-delete", "0x10400040"],
            vec!["--cap-rename", "0x10400050"],
            vec!["--cap-net-dial", "0x10400060"],
            vec!["--cap-net-read", "0x10400070"],
            vec!["--cap-net-write", "0x10400080"],
            vec!["--cap-net-shutdown", "0x10400090"],
            vec!["--cap-net-unsupported", "0x104000a0"],
            vec!["--cap-net-endpoint", "127.0.0.1:443"],
            vec!["--cap-net-range", "127.0.0.1/32"],
            vec!["--cap-net-timeout", "1000"],
            vec!["--cap-net-ca", "/tmp/ca.pem"],
            vec!["--cap-net-client-cert", "/tmp/client.pem"],
            vec!["--cap-net-client-key", "/tmp/client.key"],
            vec!["--cap-root", "/tmp"],
            vec!["--cap-rights", "read,write,create"],
            vec!["--cap-name", "probe.txt"],
        ] {
            let mut args = vec![
                cell.display().to_string(),
                "--policy".into(),
                allow.display().to_string(),
            ];
            args.extend(flag.iter().map(|s| s.to_string()));
            let err = cmd_load(&ts.ctx, &args).unwrap_err();
            assert!(
                err.contains("--exec"),
                "{} without --exec must name it: {err}",
                flag[0]
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn load_links_and_runs_the_image_through_the_runner() {
        let ts = TempStore::new();
        let cell = ts._dir.path().join("k.avm");
        write(
            &cell,
            &cell_with_imports(
                &["uk_version"],
                vec![avm_exec::AvceReloc {
                    offset: 1,
                    addend: 0,
                    kind: "Abs8".into(),
                    symbol: "uk_version".into(),
                }],
            ),
        );
        let allow = ts._dir.path().join("allow.cedar");
        write(&allow, b"permit(principal, action, resource);\n");
        // Builtins only: a hermetic root has no `grep`/`cat` to call.
        let executor = script(
            ts._dir.path(),
            "executor.sh",
            "#!/bin/sh\necho \"argv=$*\"\necho \"drv=$AVM_IMAGE_DRV\"\n\
             if [ -e cell.json ]; then echo staged-cell-json; fi\n\
             while IFS= read -r line; do echo \"$line\"; done < \"$2\"\n",
        );

        let json = cmd_load(
            &ts.ctx,
            &[
                cell.display().to_string(),
                "--policy".into(),
                allow.display().to_string(),
                "--resolve".into(),
                "uk_version=0xdead0000".into(),
                "--exec".into(),
                executor.display().to_string(),
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["spawned"], true);
        assert_eq!(v["exit"], 0);
        assert_eq!(v["calls"], serde_json::json!(["uk_version"]));
        let out = v["stdout"].as_str().unwrap();
        assert!(
            out.contains("argv=--image /dev/fd/"),
            "the image is handed over as a descriptor: {out}"
        );
        assert!(
            !out.contains("staged-cell-json"),
            "nothing may be staged in the child's cwd: {out}"
        );
        assert!(
            out.contains(&format!("drv={}", hex(&[0x33u8; 32]))),
            "the derivation reaches the executor: {out}"
        );
        // 0xdead0000 little-endian at the reloc site.
        assert!(
            out.contains("0000adde00000000"),
            "the runtime address is patched into the image: {out}"
        );
    }

    /// The live half of the capability row: with a Cedar policy named, the
    /// build is judged on the cell's own capability table *before* a tool
    /// is spawned, and a refusal is an `EPERM` — the command fails with no
    /// compiler process ever having existed. The control run (same
    /// everything, a policy that permits `Execute`) does reach the compiler,
    /// so the refusal is Cedar's and not a broken fixture.
    #[cfg(unix)]
    #[test]
    fn a_cedar_denied_build_dies_with_eperm_before_any_tool_runs() {
        let ts = TempStore::new();
        let (helper, _avce) = {
            let (_austral, helper, avce, _plan, _argv) = fake_toolchain(ts._dir.path());
            (helper, avce)
        };
        let src = ts._dir.path().join("demo.aum");
        write(&src, b"module body Demo is end module body.\n");

        // A stand-in compiler that proves it ran by writing a marker, then
        // fails: reaching it is the thing the permit case asserts.
        let ran = ts._dir.path().join("compiler-ran");
        let aussie = script(
            ts._dir.path(),
            "marking-austral",
            &format!(
                "#!/bin/sh\nprintf ran >> '{mark}'\nexit 9\n",
                mark = ran.display()
            ),
        );

        let caps = ts._dir.path().join("caps.json");
        std::fs::write(
            &caps,
            r#"[{"uid":{"type":"ExecCap","id":"exec"},"attrs":{},"parents":[]}]"#,
        )
        .unwrap();
        let deny = ts._dir.path().join("deny.cedar");
        std::fs::write(&deny, "forbid(principal, action, resource);\n").unwrap();
        let allow = ts._dir.path().join("allow.cedar");
        std::fs::write(&allow, "permit(principal, action, resource);\n").unwrap();

        let build_args = |policy: &Path| {
            vec![
                src.display().to_string(),
                "--for".into(),
                "demo".into(),
                "--sign".into(),
                hex(&[2u8; 32]),
                "--caps".into(),
                caps.display().to_string(),
                "--policy".into(),
                policy.display().to_string(),
                "--austral".into(),
                aussie.display().to_string(),
                "--cps2cell".into(),
                helper.display().to_string(),
            ]
        };

        let denied = cmd_build(&ts.ctx, &build_args(&deny)).unwrap_err();
        assert!(
            denied.starts_with("EPERM: capability denied for action"),
            "a refused build must surface EPERM: {denied}"
        );
        assert!(denied.contains("Execute"), "{denied}");
        assert!(
            !ran.exists(),
            "the capability gate must refuse before any builder process exists"
        );
        assert!(
            open_store(&ts.ctx)
                .unwrap()
                .list_manifests()
                .unwrap()
                .is_empty(),
            "a denied build records nothing"
        );

        // Same refusal through the CLI entry point: non-zero exit, message
        // printed to stderr (which is where the `EPERM:` line lands).
        let mut argv = vec![
            "--store".to_string(),
            ts.ctx.store_dir.display().to_string(),
            "build".to_string(),
        ];
        argv.extend(build_args(&deny));
        assert_eq!(run(&argv).err(), Some(1));

        // Control: permit everything and the compiler *is* spawned, so the
        // refusal above came from the policy, not from the plumbing.
        let permitted = cmd_build(&ts.ctx, &build_args(&allow)).unwrap_err();
        assert!(!permitted.contains("EPERM"), "{permitted}");
        assert!(
            ran.exists(),
            "a permitted build must reach the compiler: {permitted}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn build_reports_a_compiler_failure_verbatim() {
        let ts = TempStore::new();
        let aur = script(
            ts._dir.path(),
            "failing-austral",
            "#!/bin/sh\necho 'error: totality rejected a while loop in demo' >&2\nexit 4\n",
        );
        let src = ts._dir.path().join("bad.aum");
        write(&src, b"module body Bad is end module body.\n");
        let err = cmd_build(
            &ts.ctx,
            &[
                src.display().to_string(),
                "--sign".into(),
                hex(&[1u8; 32]),
                "--for".into(),
                "bad".into(),
                "--austral".into(),
                aur.display().to_string(),
            ],
        )
        .unwrap_err();
        assert!(err.contains("austral compile failed"), "{err}");
        assert!(err.contains("totality rejected a while loop"), "{err}");
    }

    /// Loopback REST mock of the binary cache (real sockets, real HTTP).
    struct MockCache {
        base: String,
        derivations: Arc<std::sync::Mutex<std::collections::HashMap<String, String>>>,
        puts: Arc<std::sync::atomic::AtomicUsize>,
        gets: Arc<std::sync::atomic::AtomicUsize>,
        /// `HEAD /manifests/<hex>` requests, by the requested key, so a test
        /// can prove the L3 probe never guesses a manifest id from a
        /// derivation hash.
        manifest_heads: Arc<std::sync::Mutex<Vec<String>>>,
    }

    impl MockCache {
        fn start() -> Self {
            use std::io::{Read, Write};
            use std::net::{TcpListener, TcpStream};
            use std::sync::atomic::{AtomicUsize, Ordering};
            use std::sync::Mutex;

            fn respond(s: &mut TcpStream, status: u16, body: &[u8]) {
                let reason = match status {
                    200 => "OK",
                    201 => "Created",
                    404 => "Not Found",
                    _ => "Error",
                };
                let head = format!(
                    "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = s.write_all(head.as_bytes());
                let _ = s.write_all(body);
                let _ = s.flush();
            }

            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let chunks: Arc<Mutex<std::collections::HashMap<String, Vec<u8>>>> =
                Arc::new(Mutex::new(std::collections::HashMap::new()));
            let manifests = Arc::new(Mutex::new(std::collections::HashMap::new()));
            let derivations: Arc<Mutex<std::collections::HashMap<String, String>>> =
                Arc::new(Mutex::new(std::collections::HashMap::new()));
            let manifest_heads: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
            let puts = Arc::new(AtomicUsize::new(0));
            let gets = Arc::new(AtomicUsize::new(0));

            let (c2, m2, p2, g2) = (
                chunks.clone(),
                manifests.clone(),
                puts.clone(),
                gets.clone(),
            );
            let (d2, h2) = (derivations.clone(), manifest_heads.clone());
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut s) = stream else { continue };
                    let mut head = Vec::new();
                    let mut byte = [0u8; 1];
                    while !head.ends_with(b"\r\n\r\n") {
                        match s.read(&mut byte) {
                            Ok(1) => head.push(byte[0]),
                            _ => break,
                        }
                    }
                    let text = String::from_utf8_lossy(&head).to_string();
                    let mut lines = text.split("\r\n");
                    let req = lines.next().unwrap_or("");
                    let mut parts = req.split_whitespace();
                    let method = parts.next().unwrap_or("").to_string();
                    let path = parts
                        .next()
                        .unwrap_or("")
                        .trim_start_matches('/')
                        .to_string();
                    let mut len = 0usize;
                    let mut content_encoding = String::new();
                    let mut accept_encoding = String::new();
                    for l in lines {
                        let lower = l.to_ascii_lowercase();
                        if let Some(v) = lower.strip_prefix("content-length:") {
                            len = v.trim().parse().unwrap_or(0);
                        } else if let Some(v) = lower.strip_prefix("content-encoding:") {
                            content_encoding = v.trim().to_string();
                        } else if let Some(v) = lower.strip_prefix("accept-encoding:") {
                            accept_encoding = v.trim().to_string();
                        }
                    }
                    let mut body = vec![0u8; len];
                    if len > 0 && s.read_exact(&mut body).is_err() {
                        continue;
                    }
                    let (kind, hash) = match path.split_once('/') {
                        Some((k, h)) => (k.to_string(), h.to_string()),
                        None => (path.clone(), String::new()),
                    };
                    match (method.as_str(), kind.as_str(), hash.as_str()) {
                        ("POST", "chunks", "missing") => {
                            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
                            let hashes = v["hashes"].as_array().unwrap();
                            let held = c2.lock().unwrap();
                            let missing: Vec<&str> = hashes
                                .iter()
                                .map(|h| h.as_str().unwrap())
                                .filter(|h| !held.contains_key(*h))
                                .collect();
                            drop(held);
                            let out = serde_json::json!({ "missing": missing }).to_string();
                            respond(&mut s, 200, out.as_bytes());
                        }
                        ("PUT", "chunks", h) => {
                            p2.fetch_add(1, Ordering::Relaxed);
                            // The digest a cache stores under is the
                            // plaintext's, so decode the wire codec first.
                            let plain = if content_encoding == "zstd" {
                                match zstd::stream::decode_all(&body[..]) {
                                    Ok(d) => d,
                                    Err(_) => {
                                        respond(&mut s, 400, b"");
                                        continue;
                                    }
                                }
                            } else {
                                body.clone()
                            };
                            c2.lock().unwrap().insert(h.to_string(), plain);
                            respond(&mut s, 201, b"");
                        }
                        ("GET", "chunks", h) => {
                            g2.fetch_add(1, Ordering::Relaxed);
                            match c2.lock().unwrap().get(h).cloned() {
                                Some(d) if accept_encoding.contains("zstd") => {
                                    match zstd::bulk::compress(&d, 3) {
                                        Ok(c) if c.len() < d.len() => {
                                            // A compressed body needs its
                                            // `Content-Encoding` header.
                                            let head = format!(
                                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\
                                                 Content-Encoding: zstd\r\nConnection: close\r\n\r\n",
                                                c.len()
                                            );
                                            let _ = s.write_all(head.as_bytes());
                                            let _ = s.write_all(&c);
                                            let _ = s.flush();
                                        }
                                        _ => respond(&mut s, 200, &d),
                                    }
                                }
                                Some(d) => respond(&mut s, 200, &d),
                                None => respond(&mut s, 404, b""),
                            }
                        }
                        ("HEAD", "manifests", h) => {
                            h2.lock().unwrap().push(h.to_string());
                            let ok = m2.lock().unwrap().contains_key(h);
                            respond(&mut s, if ok { 200 } else { 404 }, b"");
                        }
                        ("PUT", "manifests", h) => {
                            // Index the derivation exactly as a real cache
                            // does: decode the manifest, record its drv_hash.
                            if let Ok(m) = Manifest::from_bytes(&body) {
                                if let Some(drv) = m.drv_hash {
                                    d2.lock().unwrap().insert(hex(&drv), h.to_string());
                                }
                            }
                            m2.lock().unwrap().insert(h.to_string(), body);
                            respond(&mut s, 201, b"");
                        }
                        ("POST", "derivations", "lookup") => {
                            let v: serde_json::Value = serde_json::from_slice(&body).unwrap();
                            let want = v["derivations"].as_array().unwrap();
                            let index = d2.lock().unwrap();
                            let mut out = serde_json::Map::new();
                            for d in want.iter().filter_map(|d| d.as_str()) {
                                out.insert(
                                    d.to_string(),
                                    match index.get(d) {
                                        Some(m) => serde_json::Value::String(m.clone()),
                                        None => serde_json::Value::Null,
                                    },
                                );
                            }
                            drop(index);
                            let text = serde_json::json!({ "manifests": out }).to_string();
                            respond(&mut s, 200, text.as_bytes());
                        }
                        ("PUT", "derivations", d) => {
                            let id = String::from_utf8_lossy(&body).trim().to_string();
                            d2.lock().unwrap().insert(d.to_string(), id);
                            respond(&mut s, 201, b"");
                        }
                        ("GET", "derivations", d) => {
                            let m = d2.lock().unwrap().get(d).cloned();
                            match m {
                                Some(id) => respond(&mut s, 200, id.as_bytes()),
                                None => respond(&mut s, 404, b""),
                            }
                        }
                        ("GET", "manifests", h) => match m2.lock().unwrap().get(h).cloned() {
                            Some(d) => respond(&mut s, 200, &d),
                            None => respond(&mut s, 404, b""),
                        },
                        _ => respond(&mut s, 404, b""),
                    }
                }
            });
            MockCache {
                base,
                derivations,
                puts,
                gets,
                manifest_heads,
            }
        }
    }

    #[test]
    fn push_then_pull_moves_only_missing_chunks() {
        use std::sync::atomic::Ordering;
        let mock = MockCache::start();
        let src = TempStore::new();
        let payload = vec![0x5Au8; 400 * 1024];
        let f = src._dir.path().join("p.bin");
        write(&f, &payload);
        let put_out = cmd_put(&src.ctx, &[f.display().to_string()]).unwrap();
        let id = put_out.split_whitespace().next().unwrap().to_string();
        let manifest = open_store(&src.ctx)
            .unwrap()
            .get_manifest(&unhex(&id).unwrap())
            .unwrap();

        let pushed = cmd_push(
            &src.ctx,
            &[id.clone(), "--remote".into(), mock.base.clone()],
        )
        .unwrap();
        let pv: serde_json::Value = serde_json::from_str(&pushed).unwrap();
        assert_eq!(
            pv["chunks_sent"].as_u64().unwrap() as usize,
            manifest.chunks.len(),
            "first push sends every chunk"
        );
        assert_eq!(mock.puts.load(Ordering::Relaxed), manifest.chunks.len());

        // Idempotent: a second push travels nothing.
        let again = cmd_push(
            &src.ctx,
            &[id.clone(), "--remote".into(), mock.base.clone()],
        )
        .unwrap();
        let av: serde_json::Value = serde_json::from_str(&again).unwrap();
        assert_eq!(av["chunks_sent"], 0);
        assert_eq!(mock.puts.load(Ordering::Relaxed), manifest.chunks.len());

        // Fresh store pulls: only missing chunks are requested.
        let dst = TempStore::new();
        let out_file = dst._dir.path().join("restored.bin");
        let pulled = cmd_pull(
            &dst.ctx,
            &[
                id.clone(),
                "--remote".into(),
                mock.base.clone(),
                "-o".into(),
                out_file.display().to_string(),
            ],
        )
        .unwrap();
        let ev: serde_json::Value = serde_json::from_str(&pulled).unwrap();
        assert_eq!(
            ev["chunks_fetched"].as_u64().unwrap() as usize,
            manifest.chunks.len()
        );
        assert_eq!(
            mock.gets.load(Ordering::Relaxed),
            manifest.chunks.len(),
            "exactly one GET per missing chunk"
        );
        assert_eq!(
            std::fs::read(&out_file).unwrap(),
            payload,
            "bytes round-trip"
        );
        assert!(
            dst.ctx
                .store_dir
                .join("manifests")
                .join(format!("{id}.mfx"))
                .exists(),
            "pulled manifest persisted"
        );
    }

    /// Sprint 6.1: `put --drv` → `push` → `eval --remote` must find the
    /// build through the cache's **derivation index**. The old test seeded
    /// the mock under the derivation hash itself, which hid the real
    /// mismatch: a manifest is addressed by its identity digest, not by the
    /// derivation the plan resolves.
    #[test]
    fn eval_remote_reads_the_derivation_index_end_to_end() {
        let mock = MockCache::start();
        let src = TempStore::new();
        let ts = TempStore::new();
        let plan_path = src._dir.path().join("plan.json");
        std::fs::write(
            &plan_path,
            r#"{"derivations":[
                {"name":"base","version":"1","builder_symbol":"stdenv.build","dependencies":[],"sources":["aa"],"env_vars":[]},
                {"name":"app","version":"1","builder_symbol":"stdenv.build","dependencies":["base"],"sources":[],"env_vars":[]}
            ]}"#,
        )
        .unwrap();
        let hashes: serde_json::Value = serde_json::from_str(
            &cmd_drv_hash(&src.ctx, &[plan_path.display().to_string()]).unwrap(),
        )
        .unwrap();
        let base_drv = hashes["resolved"]["base"].as_str().unwrap().to_string();

        // A real build recorded under that derivation, pushed to the cache.
        // The evaluating store is empty on purpose: a local manifest would
        // be an L2 hit and the L3 tier would never be consulted.
        let payload = vec![0x42u8; 300 * 1024];
        let f = src._dir.path().join("base.bin");
        write(&f, &payload);
        let put = cmd_put(
            &src.ctx,
            &[
                f.display().to_string(),
                "--drv".into(),
                base_drv.clone(),
                "--name".into(),
                "base".into(),
                "--version".into(),
                "1".into(),
            ],
        )
        .unwrap();
        let manifest_id = put.split_whitespace().next().unwrap().to_string();
        assert_ne!(
            manifest_id, base_drv,
            "the fixture must exercise the key mismatch"
        );
        cmd_push(
            &src.ctx,
            &[manifest_id.clone(), "--remote".into(), mock.base.clone()],
        )
        .unwrap();
        assert_eq!(
            mock.derivations.lock().unwrap().get(&base_drv),
            Some(&manifest_id),
            "push records the derivation index"
        );

        let json = cmd_eval(
            &ts.ctx,
            &[
                plan_path.display().to_string(),
                "--remote".into(),
                mock.base.clone(),
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["remote_hits"], serde_json::json!(["base"]));
        assert_eq!(v["store_hits"], serde_json::json!([]));
        assert!(
            !mock
                .manifest_heads
                .lock()
                .unwrap()
                .iter()
                .any(|h| h == &base_drv),
            "the L3 probe must never guess a manifest id from a derivation hash"
        );

        // An explicit target still parses next to the `--remote URL` pair
        // (the URL value must not be mistaken for the target).
        let scoped = cmd_eval(
            &ts.ctx,
            &[
                plan_path.display().to_string(),
                "app".into(),
                "--remote".into(),
                mock.base.clone(),
            ],
        )
        .unwrap();
        let sv: serde_json::Value = serde_json::from_str(&scoped).unwrap();
        assert_eq!(sv["resolved"], 2, "whole dependency closure of `app`");
    }

    /// The OCaml exporter now writes a per-derivation `totality` record
    /// ("proven" under `--pkg-totality=true`, otherwise "unproven").
    /// `load_plan` must accept it (release contract point 2), a v0 plan
    /// without the field must still parse, and the record must not move
    /// any Merkle id — drv-hash stays byte-identical either way.
    #[test]
    fn plan_totality_record_is_kept_but_never_rehashes() {
        let ts = TempStore::new();
        let mk = |totality: &str| {
            format!(
                r#"{{"derivations":[
                    {{"name":"base","version":"1","builder_symbol":"stdenv.build","dependencies":[],"sources":["aa"],"env_vars":[],"totality":"{totality}"}},
                    {{"name":"app","version":"1","builder_symbol":"stdenv.build","dependencies":["base"],"sources":[],"env_vars":[],"totality":"{totality}"}}
                ]}}"#
            )
        };
        let p = |fname: &str, body: &str| {
            let f = ts._dir.path().join(fname);
            std::fs::write(&f, body).unwrap();
            f.display().to_string()
        };
        let with_prov = p("prov.json", &mk("proven"));
        let with_unprov = p("unprov.json", &mk("unproven"));
        let v0 = p(
            "v0.json",
            r#"{"derivations":[
                {"name":"base","version":"1","builder_symbol":"stdenv.build","dependencies":[],"sources":["aa"],"env_vars":[]},
                {"name":"app","version":"1","builder_symbol":"stdenv.build","dependencies":["base"],"sources":[],"env_vars":[]}
            ]}"#,
        );

        let h_prov = cmd_drv_hash(&ts.ctx, &[with_prov.clone()]).unwrap();
        let h_unprov = cmd_drv_hash(&ts.ctx, &[with_unprov.clone()]).unwrap();
        let h_v0 = cmd_drv_hash(&ts.ctx, &[v0.clone()]).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&h_prov).unwrap(),
            serde_json::from_str::<serde_json::Value>(&h_unprov).unwrap(),
            "the totality record may not move a Merkle id"
        );
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&h_prov).unwrap()["order"],
            serde_json::from_str::<serde_json::Value>(&h_v0).unwrap()["order"],
            "a v0 plan must resolve identically"
        );
        // eval also tolerates the record (same load_plan path).
        let e = cmd_eval(&ts.ctx, &[with_prov]).unwrap();
        assert!(e.contains("\"store_hits\":[]"), "{e}");
    }

    #[test]
    fn hot_bench_synthetic_reports_both_rows() {
        let ts = TempStore::new();
        let out = cmd_hot_bench(
            &ts.ctx,
            &[
                "--size".into(),
                "1M".into(),
                "--acquire".into(),
                "1000".into(),
                "--fault-ins".into(),
                "3".into(),
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["mode"], "synthetic");
        assert_eq!(v["size_bytes"], 1024 * 1024);
        assert_eq!(v["acquire_n"], 1000);
        assert!(
            v["acquire_mean_ns"].as_f64().unwrap() > 0.0,
            "acquire mean must be measured: {out}"
        );
        assert_eq!(
            v["acquire_evictions"], 0,
            "a resident fast path must not evict: {out}"
        );
        assert_eq!(v["fault_in_n"], 3);
        let median = v["fault_in_median_ms"].as_f64().unwrap();
        assert!(median > 0.0, "fault-in must be measured: {out}");
        assert!(v["fault_in_min_ms"].as_f64().unwrap() <= median);
        assert!(median <= v["fault_in_max_ms"].as_f64().unwrap());
        // A 1 MiB cell is not the spec's 50 MB row, so no verdict is claimed.
        assert_eq!(v["fault_in_row_applies"], false);
        assert!(v["fault_in_under_15ms"].is_null());
        // The configured store must stay untouched by a synthetic probe.
        assert!(!ts.ctx.store_dir.join("manifests").exists(), "{out}");
    }

    /// `--require` (the CI smoke) must pass when both rows hold and fail on
    /// a regressed row with the row named — the failure branch is judged on
    /// the report, so a slow host is not needed to exercise it.
    #[test]
    fn hot_bench_require_gates_both_latency_rows() {
        let passing = serde_json::json!({
            "acquire_mean_ns": 31.0, "acquire_under_1us": true,
            "fault_in_row_applies": true, "fault_in_median_ms": 6.5,
            "fault_in_under_15ms": true
        });
        assert_eq!(latency_regression(&passing), None);

        let slow_acquire = serde_json::json!({
            "acquire_mean_ns": 1300.0, "acquire_under_1us": false,
            "fault_in_row_applies": true, "fault_in_median_ms": 6.5,
            "fault_in_under_15ms": true
        });
        let why = latency_regression(&slow_acquire).unwrap();
        assert!(why.contains("acquire") && why.contains("1300"), "{why}");

        let slow_fault_in = serde_json::json!({
            "acquire_mean_ns": 31.0, "acquire_under_1us": true,
            "fault_in_row_applies": true, "fault_in_median_ms": 21.5,
            "fault_in_under_15ms": false
        });
        let why = latency_regression(&slow_fault_in).unwrap();
        assert!(why.contains("fault-in") && why.contains("21.5"), "{why}");

        // A cell that is not the spec's 50 MiB one has no fault-in verdict,
        // so it cannot fail that row.
        let small = serde_json::json!({
            "acquire_mean_ns": 31.0, "acquire_under_1us": true,
            "fault_in_row_applies": false, "fault_in_median_ms": 21.5,
            "fault_in_under_15ms": null
        });
        assert_eq!(latency_regression(&small), None);

        // And the flag is wired end to end: a real synthetic run passes.
        // Enough acquisitions that one scheduler preemption cannot move the
        // mean (the row itself is measured in release by the CI smoke).
        let ts = TempStore::new();
        cmd_hot_bench(
            &ts.ctx,
            &[
                "--size".into(),
                "1M".into(),
                "--acquire".into(),
                "2000".into(),
                "--fault-ins".into(),
                "2".into(),
                "--require".into(),
            ],
        )
        .expect("--require must pass when the measured rows hold");
    }

    #[test]
    fn hot_bench_measures_a_named_cell() {
        let ts = TempStore::new();
        let f = ts._dir.path().join("probe.bin");
        write(&f, &vec![0x5Au8; 256 * 1024]);
        let put = cmd_put(
            &ts.ctx,
            &[f.display().to_string(), "--name".into(), "probe".into()],
        )
        .unwrap();
        let id: String = put.split_whitespace().next().unwrap().to_string();
        let out = cmd_hot_bench(
            &ts.ctx,
            &[
                id.clone(),
                "--acquire".into(),
                "50".into(),
                "--fault-ins".into(),
                "2".into(),
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["mode"], "cell");
        assert_eq!(v["manifest"], id);
        assert_eq!(v["size_bytes"], 256 * 1024);
        assert_eq!(v["fault_in_row_applies"], false);
        assert!(v["fault_in_median_ms"].as_f64().unwrap() > 0.0);
    }

    /// Sprint 6.3: `get`, `pull` and single-cell `load` all honour the
    /// signer policy. Before this, `get` hydrated with
    /// `enforce_signatures = false`, `pull` checked only the content
    /// identity, and `load` verified the owner only when a provider was
    /// present.
    #[test]
    fn get_and_pull_enforce_the_signer_allowlist() {
        use avm_cas::crypto::{signing_key_from_seed, verifying_key_bytes};
        let seed = [0x21u8; 32];
        let trusted = hex(&verifying_key_bytes(&signing_key_from_seed(&seed)));
        let other = hex(&verifying_key_bytes(&signing_key_from_seed(&[0x22u8; 32])));

        let src = TempStore::new();
        let f = src._dir.path().join("signed.bin");
        write(&f, &vec![0x33u8; 200 * 1024]);
        let put = cmd_put(
            &src.ctx,
            &[
                f.display().to_string(),
                "--sign".into(),
                hex(&seed),
                "--name".into(),
                "signed".into(),
            ],
        )
        .unwrap();
        let id = put.split_whitespace().next().unwrap().to_string();

        let err = cmd_get(
            &src.ctx,
            &[id.clone(), "--allow-signer".into(), other.clone()],
        )
        .unwrap_err();
        assert!(err.contains("untrusted key"), "{err}");
        cmd_get(
            &src.ctx,
            &[id.clone(), "--allow-signer".into(), trusted.clone()],
        )
        .expect("the recorded signer must be accepted");

        let mock = MockCache::start();
        cmd_push(
            &src.ctx,
            &[id.clone(), "--remote".into(), mock.base.clone()],
        )
        .unwrap();
        let dst = TempStore::new();
        let err = cmd_pull(
            &dst.ctx,
            &[
                id.clone(),
                "--remote".into(),
                mock.base.clone(),
                "--allow-signer".into(),
                other.clone(),
            ],
        )
        .unwrap_err();
        assert!(err.contains("untrusted key"), "pull must refuse: {err}");
        cmd_pull(
            &dst.ctx,
            &[
                id.clone(),
                "--remote".into(),
                mock.base.clone(),
                "--allow-signer".into(),
                trusted,
            ],
        )
        .expect("a trusted manifest must pull");

        // An unsigned cell is refused when a signature is required.
        let plain = dst._dir.path().join("plain.bin");
        write(&plain, b"unsigned cell");
        let plain_put = cmd_put(&dst.ctx, &[plain.display().to_string()]).unwrap();
        let plain_id = plain_put.split_whitespace().next().unwrap().to_string();
        let err = cmd_get(&dst.ctx, &[plain_id, "--require-signatures".into()]).unwrap_err();
        assert!(err.contains("unsigned"), "{err}");
    }

    /// Sprint 6.5: `lock` writes the pin from the store, and `eval --lock`
    /// adopts a pinned id without hashing the subtree. The pin is the
    /// caller's assertion about inputs (as in any lock file), which is why
    /// its hits are reported in their own `lock_hits` bucket.
    #[test]
    fn lock_pins_a_derivation_and_eval_skips_its_subtree() {
        let ts = TempStore::new();
        let plan_path = ts._dir.path().join("plan.json");
        std::fs::write(
            &plan_path,
            r#"{"derivations":[
                {"name":"base","version":"1","builder_symbol":"stdenv.build","dependencies":[],"sources":["aa"],"env_vars":[]},
                {"name":"app","version":"1","builder_symbol":"stdenv.build","dependencies":["base"],"sources":[],"env_vars":[]}
            ]}"#,
        )
        .unwrap();
        let hashes: serde_json::Value = serde_json::from_str(
            &cmd_drv_hash(&ts.ctx, &[plan_path.display().to_string()]).unwrap(),
        )
        .unwrap();
        let base_id = hashes["resolved"]["base"].as_str().unwrap().to_string();
        let app_id = hashes["resolved"]["app"].as_str().unwrap().to_string();

        // Only `base` has a built cell; `app` has none yet.
        let f = ts._dir.path().join("base.bin");
        write(&f, &vec![0x77u8; 128 * 1024]);
        cmd_put(
            &ts.ctx,
            &[
                f.display().to_string(),
                "--drv".into(),
                base_id.clone(),
                "--name".into(),
                "base".into(),
                "--version".into(),
                "1".into(),
            ],
        )
        .unwrap();

        let lock_path = ts._dir.path().join("plan.lock");
        let out = cmd_lock(
            &ts.ctx,
            &[
                plan_path.display().to_string(),
                "--for".into(),
                "app".into(),
                "-o".into(),
                lock_path.display().to_string(),
            ],
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["entries"], 1, "only the built node can be pinned: {out}");
        assert_eq!(v["missing"], serde_json::json!(["app"]));
        assert_eq!(v["names"], serde_json::json!(["base"]));

        let eval = cmd_eval(
            &ts.ctx,
            &[
                plan_path.display().to_string(),
                "app".into(),
                "--lock".into(),
                lock_path.display().to_string(),
            ],
        )
        .unwrap();
        let ev: serde_json::Value = serde_json::from_str(&eval).unwrap();
        assert_eq!(ev["lock_hits"], serde_json::json!(["base"]));
        assert_eq!(
            ev["visited"],
            serde_json::json!(["app"]),
            "the pinned node must not be re-hashed: {eval}"
        );

        // A lock that pins the root too skips the whole plan.
        let mut full = PlanLock::new();
        let zero = [0u8; 32];
        full.insert("app", &unhex(&app_id).unwrap(), &zero, None);
        full.write(&lock_path).unwrap();
        let eval = cmd_eval(
            &ts.ctx,
            &[
                plan_path.display().to_string(),
                "app".into(),
                "--lock".into(),
                lock_path.display().to_string(),
            ],
        )
        .unwrap();
        let ev: serde_json::Value = serde_json::from_str(&eval).unwrap();
        assert_eq!(ev["lock_hits"], serde_json::json!(["app"]));
        assert_eq!(ev["visited"], serde_json::json!([]));
        assert_eq!(ev["target"], app_id);
    }

    /// Sprint 7.3: push/pull through an `fs:` pack repository travel only
    /// the chunks no pack covers, and the pack is the unit that moves.
    #[test]
    fn pack_push_and_pull_move_only_missing_packs() {
        let src = TempStore::new();
        let payload = vec![0x3Cu8; 500 * 1024];
        let f = src._dir.path().join("p.bin");
        write(&f, &payload);
        let id = cmd_put(&src.ctx, &[f.display().to_string()])
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_string();
        let manifest = open_store(&src.ctx)
            .unwrap()
            .get_manifest(&unhex(&id).unwrap())
            .unwrap();

        let remote = tempfile::tempdir().unwrap();
        let spec = format!("fs:{}", remote.path().display());
        let pushed = cmd_push(&src.ctx, &[id.clone(), "--remote".into(), spec.clone()]).unwrap();
        let pv: serde_json::Value = serde_json::from_str(&pushed).unwrap();
        assert_eq!(
            pv["chunks_sent"].as_u64().unwrap() as usize,
            manifest.chunks.len(),
            "first push sends every chunk, in one pack"
        );
        assert!(pv["pack"].is_string(), "a pack was written: {pv}");
        let packs: Vec<_> = std::fs::read_dir(remote.path().join("packs"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        assert_eq!(packs.len(), 1, "one immutable pack, not one file per chunk");
        assert!(remote.path().join("manifests").join(&id).is_file());

        // Idempotent: a second push uploads no pack and no chunk.
        let again = serde_json::from_str::<serde_json::Value>(
            &cmd_push(&src.ctx, &[id.clone(), "--remote".into(), spec.clone()]).unwrap(),
        )
        .unwrap();
        assert_eq!(again["chunks_sent"], 0);
        assert_eq!(again["pack"], serde_json::Value::Null);
        assert_eq!(
            std::fs::read_dir(remote.path().join("packs"))
                .unwrap()
                .count(),
            1
        );

        // A fresh store pulls: one pack download, every chunk extracted.
        let dst = TempStore::new();
        let out = dst._dir.path().join("restored.bin");
        let pulled = cmd_pull(
            &dst.ctx,
            &[
                id.clone(),
                "--remote".into(),
                spec.clone(),
                "-o".into(),
                out.display().to_string(),
            ],
        )
        .unwrap();
        let ev: serde_json::Value = serde_json::from_str(&pulled).unwrap();
        assert_eq!(
            ev["chunks_fetched"].as_u64().unwrap() as usize,
            manifest.chunks.len()
        );
        assert_eq!(ev["packs_fetched"], 1);
        assert_eq!(std::fs::read(&out).unwrap(), payload);

        // Nothing is fetched a second time.
        let again = serde_json::from_str::<serde_json::Value>(
            &cmd_pull(&dst.ctx, &[id.clone(), "--remote".into(), spec]).unwrap(),
        )
        .unwrap();
        assert_eq!(again["chunks_fetched"], 0);
    }

    #[test]
    fn pack_push_records_the_derivation_index() {
        let src = TempStore::new();
        let f = src._dir.path().join("cell.bin");
        write(&f, b"derived cell");
        let drv_hex = "11".repeat(32);
        let drv = unhex(&drv_hex).unwrap();
        let id = cmd_put(
            &src.ctx,
            &[f.display().to_string(), "--drv".into(), drv_hex.clone()],
        )
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .to_string();
        let remote = tempfile::tempdir().unwrap();
        let spec = format!("fs:{}", remote.path().display());
        cmd_push(&src.ctx, &[id.clone(), "--remote".into(), spec.clone()]).unwrap();
        let entry =
            std::fs::read_to_string(remote.path().join("derivations").join(hex(&drv))).unwrap();
        assert_eq!(entry, id);
    }

    /// Sprint 7.3: `deploy` materializes immutable packs and switches
    /// `current` by one rename; `rollback` returns to the predecessor.
    #[test]
    fn deploy_and_rollback_switch_current_atomically() {
        let src = TempStore::new();
        let mut ids = Vec::new();
        for (name, body) in [
            ("one.bin", b"first".as_slice()),
            ("two.bin", b"second".as_slice()),
        ] {
            let f = src._dir.path().join(name);
            write(&f, body);
            let id = cmd_put(&src.ctx, &[f.display().to_string()])
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap()
                .to_string();
            ids.push(id);
        }
        let remote = tempfile::tempdir().unwrap();
        let spec = format!("fs:{}", remote.path().display());
        for id in &ids {
            cmd_push(&src.ctx, &[id.clone(), "--remote".into(), spec.clone()]).unwrap();
        }

        let root = tempfile::tempdir().unwrap();
        let first = cmd_deploy(
            &src.ctx,
            &[
                ids[0].clone(),
                "--remote".into(),
                spec.clone(),
                "--root".into(),
                root.path().display().to_string(),
            ],
        )
        .unwrap();
        let first: serde_json::Value = serde_json::from_str(&first).unwrap();
        let current = std::fs::read_link(root.path().join("current")).unwrap();
        assert_eq!(
            current,
            Path::new("deployments").join(first["deployment"].as_str().unwrap())
        );
        assert_eq!(first["packs_fetched"], 1);

        let second = cmd_deploy(
            &src.ctx,
            &[
                ids[1].clone(),
                "--remote".into(),
                spec.clone(),
                "--root".into(),
                root.path().display().to_string(),
            ],
        )
        .unwrap();
        let second: serde_json::Value = serde_json::from_str(&second).unwrap();
        assert_eq!(second["previous"], first["deployment"]);

        let status: serde_json::Value = serde_json::from_str(
            &cmd_deployment_status(
                &src.ctx,
                &["--root".into(), root.path().display().to_string()],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(status["manifest"], ids[1]);

        let rolled: serde_json::Value = serde_json::from_str(
            &cmd_rollback(
                &src.ctx,
                &["--root".into(), root.path().display().to_string()],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(rolled["to"], first["deployment"]);
        let status: serde_json::Value = serde_json::from_str(
            &cmd_deployment_status(
                &src.ctx,
                &["--root".into(), root.path().display().to_string()],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(status["manifest"], ids[0]);
    }

    fn claim_payload() -> Vec<u8> {
        let fields = [
            "module", "profile", "schema", "sources", "features", "grants", "cps", "provider",
            "adapters", "exports",
        ];
        let evidence: serde_json::Map<String, serde_json::Value> = fields
            .into_iter()
            .map(|field| {
                (
                    field.to_string(),
                    serde_json::json!({
                        "class": "runtime-tested",
                        "assumptions": ["measured from these bytes"],
                        "gaps": [],
                    }),
                )
            })
            .collect();
        let root = serde_json::json!({
            "format": "umbrella-bundle/2",
            "schema": 1,
            "profile": "trusted-native",
            "module": "claim-fixture",
            "sources": [{
                "path": "ClaimFixture.aum",
                "sha256": "1111111111111111111111111111111111111111111111111111111111111111",
            }],
            "features": [],
            "grants": ["rs_demo"],
            "cps": {
                "sha256": "2222222222222222222222222222222222222222222222222222222222222222",
                "bytes": 128,
            },
            "provider": {
                "sha256": "3333333333333333333333333333333333333333333333333333333333333333",
                "needed": ["libc.so.6"],
                "scalar_abi": 1,
            },
            "adapters": {
                "descriptor_sha256": "4444444444444444444444444444444444444444444444444444444444444444",
            },
            "exports": [{"name": "demo", "params": [], "returns": "Int64"}],
            "signing": {"format": "avm-manifest", "signed": false},
            "evidence": evidence,
            "unbound": [
                "approved_statements",
                "object_capture_sha256",
                "policy_epoch",
                "proof_artifacts",
                "theory",
            ],
        });
        serde_json::to_vec(&root).unwrap()
    }

    /// A minimal `.avm` cell carrying `drv` and signed with `seed`, so a D24
    /// claim can bind to it (`cps.sha256` is `2222…` in `claim_payload`).
    fn claim_cell_with_drv(drv: [u8; 32], seed: [u8; 32]) -> Vec<u8> {
        let doc = parse_avce(&avce_bytes()).expect("AVCE fixture");
        build_cell(&BuildCell {
            drv_hash: drv,
            capability_table: &serde_json::json!([]),
            avce: &doc,
            signing_seed: &seed,
        })
        .expect("cell fixture")
    }

    fn claim_cell(seed: [u8; 32]) -> Vec<u8> {
        claim_cell_with_drv([0x22u8; 32], seed)
    }

    /// D24 item 3: deploy signs an emitted payload, and a deployment refuses
    /// a stale, untrusted or over-claimed claim before `current` moves.
    #[test]
    fn deploy_signs_and_refuses_a_stale_or_untrusted_claim() {
        let src = TempStore::new();
        let seed = [0x42u8; 32];
        let other_seed = [0x43u8; 32];
        let key = avm_manifest::claim::signing_key_from_seed(&seed).unwrap();
        let trusted = avm_cas::engine::hex(&avm_manifest::verifying_key_bytes(&key));
        let other = avm_cas::engine::hex(&avm_manifest::verifying_key_bytes(
            &avm_manifest::claim::signing_key_from_seed(&other_seed).unwrap(),
        ));
        let seed_hex = avm_cas::engine::hex(&seed);
        let other_seed_hex = avm_cas::engine::hex(&other_seed);
        let mut ids = Vec::new();
        let files: Vec<(&str, Vec<u8>, Option<&str>)> = vec![
            ("one.bin", b"first".to_vec(), Some(seed_hex.as_str())),
            ("two.bin", claim_cell(seed), Some(seed_hex.as_str())),
            ("unsigned.bin", b"third".to_vec(), None),
            ("foreign.bin", b"fourth".to_vec(), Some(other_seed_hex.as_str())),
            // Same signer, different derivation: wrong bundle bytes.
            (
                "wrong-drv.bin",
                claim_cell_with_drv([0x11u8; 32], seed),
                Some(seed_hex.as_str()),
            ),
            // Right derivation, cell signed by another key: not the claim signer.
            (
                "bad-cell-sig.bin",
                claim_cell_with_drv([0x22u8; 32], other_seed),
                Some(seed_hex.as_str()),
            ),
        ];
        for (name, body, sign) in files {
            let f = src._dir.path().join(name);
            write(&f, &body);
            let mut put = vec![f.display().to_string()];
            if let Some(seed) = sign {
                put.push("--sign".into());
                put.push(seed.into());
            }
            ids.push(
                cmd_put(&src.ctx, &put)
                    .unwrap()
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .to_string(),
            );
        }
        let remote = tempfile::tempdir().unwrap();
        let spec = format!("fs:{}", remote.path().display());
        for id in &ids {
            cmd_push(&src.ctx, &[id.clone(), "--remote".into(), spec.clone()]).unwrap();
        }
        let root = tempfile::tempdir().unwrap();
        let root_arg = root.path().display().to_string();

        let bundle = src._dir.path().join("bundle.json");
        std::fs::write(&bundle, claim_payload()).unwrap();
        let claim = src._dir.path().join("claim.avmc");

        let deploy_id = |id: &str, extra: &[String]| {
            let mut args = vec![
                id.to_string(),
                "--remote".into(),
                spec.clone(),
                "--root".into(),
                root_arg.clone(),
            ];
            args.extend_from_slice(extra);
            cmd_deploy(&src.ctx, &args)
        };
        let deploy = |extra: &[String]| deploy_id(&ids[1], extra);

        // Sign the emitted payload into an envelope while deploying.
        let signed = deploy(&[
            "--bundle".into(),
            bundle.display().to_string(),
            "--sign".into(),
            avm_cas::engine::hex(&seed),
            "--epoch".into(),
            "7".into(),
            "--issued-unix".into(),
            "1000".into(),
            "--claim-out".into(),
            claim.display().to_string(),
        ])
        .unwrap();
        let signed: serde_json::Value = serde_json::from_str(&signed).unwrap();
        assert_eq!(signed["claim"]["epoch"], 7);
        assert!(claim.exists(), "the envelope was written");

        // A trusted, fresh claim with the required epoch passes.
        let verified = deploy(&[
            "--claim".into(),
            claim.display().to_string(),
            "--trust".into(),
            trusted.clone(),
            "--epoch".into(),
            "7".into(),
            "--max-age".into(),
            "100".into(),
            "--now".into(),
            "1050".into(),
        ])
        .unwrap();
        let verified: serde_json::Value = serde_json::from_str(&verified).unwrap();
        assert_eq!(verified["claim"]["payload_bytes"], claim_payload().len());
        assert_eq!(verified["claim"]["claims"].as_array().unwrap().len(), 10);
        assert_eq!(verified["claim"]["unbound"].as_array().unwrap().len(), 5);

        // Stale: the same claim at a later clock is refused, and `current`
        // does not move back to the first deployment.
        let stale = deploy(&[
            "--claim".into(),
            claim.display().to_string(),
            "--trust".into(),
            trusted.clone(),
            "--max-age".into(),
            "100".into(),
            "--now".into(),
            "2000".into(),
        ])
        .unwrap_err();
        assert!(stale.contains("stale"), "{stale}");

        // Untrusted: a key not in the trust set is refused even though the
        // signature is valid for its embedded key.
        let untrusted = deploy(&[
            "--claim".into(),
            claim.display().to_string(),
            "--trust".into(),
            other,
            "--now".into(),
            "1050".into(),
        ])
        .unwrap_err();
        assert!(untrusted.contains("not trusted"), "{untrusted}");

        // Over-claimed: a symbolic floor on a runtime-tested payload.
        let over = deploy(&[
            "--claim".into(),
            claim.display().to_string(),
            "--trust".into(),
            trusted.clone(),
            "--now".into(),
            "1050".into(),
            "--require".into(),
            "cps=symbolic-invariant-proved".into(),
        ])
        .unwrap_err();
        assert!(over.contains("symbolic-invariant-proved"), "{over}");

        // A flipped byte inside the signed payload fails the signature check.
        // Build the envelope directly so the forged bytes never reach a
        // deployment root.
        let mut bytes = avm_manifest::claim::sign_claim(&claim_payload(), 7, 1000, &key);
        let payload_at = bytes.len() - 3309 - 1952 - 4 - 4 - 1;
        bytes[payload_at] ^= 1;
        let forged = src._dir.path().join("forged.avmc");
        std::fs::write(&forged, &bytes).unwrap();
        let bad_sig = deploy(&[
            "--claim".into(),
            forged.display().to_string(),
            "--trust".into(),
            trusted.clone(),
            "--now".into(),
            "1050".into(),
        ])
        .unwrap_err();
        assert!(bad_sig.contains("signature"), "{bad_sig}");

        // Binding: the claim's signer must be the manifest's signer. An
        // unsigned manifest is refused when a claim is supplied, and a
        // manifest signed by another key cannot borrow this claim.
        let unsigned = deploy_id(
            &ids[2],
            &[
                "--claim".into(),
                claim.display().to_string(),
                "--trust".into(),
                trusted.clone(),
                "--now".into(),
                "1050".into(),
            ],
        )
        .unwrap_err();
        assert!(unsigned.contains("unsigned manifest"), "{unsigned}");
        let foreign = deploy_id(
            &ids[3],
            &[
                "--claim".into(),
                claim.display().to_string(),
                "--trust".into(),
                trusted.clone(),
                "--now".into(),
                "1050".into(),
            ],
        )
        .unwrap_err();
        assert!(foreign.contains("does not match manifest signer"), "{foreign}");

        // D24 payload-digest-to-artifact binding: the same signer's claim for
        // this bundle is refused for a cell with a different derivation hash
        // and for a cell whose signature is not under the claim signer.
        let wrong_drv = deploy_id(
            &ids[4],
            &[
                "--claim".into(),
                claim.display().to_string(),
                "--trust".into(),
                trusted.clone(),
                "--now".into(),
                "1050".into(),
            ],
        )
        .unwrap_err();
        assert!(
            wrong_drv.contains("does not match the deployed cell derivation"),
            "{wrong_drv}"
        );
        let bad_cell_sig = deploy_id(
            &ids[5],
            &[
                "--claim".into(),
                claim.display().to_string(),
                "--trust".into(),
                trusted.clone(),
                "--now".into(),
                "1050".into(),
            ],
        )
        .unwrap_err();
        assert!(
            bad_cell_sig.contains("signature does not verify under the claim signer"),
            "{bad_cell_sig}"
        );

        // The successful deployment is still the active one.
        let status: serde_json::Value = serde_json::from_str(
            &cmd_deployment_status(&src.ctx, &["--root".into(), root_arg]).unwrap(),
        )
        .unwrap();
        assert_eq!(status["manifest"], ids[1]);
    }

    #[test]
    fn size_parser() {
        assert_eq!(parse_size("4096").unwrap(), 4096);
        assert_eq!(parse_size("256K").unwrap(), 256 * 1024);
        assert_eq!(parse_size("1G").unwrap(), 1024 * 1024 * 1024);
        assert!(parse_size("bogus").is_err());
    }

    // ── §11.1/§11.2: the prefix, the store default, and `install` ────

    /// The smallest ELF the audit reads: a `PT_LOAD` over the data and an
    /// optional `PT_INTERP`. No dynamic segment, so no RPATH to parse.
    fn elf64(interp: Option<&str>, load_align: u64, entry: u64) -> Vec<u8> {
        let phnum = 1 + usize::from(interp.is_some());
        let phoff = 64usize;
        let data_off = phoff + phnum * 56;
        let mut out = vec![0u8; data_off];
        if let Some(text) = interp {
            out.extend_from_slice(text.as_bytes());
            out.push(0);
        } else {
            out.push(0);
        }
        let base = 0x400000u64;
        out[0..4].copy_from_slice(b"\x7fELF");
        out[4] = 2; // ELFCLASS64
        out[5] = 1; // little endian
        out[6] = 1;
        let put16 = |out: &mut Vec<u8>, at: usize, v: u16| {
            out[at..at + 2].copy_from_slice(&v.to_le_bytes())
        };
        let put32 = |out: &mut Vec<u8>, at: usize, v: u32| {
            out[at..at + 4].copy_from_slice(&v.to_le_bytes())
        };
        let put64 = |out: &mut Vec<u8>, at: usize, v: u64| {
            out[at..at + 8].copy_from_slice(&v.to_le_bytes())
        };
        put16(&mut out, 16, 2); // ET_EXEC
        put64(&mut out, 24, entry);
        put64(&mut out, 32, phoff as u64);
        put16(&mut out, 52, 64);
        put16(&mut out, 54, 56);
        put16(&mut out, 56, phnum as u16);
        put32(&mut out, 64, 1); // PT_LOAD
        put64(&mut out, 64 + 8, data_off as u64);
        put64(&mut out, 64 + 16, base + data_off as u64);
        let data_len = out.len() as u64 - data_off as u64;
        put64(&mut out, 64 + 32, data_len);
        put64(&mut out, 64 + 48, load_align);
        if let Some(text) = interp {
            let ph = 64 + 56;
            put32(&mut out, ph, 3); // PT_INTERP
            put64(&mut out, ph + 8, data_off as u64);
            put64(&mut out, ph + 16, base + data_off as u64);
            put64(&mut out, ph + 32, text.len() as u64 + 1);
            put64(&mut out, ph + 48, 1);
        }
        out
    }

    fn store_file(ctx: &Ctx, bytes: &[u8], name: &str, version: &str) -> String {
        let path = ctx.store_dir.join(format!("{name}-{version}.cell"));
        std::fs::create_dir_all(&ctx.store_dir).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let out = cmd_put(
            ctx,
            &[
                path.display().to_string(),
                "--name".into(),
                name.into(),
                "--version".into(),
                version.into(),
            ],
        )
        .unwrap();
        out.split_whitespace().next().unwrap().to_string()
    }

    /// §11.1: the four rules in order, each one shadowing the next.
    #[test]
    fn prefix_precedence_is_flag_then_env_then_plan_then_profile() {
        let flag = Some(PathBuf::from("/flag"));
        let env = Some(PathBuf::from("/env"));
        let plan = Some(PathBuf::from("/plan"));
        assert_eq!(
            resolve_prefix(
                flag.clone(),
                env.clone(),
                plan.clone(),
                Target::PosixGeneric
            ),
            (PathBuf::from("/flag"), "flag")
        );
        assert_eq!(
            resolve_prefix(None, env.clone(), plan.clone(), Target::PosixGeneric),
            (PathBuf::from("/env"), "env")
        );
        assert_eq!(
            resolve_prefix(None, None, plan, Target::PosixGeneric),
            (PathBuf::from("/plan"), "plan")
        );
        assert_eq!(
            resolve_prefix(None, None, None, Target::PosixGeneric),
            (PathBuf::from("/usr/local"), "profile")
        );
        assert_eq!(
            resolve_prefix(None, None, None, Target::AndroidAarch64),
            (PathBuf::from("/data/data/app.suzuri/files"), "profile")
        );
    }

    /// §11.1: the store is the profile's directory under the prefix unless a
    /// store is named — `store` on a host prefix, `s` on Android (§3.2).
    #[test]
    fn store_follows_the_prefix_unless_it_is_named() {
        assert_eq!(
            resolve_store(None, Path::new("/pre"), Target::PosixGeneric),
            PathBuf::from("/pre/store")
        );
        // §11.1's chunk store is `<prefix>/store` on every profile; the
        // package slots are the profile's own directory (`s` on Android,
        // `pkg` elsewhere) and are not this path.
        assert_eq!(
            resolve_store(
                None,
                Path::new("/data/data/app.suzuri/files"),
                Target::AndroidAarch64
            ),
            PathBuf::from("/data/data/app.suzuri/files/store")
        );
        assert_eq!(
            Target::AndroidAarch64.store_root_for(Path::new("/data/data/app.suzuri/files")),
            PathBuf::from("/data/data/app.suzuri/files/s")
        );
        assert_eq!(
            resolve_store(
                Some(PathBuf::from("/elsewhere")),
                Path::new("/pre"),
                Target::PosixGeneric
            ),
            PathBuf::from("/elsewhere")
        );
    }

    /// A plan's top-level `"prefix"` is read for the commands that take one,
    /// and ignored for a command that merely stores a JSON file.
    #[test]
    fn a_plans_prefix_is_read_only_where_a_plan_is_meant() {
        let dir = tempfile::tempdir().unwrap();
        let plan = dir.path().join("plan.json");
        write(&plan, br#"{"prefix":"/from/plan","derivations":[]}"#);
        let args = vec![plan.display().to_string()];
        assert_eq!(
            plan_prefix("eval", &args),
            Some(PathBuf::from("/from/plan"))
        );
        assert_eq!(plan_prefix("put", &args), None);
        let missing = vec!["/nope/absent.json".to_string()];
        assert_eq!(plan_prefix("eval", &missing), None);
    }

    /// `init` creates §11.2's directories as well as the store, and names the
    /// prefix rule that chose the location.
    #[test]
    fn init_creates_the_prefix_layout() {
        let ts = TempStore::new();
        let text = cmd_init(&ts.ctx).unwrap();
        assert!(text.contains("prefix"), "{text}");
        assert!(text.contains("prefix from flag"), "{text}");
        for dir in LAYOUT_DIRS {
            assert!(ts.ctx.prefix.join(dir).is_dir(), "{dir} missing");
        }
        assert!(ts.ctx.store_dir.is_dir());
    }

    /// A payload that is not an ELF still installs: the `lib` and `share`
    /// projections are how a prefix records what it holds, and only an
    /// executable can be projected into `bin`.
    #[test]
    fn install_writes_lib_and_share_for_a_cell_payload() {
        let ts = TempStore::new();
        let id = store_file(&ts.ctx, b"AVMC cell bytes", "greet", "1.0");
        let report: serde_json::Value =
            serde_json::from_str(&cmd_install(&ts.ctx, std::slice::from_ref(&id)).unwrap())
                .unwrap();
        assert_eq!(report["name"], "greet");
        assert_eq!(report["identity"], id);
        assert!(report["bin"].is_null(), "{report}");
        assert!(ts.ctx.prefix.join("lib/avm/greet-1.0").is_file());
        assert!(ts
            .ctx
            .prefix
            .join("share/avm/greet/manifest.json")
            .is_file());
        let record = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert!(record.contains(&format!("identity = \"{id}\"")), "{record}");
    }

    /// An ELF the profile accepts is projected into `bin` as a relative link
    /// to a mode-`0700` payload — the shape Android will execute.
    #[test]
    #[cfg(unix)]
    fn install_projects_an_elf_into_bin_at_0700() {
        use std::os::unix::fs::PermissionsExt;
        let ts = TempStore::new();
        let id = store_file(&ts.ctx, &elf64(None, 0x1000, 0x401000), "hello", "2.12");
        let report: serde_json::Value =
            serde_json::from_str(&cmd_install(&ts.ctx, &[id]).unwrap()).unwrap();
        assert_eq!(report["bin"], "bin/hello");
        assert_eq!(report["elf"]["entry"], 0x401000u64);
        let link = ts.ctx.prefix.join("bin/hello");
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            PathBuf::from("../lib/avm/hello-2.12")
        );
        let mode = std::fs::metadata(ts.ctx.prefix.join("lib/avm/hello-2.12"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
    }

    /// The profile is the target's, so an Android install refuses a host
    /// loader — before anything is projected.
    #[test]
    fn install_refuses_an_android_image_built_for_the_host_loader() {
        let ts = TempStore::new();
        let payload = elf64(Some("/lib64/ld-linux-x86-64.so.2"), 0x4000, 0x401000);
        let id = store_file(&ts.ctx, &payload, "hello", "2.12");
        let error =
            cmd_install(&ts.ctx, &[id, "--profile".into(), "android-aarch64".into()]).unwrap_err();
        assert!(error.contains("/system/bin/linker64"), "{error}");
        assert!(!ts.ctx.prefix.join("bin/hello").exists());
        assert!(!ts.ctx.prefix.join("lib/avm/hello-2.12").exists());
    }

    /// Re-installing the same identity rewrites its record instead of
    /// appending a second one.
    #[test]
    fn install_replaces_its_record_for_the_same_identity() {
        let ts = TempStore::new();
        let id = store_file(&ts.ctx, b"AVMC cell bytes", "greet", "1.0");
        cmd_install(&ts.ctx, std::slice::from_ref(&id)).unwrap();
        cmd_install(&ts.ctx, std::slice::from_ref(&id)).unwrap();
        let record = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert_eq!(record.matches("[[installed]]").count(), 1, "{record}");
    }

    /// A canonical package archive installs into its own slot (not the old
    /// single-file projection), with the placeholders expanded on the
    /// projected copy and `profile/bin` pointing at it; `remove` takes all of
    /// it back out. §3.2 / Sprint 1 Task 1.4.
    #[test]
    #[cfg(unix)]
    fn a_package_archive_installs_into_an_isolated_slot_and_removes() {
        use std::os::unix::fs::PermissionsExt;

        let ts = TempStore::new();
        let tree = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tree.path().join("bin")).unwrap();
        std::fs::create_dir_all(tree.path().join("share/doc")).unwrap();
        std::fs::write(
            tree.path().join("bin/hello"),
            b"#!/bin/sh\nexec @SELF@/bin/hello.real \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(
            tree.path().join("bin/hello"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::fs::write(
            tree.path().join("share/doc/notes"),
            b"rendered from @STORE_ROOT@\n",
        )
        .unwrap();
        let meta = avm_exec::builder::PkgMeta::measure(
            tree.path(),
            avm_exec::builder::PkgMeta {
                schema: 1,
                upstream_pkg: "hello".into(),
                upstream_ver: "2.12".into(),
                prefix_mode: String::new(),
                store_dirname: "dir-hello".into(),
                dep_dirs: vec![],
                hooks: vec![],
                copyright_relpath: Some("share/doc/notes".into()),
                files: vec![],
            },
        )
        .unwrap();
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &meta).unwrap();
        let id = store_file(&ts.ctx, &archive, "hello", "2.12");

        let report: serde_json::Value =
            serde_json::from_str(&cmd_install(&ts.ctx, std::slice::from_ref(&id)).unwrap())
                .unwrap();
        assert_eq!(report["layout"], "isolated", "{report}");
        assert_eq!(report["files"], 2);
        let slot = ts.ctx.prefix.join("pkg/dir-hello");
        assert_eq!(report["store_dir"], slot.display().to_string());
        // Expanded on the projected copy...
        assert_eq!(
            std::fs::read_to_string(slot.join("bin/hello")).unwrap(),
            format!("#!/bin/sh\nexec {}/bin/hello.real \"$@\"\n", slot.display())
        );
        assert_eq!(
            std::fs::read_to_string(slot.join("share/doc/notes")).unwrap(),
            format!("rendered from {}\n", ts.ctx.prefix.join("pkg").display())
        );
        // ...while the archive it came from still names the placeholders, so
        // the same cell installs at another prefix unchanged.
        assert!(String::from_utf8_lossy(&archive).contains("@SELF@"));

        let link = ts.ctx.prefix.join("profile/bin/hello");
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            PathBuf::from("../../../pkg/dir-hello/bin/hello")
        );
        let record = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert!(record.contains("[[package]]"), "{record}");
        assert!(record.contains("store_dir = \"dir-hello\""), "{record}");

        let removed: serde_json::Value =
            serde_json::from_str(&cmd_remove(&ts.ctx, &["hello".to_string()]).unwrap()).unwrap();
        assert_eq!(removed["name"], "hello");
        assert_eq!(removed["bin"], serde_json::json!(["hello"]));
        assert!(!slot.exists());
        assert!(link.symlink_metadata().is_err());
        let record = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert!(!record.contains("dir-hello"), "{record}");

        // A second removal has nothing to remove, and says which names exist.
        let error = cmd_remove(&ts.ctx, &["hello".to_string()]).unwrap_err();
        assert!(error.contains("not installed"), "{error}");
    }

    /// A pinned package names the app-private root it was built for; installing
    /// it under another prefix, or under a host path, is refused before the
    /// slot is written. §3.2 / gate G3.
    #[test]
    fn a_pinned_package_refuses_a_mismatching_install_prefix() {
        let ts = TempStore::new();
        let tree = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tree.path().join("etc")).unwrap();
        std::fs::write(
            tree.path().join("etc/tool.conf"),
            b"prefix=/data/data/com.example/files/usr\n",
        )
        .unwrap();
        let meta = avm_exec::builder::PkgMeta::measure(
            tree.path(),
            avm_exec::builder::PkgMeta {
                schema: 1,
                upstream_pkg: "pinned".into(),
                upstream_ver: "1".into(),
                prefix_mode: String::new(),
                store_dirname: "dir-pinned".into(),
                dep_dirs: vec![],
                hooks: vec![],
                copyright_relpath: None,
                files: vec![],
            },
        )
        .unwrap();
        assert_eq!(meta.prefix_mode, "pinned");
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &meta).unwrap();
        let id = store_file(&ts.ctx, &archive, "pinned", "1");
        let error = cmd_install(&ts.ctx, std::slice::from_ref(&id)).unwrap_err();
        assert!(error.contains("/data/data/com.example"), "{error}");
        assert!(error.contains("cannot reach"), "{error}");
        assert!(!ts.ctx.prefix.join("pkg/dir-pinned").exists());

        // Metadata that hides the root does not bypass the content check.
        let mut hidden = meta.clone();
        hidden.prefix_mode = "relocatable".into();
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &hidden).unwrap();
        let id = store_file(&ts.ctx, &archive, "pinned", "2");
        let error = cmd_install(&ts.ctx, std::slice::from_ref(&id)).unwrap_err();
        assert!(error.contains("/data/data/com.example"), "{error}");

        assert!(check_pinned_prefix(
            "pinned",
            Path::new("/data/data/com.example/files"),
            "pinned",
            &["/data/data/com.example".to_string()],
        )
        .is_ok());
        assert!(check_pinned_prefix(
            "pinned",
            Path::new("/data/data/app.suzuri/files"),
            "pinned",
            &["/data/data/com.example".to_string()],
        )
        .is_err());
        assert!(check_pinned_prefix(
            "pinned",
            Path::new("/data/data/com.example/files"),
            "pinned",
            &[],
        )
        .is_err());
    }

    /// One package archive holding `bin/<leaf>`, under the slot `dir`.
    fn package_cell(ctx: &Ctx, dir: &str, name: &str, leaf: &str, version: &str) -> String {
        use std::os::unix::fs::PermissionsExt;
        let tree = tempfile::tempdir().unwrap();
        let bin = tree.path().join("bin").join(leaf);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, format!("#!/bin/sh\n# {version}\n")).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let meta = avm_exec::builder::PkgMeta::measure(
            tree.path(),
            avm_exec::builder::PkgMeta {
                schema: 1,
                upstream_pkg: name.into(),
                upstream_ver: version.into(),
                prefix_mode: String::new(),
                store_dirname: dir.into(),
                dep_dirs: vec![],
                hooks: vec![],
                copyright_relpath: None,
                files: vec![],
            },
        )
        .unwrap();
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &meta).unwrap();
        store_file(ctx, &archive, name, version)
    }

    /// The packaged-cell fixture signed with `seed`, so a D24 claim can bind
    /// to its manifest signer.
    fn package_cell_signed(
        ctx: &Ctx,
        dir: &str,
        name: &str,
        leaf: &str,
        version: &str,
        seed: [u8; 32],
    ) -> String {
        use std::os::unix::fs::PermissionsExt;
        let tree = tempfile::tempdir().unwrap();
        let bin = tree.path().join("bin").join(leaf);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, format!("#!/bin/sh\n# {version}\n")).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let meta = avm_exec::builder::PkgMeta::measure(
            tree.path(),
            avm_exec::builder::PkgMeta {
                schema: 1,
                upstream_pkg: name.into(),
                upstream_ver: version.into(),
                prefix_mode: String::new(),
                store_dirname: dir.into(),
                dep_dirs: vec![],
                hooks: vec![],
                copyright_relpath: None,
                files: vec![],
            },
        )
        .unwrap();
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &meta).unwrap();
        store_file_signed(ctx, &archive, name, version, seed)
    }

    /// `put --sign` into the store, for the signer-policy tests.
    fn store_file_signed(
        ctx: &Ctx,
        bytes: &[u8],
        name: &str,
        version: &str,
        seed: [u8; 32],
    ) -> String {
        let path = ctx.store_dir.join(format!("{name}-{version}-signed.cell"));
        std::fs::create_dir_all(&ctx.store_dir).unwrap();
        std::fs::write(&path, bytes).unwrap();
        let out = cmd_put(
            ctx,
            &[
                path.display().to_string(),
                "--name".into(),
                name.into(),
                "--version".into(),
                version.into(),
                "--sign".into(),
                avm_cas::engine::hex(&seed),
            ],
        )
        .unwrap();
        out.split_whitespace().next().unwrap().to_string()
    }

    /// `--allow-signer` demands a signature from a listed key: an unsigned
    /// cell and a foreign signer are both refused before anything is written,
    /// and the recorded signer installs.
    #[test]
    #[cfg(unix)]
    fn install_enforces_the_signer_allowlist() {
        let ts = TempStore::new();
        let seed = [0x42u8; 32];
        let trusted = avm_cas::engine::hex(&avm_manifest::verifying_key_bytes(
            &avm_manifest::claim::signing_key_from_seed(&seed).unwrap(),
        ));
        let other = avm_cas::engine::hex(&avm_manifest::verifying_key_bytes(
            &avm_manifest::claim::signing_key_from_seed(&[0x43u8; 32]).unwrap(),
        ));

        let unsigned = store_file(&ts.ctx, b"AVMC unsigned", "plain", "1");
        let error = cmd_install(
            &ts.ctx,
            &[unsigned, "--allow-signer".into(), trusted.clone()],
        )
        .unwrap_err();
        assert!(error.contains("unsigned"), "{error}");

        let id = store_file_signed(&ts.ctx, b"AVMC signed", "signme", "1", seed);
        let error =
            cmd_install(&ts.ctx, &[id.clone(), "--allow-signer".into(), other]).unwrap_err();
        assert!(error.contains("untrusted key"), "{error}");
        assert!(!ts.ctx.prefix.join("lib/avm/signme-1").exists());

        let report: serde_json::Value = serde_json::from_str(
            &cmd_install(&ts.ctx, &[id, "--allow-signer".into(), trusted]).unwrap(),
        )
        .unwrap();
        assert_eq!(report["name"], "signme");
    }

    /// The D24 gate runs before a package is unpacked: a claim signed by a key
    /// outside `--trust` leaves the prefix untouched, and a trusted claim at
    /// the required epoch installs. A claim only binds a manifest signed by
    /// the same key.
    #[test]
    #[cfg(unix)]
    fn install_runs_the_d24_claim_gate_before_writing() {
        let ts = TempStore::new();
        let seed = [0x42u8; 32];
        let id = store_file_signed(
            &ts.ctx,
            &claim_cell(seed),
            "claimed",
            "1",
            seed,
        );
        let key = avm_manifest::claim::signing_key_from_seed(&seed).unwrap();
        let trusted = avm_cas::engine::hex(&avm_manifest::verifying_key_bytes(&key));
        let other = avm_cas::engine::hex(&avm_manifest::verifying_key_bytes(
            &avm_manifest::claim::signing_key_from_seed(&[0x43u8; 32]).unwrap(),
        ));

        let claim = ts._dir.path().join("claim.avmc");
        std::fs::write(
            &claim,
            avm_manifest::claim::sign_claim(&claim_payload(), 7, 1_000, &key),
        )
        .unwrap();
        let claim_arg = claim.display().to_string();

        let error = cmd_install(
            &ts.ctx,
            &[
                id.clone(),
                "--claim".into(),
                claim_arg.clone(),
                "--trust".into(),
                other,
            ],
        )
        .unwrap_err();
        assert!(error.contains("not trusted"), "{error}");
        assert!(!ts.ctx.prefix.join("lib/avm/claimed-1").exists());
        assert!(!ts.ctx.prefix.join("etc/avm/installed.toml").exists());

        let report: serde_json::Value = serde_json::from_str(
            &cmd_install(
                &ts.ctx,
                &[
                    id,
                    "--claim".into(),
                    claim_arg.clone(),
                    "--trust".into(),
                    trusted.clone(),
                    "--epoch".into(),
                    "7".into(),
                ],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(report["claim"]["epoch"], 7);
        assert!(ts.ctx.prefix.join("lib/avm/claimed-1").is_file());

        // A cell with another derivation hash cannot borrow this claim.
        let wrong = store_file_signed(
            &ts.ctx,
            &claim_cell_with_drv([0x11u8; 32], seed),
            "wrong-drv",
            "1",
            seed,
        );
        let error = cmd_install(
            &ts.ctx,
            &[
                wrong,
                "--claim".into(),
                claim_arg.clone(),
                "--trust".into(),
                trusted.clone(),
            ],
        )
        .unwrap_err();
        assert!(
            error.contains("does not match the deployed cell derivation"),
            "{error}"
        );
        assert!(!ts.ctx.prefix.join("lib/avm/wrong-drv-1").exists());

        // The same claim cannot bind an unsigned artifact or one signed by a
        // different key; neither refusal writes anything.
        let unsigned = package_cell(&ts.ctx, "dir-unsigned", "unsigned", "unsigned", "1");
        let error = cmd_install(
            &ts.ctx,
            &[
                unsigned,
                "--claim".into(),
                claim_arg.clone(),
                "--trust".into(),
                trusted.clone(),
            ],
        )
        .unwrap_err();
        assert!(error.contains("unsigned manifest"), "{error}");
        assert!(!ts.ctx.prefix.join("pkg/dir-unsigned").exists());
        let foreign = package_cell_signed(
            &ts.ctx,
            "dir-foreign",
            "foreign",
            "foreign",
            "1",
            [0x43u8; 32],
        );
        let error = cmd_install(
            &ts.ctx,
            &[
                foreign,
                "--claim".into(),
                claim_arg,
                "--trust".into(),
                trusted,
            ],
        )
        .unwrap_err();
        assert!(error.contains("does not match manifest signer"), "{error}");
        assert!(!ts.ctx.prefix.join("pkg/dir-foreign").exists());
    }

    /// `upgrade` projects the new slot and link first, then drops the slot the
    /// previous version owned; it refuses a name that is not installed and a
    /// payload that owns no slot.
    #[test]
    #[cfg(unix)]
    fn upgrade_replaces_the_previous_slot_and_its_links() {
        let ts = TempStore::new();
        let first = package_cell(&ts.ctx, "dir-hello-1", "hello", "hello", "1");
        let second = package_cell(&ts.ctx, "dir-hello-2", "hello", "hello2", "2");
        let other = package_cell(&ts.ctx, "dir-other", "other", "other", "1");

        let error = cmd_upgrade(&ts.ctx, std::slice::from_ref(&second)).unwrap_err();
        assert!(error.contains("not installed"), "{error}");

        cmd_install(&ts.ctx, std::slice::from_ref(&first)).unwrap();
        let old_slot = ts.ctx.prefix.join("pkg/dir-hello-1");
        assert!(old_slot.is_dir());

        let report: serde_json::Value =
            serde_json::from_str(&cmd_upgrade(&ts.ctx, std::slice::from_ref(&second)).unwrap())
                .unwrap();
        assert_eq!(report["upgraded"], true);
        assert_eq!(
            report["previous"]["store_dir"],
            old_slot.display().to_string()
        );
        assert_eq!(report["previous"]["bin"], serde_json::json!(["hello"]));
        assert!(!old_slot.exists());
        assert!(ts.ctx.prefix.join("pkg/dir-hello-2").is_dir());
        // The old leaf is gone with its slot; the new one points at the new
        // slot, relatively.
        assert!(ts
            .ctx
            .prefix
            .join("profile/bin/hello")
            .symlink_metadata()
            .is_err());
        assert_eq!(
            std::fs::read_link(ts.ctx.prefix.join("profile/bin/hello2")).unwrap(),
            PathBuf::from("../../../pkg/dir-hello-2/bin/hello2")
        );
        let record = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert_eq!(record.matches("[[package]]").count(), 1, "{record}");
        assert!(record.contains("dir-hello-2"), "{record}");
        assert!(!record.contains("dir-hello-1"), "{record}");

        // A single-file payload has no slot to replace.
        let plain = store_file(&ts.ctx, b"AVMC cell bytes", "hello", "3");
        let error = cmd_upgrade(&ts.ctx, &[plain]).unwrap_err();
        assert!(error.contains("single-file"), "{error}");

        // Upgrading one package leaves another's slot in place.
        cmd_install(&ts.ctx, std::slice::from_ref(&other)).unwrap();
        assert!(ts.ctx.prefix.join("pkg/dir-other").is_dir());
        assert!(ts.ctx.prefix.join("pkg/dir-hello-2").is_dir());
    }

    /// One package archive under the slot `dir`, carrying `deps` and (with
    /// `--drv`) the derivation the plan gives it; returns the manifest hash.
    fn dep_cell(ctx: &Ctx, dir: &str, name: &str, drv: Option<&str>) -> String {
        use std::os::unix::fs::PermissionsExt;
        let tree = tempfile::tempdir().unwrap();
        let bin = tree.path().join("bin").join(name);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let meta = avm_exec::builder::PkgMeta::measure(
            tree.path(),
            avm_exec::builder::PkgMeta {
                schema: 1,
                upstream_pkg: name.into(),
                upstream_ver: "1".into(),
                prefix_mode: String::new(),
                store_dirname: dir.into(),
                dep_dirs: vec![],
                hooks: vec![],
                copyright_relpath: None,
                files: vec![],
            },
        )
        .unwrap();
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &meta).unwrap();
        let path = ctx.store_dir.join(format!("{name}-{dir}.cell"));
        std::fs::create_dir_all(&ctx.store_dir).unwrap();
        std::fs::write(&path, &archive).unwrap();
        let mut args = vec![
            path.display().to_string(),
            "--name".into(),
            name.into(),
            "--version".into(),
            "1".into(),
        ];
        if let Some(drv) = drv {
            args.push("--drv".into());
            args.push(drv.into());
        }
        cmd_put(ctx, &args)
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .to_string()
    }

    /// One plan file holding a single derivation; returns its path and the
    /// Merkle id the plan itself resolves it to.
    fn one_derivation_plan(path: &Path, name: &str) -> ([u8; 32], String) {
        let doc = serde_json::json!({
            "derivations": [{
                "name": name,
                "version": "1",
                "builder_symbol": "stdenv.build",
                "dependencies": [],
                "sources": [],
                "env_vars": [],
            }],
        });
        std::fs::write(path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        let plan = load_plan(&path.display().to_string()).unwrap();
        let id = plan.resolve(None).unwrap().ids[name];
        (id, path.display().to_string())
    }

    /// `install --remote --plan` walks a package's `dep_dirs` through the
    /// repository's derivation index: the dependency's manifest and chunks
    /// are pulled, its slot is projected before the package that links it, and
    /// both are recorded. §3.2 / Sprint 1 Task 1.4.
    #[test]
    #[cfg(unix)]
    fn install_pulls_a_packages_dep_dirs_from_the_repository() {
        let src = TempStore::new();
        let dst = TempStore::new();
        let plan_path = src._dir.path().join("plan.json");
        let (drv, plan_arg) = one_derivation_plan(&plan_path, "libgreet");
        let dep_id = dep_cell(
            &src.ctx,
            "aaaaaaaaaaaaaaaaaaaaaaaaaa-libgreet",
            "libgreet",
            Some(&hex(&drv)),
        );

        // The repository holds only the dependency: the named package is
        // local, which is what makes the pull part of `install`.
        let remote = src._dir.path().join("repo");
        let spec = format!("fs:{}", remote.display());
        cmd_push(&src.ctx, &[dep_id.clone(), "--remote".into(), spec.clone()]).unwrap();

        // The target archive names the slot its `$ORIGIN` hops reach.
        let tree = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(tree.path().join("bin")).unwrap();
        std::fs::write(tree.path().join("bin/app"), b"#!/bin/sh\n").unwrap();
        let meta = avm_exec::builder::PkgMeta::measure(
            tree.path(),
            avm_exec::builder::PkgMeta {
                schema: 1,
                upstream_pkg: "app".into(),
                upstream_ver: "1".into(),
                prefix_mode: String::new(),
                store_dirname: "bbbbbbbbbbbbbbbbbbbbbbbbbb-app".into(),
                dep_dirs: vec!["aaaaaaaaaaaaaaaaaaaaaaaaaa-libgreet".into()],
                hooks: vec![],
                copyright_relpath: None,
                files: vec![],
            },
        )
        .unwrap();
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &meta).unwrap();
        let app_id = store_file(&dst.ctx, &archive, "app", "1");

        let report: serde_json::Value = serde_json::from_str(
            &cmd_install(
                &dst.ctx,
                &[app_id, "--remote".into(), spec, "--plan".into(), plan_arg],
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            report["dependencies"].as_array().unwrap().len(),
            1,
            "{report}"
        );
        assert_eq!(report["dependencies"][0]["name"], "libgreet");

        let dep_slot = dst
            .ctx
            .prefix
            .join("pkg/aaaaaaaaaaaaaaaaaaaaaaaaaa-libgreet");
        assert!(dep_slot.join("bin/libgreet").is_file(), "{report}");
        assert!(dst
            .ctx
            .prefix
            .join("pkg/bbbbbbbbbbbbbbbbbbbbbbbbbb-app")
            .is_dir());
        assert_eq!(
            std::fs::read_link(dst.ctx.prefix.join("profile/bin/libgreet")).unwrap(),
            PathBuf::from("../../../pkg/aaaaaaaaaaaaaaaaaaaaaaaaaa-libgreet/bin/libgreet")
        );

        // The dependency was pulled, not merely referenced: its manifest is
        // now in this store, and both slots are recorded.
        let store = open_store(&dst.ctx).unwrap();
        let pulled = unhex(&dep_id).unwrap();
        assert!(store.get_manifest(&pulled).is_ok());
        let record =
            std::fs::read_to_string(dst.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert!(
            record.contains("store_dir = \"aaaaaaaaaaaaaaaaaaaaaaaaaa-libgreet\""),
            "{record}"
        );
        assert!(
            record.contains("store_dir = \"bbbbbbbbbbbbbbbbbbbbbbbbbb-app\""),
            "{record}"
        );
    }

    /// The repository's name index resolves a `dep_dirs` slot with no plan:
    /// `push` publishes `index/<name>/<manifest>`, and `install --remote`
    /// picks the manifest whose own archive names the slot.
    #[test]
    #[cfg(unix)]
    fn install_resolves_a_dependency_through_the_repositorys_name_index() {
        let src = TempStore::new();
        let dst = TempStore::new();
        let dep_dir = "aaaaaaaaaaaaaaaaaaaaaaaaaa-libgreet";
        let dep_id = linked_cell(&src.ctx, dep_dir, "libgreet", &[]);
        let remote = src._dir.path().join("repo");
        let spec = format!("fs:{}", remote.display());
        cmd_push(&src.ctx, &[dep_id.clone(), "--remote".into(), spec.clone()]).unwrap();

        let app = linked_cell(
            &dst.ctx,
            "bbbbbbbbbbbbbbbbbbbbbbbbbb-app",
            "app",
            &[dep_dir.to_string()],
        );
        let report: serde_json::Value =
            serde_json::from_str(&cmd_install(&dst.ctx, &[app, "--remote".into(), spec]).unwrap())
                .unwrap();
        assert_eq!(report["dependencies"][0]["name"], "libgreet", "{report}");
        assert!(dst.ctx.prefix.join(format!("pkg/{dep_dir}")).is_dir());
        let record =
            std::fs::read_to_string(dst.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert_eq!(
            record_named(&record, "libgreet").boolean("explicit"),
            Some(false)
        );
    }

    /// `install` takes a package name as well as a manifest hash: the name is
    /// what the profile's `pkg` shim passes, and the repository's index answers
    /// which manifest it published under that name.
    #[test]
    #[cfg(unix)]
    fn install_resolves_a_package_name_through_the_repository() {
        let src = TempStore::new();
        let dst = TempStore::new();
        let dir = "aaaaaaaaaaaaaaaaaaaaaaaaaa-libgreet";
        let id = linked_cell(&src.ctx, dir, "libgreet", &[]);
        let remote = src._dir.path().join("repo");
        let spec = format!("fs:{}", remote.display());
        cmd_push(&src.ctx, &[id.clone(), "--remote".into(), spec.clone()]).unwrap();

        let report: serde_json::Value = serde_json::from_str(
            &cmd_install(&dst.ctx, &["libgreet".into(), "--remote".into(), spec]).unwrap(),
        )
        .unwrap();
        assert_eq!(report["name"], "libgreet", "{report}");
        assert_eq!(report["identity"], id, "{report}");
        assert!(dst.ctx.prefix.join(format!("pkg/{dir}")).is_dir());
    }

    /// A name with two published manifests is a refusal: the index keeps every
    /// version, and picking one would install a version nobody asked for.
    #[test]
    #[cfg(unix)]
    fn install_refuses_a_name_with_two_published_manifests() {
        let src = TempStore::new();
        let dst = TempStore::new();
        let remote = src._dir.path().join("repo");
        let spec = format!("fs:{}", remote.display());
        for dir in [
            "aaaaaaaaaaaaaaaaaaaaaaaaaa-libgreet",
            "cccccccccccccccccccccccccc-libgreet",
        ] {
            let id = linked_cell(&src.ctx, dir, "libgreet", &[]);
            cmd_push(&src.ctx, &[id, "--remote".into(), spec.clone()]).unwrap();
        }

        let error = cmd_install(&dst.ctx, &["libgreet".into(), "--remote".into(), spec])
            .unwrap_err();
        assert!(
            error.contains("publishes 2 manifests under `libgreet`"),
            "{error}"
        );
    }

    /// A name without a repository has nowhere to resolve, so the refusal names
    /// the flag that would answer it.
    #[test]
    fn install_refuses_a_name_without_a_remote() {
        let ts = TempStore::new();
        let error = cmd_install(&ts.ctx, &["libgreet".into()]).unwrap_err();
        assert!(error.contains("needs --remote"), "{error}");
    }

    /// A dependency that is neither installed nor named by a stored manifest
    /// is a refusal — never a package projected with a dangling `$ORIGIN` hop.
    #[test]
    #[cfg(unix)]
    fn install_refuses_an_unresolvable_dependency() {
        let ts = TempStore::new();
        let tree = tempfile::tempdir().unwrap();
        std::fs::write(tree.path().join("file"), b"payload").unwrap();
        let meta = avm_exec::builder::PkgMeta::measure(
            tree.path(),
            avm_exec::builder::PkgMeta {
                schema: 1,
                upstream_pkg: "app".into(),
                upstream_ver: "1".into(),
                prefix_mode: String::new(),
                store_dirname: "bbbbbbbbbbbbbbbbbbbbbbbbbb-app".into(),
                dep_dirs: vec!["cccccccccccccccccccccccccc-missing".into()],
                hooks: vec![],
                copyright_relpath: None,
                files: vec![],
            },
        )
        .unwrap();
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &meta).unwrap();
        let id = store_file(&ts.ctx, &archive, "app", "1");

        let error = cmd_install(&ts.ctx, std::slice::from_ref(&id)).unwrap_err();
        assert!(error.contains("no stored manifest names it"), "{error}");
        assert!(
            error.contains("cccccccccccccccccccccccccc-missing"),
            "{error}"
        );
        assert!(!ts
            .ctx
            .prefix
            .join("pkg/bbbbbbbbbbbbbbbbbbbbbbbbbb-app")
            .exists());

        // A plan only resolves through the repository it names.
        let plan_path = ts._dir.path().join("plan.json");
        one_derivation_plan(&plan_path, "missing");
        let error = cmd_install(
            &ts.ctx,
            &[id, "--plan".into(), plan_path.display().to_string()],
        )
        .unwrap_err();
        assert!(error.contains("needs --remote"), "{error}");
    }

    /// A package whose inventory does not match its bytes is refused before
    /// anything is projected into the prefix.
    #[test]
    #[cfg(unix)]
    fn a_package_that_does_not_match_its_inventory_is_refused() {
        let ts = TempStore::new();
        let tree = tempfile::tempdir().unwrap();
        std::fs::write(tree.path().join("file"), b"original").unwrap();
        let mut meta = avm_exec::builder::PkgMeta::measure(
            tree.path(),
            avm_exec::builder::PkgMeta {
                schema: 1,
                upstream_pkg: "odd".into(),
                upstream_ver: "1".into(),
                prefix_mode: String::new(),
                store_dirname: "dir-odd".into(),
                dep_dirs: vec![],
                hooks: vec![],
                copyright_relpath: None,
                files: vec![],
            },
        )
        .unwrap();
        meta.files[0].blake3 = "00".repeat(32);
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &meta).unwrap();
        let id = store_file(&ts.ctx, &archive, "odd", "1");
        let error = cmd_install(&ts.ctx, std::slice::from_ref(&id)).unwrap_err();
        assert!(error.contains("does not hash"), "{error}");
        assert!(!ts.ctx.prefix.join("pkg/dir-odd").exists());
        let record = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml"));
        assert!(
            record.map(|r| !r.contains("dir-odd")).unwrap_or(true),
            "a refused install must not be recorded"
        );
    }

    /// One package archive holding `bin/<name>` under the slot `dir`, naming
    /// `deps` as the slots its `$ORIGIN` hops reach.
    fn linked_cell(ctx: &Ctx, dir: &str, name: &str, deps: &[String]) -> String {
        use std::os::unix::fs::PermissionsExt;
        let tree = tempfile::tempdir().unwrap();
        let bin = tree.path().join("bin").join(name);
        std::fs::create_dir_all(bin.parent().unwrap()).unwrap();
        std::fs::write(&bin, b"#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let meta = avm_exec::builder::PkgMeta::measure(
            tree.path(),
            avm_exec::builder::PkgMeta {
                schema: 1,
                upstream_pkg: name.into(),
                upstream_ver: "1".into(),
                prefix_mode: String::new(),
                store_dirname: dir.into(),
                dep_dirs: deps.to_vec(),
                hooks: vec![],
                copyright_relpath: None,
                files: vec![],
            },
        )
        .unwrap();
        let (archive, _, _) = avm_exec::builder::canonical_package(tree.path(), &meta).unwrap();
        store_file(ctx, &archive, name, "1")
    }

    /// One `[[package]]` record by name, out of the file's text.
    fn record_named(current: &str, name: &str) -> Record {
        parse_records(current)
            .into_iter()
            .find(|record| record.text("name").as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no record for {name} in {current}"))
    }

    /// `install` records a dependency with `explicit = false` and a refcount
    /// counting the packages that name it; `remove` drops a dependency only
    /// when the package it came in with was the last one holding it.
    #[test]
    #[cfg(unix)]
    fn remove_prunes_a_dependency_no_other_package_references() {
        let ts = TempStore::new();
        let dep = "aaaaaaaaaaaaaaaaaaaaaaaaaa-libgreet";
        linked_cell(&ts.ctx, dep, "libgreet", &[]);
        let app = linked_cell(
            &ts.ctx,
            "bbbbbbbbbbbbbbbbbbbbbbbbbb-app",
            "app",
            &[dep.to_string()],
        );
        let other = linked_cell(
            &ts.ctx,
            "cccccccccccccccccccccccccc-other",
            "other",
            &[dep.to_string()],
        );

        cmd_install(&ts.ctx, std::slice::from_ref(&app)).unwrap();
        let text = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert_eq!(
            record_named(&text, "libgreet").boolean("explicit"),
            Some(false)
        );
        assert_eq!(record_named(&text, "libgreet").count("refcount"), Some(1));
        assert_eq!(record_named(&text, "app").boolean("explicit"), Some(true));
        assert_eq!(record_named(&text, "app").count("refcount"), Some(1));
        assert_eq!(
            record_named(&text, "app").list("deps"),
            vec![dep.to_string()]
        );

        // A second package that names the same slot raises its refcount.
        cmd_install(&ts.ctx, std::slice::from_ref(&other)).unwrap();
        let text = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert_eq!(record_named(&text, "libgreet").count("refcount"), Some(2));

        // Removing one of them keeps the slot: the other still reaches it.
        cmd_remove(&ts.ctx, &["app".to_string()]).unwrap();
        let dep_slot = ts.ctx.prefix.join(format!("pkg/{dep}"));
        assert!(dep_slot.is_dir());
        assert!(ts.ctx.prefix.join("profile/bin/libgreet").exists());
        let text = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert_eq!(record_named(&text, "libgreet").count("refcount"), Some(1));

        // Removing the last one prunes the dependency with it.
        let removed: serde_json::Value =
            serde_json::from_str(&cmd_remove(&ts.ctx, &["other".to_string()]).unwrap()).unwrap();
        assert_eq!(removed["pruned"][0]["name"], "libgreet");
        assert!(!dep_slot.exists());
        assert!(ts
            .ctx
            .prefix
            .join("profile/bin/libgreet")
            .symlink_metadata()
            .is_err());
        let text = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert!(!text.contains("[[package]]"), "{text}");
    }

    /// `upgrade` replaces the record with the new version's `deps`, so a slot
    /// only the old closure named is pruned with it, while a slot both
    /// versions reach stays.
    #[test]
    #[cfg(unix)]
    fn upgrade_prunes_a_dependency_the_new_version_no_longer_references() {
        let ts = TempStore::new();
        let keep = "aaaaaaaaaaaaaaaaaaaaaaaaaa-libkeep";
        let drop = "bbbbbbbbbbbbbbbbbbbbbbbbbb-libdrop";
        linked_cell(&ts.ctx, keep, "libkeep", &[]);
        linked_cell(&ts.ctx, drop, "libdrop", &[]);
        let old = linked_cell(
            &ts.ctx,
            "cccccccccccccccccccccccccc-app-v1",
            "app",
            &[keep.to_string(), drop.to_string()],
        );
        cmd_install(&ts.ctx, &[old]).unwrap();
        assert!(ts.ctx.prefix.join(format!("pkg/{drop}")).is_dir());
        assert!(ts.ctx.prefix.join(format!("pkg/{keep}")).is_dir());

        let new = linked_cell(
            &ts.ctx,
            "dddddddddddddddddddddddddd-app-v2",
            "app",
            &[keep.to_string()],
        );
        let report: serde_json::Value =
            serde_json::from_str(&cmd_upgrade(&ts.ctx, &[new]).unwrap()).unwrap();
        assert_eq!(report["upgraded"], true);
        assert_eq!(
            report["previous"]["store_dir"],
            ts.ctx
                .prefix
                .join("pkg/cccccccccccccccccccccccccc-app-v1")
                .display()
                .to_string()
        );
        assert_eq!(report["pruned"][0]["name"], "libdrop");

        // The new slot is projected and the old one is gone; the kept
        // dependency was not pruned and still reads with refcount 1.
        assert!(ts
            .ctx
            .prefix
            .join("pkg/dddddddddddddddddddddddddd-app-v2")
            .is_dir());
        assert!(!ts
            .ctx
            .prefix
            .join("pkg/cccccccccccccccccccccccccc-app-v1")
            .exists());
        assert!(ts.ctx.prefix.join(format!("pkg/{keep}")).is_dir());
        assert!(!ts.ctx.prefix.join(format!("pkg/{drop}")).exists());
        assert!(ts
            .ctx
            .prefix
            .join("profile/bin/libdrop")
            .symlink_metadata()
            .is_err());
        assert!(ts.ctx.prefix.join("profile/bin/libkeep").exists());

        let text = std::fs::read_to_string(ts.ctx.prefix.join("etc/avm/installed.toml")).unwrap();
        assert!(!text.contains("libdrop"), "{text}");
        assert_eq!(record_named(&text, "libkeep").count("refcount"), Some(1));
        assert_eq!(record_named(&text, "app").count("refcount"), Some(1));
        assert_eq!(record_named(&text, "app").list("deps"), vec![keep.to_string()]);
    }

    /// `profile` is a symlink to an immutable generation, switched with one
    /// rename: an install keeps the previous generation whole.
    #[test]
    #[cfg(unix)]
    fn install_switches_the_profile_generation() {
        let ts = TempStore::new();
        let one = package_cell(&ts.ctx, "dir-one", "one", "one", "1");
        let two = package_cell(&ts.ctx, "dir-two", "two", "two", "1");
        cmd_install(&ts.ctx, std::slice::from_ref(&one)).unwrap();
        cmd_install(&ts.ctx, std::slice::from_ref(&two)).unwrap();

        let profile = ts.ctx.prefix.join("profile");
        assert!(
            profile.symlink_metadata().unwrap().file_type().is_symlink(),
            "profile must be a switched symlink"
        );
        let active = std::fs::read_link(&profile).unwrap();
        assert!(active.starts_with("profile.generations"), "{active:?}");
        // Both entries are visible through the one active generation.
        assert!(ts.ctx.prefix.join("profile/bin/one").exists());
        assert!(ts.ctx.prefix.join("profile/bin/two").exists());
        let generations: Vec<String> = std::fs::read_dir(ts.ctx.prefix.join("profile.generations"))
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(generations.len(), 2, "{generations:?}");
    }

    /// A `profile/bin` written by an older version (a real directory, links one
    /// level shallower) is migrated into a generation and keeps resolving.
    #[test]
    #[cfg(unix)]
    fn a_plain_profile_directory_is_migrated_into_a_generation() {
        let ts = TempStore::new();
        let slot = ts.ctx.prefix.join("pkg/dir-old");
        std::fs::create_dir_all(slot.join("bin")).unwrap();
        std::fs::write(slot.join("bin/old"), b"#!/bin/sh\n").unwrap();
        std::fs::create_dir_all(ts.ctx.prefix.join("profile/bin")).unwrap();
        std::os::unix::fs::symlink(
            "../../pkg/dir-old/bin/old",
            ts.ctx.prefix.join("profile/bin/old"),
        )
        .unwrap();

        let id = package_cell(&ts.ctx, "dir-new", "new", "new", "1");
        cmd_install(&ts.ctx, std::slice::from_ref(&id)).unwrap();

        let link = ts.ctx.prefix.join("profile/bin/old");
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            PathBuf::from("../../../pkg/dir-old/bin/old")
        );
        assert!(
            std::fs::read_to_string(&link).is_ok(),
            "the old link must resolve"
        );
        assert!(ts.ctx.prefix.join("profile/bin/new").exists());
    }

    /// Task 2.2: dependency outputs merge into one sysroot, and the generated
    /// compiler/linker wrappers carry the sysroot plus relative `$ORIGIN`
    /// RUNPATH entries for every declared dependency.
    #[test]
    fn build_chain_merges_dependencies_and_wraps_the_linker() {
        let root = tempfile::tempdir().unwrap();
        let lib = root.path().join("libout");
        let tool = root.path().join("toolout");
        for (out, header, libfile) in [
            (&lib, "libfoo.h", "libfoo.so"),
            (&tool, "app.h", "libtool.so"),
        ] {
            std::fs::create_dir_all(out.join("include")).unwrap();
            std::fs::create_dir_all(out.join("lib")).unwrap();
            std::fs::write(out.join("include").join(header), b"// header").unwrap();
            std::fs::write(out.join("lib").join(libfile), b"\x7fELF").unwrap();
        }
        let sysroot = root.path().join("sysroot");
        merge_dependency_sysroot(&sysroot, &[lib.clone(), tool.clone()]).unwrap();
        assert_eq!(
            std::fs::read(sysroot.join("include/libfoo.h")).unwrap(),
            b"// header"
        );
        assert_eq!(
            std::fs::read(sysroot.join("lib/libtool.so")).unwrap(),
            b"\x7fELF"
        );

        let wrappers = root.path().join("wrappers");
        let deps = vec![
            ("aaaaaaaaaaaaaaaaaaaaaaaaaa-libfoo".to_string(), lib.clone()),
            ("bbbbbbbbbbbbbbbbbbbbbbbbbb-tool".to_string(), tool.clone()),
        ];
        let toolbin = root.path().join("toolbin");
        std::fs::create_dir_all(&toolbin).unwrap();
        std::fs::write(
            toolbin.join("aarch64-linux-android26-clang"),
            b"#!/bin/sh\n",
        )
        .unwrap();
        std::fs::write(toolbin.join("cc"), b"#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                toolbin.join("cc"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        let self_out = root.path().join("selfout");
        write_dependency_wrappers(&wrappers, Some(&sysroot), &self_out, &deps, &[toolbin.clone()])
            .unwrap();
        let cc = std::fs::read_to_string(wrappers.join("cc")).unwrap();
        assert!(
            cc.contains(&format!("-isystem '{}'", sysroot.join("include").display())),
            "the dependency headers are on the search path: {cc}"
        );
        assert!(
            cc.contains(&format!("-L'{}'", sysroot.join("lib").display())),
            "the dependency libs are on the search path: {cc}"
        );
        assert!(
            !cc.contains("--sysroot"),
            "a merged dependency tree is not a sysroot: {cc}"
        );
        assert!(cc.contains("--enable-new-dtags"), "{cc}");
        assert!(cc.contains("max-page-size=16384"), "{cc}");
        assert!(
            cc.contains("-rpath,'$ORIGIN/../lib:$ORIGIN/../../aaaaaaaaaaaaaaaaaaaaaaaaaa-libfoo/lib:$ORIGIN/../../bbbbbbbbbbbbbbbbbbbbbbbbbb-tool/lib'"),
            "{cc}"
        );
        let triple =
            std::fs::read_to_string(wrappers.join("aarch64-linux-android26-clang")).unwrap();
        assert!(
            triple.contains("-rpath,'$ORIGIN/../lib:"),
            "a triple-prefixed compiler must get the same wrapper: {triple}"
        );
        let ld = std::fs::read_to_string(wrappers.join("ld")).unwrap();
        assert!(ld.contains("-rpath '$ORIGIN/../lib"), "{ld}");
        let ld_exec = ld.lines().last().unwrap();
        assert!(
            ld_exec.starts_with("exec ld ") && !ld_exec.contains("-Wl,"),
            "the linker wrapper passes ld flags directly: {ld_exec}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(wrappers.join("cc")).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "a wrapper must be executable");
        }
        let output = Command::new(wrappers.join("cc"))
            .args([
                format!("-Wl,-rpath,{}/lib", self_out.display()),
                format!("-Wl,-rpath,{}/lib", lib.display()),
                "-Wl,-rpath,/elsewhere".to_string(),
            ])
            .arg("keep")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", toolbin.display()),
            )
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&output.stdout);
        let args: Vec<&str> = printed.lines().collect();
        assert!(
            args.contains(&"-Wl,-rpath,$ORIGIN/../lib"),
            "the stage's own libdir becomes a relative entry: {printed}"
        );
        assert!(
            args.contains(&"-Wl,-rpath,$ORIGIN/../../aaaaaaaaaaaaaaaaaaaaaaaaaa-libfoo/lib"),
            "a dependency libdir becomes its relative slot: {printed}"
        );
        assert!(!printed.contains("/elsewhere"), "{printed}");
        assert!(args.contains(&"keep"), "{printed}");

        let compile_only = Command::new(wrappers.join("cc"))
            .args(["-c", "unit.c", "-o", "unit.o"])
            .env("PATH", format!("{}:/usr/bin:/bin", toolbin.display()))
            .output()
            .unwrap();
        let printed = String::from_utf8_lossy(&compile_only.stdout);
        assert!(
            printed.contains(&sysroot.join("include").display().to_string()),
            "compile-only calls keep the include path: {printed}"
        );
        assert!(
            !printed.contains("-Wl,") && !printed.contains("-L"),
            "compile-only calls must not get linker flags: {printed}"
        );
    }
}
