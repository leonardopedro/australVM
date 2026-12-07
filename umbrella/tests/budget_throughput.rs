//! U30 item 1: filesystem and loopback-network end-to-end throughput.
//!
//! The transport under measurement is the real umbrella one: a provider
//! `cdylib` exports `avm_fs_sink` / `avm_net_sink`, the same generator that
//! renders every buffer wrapper renders theirs, and both are compiled into one
//! crate. The provider symbols are called directly and through the generated
//! `__adapter` wrappers, so the reported MiB/s is what a JIT-passed buffer
//! reaches after the ABI crossing, not a bare `File::write` benchmark.
//!
//! Ignored by default: `scripts/umbrella-budget --phase throughput` runs it and
//! parses the `budget ` lines. The numbers are host measurements (single host,
//! medians of the budget script's runs), not a cross-platform claim.

mod support;

use std::ffi::CString;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use umbrella::interface::{
    render_buffer_wrapper, BufferAdapter, BufferMode, BufferParam, EmptyConvention, Scalar,
    BUFFER_ABI_VERSION, DESCRIPTOR_SCHEMA,
};

const CHUNK: usize = 64 * 1024;
const WARM: usize = 32;
const TIMED: usize = 512;

fn scratch(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "umbrella-throughput-{}-{unique}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch");
    support::cleanup_on_exit("umbrella-throughput");
    dir
}

fn adapter_rt_rlib() -> PathBuf {
    let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug");
    let mut found: Vec<PathBuf> = Vec::new();
    for dir in [target.join("deps"), target.clone()] {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for path in entries.filter_map(|e| e.ok().map(|e| e.path())) {
            let is_rlib = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e == "rlib");
            let named = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("libavm_adapter_rt-"));
            if is_rlib && named {
                found.push(path);
            }
        }
    }
    found.sort();
    found
        .pop()
        .expect("the adapter runtime rlib must exist (build the umbrella first)")
}

fn sink_adapter(wrapper: &str, target: &str) -> BufferAdapter {
    BufferAdapter {
        schema: DESCRIPTOR_SCHEMA,
        abi_version: BUFFER_ABI_VERSION,
        symbol: wrapper.to_string(),
        target: target.to_string(),
        params: 2,
        lengths: Scalar::I64,
        buffers: vec![BufferParam {
            mode: BufferMode::Read,
            buffer: 0,
            length: 1,
        }],
        scalars: vec![],
        empty: EmptyConvention::NullLen0,
        returns: Scalar::I64,
    }
}

/// The provider opens its file and its socket on the first call and keeps both
/// for the process, so a measured call is one `write_all` on an already-open
/// endpoint rather than open/connect setup.
fn provider_source() -> String {
    String::from(
        r#"// fs and loopback sinks, as a JIT adapter provider would declare them
use std::io::{Read, Write};
use std::sync::{Mutex, OnceLock};

fn fs_file() -> &'static Mutex<std::fs::File> {
    static FS: OnceLock<Mutex<std::fs::File>> = OnceLock::new();
    FS.get_or_init(|| {
        let path = std::env::var("AVM_FS_PATH").expect("AVM_FS_PATH");
        Mutex::new(std::fs::File::create(path).expect("create the fs sink"))
    })
}

fn net_socket() -> &'static Mutex<std::net::TcpStream> {
    static NET: OnceLock<Mutex<std::net::TcpStream>> = OnceLock::new();
    NET.get_or_init(|| {
        let addr = std::env::var("AVM_NET_ADDR").expect("AVM_NET_ADDR");
        Mutex::new(std::net::TcpStream::connect(addr).expect("connect the net sink"))
    })
}

#[export_name = "avm_fs_sink"]
pub extern "C" fn fs_sink(buf: *const u8, len: i64) -> i64 {
    if len == 0 { return 0; }
    if buf.is_null() { return -1; }
    let bytes = unsafe { std::slice::from_raw_parts(buf, len as usize) };
    let mut file = fs_file().lock().expect("fs sink lock");
    match file.write_all(bytes) { Ok(()) => len, Err(_) => -1 }
}

#[export_name = "avm_net_sink"]
pub extern "C" fn net_sink(buf: *const u8, len: i64) -> i64 {
    if len == 0 { return 0; }
    if buf.is_null() { return -1; }
    let bytes = unsafe { std::slice::from_raw_parts(buf, len as usize) };
    let mut socket = net_socket().lock().expect("net sink lock");
    match socket.write_all(bytes) { Ok(()) => len, Err(_) => -1 }
}
"#,
    )
}

fn compile(source: &str, crate_name: &str) -> PathBuf {
    let dir = scratch(crate_name);
    let file = dir.join("lib.rs");
    std::fs::write(&file, source).expect("write library");
    let deps = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/deps");
    let rlib = adapter_rt_rlib();
    let out = dir.join("libthroughput.so");
    let output = Command::new("rustc")
        .arg("--crate-type=cdylib")
        .arg("--edition=2021")
        .arg(format!("--crate-name={crate_name}"))
        .arg("-L")
        .arg(format!("dependency={}", deps.display()))
        .arg("--extern")
        .arg(format!("avm_adapter_rt={}", rlib.display()))
        .arg("-o")
        .arg(&out)
        .arg(&file)
        .output()
        .expect("spawn rustc");
    assert!(
        output.status.success(),
        "the provider and its wrappers must compile:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    out
}

struct Library(*mut libc::c_void);

impl Library {
    fn open(path: &Path) -> Self {
        let c = CString::new(path.to_str().expect("utf-8 path")).expect("no NUL");
        let handle = unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        assert!(!handle.is_null(), "dlopen {}", path.display());
        Self(handle)
    }

    fn symbol(&self, name: &str) -> *mut libc::c_void {
        let c = CString::new(name).expect("no NUL");
        let ptr = unsafe { libc::dlsym(self.0, c.as_ptr()) };
        assert!(!ptr.is_null(), "dlsym {name}");
        ptr
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe {
            libc::dlclose(self.0);
        }
    }
}

type Sink = extern "C" fn(*const u8, i64) -> i64;
type Wrapper = extern "C" fn(u64, u64) -> u64;

fn mib_per_second(bytes: usize, start: std::time::Instant) -> f64 {
    bytes as f64 / start.elapsed().as_secs_f64() / (1024.0 * 1024.0)
}

fn time_direct(sink: Sink, data: &[u8]) -> f64 {
    let ptr = std::hint::black_box(data.as_ptr());
    let len = std::hint::black_box(data.len() as i64);
    for _ in 0..WARM {
        assert_eq!(sink(ptr, len), len as i64);
    }
    let start = std::time::Instant::now();
    for _ in 0..TIMED {
        assert_eq!(
            sink(std::hint::black_box(ptr), std::hint::black_box(len)),
            len as i64
        );
    }
    mib_per_second(TIMED * data.len(), start)
}

fn time_wrapper(wrapper: Wrapper, data: &[u8]) -> f64 {
    let ptr = std::hint::black_box(data.as_ptr() as u64);
    let len = std::hint::black_box(data.len() as u64);
    for _ in 0..WARM {
        assert_eq!(wrapper(ptr, len), len);
    }
    let start = std::time::Instant::now();
    for _ in 0..TIMED {
        assert_eq!(
            wrapper(std::hint::black_box(ptr), std::hint::black_box(len)),
            len
        );
    }
    mib_per_second(TIMED * data.len(), start)
}

#[test]
#[ignore]
fn adapter_throughput_is_measured() {
    let dir = scratch("sinks");
    let fs_path = dir.join("sink.bin");

    // A loopback receiver that drains the exact byte count both net loops send
    // (warm-up included), so the sender never measures a blocked socket.
    let listener = TcpListener::bind((IpAddr::V4(Ipv4Addr::LOCALHOST), 0)).expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let expected = 2 * (WARM + TIMED) * CHUNK;
    let received = Arc::new(AtomicUsize::new(0));
    let drained = Arc::clone(&received);
    let receiver = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().expect("accept");
        let mut buf = vec![0u8; CHUNK];
        while drained.load(Ordering::Relaxed) < expected {
            match socket.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    drained.fetch_add(n, Ordering::Relaxed);
                }
                Err(_) => break,
            }
        }
    });

    std::env::set_var("AVM_FS_PATH", &fs_path);
    std::env::set_var("AVM_NET_ADDR", addr.to_string());

    let mut source = provider_source();
    for (i, adapter) in [
        sink_adapter("avm_fs_sink__adapter", "avm_fs_sink"),
        sink_adapter("avm_net_sink__adapter", "avm_net_sink"),
    ]
    .iter()
    .enumerate()
    {
        source.push_str(&format!(
            "mod w{i} {{\n{}\n}}\n",
            render_buffer_wrapper(adapter).expect("render")
        ));
    }
    let path = compile(&source, "budget_throughput");
    let lib = Library::open(&path);

    let fs_direct: Sink = unsafe { std::mem::transmute(lib.symbol("avm_fs_sink")) };
    let fs_wrapper: Wrapper =
        unsafe { std::mem::transmute(lib.symbol("avm_fs_sink__adapter")) };
    let net_direct: Sink = unsafe { std::mem::transmute(lib.symbol("avm_net_sink")) };
    let net_wrapper: Wrapper =
        unsafe { std::mem::transmute(lib.symbol("avm_net_sink__adapter")) };

    let data = vec![0xA5u8; CHUNK];
    let fs_direct_mib_s = time_direct(fs_direct, &data);
    let fs_adapter_mib_s = time_wrapper(fs_wrapper, &data);
    let net_direct_mib_s = time_direct(net_direct, &data);
    let net_adapter_mib_s = time_wrapper(net_wrapper, &data);

    receiver.join().expect("drain the loopback receiver");
    let file_bytes = std::fs::metadata(&fs_path).expect("fs sink metadata").len();
    assert!(
        file_bytes >= 2 * TIMED as u64 * CHUNK as u64,
        "the fs sink wrote {file_bytes} bytes, expected at least {}",
        2 * TIMED as u64 * CHUNK as u64
    );
    assert!(
        received.load(Ordering::Relaxed) >= expected,
        "the net sink sent {} bytes, expected {expected}",
        received.load(Ordering::Relaxed)
    );

    println!("budget fs_write_direct_mib_s={fs_direct_mib_s:.3}");
    println!("budget fs_write_adapter_mib_s={fs_adapter_mib_s:.3}");
    println!("budget net_send_direct_mib_s={net_direct_mib_s:.3}");
    println!("budget net_send_adapter_mib_s={net_adapter_mib_s:.3}");
}
