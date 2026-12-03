//! Coverage-guided fuzzing of the front-end cache key boundary.
//!
//! The key is what decides whether a warm run may skip the compiler, so every
//! input it covers must move it: the compiler bytes, every module source (in
//! the derived order, `interface,body` pairs included), the liquid flag, and
//! the provider half when a build is authorized. This target only varies file
//! *contents*, which it writes into its own scratch directory, so a fuzz input
//! can never choose a path on this host. A crash is a finding and libFuzzer
//! writes the input under `fuzz/corpus/cache_key/`.
#![no_main]

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use libfuzzer_sys::fuzz_target;
use umbrella::cache::{self, KeyInputs};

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
            .try_lock()
            .expect("the released scratch lock must not contend");
    });
}

fn write(name: &str, bytes: &[u8]) -> PathBuf {
    let path = scratch().join(name);
    std::fs::write(&path, bytes).expect("write the fuzz scratch file");
    path
}

fn key_of(compiler: &Path, modules: &[PathBuf], liquid: bool) -> Result<String, String> {
    cache::key(&KeyInputs {
        austral: compiler,
        modules,
        liquid_required: liquid,
        // No provider build: the provider half probes the toolchain with
        // subprocesses and walks a crate tree, which is not this boundary.
        provider: None,
    })
}

fn check(data: &[u8]) {
    contended_once();
    let _lock = Lock::acquire();
    let (compiler, module) = data.split_at(data.len() / 2);
    let liquid = data.first().is_some_and(|b| b & 1 == 1);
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

    let first = key_of(&austral, &modules, liquid);
    match &first {
        Ok(key) => {
            assert_eq!(key.len(), 64, "a key is a sha256 digest, not `{key}`");
            assert!(
                key.bytes().all(|b| b.is_ascii_hexdigit()),
                "a key must be hex, not `{key}`"
            );
            assert_eq!(
                key_of(&austral, &modules, liquid),
                first,
                "the same inputs produced a different key"
            );
            // The compiler bytes are part of the key.
            let mut changed = compiler.to_vec();
            changed.push(0x20);
            let perturbed = write("austral", &changed);
            assert_ne!(
                key_of(&perturbed, &modules, liquid),
                first,
                "a changed compiler byte did not change the key"
            );
            write("austral", compiler);
            // The liquid flag is part of the key.
            assert_ne!(
                key_of(&austral, &modules, !liquid),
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
                key_of(&austral, &modules, liquid),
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
