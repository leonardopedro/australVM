//! L12 stage C.1: the replayer process split.
//!
//! A batch is admitted in the hosting process (`batch::admit`) and *executed*
//! in a worker process that has no manifest, no grant table, no module pointer
//! and no credential: its only input is one framed batch body on a pipe, and its
//! only output is one framed result. That is the shape
//! `safestos/cranelift/src/isolation.rs::call_exec` already uses for a CPS
//! entry — exec a worker, hand it one request, read back a fixed-size answer —
//! with a GPU dispatch as the request.
//!
//! The frame grammar is this module's and is deliberately the batch grammar
//! again rather than a second one:
//!
//! ```text
//! request  = version:u8 body_len:u32 body:[u8; body_len]     (body = GpuBatch::encode)
//! response = version:u8 status:i64 out_len:u32 out:[u8; out_len]
//! ```
//!
//! Both directions are bounded by the message cap the transport already uses
//! ([`crate::batch::MAX_BATCH_BYTES`] — one L9 field, 64 KiB): a declared length
//! is checked against that cap *before* the bytes it describes are read, the way
//! `ipc::Message::decode` checks its own lengths.
//!
//! Admission does **not** move here. The worker receives a body the host already
//! decided on, and it re-decodes it only to obtain the words its executor runs;
//! it holds no budget and cannot admit anything. The artifact it executes is
//! validated when the worker starts (the same `Artifacts::admit` the host runs)
//! and is addressed by the digest the frame names.
//!
//! A worker that dies — a driver abort, `SIGKILL`, or a deadline — is
//! [`DEVICE_LOST`] (-9) for its device: the next [`Replayer::submit`] reports it
//! and every later one is refused, so the host process outlives the worker
//! rather than sharing its fate. A submission's wait is bounded by
//! [`SUBMIT_BUDGET`] (a host-side deadline, never a field in the result frame),
//! and [`Replayer::submit_within`] names one explicitly; [`Replayer::teardown`]
//! is the one call that waits for it and releases the device, the same division
//! `coordinator::teardown` makes for an in-process worker.
//!
//! The executor inside the worker is chosen when it starts ([`Executor`]): the
//! bounded reference evaluator ([`crate::reference::Evaluator`]) on a CPU host,
//! or a `wgpu` dispatch through [`crate::run::run`] when the crate is built with
//! `device` and the worker was given `--device`. Which one ran is the worker's
//! own evidence, not a guess: the device path records the adapter it executed
//! on, and a lost device ends the worker after it reports `DEVICE_LOST`, so the
//! same device cannot be handed a second batch as if nothing happened.

use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::schema::KernelBundle;

use crate::batch::{
    Artifacts, GpuBatch, BUNDLE_REFUSED, INVALID_ARGUMENT, MAX_BATCH_BUFFERS, MAX_BATCH_BYTES,
};
use crate::reference::{Evaluator, Limits};
use crate::schema::WORKGROUP_SIZE;

/// The frame version. A frame of any other version is not reinterpreted.
pub const REPLAY_VERSION: u8 = 1;

/// How long [`Replayer::submit`] waits for a result before it calls the worker
/// dead.
///
/// This is a hang bound, not a performance target: it is the same 30 s
/// `run::run` puts on a device poll and the work-done callback, so a worker
/// whose driver never returns is retired at the deadline the in-process path
/// already uses. A deployment that knows its frame budget can pass a tighter one
/// through [`Replayer::submit_within`]; nothing here is measured against a
/// device, and the result frame carries no duration field.
pub const SUBMIT_BUDGET: Duration = Duration::from_secs(30);

/// The most bytes one frame may carry: the batch cap, which is one L9 message
/// field. A batch that could not travel to the host cannot travel to a worker.
pub const MAX_REPLAY_BYTES: usize = MAX_BATCH_BYTES;

/// The frame is not a replayer frame this grammar admits.
pub const LFI_GPU_REPLAY: &str = "LFI-7156";

/// The GPU service status for a device whose worker is gone
/// (`service::DEVICE_LOST`). Declared here so the driver is decidable without
/// the `service` feature; `the_replayers_device_lost_matches_the_service` holds
/// the two equal when it is on.
pub const DEVICE_LOST: i64 = -9;

/// The status word a worker writes for a frame it executed.
pub const REPLAY_DONE: i64 = 0;

/// Request header: version, body length.
pub const REQUEST_HEADER_BYTES: usize = 1 + 4;
/// Response header: version, status, output length.
pub const RESPONSE_HEADER_BYTES: usize = 1 + 8 + 4;

fn push_u32(out: &mut Vec<u8>, value: usize) -> Result<(), String> {
    let len = u32::try_from(value)
        .map_err(|_| format!("{LFI_GPU_REPLAY}: a declared length is longer than u32"))?;
    out.extend_from_slice(&len.to_le_bytes());
    Ok(())
}

fn check_cap(len: usize, what: &str) -> Result<(), String> {
    if len > MAX_REPLAY_BYTES {
        return Err(format!(
            "{LFI_GPU_REPLAY}: a {len}-byte {what} exceeds the cap of {MAX_REPLAY_BYTES}"
        ));
    }
    Ok(())
}

/// Frame one batch body as a request.
pub fn encode_request(body: &[u8]) -> Result<Vec<u8>, String> {
    check_cap(body.len(), "request body")?;
    let mut out = Vec::with_capacity(REQUEST_HEADER_BYTES + body.len());
    out.push(REPLAY_VERSION);
    push_u32(&mut out, body.len())?;
    out.extend_from_slice(body);
    Ok(out)
}

/// Frame one result as a response.
pub fn encode_response(status: i64, out: &[u8]) -> Result<Vec<u8>, String> {
    check_cap(out.len(), "response body")?;
    let mut frame = Vec::with_capacity(RESPONSE_HEADER_BYTES + out.len());
    frame.push(REPLAY_VERSION);
    frame.extend_from_slice(&status.to_le_bytes());
    push_u32(&mut frame, out.len())?;
    frame.extend_from_slice(out);
    Ok(frame)
}

/// Parse a request frame's body, borrowed from `frame`.
pub fn decode_request(frame: &[u8]) -> Result<&[u8], String> {
    if frame.len() < REQUEST_HEADER_BYTES {
        return Err(format!(
            "{LFI_GPU_REPLAY}: a {}-byte frame is shorter than the {REQUEST_HEADER_BYTES}-byte header",
            frame.len()
        ));
    }
    if frame[0] != REPLAY_VERSION {
        return Err(format!(
            "{LFI_GPU_REPLAY}: frame version {} is not {REPLAY_VERSION}",
            frame[0]
        ));
    }
    let len = u32::from_le_bytes(frame[1..5].try_into().unwrap()) as usize;
    check_cap(len, "request body")?;
    let body = frame
        .get(REQUEST_HEADER_BYTES..REQUEST_HEADER_BYTES + len)
        .ok_or_else(|| {
            format!(
                "{LFI_GPU_REPLAY}: a declared length of {len} byte(s) runs past the remaining {}",
                frame.len() - REQUEST_HEADER_BYTES
            )
        })?;
    if frame.len() != REQUEST_HEADER_BYTES + len {
        return Err(format!(
            "{LFI_GPU_REPLAY}: {} trailing byte(s) after the request body",
            frame.len() - REQUEST_HEADER_BYTES - len
        ));
    }
    Ok(body)
}

/// Parse a response frame into its status and output bytes.
pub fn decode_response(frame: &[u8]) -> Result<(i64, &[u8]), String> {
    if frame.len() < RESPONSE_HEADER_BYTES {
        return Err(format!(
            "{LFI_GPU_REPLAY}: a {}-byte frame is shorter than the {RESPONSE_HEADER_BYTES}-byte header",
            frame.len()
        ));
    }
    if frame[0] != REPLAY_VERSION {
        return Err(format!(
            "{LFI_GPU_REPLAY}: frame version {} is not {REPLAY_VERSION}",
            frame[0]
        ));
    }
    let status = i64::from_le_bytes(frame[1..9].try_into().unwrap());
    let len = u32::from_le_bytes(frame[9..13].try_into().unwrap()) as usize;
    check_cap(len, "response body")?;
    let out = frame
        .get(RESPONSE_HEADER_BYTES..RESPONSE_HEADER_BYTES + len)
        .ok_or_else(|| {
            format!(
                "{LFI_GPU_REPLAY}: a declared length of {len} byte(s) runs past the remaining {}",
                frame.len() - RESPONSE_HEADER_BYTES
            )
        })?;
    if frame.len() != RESPONSE_HEADER_BYTES + len {
        return Err(format!(
            "{LFI_GPU_REPLAY}: {} trailing byte(s) after the response body",
            frame.len() - RESPONSE_HEADER_BYTES - len
        ));
    }
    Ok((status, out))
}

/// Read one request body. `Ok(None)` is a clean end of stream: the peer closed
/// the pipe with no frame in flight.
pub fn read_request<R: Read>(input: &mut R) -> Result<Option<Vec<u8>>, String> {
    let mut header = [0u8; REQUEST_HEADER_BYTES];
    let mut filled = 0;
    while filled < header.len() {
        match input.read(&mut header[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => {
                return Err(format!(
                    "{LFI_GPU_REPLAY}: the stream ended {filled} byte(s) into a request header"
                ))
            }
            Ok(n) => filled += n,
            Err(e) => return Err(format!("{LFI_GPU_REPLAY}: request read failed: {e}")),
        }
    }
    let frame = read_request_body(input, &header)?;
    Ok(Some(frame))
}

fn read_request_body<R: Read>(
    input: &mut R,
    header: &[u8; REQUEST_HEADER_BYTES],
) -> Result<Vec<u8>, String> {
    if header[0] != REPLAY_VERSION {
        return Err(format!(
            "{LFI_GPU_REPLAY}: frame version {} is not {REPLAY_VERSION}",
            header[0]
        ));
    }
    let len = u32::from_le_bytes(header[1..5].try_into().unwrap()) as usize;
    check_cap(len, "request body")?;
    let mut body = vec![0u8; len];
    input
        .read_exact(&mut body)
        .map_err(|e| format!("{LFI_GPU_REPLAY}: request body read failed: {e}"))?;
    Ok(body)
}

/// Read one response. `Ok(None)` is a clean end of stream.
pub fn read_response<R: Read>(input: &mut R) -> Result<Option<(i64, Vec<u8>)>, String> {
    let mut header = [0u8; RESPONSE_HEADER_BYTES];
    let mut filled = 0;
    while filled < header.len() {
        match input.read(&mut header[filled..]) {
            Ok(0) if filled == 0 => return Ok(None),
            Ok(0) => {
                return Err(format!(
                    "{LFI_GPU_REPLAY}: the stream ended {filled} byte(s) into a response header"
                ))
            }
            Ok(n) => filled += n,
            Err(e) => return Err(format!("{LFI_GPU_REPLAY}: response read failed: {e}")),
        }
    }
    if header[0] != REPLAY_VERSION {
        return Err(format!(
            "{LFI_GPU_REPLAY}: frame version {} is not {REPLAY_VERSION}",
            header[0]
        ));
    }
    let status = i64::from_le_bytes(header[1..9].try_into().unwrap());
    let len = u32::from_le_bytes(header[9..13].try_into().unwrap()) as usize;
    check_cap(len, "response body")?;
    let mut out = vec![0u8; len];
    input
        .read_exact(&mut out)
        .map_err(|e| format!("{LFI_GPU_REPLAY}: response body read failed: {e}"))?;
    Ok(Some((status, out)))
}

/// The workgroups a batch of `n` elements needs: `ceil(n / 64)`.
pub fn expected_workgroups(n: usize) -> u32 {
    (n as u64).div_ceil(WORKGROUP_SIZE as u64) as u32
}

/// The body a worker admits to executing: the artifact it names (which the
/// worker must hold) and the input words, with the shape re-derived from those
/// words rather than trusted from the body.
fn admitted_words<'a>(
    artifacts: &'a Artifacts,
    body: &[u8],
) -> Result<(&'a KernelBundle, Vec<Vec<u32>>), i64> {
    let batch = GpuBatch::decode(body).map_err(|_| INVALID_ARGUMENT)?;
    let bundle = artifacts.bundle(&batch.ir_sha256).ok_or(BUNDLE_REFUSED)?;
    if batch.inputs.len() > MAX_BATCH_BUFFERS {
        return Err(INVALID_ARGUMENT);
    }
    let words = batch.words().map_err(|_| INVALID_ARGUMENT)?;
    if words.len() != bundle.input_arity as usize {
        return Err(INVALID_ARGUMENT);
    }
    let n = words.first().map(|input| input.len()).unwrap_or(0);
    if batch.workgroups != expected_workgroups(n) {
        return Err(INVALID_ARGUMENT);
    }
    Ok((bundle, words))
}

/// What executes a batch inside the worker.
#[derive(Default)]
pub enum Executor {
    /// The bounded reference evaluator: the CPU path, available in every build.
    #[default]
    Reference,
    /// A `wgpu` dispatch through [`crate::run::run`].
    #[cfg(feature = "device")]
    Device(DeviceExecutor),
}

/// The device path's settings and the adapter evidence it produced.
#[cfg(feature = "device")]
#[derive(Default)]
pub struct DeviceExecutor {
    /// The adapter the operator named, or wgpu's default choice.
    pub selection: crate::device::Selection,
    /// Whether a non-physical adapter is refused. Off by default so a software
    /// adapter can stand in; the evidence says which one ran.
    pub require_hardware: bool,
    /// What was actually selected, filled in when the worker starts.
    pub adapter: Option<crate::device::AdapterEvidence>,
    /// The device, queue and pipeline this worker opens at startup and holds
    /// for its lifetime (L12 C.3). A frame pays only its own buffers,
    /// submission and readback; a worker without one has no device to hand a
    /// batch to.
    runner: Option<crate::run::DeviceRunner>,
    /// Frames this executor has answered, and the count after which it trips a
    /// device loss. `None` never trips one; this is the C.3 reset measurement,
    /// not a deployment setting.
    served: u64,
    trip_after: Option<u64>,
}

#[cfg(feature = "device")]
impl DeviceExecutor {
    /// The device path's settings: the adapter to select, and whether a
    /// non-physical one is refused. The device itself is opened by
    /// [`Worker::device`].
    pub fn new(selection: crate::device::Selection, require_hardware: bool) -> DeviceExecutor {
        DeviceExecutor {
            selection,
            require_hardware,
            adapter: None,
            runner: None,
            served: 0,
            trip_after: None,
        }
    }

    /// Trip a device loss after `frames` answered frames (L12 C.3). The next
    /// frame is answered `DEVICE_LOST` and the worker retires, which is how the
    /// reset path is measured on a real adapter: the loss is a driver event
    /// (`destroy` fires the device-lost callback), not a fabricated status.
    pub fn trip_loss_after(&mut self, frames: u64) {
        self.trip_after = Some(frames.max(1));
    }
}

impl Executor {
    /// The name an operator's report and a test can read.
    pub fn name(&self) -> &'static str {
        match self {
            Executor::Reference => "reference",
            #[cfg(feature = "device")]
            Executor::Device(_) => "device",
        }
    }

    fn run(
        &mut self,
        bundle: &KernelBundle,
        wgsl: &str,
        inputs: &[Vec<u32>],
    ) -> Result<Vec<u32>, i64> {
        match self {
            Executor::Reference => {
                // The reference path never reads shader text; only a device does.
                let _ = wgsl;
                let mut evaluator = Evaluator::new(&bundle.kernel_ir, Limits::default())
                    .map_err(|_| INVALID_ARGUMENT)?;
                evaluator.run(inputs).map_err(|_| INVALID_ARGUMENT)
            }
            #[cfg(feature = "device")]
            Executor::Device(device) => {
                // The device and pipeline were opened when the worker started;
                // a frame only dispatches on them. Without one there is no
                // device to run on, which is the same answer a lost device gets.
                let Some(runner) = device.runner.as_ref() else {
                    return Err(DEVICE_LOST);
                };
                let _ = wgsl;
                if let Some(after) = device.trip_after {
                    if device.served >= after {
                        runner.trip_loss();
                        device.trip_after = None;
                        return Err(DEVICE_LOST);
                    }
                }
                device.served += 1;
                match runner.execute(bundle, inputs) {
                    Ok(output) => Ok(output),
                    // No adapter, a lost device or a dispatch that never
                    // completed: the device is gone, and the worker stops after
                    // reporting it so the same device cannot run another batch.
                    Err(crate::run::RunFailure::Unavailable(_)) => Err(DEVICE_LOST),
                    Err(crate::run::RunFailure::Refused(message)) if is_device_loss(&message) => {
                        Err(DEVICE_LOST)
                    }
                    Err(crate::run::RunFailure::Refused(_)) => Err(INVALID_ARGUMENT),
                }
            }
        }
    }
}

/// Whether a device-path refusal means the device is gone rather than the batch
/// being wrong. `run` reports a lost device through its lost callback and a
/// dispatch that never finished through the poll/callback timeouts; both retire
/// the device, while a shader or buffer refusal does not.
#[cfg(feature = "device")]
fn is_device_loss(message: &str) -> bool {
    message.starts_with("device lost")
        || message.contains("timed out")
        || message.contains("did not arrive")
}

/// A worker: the artifacts it validated, the shader text its device path needs,
/// and the executor it was started with. `serve` is its loop and `execute` is
/// one frame of it.
pub struct Worker {
    artifacts: Artifacts,
    wgsl: String,
    executor: Executor,
}

impl Worker {
    /// A worker that evaluates in this process.
    pub fn reference(artifacts: Artifacts, wgsl: impl Into<String>) -> Worker {
        Worker {
            artifacts,
            wgsl: wgsl.into(),
            executor: Executor::Reference,
        }
    }

    /// A worker that dispatches on a device. The adapter is selected now, so a
    /// worker started on a host with no adapter fails at startup rather than
    /// answering every frame with the same refusal.
    #[cfg(feature = "device")]
    pub fn device(
        artifacts: Artifacts,
        wgsl: impl Into<String>,
        mut executor: DeviceExecutor,
    ) -> Result<Worker, String> {
        let wgsl = wgsl.into();
        let (adapter, evidence) = match crate::device::request(&executor.selection) {
            Ok(pair) => pair,
            Err(crate::device::ProbeError::NotPhysical(evidence)) => {
                return Err(format!(
                    "adapter {} is {}, not a physical GPU",
                    evidence.name, evidence.device_type
                ))
            }
            Err(crate::device::ProbeError::Unavailable(message)) => {
                return Err(format!("no GPU adapter: {message}"))
            }
            Err(crate::device::ProbeError::Failed(message)) => {
                return Err(format!("adapter selection failed: {message}"))
            }
        };
        if executor.require_hardware && !evidence.physical {
            return Err(format!(
                "adapter {} is {}, not a physical GPU",
                evidence.name, evidence.device_type
            ));
        }
        // The device and pipeline are this worker's for its lifetime, so a
        // frame pays only its own dispatch (L12 C.3).
        let runner = crate::run::DeviceRunner::on_adapter(adapter, evidence.clone(), &wgsl)
            .map_err(|failure| match failure {
                crate::run::RunFailure::Unavailable(message) => {
                    format!("no GPU adapter: {message}")
                }
                crate::run::RunFailure::Refused(message) => {
                    format!("adapter selection failed: {message}")
                }
            })?;
        executor.adapter = Some(evidence);
        executor.runner = Some(runner);
        Ok(Worker {
            artifacts,
            wgsl,
            executor: Executor::Device(executor),
        })
    }

    pub fn executor_name(&self) -> &'static str {
        self.executor.name()
    }

    /// The adapter the device path selected, if this worker has one.
    #[cfg(feature = "device")]
    pub fn adapter(&self) -> Option<&crate::device::AdapterEvidence> {
        match &self.executor {
            Executor::Device(device) => device.adapter.as_ref(),
            Executor::Reference => None,
        }
    }

    /// Execute one framed body and return `(status, output bytes)`.
    ///
    /// A digest this worker does not hold is [`BUNDLE_REFUSED`], a body or a
    /// shape outside the grammar is [`INVALID_ARGUMENT`], and a completed run is
    /// [`REPLAY_DONE`] with the output words little-endian. There is no duration,
    /// no timestamp and no device query in the answer — stage C's timing
    /// suppression is a property of the frame, not of a convention.
    pub fn execute(&mut self, body: &[u8]) -> (i64, Vec<u8>) {
        let (bundle, words) = match admitted_words(&self.artifacts, body) {
            Ok(pair) => pair,
            Err(status) => return (status, Vec::new()),
        };
        match self.executor.run(bundle, &self.wgsl, &words) {
            Ok(out) => (
                REPLAY_DONE,
                out.iter().flat_map(|word| word.to_le_bytes()).collect(),
            ),
            Err(status) => (status, Vec::new()),
        }
    }

    /// Serve request frames until the peer closes the pipe. Returns how many
    /// frames were answered; a framing error ends the loop with the error,
    /// because a stream that is not framed cannot be resynchronised, and a
    /// `DEVICE_LOST` answer ends it too, so the process retires with the device
    /// it lost.
    pub fn serve<In: Read, Out: Write>(
        &mut self,
        input: &mut In,
        output: &mut Out,
    ) -> Result<u64, String> {
        let mut served = 0u64;
        while let Some(body) = read_request(input)? {
            let (status, out) = self.execute(&body);
            let frame = encode_response(status, &out)?;
            output
                .write_all(&frame)
                .and_then(|_| output.flush())
                .map_err(|e| format!("{LFI_GPU_REPLAY}: response write failed: {e}"))?;
            served += 1;
            if status == DEVICE_LOST {
                return Ok(served);
            }
        }
        Ok(served)
    }
}

/// Execute one framed body with the reference evaluator. This is
/// [`Worker::execute`] for a worker with no device, kept free because the CPU
/// path is the one every build has.
pub fn execute(artifacts: &Artifacts, body: &[u8]) -> (i64, Vec<u8>) {
    let (bundle, words) = match admitted_words(artifacts, body) {
        Ok(pair) => pair,
        Err(status) => return (status, Vec::new()),
    };
    match Executor::Reference.run(bundle, "", &words) {
        Ok(out) => (
            REPLAY_DONE,
            out.iter().flat_map(|word| word.to_le_bytes()).collect(),
        ),
        Err(status) => (status, Vec::new()),
    }
}

/// Serve request frames with the reference evaluator.
pub fn serve<In: Read, Out: Write>(
    artifacts: &Artifacts,
    input: &mut In,
    output: &mut Out,
) -> Result<u64, String> {
    let mut served = 0u64;
    while let Some(body) = read_request(input)? {
        let (status, out) = execute(artifacts, &body);
        let frame = encode_response(status, &out)?;
        output
            .write_all(&frame)
            .and_then(|_| output.flush())
            .map_err(|e| format!("{LFI_GPU_REPLAY}: response write failed: {e}"))?;
        served += 1;
    }
    Ok(served)
}

/// The host's handle on one worker process. One batch per frame, one result per
/// frame, no shared address space.
///
/// A handle either owns its worker (the default: the child is killed by
/// `teardown`) or is attached to one another host started (`connect`, the warm
/// path: ending the session closes the connection and leaves the worker — and
/// its device — running).
pub struct Replayer {
    child: Option<Child>,
    stdin: Option<Box<dyn Write + Send>>,
    stdout: Option<Box<dyn Read + Send>>,
    lost: bool,
    frames: u64,
}

impl Replayer {
    /// Start a worker. The command is the caller's: the host names the binary
    /// and the artifact paths, and nothing else travels to the worker.
    pub fn spawn(mut command: Command) -> Result<Replayer, String> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // The worker's diagnostics are the deployment's, not a result.
            .stderr(Stdio::inherit());
        let mut child = command
            .spawn()
            .map_err(|e| format!("the GPU replayer could not be started: {e}"))?;
        let stdin = child
            .stdin
            .take()
            .map(|s| Box::new(s) as Box<dyn Write + Send>);
        let stdout = child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>);
        Ok(Replayer {
            child: Some(child),
            stdin,
            stdout,
            lost: false,
            frames: 0,
        })
    }

    /// Attach to a worker that is already serving on `path` (the
    /// `gpu_replayer --serve` socket). No process is started and none is killed
    /// when this handle goes away: the worker keeps its adapter, device and
    /// pipeline, so the next session pays no startup.
    #[cfg(unix)]
    pub fn connect(path: &std::path::Path) -> Result<Replayer, String> {
        let stream = std::os::unix::net::UnixStream::connect(path)
            .map_err(|e| format!("no worker is serving on {}: {e}", path.display()))?;
        let reader = stream
            .try_clone()
            .map_err(|e| format!("the worker socket cannot be read: {e}"))?;
        Ok(Replayer {
            child: None,
            stdin: Some(Box::new(stream)),
            stdout: Some(Box::new(reader)),
            lost: false,
            frames: 0,
        })
    }

    /// Attach is unavailable without unix sockets; the warm path is a Linux
    /// measurement here, and a host that cannot attach says so instead of
    /// silently spawning a cold worker.
    #[cfg(not(unix))]
    pub fn connect(path: &std::path::Path) -> Result<Replayer, String> {
        Err(format!(
            "the warm-worker socket {} needs unix sockets",
            path.display()
        ))
    }

    /// Submit one batch body and read its result.
    ///
    /// `Ok(words)` is a completed execution. `Err(code)` is either the worker's
    /// own refusal (it answered, and is still alive — `LIMIT_REFUSED`,
    /// `BUNDLE_REFUSED`, `INVALID_ARGUMENT`) or [`DEVICE_LOST`], which also
    /// retires this handle: every later submission is refused the same way.
    pub fn submit(&mut self, body: &[u8]) -> Result<Vec<u32>, i64> {
        self.submit_within(body, SUBMIT_BUDGET)
    }

    /// Submit one batch body and read its result, waiting at most `budget`.
    ///
    /// A worker that misses the budget is retired the way a killed one is —
    /// `DEVICE_LOST` here and for every later submission — because a dispatch
    /// that has not answered by the deadline is a hung device, and handing it a
    /// second batch is the bug the process split exists to prevent. The read
    /// runs on a helper thread so a wedged worker cannot park the host; the
    /// thread ends when `teardown` kills the worker and its pipe closes.
    pub fn submit_within(&mut self, body: &[u8], budget: Duration) -> Result<Vec<u32>, i64> {
        if self.is_lost() {
            return Err(DEVICE_LOST);
        }
        let frame = encode_request(body).map_err(|_| INVALID_ARGUMENT)?;
        let written = match self.stdin.as_mut() {
            Some(stdin) => stdin.write_all(&frame).and_then(|_| stdin.flush()).is_ok(),
            None => false,
        };
        if !written {
            self.lost = true;
            return Err(DEVICE_LOST);
        }
        let mut stdout = match self.stdout.take() {
            Some(stdout) => stdout,
            None => {
                self.lost = true;
                return Err(DEVICE_LOST);
            }
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let reply = read_response(&mut stdout);
            let _ = sender.send((reply, stdout));
        });
        let (reply, stdout) = match receiver.recv_timeout(budget) {
            Ok(pair) => pair,
            Err(_) => {
                self.lost = true;
                if let Some(child) = self.child.as_mut() {
                    let _ = child.kill();
                }
                return Err(DEVICE_LOST);
            }
        };
        self.stdout = Some(stdout);
        match reply {
            Ok(Some((REPLAY_DONE, out))) => {
                if out.len() % 4 != 0 {
                    // A result that is not whole words is a protocol breach, not
                    // a value the caller may read.
                    self.lost = true;
                    return Err(DEVICE_LOST);
                }
                let (words, _) = out.as_chunks::<4>();
                self.frames += 1;
                Ok(words.iter().map(|word| u32::from_le_bytes(*word)).collect())
            }
            Ok(Some((code, _))) => Err(code),
            Ok(None) | Err(_) => {
                self.lost = true;
                Err(DEVICE_LOST)
            }
        }
    }

    /// Whether the worker is gone: it was retired here, or it exited on its own
    /// (a driver abort, a kill). Read-only on a live worker.
    pub fn is_lost(&mut self) -> bool {
        if !self.lost {
            if let Some(child) = self.child.as_mut() {
                if let Ok(Some(_)) = child.try_wait() {
                    self.lost = true;
                }
            }
        }
        self.lost
    }

    /// How many frames this worker answered.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// The worker's pid, when this handle started it. `None` says the worker is
    /// another host's (`connect`), which is what a warm session holds.
    pub fn id(&self) -> Option<u32> {
        self.child.as_ref().map(|child| child.id())
    }

    /// Whether this handle owns the worker process it talks to.
    pub fn owns_worker(&self) -> bool {
        self.child.is_some()
    }

    /// Retire the worker: end its process, wait for it, and keep the device lost
    /// for this handle. Returns 0 the way `coordinator::teardown` does.
    pub fn teardown(&mut self) -> i64 {
        self.stdin = None;
        self.stdout = None;
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.lost = true;
        0
    }
}

impl Drop for Replayer {
    fn drop(&mut self) {
        // A handle that goes away must not leave a process behind; `teardown`
        // is for a caller that wants the return code.
        self.teardown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_and_a_response_round_trip() {
        let body = vec![7u8; 32];
        let frame = encode_request(&body).unwrap();
        assert_eq!(decode_request(&frame).unwrap(), body);

        let frame = encode_response(REPLAY_DONE, &[1, 2, 3, 4]).unwrap();
        let (status, out) = decode_response(&frame).unwrap();
        assert_eq!(status, REPLAY_DONE);
        assert_eq!(out, [1, 2, 3, 4]);
    }

    #[test]
    fn a_frame_outside_the_grammar_is_refused_before_it_is_read() {
        let body = vec![0u8; 8];
        let mut frame = encode_request(&body).unwrap();

        // Another version.
        frame[0] = REPLAY_VERSION + 1;
        assert!(decode_request(&frame).unwrap_err().contains("version"));
        frame[0] = REPLAY_VERSION;

        // A declared length past the frame.
        frame[1..5].copy_from_slice(&64u32.to_le_bytes());
        assert!(decode_request(&frame)
            .unwrap_err()
            .contains("runs past the remaining"));

        // A declared length past the cap is refused as a size, before any bound
        // arithmetic on the remaining bytes.
        frame[1..5].copy_from_slice(&(MAX_REPLAY_BYTES as u32 + 1).to_le_bytes());
        assert!(decode_request(&frame)
            .unwrap_err()
            .contains("exceeds the cap"));

        // A trailing byte.
        let mut frame = encode_request(&body).unwrap();
        frame.push(0);
        assert!(decode_request(&frame).unwrap_err().contains("trailing"));
    }

    #[cfg(feature = "service")]
    #[test]
    fn the_replayers_device_lost_matches_the_service() {
        // A refusal status is the service's vocabulary; "done" is this
        // grammar's own zero, which is why only the loss code is held equal.
        assert_eq!(DEVICE_LOST, crate::service::DEVICE_LOST);
        assert_eq!(REPLAY_DONE, 0);
    }
}
