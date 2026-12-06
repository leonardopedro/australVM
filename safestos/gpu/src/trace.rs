//! L12 stage C.2: a trace of admitted batches, replayed through the worker.
//!
//! A trace is what the host *decided*, in order: every admitted batch written as
//! the same request frame the replayer takes (`replayer::encode_request` over
//! `GpuBatch::encode`). Nothing else is recorded — no pointer, no module
//! identity, no duration — so a trace is canonical by construction and carries
//! only the digest, the words and the dispatch shape the host accepted.
//!
//! Because the frame is the replayer's own, replay is not a second grammar: a
//! trace file can be handed frame by frame to a worker exactly as the pipe
//! hands one, and a device result can be compared with the reference evaluation
//! of the same frames. Refusals:
//!
//! - `LFI-7150`/`LFI-7156` — the bytes are not a trace frame: a truncated header
//!   or body, another version, a length past the 64 KiB cap, or trailing bytes.
//! - `LFI-7151` — the frame names an artifact the replaying host did not
//!   validate. That refusal belongs to the replayer, which answers
//!   `BUNDLE_REFUSED` rather than launching anything; the caller that knows its
//!   own digest can also refuse before the frame is sent.
//!
//! A trace records admitted batches, so replaying it does not re-admit: it
//! cannot widen a budget retroactively, and it cannot admit a batch the host
//! refused (a refusal was never written).

use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Write};
use std::path::Path;

use crate::batch::GpuBatch;
use crate::replayer::{encode_request, read_request, LFI_GPU_REPLAY};

/// Appends admitted batches to a trace file, one request frame each.
pub struct TraceWriter {
    file: BufWriter<File>,
    frames: u64,
}

impl TraceWriter {
    /// Create or truncate a trace.
    pub fn create(path: &Path) -> Result<TraceWriter, String> {
        let file = File::create(path)
            .map_err(|e| format!("cannot create trace {}: {e}", path.display()))?;
        Ok(TraceWriter {
            file: BufWriter::new(file),
            frames: 0,
        })
    }

    /// Append one batch body, framed exactly as it would be sent to a worker.
    pub fn append_body(&mut self, body: &[u8]) -> Result<(), String> {
        let frame = encode_request(body)?;
        self.file
            .write_all(&frame)
            .map_err(|e| format!("{LFI_GPU_REPLAY}: trace write failed: {e}"))?;
        self.frames += 1;
        Ok(())
    }

    /// Append an admitted batch: the decision the host made, not the module's
    /// original bytes.
    pub fn append(&mut self, batch: &crate::batch::AdmittedBatch) -> Result<(), String> {
        let wire = batch.wire_batch()?;
        self.append_body(&wire.encode()?)
    }

    /// Flush and return how many frames were written.
    pub fn finish(mut self) -> Result<u64, String> {
        self.file
            .flush()
            .map_err(|e| format!("{LFI_GPU_REPLAY}: trace flush failed: {e}"))?;
        Ok(self.frames)
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }
}

/// Reads a trace back, one frame at a time.
pub struct TraceReader {
    file: BufReader<File>,
    frames: u64,
}

impl TraceReader {
    pub fn open(path: &Path) -> Result<TraceReader, String> {
        let file =
            File::open(path).map_err(|e| format!("cannot open trace {}: {e}", path.display()))?;
        Ok(TraceReader {
            file: BufReader::new(file),
            frames: 0,
        })
    }

    /// The next frame's batch, or `None` at the end of the trace.
    pub fn next_frame(&mut self) -> Result<Option<GpuBatch>, String> {
        let Some(body) = read_request(&mut self.file)? else {
            return Ok(None);
        };
        self.frames += 1;
        let batch = GpuBatch::decode(&body)
            .map_err(|e| format!("{LFI_GPU_REPLAY}: trace frame {}: {e}", self.frames))?;
        Ok(Some(batch))
    }

    /// Frames read so far.
    pub fn frames(&self) -> u64 {
        self.frames
    }
}

/// Read every frame of a trace, bounded by the cap, for a caller that wants the
/// whole record before it replays any of it.
pub fn read_all(path: &Path) -> Result<Vec<GpuBatch>, String> {
    let mut reader = TraceReader::open(path)?;
    let mut frames = Vec::new();
    while let Some(batch) = reader.next_frame()? {
        frames.push(batch);
    }
    Ok(frames)
}

/// Reopen an existing trace and append to it instead of truncating it.
pub fn append_to(path: &Path) -> Result<TraceWriter, String> {
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| format!("cannot append to trace {}: {e}", path.display()))?;
    Ok(TraceWriter {
        file: BufWriter::new(file),
        frames: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(n: usize) -> Vec<u8> {
        let batch = GpuBatch {
            schema: crate::schema::SCHEMA.to_string(),
            ir_sha256: "a".repeat(64),
            inputs: vec![(0..n).flat_map(|i| (i as u32).to_le_bytes()).collect()],
            workgroups: 1,
        };
        batch.encode().unwrap()
    }

    #[test]
    fn a_trace_round_trips_its_frames_in_order() {
        let dir = std::env::temp_dir().join(format!("avm-gpu-trace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.frames");
        let mut writer = TraceWriter::create(&path).unwrap();
        writer.append_body(&frame(2)).unwrap();
        writer.append_body(&frame(3)).unwrap();
        assert_eq!(writer.finish().unwrap(), 2);

        let frames = read_all(&path).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].inputs[0].len(), 8);
        assert_eq!(frames[1].inputs[0].len(), 12);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_truncated_trace_is_refused_at_the_frame_it_ends_in() {
        let dir = std::env::temp_dir().join(format!("avm-gpu-trace-trunc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.frames");
        let mut writer = TraceWriter::create(&path).unwrap();
        writer.append_body(&frame(2)).unwrap();
        writer.finish().unwrap();

        let mut bytes = std::fs::read(&path).unwrap();
        bytes.pop();
        std::fs::write(&path, &bytes).unwrap();
        let error = read_all(&path).unwrap_err();
        assert!(error.starts_with(LFI_GPU_REPLAY), "{error}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn appending_keeps_the_frames_already_recorded() {
        let dir = std::env::temp_dir().join(format!("avm-gpu-trace-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.frames");
        TraceWriter::create(&path)
            .unwrap()
            .append_body(&frame(2))
            .unwrap();
        let mut writer = append_to(&path).unwrap();
        writer.append_body(&frame(4)).unwrap();
        writer.finish().unwrap();
        assert_eq!(read_all(&path).unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
