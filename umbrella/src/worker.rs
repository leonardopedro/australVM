//! U23 step 1 — the worker IPC frame contract.
//!
//! A supervised worker runs one loaded native generation in its own process.
//! The parent and the worker exchange length-delimited frames so a caller never
//! reads an unbounded stream into memory and a frame cannot be attributed to a
//! different instance. This module is the wire format only: the supervisor, the
//! worker binary and the fault fixtures are later U23 steps.
//!
//! Layout (little-endian):
//!
//! ```text
//! 0..4    magic  "AWKR"
//! 4..6    version (u16)
//! 6..8    kind (u16: 1 request, 2 response, 3 heartbeat)
//! 8..16   instance identity (u64)
//! 16..20  payload length (u32)
//! 20..    payload
//! ```
//!
//! The identity is part of the authenticated header, not the payload: a frame
//! minted for one instance is refused by another rather than being parsed and
//! handed to native code. A declared length above [`MAX_PAYLOAD`] is refused
//! *before* any allocation, which is what stops a hostile header from becoming
//! an allocation request.

/// The four bytes every frame starts with. A stream that does not begin with
/// them is not a worker frame, so the reader can fail fast instead of probing.
pub const MAGIC: [u8; 4] = *b"AWKR";

/// The bridge's own sha256 of a CPS buffer. Shared by the worker, which reports
/// it as part of the generation identity, and the driver, which asks the worker
/// to run only the identity it admitted.
pub fn cps_fingerprint(bytes: &[u8]) -> String {
    use std::ffi::CStr;
    let ptr = unsafe {
        austral_cranelift_bridge::fingerprint::austral_cps_fingerprint(
            bytes.as_ptr(),
            bytes.len(),
        )
    };
    if ptr.is_null() {
        return String::new();
    }
    let hex = unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned();
    austral_cranelift_bridge::cranelift_free_string(ptr);
    hex
}

/// The identity of one loaded generation: the entry name, the bridge's digest
/// of the CPS bytes, the provider's sha256 (or `none`) and every mapped
/// adapter's sha256 in mapping order (or `none`). One formatter is shared by
/// the worker that reports it and the driver that enforces it, so the two
/// cannot disagree about what an identity string means.
pub fn generation_identity(
    entry: &str,
    cps_sha256: &str,
    provider_sha256: Option<&str>,
    adapter_sha256: &[String],
) -> String {
    let provider = provider_sha256.unwrap_or("none");
    let adapters = if adapter_sha256.is_empty() {
        "none".to_string()
    } else {
        adapter_sha256.join(",")
    };
    format!("entry={entry} cps={cps_sha256} provider={provider} adapters={adapters}")
}

/// The request payload the driver sends so the worker executes only the
/// generation identity the driver admitted. A worker that loaded different
/// bytes refuses before entering the generation.
pub fn invoke_if_request(identity: &str) -> Vec<u8> {
    format!("invoke-if {identity}").into_bytes()
}

/// The only frame version this build understands.
pub const VERSION: u16 = 1;

/// Fixed header extent. Kept public so a reader can size its probe without
/// duplicating the layout.
pub const HEADER_LEN: usize = 20;

/// The largest payload a frame may declare. Enforced before allocation: a
/// header claiming more is refused as [`FrameError::TooLarge`].
pub const MAX_PAYLOAD: usize = 1 << 20;

/// Written to stderr by the worker as one whole line, immediately before it
/// executes a loaded generation. The parent has no other way to tell a call
/// that failed *before* native code ran from one that may already have applied
/// an external effect, so this marker is the accounting boundary: seeing it
/// does not prove an effect happened, but not seeing it proves the generation
/// was never entered.
pub const ENTERED_MARKER: &str = "umbrella-worker: entered generation";

/// Whether a worker's captured stderr shows it entered its generation.
pub fn entered_marker_seen(diagnostics: &str) -> bool {
    diagnostics.lines().any(|line| line == ENTERED_MARKER)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Request,
    Response,
    Heartbeat,
}

impl Kind {
    fn code(self) -> u16 {
        match self {
            Kind::Request => 1,
            Kind::Response => 2,
            Kind::Heartbeat => 3,
        }
    }

    fn from_code(code: u16) -> Result<Self, FrameError> {
        match code {
            1 => Ok(Kind::Request),
            2 => Ok(Kind::Response),
            3 => Ok(Kind::Heartbeat),
            other => Err(FrameError::UnknownKind(other)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: Kind,
    /// The instance the frame belongs to. The receiver refuses a frame whose
    /// identity is not its own; it is never used to select a generation.
    pub instance: u64,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    /// Fewer bytes than a complete frame. `needed` is the total frame extent
    /// the reader will have to have before it can decide anything else, so a
    /// streaming reader can distinguish "keep reading" from "refuse".
    Incomplete { needed: usize },
    BadMagic,
    UnsupportedVersion(u16),
    UnknownKind(u16),
    /// The header declares a payload larger than [`MAX_PAYLOAD`].
    TooLarge { declared: usize, limit: usize },
    /// The frame was well formed but minted for a different instance.
    ForeignInstance { expected: u64, found: u64 },
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FrameError::Incomplete { needed } => {
                write!(f, "worker frame incomplete: need {needed} bytes in total")
            }
            FrameError::BadMagic => write!(f, "worker frame does not start with AWKR"),
            FrameError::UnsupportedVersion(version) => {
                write!(f, "worker frame version {version} is not {VERSION}")
            }
            FrameError::UnknownKind(kind) => write!(f, "worker frame kind {kind} is not defined"),
            FrameError::TooLarge { declared, limit } => write!(
                f,
                "worker frame declares {declared} bytes, above the {limit}-byte limit"
            ),
            FrameError::ForeignInstance { expected, found } => write!(
                f,
                "worker frame belongs to instance {found}, not this instance {expected}"
            ),
        }
    }
}

impl std::error::Error for FrameError {}

/// Encode one frame. The payload must already respect [`MAX_PAYLOAD`]; this is
/// a programming error rather than a wire condition, so an over-long payload
/// panics instead of producing a frame the peer will refuse.
pub fn encode(kind: Kind, instance: u64, payload: &[u8]) -> Vec<u8> {
    assert!(
        payload.len() <= MAX_PAYLOAD,
        "worker payload {} exceeds the {MAX_PAYLOAD}-byte frame limit",
        payload.len()
    );
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&kind.code().to_le_bytes());
    out.extend_from_slice(&instance.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

/// Decode one frame from the front of `input`, returning it and the number of
/// bytes consumed so a caller can parse a sequence without re-reading.
///
/// `expected_instance` is the receiver's identity. A frame for another
/// instance is refused after the header is validated but before the payload is
/// returned, so a foreign frame never reaches a caller as data.
pub fn decode(input: &[u8], expected_instance: u64) -> Result<(Frame, usize), FrameError> {
    if input.len() < HEADER_LEN {
        return Err(FrameError::Incomplete {
            needed: HEADER_LEN,
        });
    }
    if input[0..4] != MAGIC {
        return Err(FrameError::BadMagic);
    }
    let version = u16::from_le_bytes([input[4], input[5]]);
    if version != VERSION {
        return Err(FrameError::UnsupportedVersion(version));
    }
    let kind = Kind::from_code(u16::from_le_bytes([input[6], input[7]]))?;
    let instance = u64::from_le_bytes([
        input[8], input[9], input[10], input[11], input[12], input[13], input[14], input[15],
    ]);
    let declared =
        u32::from_le_bytes([input[16], input[17], input[18], input[19]]) as usize;
    // The bound is checked against the header alone: an attacker chooses this
    // number, so waiting for the bytes it promises would be the denial itself.
    if declared > MAX_PAYLOAD {
        return Err(FrameError::TooLarge {
            declared,
            limit: MAX_PAYLOAD,
        });
    }
    let total = HEADER_LEN + declared;
    if input.len() < total {
        return Err(FrameError::Incomplete { needed: total });
    }
    if instance != expected_instance {
        return Err(FrameError::ForeignInstance {
            expected: expected_instance,
            found: instance,
        });
    }
    let payload = input[HEADER_LEN..total].to_vec();
    Ok((
        Frame {
            kind,
            instance,
            payload,
        },
        total,
    ))
}

/// A refusal from the worker-side serve loop. IO errors and protocol errors are
/// separate so a caller can tell "the peer went away" from "the peer sent a
/// frame this worker must not accept".
#[derive(Debug)]
pub enum WorkerError {
    Io(std::io::Error),
    Frame(FrameError),
    /// The peer closed (or never sent) a frame where one was required. Clean
    /// end-of-stream is only normal for [`serve`]; a client waiting for a reply
    /// must treat it as a failure.
    Closed,
    /// A frame kind arrived in the wrong direction for this loop.
    UnexpectedFrame(Kind),
    /// The handler produced a frame larger than [`MAX_PAYLOAD`]. Refused rather
    /// than truncated: a truncated response would be a different answer.
    ResponseTooLarge { len: usize, limit: usize },
    /// The worker could not be started at all.
    Spawn(String),
    /// The reply did not arrive within the deadline; the group was killed.
    /// `entered` says whether the worker had already begun the generation, so a
    /// timed-out call that never entered cannot have applied an effect.
    Timeout {
        waited: std::time::Duration,
        entered: bool,
    },
    /// The worker ended without a reply. A non-zero status is a native failure,
    /// and the captured stderr is the only diagnostic the parent gets. `entered`
    /// is the same before/after-effect boundary [`WorkerError::Timeout`] has.
    Exit {
        code: Option<i32>,
        entered: bool,
        stderr: String,
    },
}

impl std::fmt::Display for WorkerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WorkerError::Io(e) => write!(f, "worker io: {e}"),
            WorkerError::Frame(e) => write!(f, "worker protocol: {e}"),
            WorkerError::Closed => write!(f, "worker closed before sending a frame"),
            WorkerError::UnexpectedFrame(kind) => {
                write!(f, "worker received a {kind:?} frame it cannot serve")
            }
            WorkerError::ResponseTooLarge { len, limit } => write!(
                f,
                "worker response would be {len} bytes, above the {limit}-byte limit"
            ),
            WorkerError::Spawn(e) => write!(f, "worker could not be started: {e}"),
            WorkerError::Timeout { waited, entered } => {
                write!(f, "worker did not reply within {waited:?}; its group was killed")?;
                if *entered {
                    write!(f, " after entering its generation")?;
                }
                Ok(())
            }
            WorkerError::Exit {
                code,
                entered,
                stderr,
            } => {
                write!(f, "worker exited with {code:?} before replying")?;
                if *entered {
                    write!(f, " after entering its generation")?;
                }
                if !stderr.is_empty() {
                    write!(f, ": {stderr}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for WorkerError {}

impl From<std::io::Error> for WorkerError {
    fn from(e: std::io::Error) -> Self {
        WorkerError::Io(e)
    }
}

impl From<FrameError> for WorkerError {
    fn from(e: FrameError) -> Self {
        WorkerError::Frame(e)
    }
}

/// Serve one instance until the peer closes the connection cleanly.
///
/// Only `Request` frames are dispatched; a `Heartbeat` is answered with an empty
/// heartbeat and a `Response` arriving at a worker is a protocol error (the
/// worker is the responder). Each request gets exactly one response frame under
/// the same instance identity, so a reply cannot be attributed to a neighbour.
/// The declared payload length is bounded by [`decode`] before the bytes are
/// read, and the handler's answer is bounded before it is written.
/// Read exactly one frame, or `Ok(None)` when the peer closes cleanly at a
/// frame boundary. A partial header or payload is an error, never a silent EOF:
/// a caller must not mistake a truncated request for a completed one.
fn read_frame<R: std::io::Read>(
    reader: &mut R,
    instance: u64,
) -> Result<Option<Frame>, WorkerError> {
    let mut header = [0u8; HEADER_LEN];
    let mut filled = 0;
    while filled < HEADER_LEN {
        match reader.read(&mut header[filled..])? {
            0 if filled == 0 => return Ok(None),
            0 => {
                return Err(WorkerError::Frame(FrameError::Incomplete {
                    needed: HEADER_LEN,
                }))
            }
            n => filled += n,
        }
    }
    // The header alone decides the frame extent; `decode` owns the bound.
    if header[0..4] != MAGIC {
        return Err(WorkerError::Frame(FrameError::BadMagic));
    }
    let declared = u32::from_le_bytes([header[16], header[17], header[18], header[19]]) as usize;
    if declared > MAX_PAYLOAD {
        return Err(WorkerError::Frame(FrameError::TooLarge {
            declared,
            limit: MAX_PAYLOAD,
        }));
    }
    let mut body = vec![0u8; HEADER_LEN + declared];
    body[..HEADER_LEN].copy_from_slice(&header);
    reader.read_exact(&mut body[HEADER_LEN..])?;
    let (frame, used) = decode(&body, instance)?;
    debug_assert_eq!(used, body.len());
    Ok(Some(frame))
}

/// Send one request (or heartbeat) and read the one reply it is owed.
///
/// A caller may not send a `Response`: the worker is the responder, and a reply
/// on this side would be attributed to a request that does not exist. A closed
/// peer is [`WorkerError::Closed`], not an empty answer.
pub fn request<R: std::io::Read, W: std::io::Write>(
    writer: &mut W,
    reader: &mut R,
    instance: u64,
    kind: Kind,
    payload: &[u8],
) -> Result<Frame, WorkerError> {
    if kind == Kind::Response {
        return Err(WorkerError::UnexpectedFrame(kind));
    }
    if payload.len() > MAX_PAYLOAD {
        // A local caller error, refused before anything reaches the wire.
        return Err(WorkerError::ResponseTooLarge {
            len: payload.len(),
            limit: MAX_PAYLOAD,
        });
    }
    writer.write_all(&encode(kind, instance, payload))?;
    writer.flush()?;
    let reply = read_frame(reader, instance)?.ok_or(WorkerError::Closed)?;
    let expected = if kind == Kind::Heartbeat {
        Kind::Heartbeat
    } else {
        Kind::Response
    };
    if reply.kind != expected {
        return Err(WorkerError::UnexpectedFrame(reply.kind));
    }
    Ok(reply)
}

/// Native resource bounds applied to the worker before it execs. `None` means
/// the host's limit is inherited, so a bound is opt-in and never a silent
/// tightening of the caller's environment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    /// Cap on the worker's address space (`RLIMIT_AS`). An allocation past it
    /// fails inside the worker, so a runaway generation dies without a reply
    /// instead of competing with the host's other processes.
    ///
    /// The JIT reserves 4 GiB of address space for its arena, so a cap below
    /// that stops the worker while it loads the generation (before any effect
    /// is possible); the useful range starts above the arena.
    pub address_space_bytes: Option<u64>,
}

/// Run one supervised request against a worker process.
///
/// The child is started in its own process group with `--instance <u64>`, one
/// authenticated request is sent, and the reply is awaited under `deadline`.
/// On timeout the whole group is killed with `SIGKILL` and reaped; a worker that
/// exits without replying is [`WorkerError::Exit`] with its captured stderr.
/// One process serves one request: U23's containment is "one loaded native
/// generation per worker", so a caller never reuses a worker it does not trust
/// for the next invocation.
///
/// The stderr pipe is read only after the child is gone. It is a diagnostic
/// channel (a worker writes errors there and exits), not a data channel, so a
/// worker that fills it without exiting is already a stuck worker and dies at
/// the deadline.
pub fn call(
    program: &std::path::Path,
    instance: u64,
    payload: &[u8],
    deadline: std::time::Duration,
) -> Result<Frame, WorkerError> {
    call_with(program, instance, &[], payload, deadline)
}

/// [`call_with`] under explicit [`Limits`]. Used by the driver's `--supervised`
/// path, which is the only place a caller can name an address-space cap.
pub fn call_bounded(
    program: &std::path::Path,
    instance: u64,
    extra_args: &[std::ffi::OsString],
    payload: &[u8],
    deadline: std::time::Duration,
    limits: Limits,
) -> Result<Frame, WorkerError> {
    call_inner(program, instance, extra_args, payload, deadline, limits)
}

/// [`call`] with extra worker arguments (`--cps <file> --entry <name>`), so a
/// generation can be loaded before the request. The instance argument is still
/// supplied here, never by the caller, so identity cannot be forgotten.
pub fn call_with(
    program: &std::path::Path,
    instance: u64,
    extra_args: &[std::ffi::OsString],
    payload: &[u8],
    deadline: std::time::Duration,
) -> Result<Frame, WorkerError> {
    call_inner(
        program,
        instance,
        extra_args,
        payload,
        deadline,
        Limits::default(),
    )
}

fn call_inner(
    program: &std::path::Path,
    instance: u64,
    extra_args: &[std::ffi::OsString],
    payload: &[u8],
    deadline: std::time::Duration,
    limits: Limits,
) -> Result<Frame, WorkerError> {
    use std::io::Read;
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    if payload.len() > MAX_PAYLOAD {
        return Err(WorkerError::ResponseTooLarge {
            len: payload.len(),
            limit: MAX_PAYLOAD,
        });
    }
    let mut command = Command::new(program);
    command
        .arg("--instance")
        .arg(instance.to_string())
        .args(extra_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    if let Some(bytes) = limits.address_space_bytes {
        // `pre_exec` runs after fork and before exec, so the limit is in place
        // for the worker's whole life and cannot be raised again by it.
        unsafe {
            command.pre_exec(move || set_address_space(bytes));
        }
    }
    let mut child = command
        .spawn()
        .map_err(|e| WorkerError::Spawn(format!("{}: {e}", program.display())))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| WorkerError::Spawn("worker stdin was not piped".to_string()))?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| WorkerError::Spawn("worker stdout was not piped".to_string()))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or_else(|| WorkerError::Spawn("worker stderr was not piped".to_string()))?;

    let (tx, rx) = std::sync::mpsc::channel();
    let payload = payload.to_vec();
    // The thread owns both pipe ends; returning drops them, which sends EOF to
    // the worker so a successful call also ends the process.
    std::thread::spawn(move || {
        let _ = tx.send(request(
            &mut stdin,
            &mut stdout,
            instance,
            Kind::Request,
            &payload,
        ));
    });

    let outcome = rx.recv_timeout(deadline);
    let mut diagnostics = String::new();
    match outcome {
        Ok(Ok(frame)) => {
            // Bound the shutdown wait too: the peer got its answer, but a worker
            // that does not exit on EOF must not hold the parent.
            let start = std::time::Instant::now();
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if start.elapsed() > std::time::Duration::from_secs(2) => {
                        kill_group(&child);
                        let _ = child.wait();
                        break;
                    }
                    Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
                    Err(_) => break,
                }
            }
            let _ = stderr.read_to_string(&mut diagnostics);
            Ok(frame)
        }
        Ok(Err(e)) => {
            let status = child.wait().ok();
            let _ = stderr.read_to_string(&mut diagnostics);
            match e {
                WorkerError::Closed | WorkerError::Io(_) => Err(WorkerError::Exit {
                    code: status.and_then(|s| s.code()),
                    entered: entered_marker_seen(&diagnostics),
                    stderr: diagnostics.trim().to_string(),
                }),
                other => Err(other),
            }
        }
        Err(_) => {
            kill_group(&child);
            let _ = child.wait();
            // The killed worker's stderr is still in the pipe, and the marker
            // may already have been written: a call that entered its generation
            // may have applied an effect before it hung, so this is read even
            // on the timeout path.
            let _ = stderr.read_to_string(&mut diagnostics);
            Err(WorkerError::Timeout {
                waited: deadline,
                entered: entered_marker_seen(&diagnostics),
            })
        }
    }
}

/// `SIGKILL` the worker's process group, leader and descendants alike.
/// Set the child's address-space cap. This runs between fork and exec, so it
/// stays async-signal-safe: one syscall, no allocation, no formatting.
fn set_address_space(bytes: u64) -> std::io::Result<()> {
    let limit = libc::rlimit {
        rlim_cur: bytes as libc::rlim_t,
        rlim_max: bytes as libc::rlim_t,
    };
    if unsafe { libc::setrlimit(libc::RLIMIT_AS, &limit) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

fn kill_group(child: &std::process::Child) {
    let pid = child.id() as i32;
    if pid > 0 {
        unsafe {
            libc::kill(-pid, libc::SIGKILL);
        }
    }
}

pub fn serve<R: std::io::Read, W: std::io::Write, F>(
    mut reader: R,
    mut writer: W,
    instance: u64,
    mut handle: F,
) -> Result<(), WorkerError>
where
    F: FnMut(&[u8]) -> Result<Vec<u8>, String>,
{
    while let Some(frame) = read_frame(&mut reader, instance)? {
        let reply = match frame.kind {
            // A handler refusal is a response, not a loop failure: the parent
            // sees a typed refusal for this request and can keep the worker.
            Kind::Request => match handle(&frame.payload) {
                Ok(payload) => payload,
                Err(reason) => {
                    let mut payload = b"refused: ".to_vec();
                    payload.extend_from_slice(reason.as_bytes());
                    payload
                }
            },
            Kind::Heartbeat => Vec::new(),
            Kind::Response => return Err(WorkerError::UnexpectedFrame(frame.kind)),
        };
        if reply.len() > MAX_PAYLOAD {
            return Err(WorkerError::ResponseTooLarge {
                len: reply.len(),
                limit: MAX_PAYLOAD,
            });
        }
        let kind = match frame.kind {
            Kind::Heartbeat => Kind::Heartbeat,
            _ => Kind::Response,
        };
        writer.write_all(&encode(kind, instance, &reply))?;
        // A request/response channel must make each reply visible before it
        // waits for the next request; stdout is line-buffered and a frame is
        // binary, so without this the peer sees nothing until exit.
        writer.flush()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const INSTANCE: u64 = 0x0123_4567_89ab_cdef;

    #[test]
    fn a_generation_identity_names_every_part_and_uses_none_when_absent() {
        assert_eq!(
            generation_identity("compute", "aa", None, &[]),
            "entry=compute cps=aa provider=none adapters=none"
        );
        assert_eq!(
            generation_identity("main", "bb", Some("cc"), &["dd".to_string(), "ee".to_string()]),
            "entry=main cps=bb provider=cc adapters=dd,ee"
        );
        assert_eq!(
            invoke_if_request("entry=main cps=bb provider=none adapters=none"),
            b"invoke-if entry=main cps=bb provider=none adapters=none".to_vec()
        );
    }

    #[test]
    fn a_frame_round_trips_and_consumes_exactly_its_extent() {
        let first = encode(Kind::Request, INSTANCE, b"compute");
        let second = encode(Kind::Response, INSTANCE, b"");
        let mut stream = first.clone();
        stream.extend_from_slice(&second);

        let (frame, used) = decode(&stream, INSTANCE).expect("first frame");
        assert_eq!(frame.kind, Kind::Request);
        assert_eq!(frame.instance, INSTANCE);
        assert_eq!(frame.payload, b"compute");
        assert_eq!(used, first.len());

        let (frame, used) = decode(&stream[used..], INSTANCE).expect("second frame");
        assert_eq!(frame.kind, Kind::Response);
        assert!(frame.payload.is_empty());
        assert_eq!(used, second.len());
    }

    #[test]
    fn a_short_prefix_is_incomplete_rather_than_invalid() {
        let frame = encode(Kind::Heartbeat, INSTANCE, b"x");
        for cut in 0..HEADER_LEN {
            match decode(&frame[..cut], INSTANCE) {
                Err(FrameError::Incomplete { needed }) => assert_eq!(needed, HEADER_LEN),
                other => panic!("cut {cut} decoded as {other:?}"),
            }
        }
        // A complete header with an incomplete payload reports the total frame
        // extent, not just the header, so the caller knows what to wait for.
        match decode(&frame[..HEADER_LEN], INSTANCE) {
            Err(FrameError::Incomplete { needed }) => assert_eq!(needed, frame.len()),
            other => panic!("header-only prefix decoded as {other:?}"),
        }
    }

    #[test]
    fn a_declared_length_above_the_limit_is_refused_before_the_payload_arrives() {
        let mut frame = encode(Kind::Request, INSTANCE, b"");
        let declared = (MAX_PAYLOAD + 1) as u32;
        frame[16..20].copy_from_slice(&declared.to_le_bytes());
        // No payload bytes follow; the header alone must be the refusal.
        match decode(&frame, INSTANCE) {
            Err(FrameError::TooLarge { declared, limit }) => {
                assert_eq!(declared, MAX_PAYLOAD + 1);
                assert_eq!(limit, MAX_PAYLOAD);
            }
            other => panic!("oversized header decoded as {other:?}"),
        }
    }

    #[test]
    fn the_payload_limit_boundary_is_accepted() {
        let payload = vec![0xa5; MAX_PAYLOAD];
        let frame = encode(Kind::Request, INSTANCE, &payload);
        let (decoded, used) = decode(&frame, INSTANCE).expect("boundary frame");
        assert_eq!(used, HEADER_LEN + MAX_PAYLOAD);
        assert_eq!(decoded.payload.len(), MAX_PAYLOAD);
    }

    #[test]
    fn a_foreign_magic_version_or_kind_is_refused() {
        let frame = encode(Kind::Request, INSTANCE, b"x");
        let mut bad = frame.clone();
        bad[0] = b'X';
        assert_eq!(decode(&bad, INSTANCE), Err(FrameError::BadMagic));

        let mut bad = frame.clone();
        bad[4..6].copy_from_slice(&(VERSION + 1).to_le_bytes());
        assert_eq!(
            decode(&bad, INSTANCE),
            Err(FrameError::UnsupportedVersion(VERSION + 1))
        );

        let mut bad = frame;
        bad[6..8].copy_from_slice(&99u16.to_le_bytes());
        assert_eq!(decode(&bad, INSTANCE), Err(FrameError::UnknownKind(99)));
    }

    #[test]
    fn a_frame_for_another_instance_is_refused_even_when_complete() {
        let frame = encode(Kind::Response, INSTANCE + 1, b"secret");
        assert_eq!(
            decode(&frame, INSTANCE),
            Err(FrameError::ForeignInstance {
                expected: INSTANCE,
                found: INSTANCE + 1,
            })
        );
        // The same bytes are valid for their own instance, which is what makes
        // the refusal about identity rather than about the wire.
        let (decoded, _) = decode(&frame, INSTANCE + 1).expect("own frame");
        assert_eq!(decoded.payload, b"secret");
    }

    fn serve_stream(frames: Vec<Vec<u8>>, instance: u64, reply: Vec<u8>) -> (Result<(), WorkerError>, Vec<u8>) {
        let input: Vec<u8> = frames.into_iter().flatten().collect();
        let mut output = Vec::new();
        let result = serve(
            std::io::Cursor::new(input),
            &mut output,
            instance,
            |_| Ok(reply.clone()),
        );
        (result, output)
    }

    #[test]
    fn serve_answers_requests_and_heartbeats_then_stops_at_a_clean_eof() {
        let stream = vec![
            encode(Kind::Request, INSTANCE, b"compute"),
            encode(Kind::Heartbeat, INSTANCE, b""),
        ];
        let (result, output) = serve_stream(stream, INSTANCE, b"ok".to_vec());
        result.expect("clean eof is not an error");
        let (first, used) = decode(&output, INSTANCE).expect("response");
        assert_eq!(first.kind, Kind::Response);
        assert_eq!(first.payload, b"ok");
        let (second, _) = decode(&output[used..], INSTANCE).expect("heartbeat reply");
        assert_eq!(second.kind, Kind::Heartbeat);
        assert!(second.payload.is_empty());
    }

    #[test]
    fn a_handler_refusal_is_a_response_and_the_loop_continues() {
        let stream = vec![
            encode(Kind::Request, INSTANCE, b"nope"),
            encode(Kind::Request, INSTANCE, b"again"),
        ];
        let input: Vec<u8> = stream.into_iter().flatten().collect();
        let mut output = Vec::new();
        let mut calls = 0;
        let result = serve(std::io::Cursor::new(input), &mut output, INSTANCE, |_| {
            calls += 1;
            if calls == 1 {
                Err("not granted".to_string())
            } else {
                Ok(b"done".to_vec())
            }
        });
        result.expect("handler refusals do not end the loop");
        assert_eq!(calls, 2);
        let (first, used) = decode(&output, INSTANCE).expect("refusal");
        assert_eq!(first.payload, b"refused: not granted");
        let (second, _) = decode(&output[used..], INSTANCE).expect("second reply");
        assert_eq!(second.payload, b"done");
    }

    #[test]
    fn serve_refuses_a_foreign_instance_without_calling_the_handler() {
        let stream = encode(Kind::Request, INSTANCE + 1, b"compute");
        let mut called = false;
        let mut output = Vec::new();
        let result = serve(
            std::io::Cursor::new(stream),
            &mut output,
            INSTANCE,
            |_| {
                called = true;
                Ok(Vec::new())
            },
        );
        match result {
            Err(WorkerError::Frame(FrameError::ForeignInstance { .. })) => {}
            other => panic!("foreign frame served as {other:?}"),
        }
        assert!(!called, "the handler must not see a foreign frame");
        assert!(output.is_empty());
    }

    #[test]
    fn serve_refuses_an_oversized_header_before_reading_a_payload() {
        let mut header = encode(Kind::Request, INSTANCE, b"");
        let declared = (MAX_PAYLOAD + 1) as u32;
        header[16..20].copy_from_slice(&declared.to_le_bytes());
        let mut output = Vec::new();
        match serve(std::io::Cursor::new(header), &mut output, INSTANCE, |_| Ok(Vec::new())) {
            Err(WorkerError::Frame(FrameError::TooLarge { declared, .. })) => {
                assert_eq!(declared, MAX_PAYLOAD + 1)
            }
            other => panic!("oversized frame served as {other:?}"),
        }
    }

    #[test]
    fn serve_treats_a_truncated_payload_as_io_and_not_as_a_request() {
        let mut frame = encode(Kind::Request, INSTANCE, b"abcdef");
        frame.truncate(frame.len() - 2);
        let mut output = Vec::new();
        match serve(std::io::Cursor::new(frame), &mut output, INSTANCE, |_| Ok(Vec::new())) {
            Err(WorkerError::Io(e)) => assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof),
            other => panic!("truncated payload served as {other:?}"),
        }
    }

    #[test]
    fn serve_refuses_a_response_frame_and_an_oversized_reply() {
        let mut output = Vec::new();
        match serve(
            std::io::Cursor::new(encode(Kind::Response, INSTANCE, b"x")),
            &mut output,
            INSTANCE,
            |_| Ok(Vec::new()),
        ) {
            Err(WorkerError::UnexpectedFrame(Kind::Response)) => {}
            other => panic!("a response frame served as {other:?}"),
        }

        let request = encode(Kind::Request, INSTANCE, b"x");
        match serve(
            std::io::Cursor::new(request),
            &mut output,
            INSTANCE,
            |_| Ok(vec![0u8; MAX_PAYLOAD + 1]),
        ) {
            Err(WorkerError::ResponseTooLarge { len, limit }) => {
                assert_eq!(len, MAX_PAYLOAD + 1);
                assert_eq!(limit, MAX_PAYLOAD);
            }
            other => panic!("oversized reply served as {other:?}"),
        }
        assert!(output.is_empty(), "nothing may be written for a refused reply");
    }

    #[test]
    fn a_client_and_a_server_exchange_requests_over_a_socket_pair() {
        use std::os::unix::net::UnixStream;
        let (client, server) = UnixStream::pair().expect("socket pair");
        let mut server_reader = server.try_clone().expect("clone server");
        let mut server_writer = server;
        let worker = std::thread::spawn(move || {
            serve(&mut server_reader, &mut server_writer, INSTANCE, |payload| {
                if payload == b"deny" {
                    return Err("not granted".to_string());
                }
                let mut out = b"pong:".to_vec();
                out.extend_from_slice(payload);
                Ok(out)
            })
        });

        let mut reader = client.try_clone().expect("clone client");
        let mut writer = client;
        let reply = request(
            &mut writer,
            &mut reader,
            INSTANCE,
            Kind::Request,
            b"compute",
        )
        .expect("request");
        assert_eq!(reply.kind, Kind::Response);
        assert_eq!(reply.instance, INSTANCE);
        assert_eq!(reply.payload, b"pong:compute");

        let refused = request(
            &mut writer,
            &mut reader,
            INSTANCE,
            Kind::Request,
            b"deny",
        )
        .expect("refusal is a response");
        assert_eq!(refused.payload, b"refused: not granted");

        let beat = request(
            &mut writer,
            &mut reader,
            INSTANCE,
            Kind::Heartbeat,
            b"",
        )
        .expect("heartbeat");
        assert_eq!(beat.kind, Kind::Heartbeat);

        // Dropping the client closes the connection; the server's clean EOF is
        // not an error.
        drop(reader);
        drop(writer);
        worker.join().expect("server thread").expect("clean shutdown");
    }

    #[test]
    fn a_client_refuses_a_response_kind_and_a_missing_reply() {
        let mut output = Vec::new();
        let mut empty = std::io::Cursor::new(Vec::new());
        match request(
            &mut output,
            &mut empty,
            INSTANCE,
            Kind::Response,
            b"x",
        ) {
            Err(WorkerError::UnexpectedFrame(Kind::Response)) => {}
            other => panic!("a Response was sent as {other:?}"),
        }
        assert!(output.is_empty(), "a Response must not be written");

        let mut output = Vec::new();
        match request(&mut output, &mut empty, INSTANCE, Kind::Request, b"x") {
            Err(WorkerError::Closed) => {}
            other => panic!("a missing reply became {other:?}"),
        }
    }

    #[test]
    fn the_error_messages_name_the_bound_and_the_identity() {
        let oversized = FrameError::TooLarge {
            declared: MAX_PAYLOAD + 1,
            limit: MAX_PAYLOAD,
        };
        assert!(oversized.to_string().contains(&MAX_PAYLOAD.to_string()));
        let foreign = FrameError::ForeignInstance {
            expected: 1,
            found: 2,
        };
        assert!(foreign.to_string().contains("instance 2"));
        assert!(FrameError::Incomplete { needed: 40 }
            .to_string()
            .contains("need 40 bytes"));
    }
}
