//! L11 tier 2: the fixed-step tick contract for a module that needs a loop.
//!
//! The plan (`plan_lfi.md` §L11) describes tier 2 as `ipc = "ring"` plus
//! `tick_begin`/`tick_end`, a fixed step of 60 or 120 Hz, and a frame budget per
//! tick, where **a tick that overruns is killed and the instance is retired, not
//! the host**. This file is that contract, and nothing else: it owns no thread
//! and no clock. The caller passes `now`, so a test can drive a minute of ticks
//! without sleeping, and the daemon that owns the loop decides what to do when
//! the driver says the instance is retired.
//!
//! What a tick may return is a list of [`Message`]s — the same pointer-free TLV
//! either IPC mode carries (`crate::ipc`). A tick cannot return a closure, a
//! pointer or a handle to host state, which is the property the tier is for: the
//! host applies the commands under its own policy, after the module has stopped
//! running for this frame.
//!
//! Refusals, all before anything is executed:
//!
//! * `LFI-7204` — a rate the plan does not name, or a frame budget that does not
//!   fit inside one step, is refused when the driver is built.
//! * `LFI-7201` — `end` for a tick that is not the one open (or `begin` while
//!   one is still open) is out of order; the module is confused about its own
//!   frames.
//! * `LFI-7202` — the frame took longer than its budget: the instance is
//!   retired and the tick's commands are discarded, never applied late.
//! * `LFI-7203` — a retired instance may not begin another tick. Retirement is
//!   final for the driver, which is what "killed" means here.

use std::time::{Duration, Instant};

use crate::ipc::Message;

/// The driver was asked to end a tick that is not the open one, or to begin one
/// while another is still open.
pub const LFI_TICK_ORDER: &str = "LFI-7201";
/// The frame overran its budget; the instance is retired.
pub const LFI_TICK_BUDGET: &str = "LFI-7202";
/// The instance was retired and cannot begin another tick.
pub const LFI_TICK_RETIRED: &str = "LFI-7203";
/// The rate or the frame budget the deployment asked for is refused.
pub const LFI_TICK_RATE: &str = "LFI-7204";

/// The rates the plan names. A deployment that wants another rate changes the
/// plan first, so a device measurement cannot be taken at a rate nothing
/// describes.
pub const NAMED_HZ: [u32; 2] = [60, 120];

/// The default frame budget: half a 120 Hz step, which leaves the other half of
/// the step for the host to apply the commands.
pub const DEFAULT_FRAME_BUDGET: Duration = Duration::from_micros(4_166);

/// One frame the module owes the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tick {
    /// Monotonic within a driver, starting at 1.
    pub id: u64,
    /// When `begin` was called.
    pub started: Instant,
    /// When this tick was due, which is where the fixed step comes from and not
    /// from when the caller got round to it.
    pub due: Instant,
}

/// The fixed-step driver for one instance.
#[derive(Debug)]
pub struct TickDriver {
    hz: u32,
    step: Duration,
    frame_budget: Duration,
    next_due: Instant,
    open: Option<Tick>,
    ticks: u64,
    late: u64,
    overruns: u64,
    retired: Option<String>,
}

impl TickDriver {
    /// Build a driver at `hz`, calling the first tick due at `start`.
    ///
    /// `frame_budget` is the most one tick may take; it must fit inside the
    /// step, because a budget larger than the step says the module may run past
    /// the frame it is being charged to and there would be nothing to measure.
    pub fn new(hz: u32, frame_budget: Duration, start: Instant) -> Result<Self, String> {
        if !NAMED_HZ.contains(&hz) {
            return Err(format!(
                "{LFI_TICK_RATE}: {hz} Hz is not a named rate ({NAMED_HZ:?})"
            ));
        }
        if frame_budget.is_zero() {
            return Err(format!("{LFI_TICK_RATE}: a zero frame budget is not a budget"));
        }
        // Whole nanoseconds, so two drivers built at the same rate agree bit for
        // bit: a 60 Hz step is 16_666_666 ns and loses 40 ns per second to the
        // truncation, which is 2.4 ms a minute and is quoted, not hidden.
        let step = Duration::from_nanos(1_000_000_000 / hz as u64);
        if frame_budget >= step {
            return Err(format!(
                "{LFI_TICK_RATE}: a {} µs frame budget does not fit in a {} µs step",
                frame_budget.as_micros(),
                step.as_micros()
            ));
        }
        Ok(Self {
            hz,
            step,
            frame_budget,
            next_due: start,
            open: None,
            ticks: 0,
            late: 0,
            overruns: 0,
            retired: None,
        })
    }

    pub fn hz(&self) -> u32 {
        self.hz
    }

    /// One step, as `1/hz` seconds truncated to nanoseconds.
    pub fn step(&self) -> Duration {
        self.step
    }

    pub fn frame_budget(&self) -> Duration {
        self.frame_budget
    }

    /// Ticks that ended inside their budget.
    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    /// Ticks that began only after the step they were due at had already
    /// elapsed — a whole frame missed, which is what "descheduled" means here.
    /// A wakeup a few µs after the due instant is still inside its own step and
    /// is not counted, so a paced loop does not report every frame as late.
    pub fn late(&self) -> u64 {
        self.late
    }

    pub fn overruns(&self) -> u64 {
        self.overruns
    }

    pub fn is_retired(&self) -> bool {
        self.retired.is_some()
    }

    /// Why the instance was retired, if it was.
    pub fn retirement(&self) -> Option<&str> {
        self.retired.as_deref()
    }

    /// The instant the next tick is due at, so a loop can sleep until it
    /// instead of busy-waiting on its own copy of the schedule.
    pub fn due(&self) -> Instant {
        self.next_due
    }

    /// Begin the tick due at or after `now`.
    ///
    /// A caller that is late is counted in [`Self::late`] rather than refused:
    /// a host that was descheduled for a frame should skip forward, not lose
    /// the instance. The step the tick is charged to is still the one it was
    /// due at, so a burst of late ticks cannot make the module's per-frame
    /// budget grow.
    pub fn begin(&mut self, now: Instant) -> Result<Tick, String> {
        if let Some(reason) = &self.retired {
            return Err(format!(
                "{LFI_TICK_RETIRED}: the instance is retired: {reason}"
            ));
        }
        if let Some(open) = self.open {
            return Err(format!(
                "{LFI_TICK_ORDER}: tick {} is still open, so tick {} cannot begin",
                open.id,
                self.ticks + 1
            ));
        }
        // `now > next_due` alone would count every real wakeup: a loop that
        // sleeps until its due instant wakes a few µs after it on any OS. A
        // missed *frame* is a begin that arrived once the step it was due in
        // had already passed, and that is the number a device run reads.
        if now >= self.next_due + self.step {
            self.late += 1;
        }
        let tick = Tick {
            id: self.ticks + 1,
            started: now,
            due: self.next_due,
        };
        self.next_due += self.step;
        self.open = Some(tick);
        Ok(tick)
    }

    /// End `tick`, keeping its commands only if it stayed inside its budget.
    ///
    /// An overrun is the one failure that ends the instance: the commands are
    /// dropped, the driver refuses every later `begin`, and the caller retires
    /// the sandbox it drives.
    pub fn end(
        &mut self,
        tick: Tick,
        commands: Vec<Message>,
        now: Instant,
    ) -> Result<Vec<Message>, String> {
        let open = self.open.ok_or_else(|| {
            format!(
                "{LFI_TICK_ORDER}: tick {} ended with no tick open",
                tick.id
            )
        })?;
        if open.id != tick.id {
            return Err(format!(
                "{LFI_TICK_ORDER}: tick {} ended while tick {} is open",
                tick.id, open.id
            ));
        }
        let spent = now.saturating_duration_since(tick.started);
        if spent > self.frame_budget {
            self.open = None;
            self.overruns += 1;
            let reason = format!(
                "tick {} took {} µs of a {} µs frame budget",
                tick.id,
                spent.as_micros(),
                self.frame_budget.as_micros()
            );
            self.retired = Some(reason.clone());
            return Err(format!("{LFI_TICK_BUDGET}: {reason}"));
        }
        self.open = None;
        self.ticks += 1;
        Ok(commands)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::Wire;

    fn driver() -> TickDriver {
        TickDriver::new(60, Duration::from_millis(8), Instant::now()).expect("60 Hz driver")
    }

    #[test]
    fn a_named_rate_is_required() {
        let start = Instant::now();
        for hz in [0u32, 1, 59, 144, 1000] {
            let error = TickDriver::new(hz, Duration::from_millis(1), start).unwrap_err();
            assert!(error.starts_with(LFI_TICK_RATE), "{error}");
        }
        let error = TickDriver::new(60, Duration::from_millis(17), start).unwrap_err();
        assert!(error.starts_with(LFI_TICK_RATE), "{error}");
    }

    #[test]
    fn the_step_is_fixed() {
        let start = Instant::now();
        let mut driver = TickDriver::new(120, Duration::from_millis(4), start).unwrap();
        let step = driver.step();
        let mut due = start;
        for id in 1..=120u64 {
            let tick = driver.begin(start + step * (id as u32 - 1)).unwrap();
            assert_eq!(tick.due, due, "tick {id}");
            due += step;
            driver
                .end(tick, Vec::new(), tick.started)
                .expect("inside budget");
        }
        assert_eq!(driver.ticks(), 120);
        assert_eq!(driver.late(), 0);
        // The step is fixed: 120 ticks advance the due time by exactly 120
        // steps on any machine, which is what a device run would compare
        // against its measured idle CPU and wakeups.
        assert_eq!(driver.next_due, start + step * 120);
        assert_eq!(step, Duration::from_nanos(8_333_333));
    }

    #[test]
    fn an_overrun_retires_the_instance_and_drops_its_commands() {
        let mut driver = driver();
        let tick = driver.begin(driver.next_due).unwrap();
        let mut commands = Vec::new();
        commands.push(Message::new(vec![(1, Wire::Text("late".into()))]));
        let error = driver
            .end(tick, commands, tick.started + Duration::from_millis(9))
            .unwrap_err();
        assert!(error.starts_with(LFI_TICK_BUDGET), "{error}");
        assert!(error.contains("tick 1 took 9000 µs of a 8000 µs frame budget"));
        assert!(driver.is_retired());
        assert_eq!(driver.overruns(), 1);

        let refused = driver.begin(tick.started + Duration::from_millis(10)).unwrap_err();
        assert!(refused.starts_with(LFI_TICK_RETIRED), "{refused}");
        assert_eq!(driver.ticks(), 0);
    }

    #[test]
    fn a_tick_ends_only_once_and_in_order() {
        let mut driver = driver();
        let first = driver.begin(driver.next_due).unwrap();
        let refused = driver.begin(driver.next_due).unwrap_err();
        assert!(refused.starts_with(LFI_TICK_ORDER), "{refused}");

        let second = Tick {
            id: 2,
            ..first
        };
        let refused = driver.end(second, Vec::new(), first.started).unwrap_err();
        assert!(refused.starts_with(LFI_TICK_ORDER), "{refused}");

        driver.end(first, Vec::new(), first.started).unwrap();
        let refused = driver.end(first, Vec::new(), first.started).unwrap_err();
        assert!(refused.starts_with(LFI_TICK_ORDER), "{refused}");
    }

    #[test]
    fn a_late_begin_is_counted_and_the_due_time_does_not_drift() {
        let mut driver = driver();
        let start = driver.next_due;
        for id in 1..=3u32 {
            // Every begin arrives a whole step late.
            let tick = driver.begin(start + driver.step() * id).unwrap();
            assert_eq!(tick.due, start + driver.step() * (id - 1));
            driver.end(tick, Vec::new(), tick.started).unwrap();
        }
        assert_eq!(driver.late(), 3, "all three arrived after their due time");
        assert_eq!(driver.ticks(), 3);
        // A late tick is charged to the step it was due at, so the next due
        // time is still one step after the last one, not one after `now`.
        assert_eq!(driver.next_due, start + driver.step() * 3);
    }

    #[test]
    fn a_tick_carries_messages_not_closures() {
        let mut driver = driver();
        let tick = driver.begin(driver.next_due).unwrap();
        let command = Message::new(vec![(7, Wire::Int(60)), (8, Wire::Bytes(vec![1, 2, 3]))]);
        let out = driver
            .end(tick, vec![command.clone()], tick.started)
            .expect("inside budget");
        assert_eq!(out, vec![command]);
        // The commands are the wire format of both IPC modes, so they survive
        // the framing the host reads them through.
        let framed = out[0].encode().unwrap();
        assert_eq!(Message::decode(&framed).unwrap(), out[0]);
    }
}
