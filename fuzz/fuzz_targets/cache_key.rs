//! Coverage-guided fuzzing of the front-end cache key boundary.
//!
//! The key is what decides whether a warm run may skip the compiler, so every
//! input it covers must move it: the compiler bytes, every module source (in
//! the derived order, `interface,body` pairs included), the liquid flag, the
//! hardening posture, and the provider half when a build is authorized. This target only varies file
//! *contents*, which it writes into its own scratch directory, so a fuzz input
//! can never choose a path on this host. A crash is a finding and libFuzzer
//! writes the input under `fuzz/corpus/cache_key/`.
#![no_main]

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use libfuzzer_sys::fuzz_target;
use umbrella::cache::{self, KeyInputs};
use umbrella::frontend::Hardening;

/// One scratch directory for every process, not one per process. `cache::key`
/// hashes each module's *path* as well as its bytes, so a process-named
/// directory gave every run a different string, and therefore different hit
/// counts in sha2's inner loops. Workers are isolated by an exclusive lock
/// instead: each `check` holds [`Lock`] across its writes and key
/// derivations, so concurrent `-jobs` workers take turns rather than rewrite
/// each other's files mid-read.
fn scratch() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join("umbrella_fuzz_cache_key");
        std::fs::create_dir_all(&dir).expect("create the fuzz scratch directory");
        dir
    })
}

/// The scratch directory's exclusive lock, released by [`Drop`].
///
/// It is an **advisory** `flock`: the kernel only makes other `lock` /
/// `try_lock` callers on the same file wait, and it does not stop a process
/// that never locks from opening and rewriting these files. That is enough,
/// and all that is wanted, here: the directory is a fixed path under the
/// system temp dir, and every writer whose bytes can reach a key is a `-jobs`
/// worker of this binary, which always takes the lock. A mandatory lock would
/// need privileges (`F_MANDLOCK`) and would still not bind a process that
/// writes the files directly; per-process directories were the alternative,
/// and they broke determinism by putting a different path into every key. So
/// determinism is defined over cooperating workers only: the scratch dir holds
/// no durable state or secrets, just per-check inputs regenerated from the
/// fuzz input, and [`contended_once`] pins both halves of that contract.
struct Lock(File);

impl Lock {
    fn open() -> File {
        let path = scratch().join("lock");
        std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .expect("open the fuzz scratch lock")
    }

    fn acquire() -> Lock {
        let file = Lock::open();
        file.lock().expect("lock the fuzz scratch directory");
        Lock(file)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Checks the lock's two properties once per process, before the first check:
/// while it is held a second handle contends (so `-jobs` workers serialise
/// rather than interleave), and an unlocked `std::fs::write` still succeeds
/// (so the lock is advisory, not mandatory). This is the documented contract
/// the comment on [`Lock`] states, made executable: a lock that stopped
/// contending would let workers corrupt each other, and a lock that blocked
/// plain writers would be mandatory, which this design does not rely on.
///
/// The release half **blocks** instead of asserting that `try_lock` succeeds.
/// Several processes legitimately share this scratch directory (a `-jobs`
/// run, or two separate invocations), and one of them may take the lock in
/// the window between our `drop` and our retry; a `try_lock` there fails for
/// a reason that is not a defect, and aborting on it made the self-check
/// itself the crash (measured with eight simultaneous processes). A blocking
/// acquisition waits out any such holder and still fails if the lock were
/// never released at all.
fn contended_once() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        let held = Lock::acquire();
        // A second `open` is a second open file description, so `flock`
        // contends with it even inside this process.
        let rival = Lock::open();
        match rival.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => {}
            other => panic!("a second handle did not contend for the scratch lock: {other:?}"),
        }
        let probe = scratch().join("advisory-probe");
        std::fs::write(&probe, b"advisory, not mandatory")
            .expect("the lock is advisory: an unlocked write must still be allowed");
        drop(held);
        rival
            .lock()
            .expect("the released scratch lock must be acquirable");
    });
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is after the epoch")
        .as_nanos()
}

/// The child half of [`two_processes_once`]: hold the lock, record the hold
/// with a timestamp, release it, and exit. `check` routes here before any
/// fuzzing when the probe variable is set, so a child is one ordinary
/// invocation of this same binary.
fn probe(log: &Path) {
    let held = Lock::acquire();
    let pid = std::process::id();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .expect("open the two-process lock log");
    writeln!(file, "held {pid} {}", now_nanos()).expect("record the probe hold");
    std::thread::sleep(Duration::from_millis(300));
    writeln!(file, "released {pid} {}", now_nanos()).expect("record the probe release");
    drop(held);
}

/// Checks mutual exclusion across **processes**, which [`contended_once`]
/// cannot: its two handles are two open file descriptions in one process, and
/// an advisory `flock` is per open file description, so that pair shows
/// contention without showing that a second process takes turns. This spawns
/// this same binary twice (each child reaches [`probe`] before fuzzing), and
/// the recorded holds must be strictly sequential and from different pids:
/// `held, released, held, released`. Two overlapping holds would mean the
/// shared scratch directory is not isolated and the fixed path — the thing
/// that makes keys deterministic — is unsafe for `-jobs` workers.
fn two_processes_once() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        // One log per invoking process: `-jobs` runs several parents at once,
        // all sharing the scratch directory, and a shared log would mix their
        // children's holds into a sequence this parent never ordered.
        let log = scratch().join(format!("two-processes-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let exe = std::env::current_exe().expect("locate this fuzz binary");
        let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus/cache_key");
        let children: Vec<_> = (0..2)
            .map(|_| {
                std::process::Command::new(&exe)
                    .arg("-runs=1")
                    .arg(&corpus)
                    .env("AVM_CACHE_KEY_PROBE", &log)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .expect("spawn a cache_key lock probe")
            })
            .collect();
        for child in children {
            let output = child.wait_with_output().expect("wait for a lock probe");
            assert!(
                output.status.success(),
                "a two-process lock probe failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let log = std::fs::read_to_string(&log).expect("read the two-process lock log");
        let mut events: Vec<(u128, &str, u32)> = log
            .lines()
            .map(|line| {
                let mut parts = line.split(' ');
                let event = parts.next().expect("an event word");
                let pid = parts.next().expect("a pid").parse().expect("a numeric pid");
                let at = parts
                    .next()
                    .expect("a timestamp")
                    .parse()
                    .expect("a timestamp");
                (at, event, pid)
            })
            .collect();
        events.sort();
        assert_eq!(events.len(), 4, "two processes each hold and release once");
        let shapes: Vec<(&str, u32)> = events.iter().map(|(_, e, p)| (*e, *p)).collect();
        let (h1, p1) = shapes[0];
        let (r1, q1) = shapes[1];
        let (h2, p2) = shapes[2];
        let (r2, q2) = shapes[3];
        assert_eq!(
            (h1, r1, h2, r2),
            ("held", "released", "held", "released"),
            "two processes overlapped on the scratch lock: {shapes:?}"
        );
        assert_eq!(p1, q1, "the first hold must be released by its holder");
        assert_eq!(p2, q2, "the second hold must be released by its holder");
        assert_ne!(p1, p2, "both holds came from the same process");
    });
}

fn write(name: &str, bytes: &[u8]) -> PathBuf {
    let path = scratch().join(name);
    std::fs::write(&path, bytes).expect("write the fuzz scratch file");
    path
}

fn key_of(
    compiler: &Path,
    modules: &[PathBuf],
    liquid: bool,
    hardening: &Hardening,
) -> Result<String, String> {
    cache::key(&KeyInputs {
        austral: compiler,
        modules,
        liquid_required: liquid,
        hardening,
        // No provider build: the provider half probes the toolchain with
        // subprocesses and walks a crate tree, which is not this boundary.
        provider: None,
    })
}

fn check(data: &[u8]) {
    if let Some(log) = std::env::var_os("AVM_CACHE_KEY_PROBE") {
        // The child replays the committed corpus at startup, so it reaches
        // `check` once per file; the probe must record one hold, not fourteen.
        // Returning lets libFuzzer finish normally (exiting here is
        // "fuzz target exited", 77).
        static PROBED: OnceLock<()> = OnceLock::new();
        PROBED.get_or_init(|| probe(Path::new(&log)));
        return;
    }
    contended_once();
    two_processes_once();
    let _lock = Lock::acquire();
    let (compiler, module) = data.split_at(data.len() / 2);
    let liquid = data.first().is_some_and(|b| b & 1 == 1);
    // The hardening posture is part of the key (§2.7), and it is built here
    // rather than with `Hardening::none()` so the fuzzed switches and audit
    // policy are the ones under test, not the host environment's.
    let switches = data.first().copied().unwrap_or(0);
    let hardening = Hardening {
        sandbox: switches & 2 == 2,
        totality: switches & 4 == 4,
        allow: (switches & 8 == 8)
            .then(|| String::from_utf8_lossy(&data[data.len() / 2..]).into_owned()),
        deny: (switches & 16 == 16)
            .then(|| String::from_utf8_lossy(&data[..data.len() / 2]).into_owned()),
    };
    let austral = write("austral", compiler);
    let interface = write("Interface.aui", module);
    let body = write("Body.aum", &module[module.len() / 2..]);
    // An odd input carries the derived `interface,body` pair; an even one the
    // single interface path.
    let modules = if data.len() % 2 == 1 {
        vec![PathBuf::from(format!(
            "{},{}",
            interface.display(),
            body.display()
        ))]
    } else {
        vec![interface.clone()]
    };

    let first = key_of(&austral, &modules, liquid, &hardening);
    match &first {
        Ok(key) => {
            assert_eq!(key.len(), 64, "a key is a sha256 digest, not `{key}`");
            assert!(
                key.bytes().all(|b| b.is_ascii_hexdigit()),
                "a key must be hex, not `{key}`"
            );
            assert_eq!(
                key_of(&austral, &modules, liquid, &hardening),
                first,
                "the same inputs produced a different key"
            );
            // Both hardening switches are part of the key.
            assert_ne!(
                key_of(
                    &austral,
                    &modules,
                    liquid,
                    &Hardening {
                        sandbox: !hardening.sandbox,
                        ..hardening.clone()
                    }
                ),
                first,
                "the sandbox switch did not change the key"
            );
            assert_ne!(
                key_of(
                    &austral,
                    &modules,
                    liquid,
                    &Hardening {
                        totality: !hardening.totality,
                        ..hardening.clone()
                    }
                ),
                first,
                "the totality switch did not change the key"
            );
            // The audit policy is presence-tagged, so an unset allowlist and
            // one set to the empty string must not share an entry.
            assert_ne!(
                key_of(
                    &austral,
                    &modules,
                    liquid,
                    &Hardening {
                        allow: None,
                        deny: None,
                        ..hardening.clone()
                    }
                ),
                key_of(
                    &austral,
                    &modules,
                    liquid,
                    &Hardening {
                        allow: Some(String::new()),
                        deny: None,
                        ..hardening.clone()
                    }
                ),
                "an unset allow policy and an empty one produced the same key"
            );
            // The compiler bytes are part of the key.
            let mut changed = compiler.to_vec();
            changed.push(0x20);
            let perturbed = write("austral", &changed);
            assert_ne!(
                key_of(&perturbed, &modules, liquid, &hardening),
                first,
                "a changed compiler byte did not change the key"
            );
            write("austral", compiler);
            // The liquid flag is part of the key.
            assert_ne!(
                key_of(&austral, &modules, !liquid, &hardening),
                first,
                "the liquid flag did not change the key"
            );
            // The module sources are part of the key, whichever shape they
            // take: a longer body must be a different key.
            let mut longer = module.to_vec();
            longer.push(0x20);
            write("Body.aum", &longer[longer.len() / 2..]);
            write("Interface.aui", &longer);
            assert_ne!(
                key_of(&austral, &modules, liquid, &hardening),
                first,
                "a changed module byte did not change the key"
            );
            write("Body.aum", &module[module.len() / 2..]);
            write("Interface.aui", module);
        }
        Err(error) => assert!(
            !error.trim().is_empty(),
            "refused a key with an empty diagnostic"
        ),
    }
}

fuzz_target!(|data: &[u8]| {
    check(data);
});
