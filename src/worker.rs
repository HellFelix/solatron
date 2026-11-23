//! I/O worker thread: owns the transport, serialises all bus traffic,
//! serial-polls the 1260 and turns its output into events.

use crate::protocol::command::Command;
use crate::protocol::fra1260::{self, IoChange, readings, status};
use crate::protocol::readings::Reading;
use crate::transport::{Transport, TransportError};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Longest single read, so a set break flag is seen while waiting for a reply.
const READ_SLICE: Duration = Duration::from_millis(100);
/// Probe replies end on EOI or this timeout, since the terminator is unknown.
const PROBE_TIMEOUT: Duration = Duration::from_millis(300);
const DRAIN_MAX: usize = 32;

pub enum Request {
    /// Send commands one by one; queries have their reply read. With
    /// `verify`, every non-query command is checked with the error query.
    /// The batch stops at the first command that fails.
    Commands {
        id: u64,
        cmds: Vec<Command>,
        verify: bool,
    },
    /// Send a command and collect every output line until the bus is quiet.
    /// With `file`, result lines are returned as readings (history file);
    /// otherwise collection stops after `max_lines` text lines.
    Collect {
        id: u64,
        cmd: Command,
        title: String,
        file: bool,
        max_lines: Option<usize>,
    },
    Clear,
    GoToLocal,
    LocalLockout,
    RemoteEnable(bool),
    SetPolling(bool),
    /// Optionally BREAK, then go to local and end the thread.
    Shutdown {
        break_first: bool,
    },
}

#[derive(Debug, Clone)]
pub enum Event {
    Connected(String),
    Info(String),
    TransportError {
        during: String,
        error: TransportError,
    },
    /// The bus went bad (false) or recovered (true).
    Bus(bool),
    Sent(String),
    Reply {
        cmd: String,
        text: String,
    },
    Accepted(Command),
    Rejected {
        cmd: Command,
        code: u32,
    },
    /// Sent, but the error query gave no answer: the outcome is unknown.
    Unverified {
        cmd: Command,
        reason: String,
    },
    /// Instrument error/warning/message reported via the error query.
    InstrumentError(u32),
    Reading(Reading),
    Status(u8),
    Collected {
        title: String,
        lines: Vec<String>,
        readings: Vec<Reading>,
    },
    Unsolicited(String),
    BatchStarted {
        id: u64,
    },
    BatchFinished {
        id: u64,
        ok: bool,
    },
    BreakDone,
    BreakFailed(TransportError),
    /// Last event before the thread ends.
    Stopped {
        bk: Option<Result<(), TransportError>>,
        gtl: Result<(), TransportError>,
    },
}

pub struct WorkerConfig {
    pub poll_interval: Duration,
    pub reply_timeout: Duration,
    pub quiet_time: Duration,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        WorkerConfig {
            poll_interval: Duration::from_millis(100),
            reply_timeout: Duration::from_secs(2),
            quiet_time: Duration::from_millis(1500),
        }
    }
}

pub struct WorkerHandle {
    pub req: Sender<Request>,
    pub events: Receiver<Event>,
    /// Set to make the worker drop what it is doing and send BK.
    pub break_flag: Arc<AtomicBool>,
    /// `None` only in tests that drive the app without a worker.
    pub thread: Option<JoinHandle<()>>,
}

/// Why an operation did not complete.
#[derive(Debug)]
enum Fail {
    Break,
    Bus {
        during: String,
        error: TransportError,
    },
}

type R<T> = Result<T, Fail>;

fn bus(during: impl Into<String>) -> impl FnOnce(TransportError) -> Fail {
    let during = during.into();
    move |error| Fail::Bus { during, error }
}

fn secs(d: Duration) -> String {
    format!("{} s", d.as_secs_f64())
}

fn break_cmd() -> Command {
    fra1260::parse_one(fra1260::BREAK).expect("BK is in the catalogue")
}

struct Worker {
    t: Box<dyn Transport>,
    tx: Sender<Event>,
    cfg: WorkerConfig,
    break_flag: Arc<AtomicBool>,
    /// Length of binary dump records when the instrument is in a dump mode.
    dump_len: Option<usize>,
    /// Line terminator the instrument uses (OT setting).
    eos: u8,
    last_stb: Option<u8>,
    polling: bool,
    bus_ok: bool,
    /// Last reported bus error, so a poll failure of the same kind is not repeated.
    last_bus_error: Option<TransportError>,
    busy_until: Option<Instant>,
}

pub fn spawn(t: Box<dyn Transport>, cfg: WorkerConfig) -> WorkerHandle {
    let (req_tx, req_rx) = crossbeam_channel::unbounded();
    let (ev_tx, ev_rx) = crossbeam_channel::unbounded();
    let break_flag = Arc::new(AtomicBool::new(false));
    let flag = break_flag.clone();
    let thread = std::thread::Builder::new()
        .name("gpib".into())
        .spawn(move || {
            let mut w = Worker {
                t,
                tx: ev_tx,
                cfg,
                break_flag: flag,
                dump_len: None,
                eos: b'\n',
                last_stb: None,
                polling: true,
                bus_ok: true,
                last_bus_error: None,
                busy_until: None,
            };
            w.run(req_rx);
        })
        .expect("spawning a thread only fails when the OS is out of resources");
    WorkerHandle {
        req: req_tx,
        events: ev_rx,
        break_flag,
        thread: Some(thread),
    }
}

impl Worker {
    fn emit(&self, e: Event) {
        if self.tx.send(e).is_err() {
            tracing::warn!("event dropped: the application has stopped listening");
        }
    }

    fn break_requested(&self) -> bool {
        self.break_flag.load(Ordering::SeqCst)
    }

    fn run(&mut self, rx: Receiver<Request>) {
        self.emit(Event::Connected(self.t.describe()));
        if let Err(e) = self.t.remote_enable(true) {
            self.report("REN on at start-up".into(), e, true);
        }
        self.device_clear(false);
        let idn = fra1260::parse_one(fra1260::IDENTIFY).expect("*IDN? is in the catalogue");
        let identified = self.send_query(&idn);
        self.absorb(identified, true);
        let started = self.send_startup();
        self.absorb(started, true);
        let probed = self.probe_format();
        self.absorb(probed, true);
        loop {
            if self.break_requested()
                && let Some(break_first) = self.do_break(&rx)
            {
                return self.shutdown(break_first);
            }
            match rx.recv_timeout(self.cfg.poll_interval) {
                Ok(Request::Shutdown { break_first }) => return self.shutdown(break_first),
                Ok(req) => self.handle(req),
                Err(RecvTimeoutError::Timeout) => {}
                // the app is gone without saying goodbye: make safe
                Err(RecvTimeoutError::Disconnected) => return self.shutdown(true),
            }
            if self.polling && !self.break_requested() {
                let polled = self.poll();
                self.absorb(polled, false);
            }
        }
    }

    /// BREAK: drop every queued request, send BK. Returns `Some` when a
    /// shutdown was among the dropped requests.
    fn do_break(&mut self, rx: &Receiver<Request>) -> Option<bool> {
        self.break_flag.store(false, Ordering::SeqCst);
        let mut shutdown = None;
        let mut dropped = 0;
        while let Ok(req) = rx.try_recv() {
            match req {
                Request::Shutdown { break_first } => shutdown = Some(break_first),
                Request::Commands { id, .. } | Request::Collect { id, .. } => {
                    dropped += 1;
                    self.emit(Event::BatchFinished { id, ok: false });
                }
                _ => dropped += 1,
            }
        }
        if dropped > 0 {
            self.emit(Event::Info(format!(
                "BREAK: dropped {dropped} queued request(s)"
            )));
        }
        // the shutdown sends BK itself
        if shutdown == Some(true) {
            return shutdown;
        }
        match self.write(fra1260::BREAK) {
            Ok(()) => {
                let bk = break_cmd();
                self.emit(Event::Sent(bk.wire()));
                self.emit(Event::BreakDone);
                self.track(&bk);
                let restarted = self.send_startup();
                self.absorb(restarted, true);
            }
            Err(Fail::Bus { during, error }) => {
                self.report(during, error.clone(), true);
                self.emit(Event::BreakFailed(error));
            }
            Err(Fail::Break) => unreachable!("write does not check the break flag"),
        }
        shutdown
    }

    fn shutdown(&mut self, break_first: bool) {
        let bk = break_first.then(|| {
            self.wait_busy();
            tracing::info!("write {}", fra1260::BREAK);
            let r = self.t.write(fra1260::BREAK);
            if r.is_ok() {
                // a real 1260 does not listen for a moment after BK
                self.busy_until = fra1260::settle(&break_cmd()).map(|d| Instant::now() + d);
            }
            r
        });
        self.wait_busy();
        tracing::info!("go to local");
        let gtl = self.t.go_to_local();
        for (what, r) in [("BK", bk.as_ref()), ("go-to-local", Some(&gtl))] {
            if let Some(Err(e)) = r {
                tracing::error!("shutdown: {what} failed: {e}");
            }
        }
        self.emit(Event::Stopped { bk, gtl });
    }

    /// Report a bus failure. Poll failures (`user` false) of the kind
    /// already reported are not repeated.
    fn report(&mut self, during: String, error: TransportError, user: bool) {
        let new_kind = self.last_bus_error.as_ref() != Some(&error);
        tracing::warn!("bus: {during}: {error}");
        if user || self.bus_ok || new_kind {
            self.emit(Event::TransportError {
                during,
                error: error.clone(),
            });
        }
        self.last_bus_error = Some(error);
        if self.bus_ok {
            self.bus_ok = false;
            self.emit(Event::Bus(false));
        }
    }

    /// Report a failure and return the value of a success.
    fn absorb<T>(&mut self, r: R<T>, user: bool) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(Fail::Bus { during, error }) => {
                self.report(during, error, user);
                None
            }
            // the main loop sees the flag
            Err(Fail::Break) => None,
        }
    }

    fn bus_good(&mut self) {
        if !self.bus_ok {
            self.emit(Event::Bus(true));
        }
        self.bus_ok = true;
        self.last_bus_error = None;
    }

    /// Selected device clear. The 1260 drops off the bus for a moment
    /// afterwards (a write straight after it fails with "no listeners"),
    /// so the next command waits.
    fn device_clear(&mut self, announce: bool) {
        match self.t.clear() {
            Ok(()) => {
                self.busy_until = Some(Instant::now() + Duration::from_millis(1000));
                if announce {
                    self.emit(Event::Info("device clear sent".into()));
                }
            }
            Err(e) => self.report("device clear".into(), e, true),
        }
    }

    /// Failures are reported here: they do not stop the caller.
    fn send_startup(&mut self) -> R<()> {
        for c in fra1260::STARTUP {
            let r = self.write(c);
            self.absorb(r, true);
        }
        Ok(())
    }

    /// Honour the pause the manual requires after some commands (BREAK, reset...).
    fn wait_busy(&mut self) {
        if let Some(t) = self.busy_until.take() {
            let now = Instant::now();
            if t > now {
                std::thread::sleep(t - now);
            }
        }
    }

    fn write(&mut self, cmd: &str) -> R<()> {
        self.wait_busy();
        tracing::info!("write {cmd}");
        self.t.write(cmd).map_err(bus(format!("write {cmd}")))?;
        self.bus_good();
        Ok(())
    }

    fn serial_poll(&mut self) -> R<u8> {
        let stb = self.t.serial_poll().map_err(bus("serial poll"))?;
        self.bus_good();
        if self.last_stb != Some(stb) {
            self.emit(Event::Status(stb));
        }
        self.last_stb = Some(stb);
        Ok(stb)
    }

    /// Read one line within `timeout`, in slices so a BREAK is noticed.
    fn read_line_within(&mut self, timeout: Duration, during: &str) -> R<String> {
        let deadline = Instant::now() + timeout;
        loop {
            if self.break_requested() {
                return Err(Fail::Break);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            match self.t.read_line(left.min(READ_SLICE)) {
                Ok(line) => return Ok(line),
                Err(TransportError::Timeout) if Instant::now() < deadline => {}
                Err(error) => {
                    return Err(Fail::Bus {
                        during: during.to_string(),
                        error,
                    });
                }
            }
        }
    }

    /// Read a reply line, diverting any measurement lines that arrive first.
    fn read_reply_within(&mut self, timeout: Duration, during: &str) -> R<String> {
        for _ in 0..50 {
            let line = self.read_line_within(timeout, during)?;
            match readings::parse_ascii(&line) {
                Some(r) => self.emit(Event::Reading(r)),
                None => return Ok(line),
            }
        }
        Err(Fail::Bus {
            during: format!("{during}: only readings arrived (50)"),
            error: TransportError::Timeout,
        })
    }

    fn send_query(&mut self, cmd: &Command) -> R<String> {
        let w = cmd.wire();
        self.drain_pending()?;
        self.write(&w)?;
        self.emit(Event::Sent(w.clone()));
        let timeout = fra1260::reply_timeout(cmd, self.cfg.reply_timeout);
        let during = format!("reply to {w} ({})", secs(timeout));
        let text = self.read_reply_within(timeout, &during)?;
        self.emit(Event::Reply {
            cmd: w,
            text: text.clone(),
        });
        // `:sync` and typed queries keep the I/O format in step
        if cmd.query
            && let Some(v) = fra1260::reply_to_arg(cmd.spec, &text)
            && let Ok(v) = v.parse::<i64>()
            && let Some(change) = fra1260::io_setting(cmd.key(), v)
        {
            self.apply_io(change);
        }
        Ok(text)
    }

    /// Ask for the last error. Returns the reply text.
    fn query_error(&mut self, after: &str) -> R<String> {
        self.drain_pending()?;
        self.write(fra1260::ERROR_QUERY)?;
        let timeout = self.cfg.reply_timeout;
        let during = format!("{} {after} ({})", fra1260::ERROR_QUERY, secs(timeout));
        self.read_reply_within(timeout, &during)
    }

    fn clear_errors(&mut self, after: &str) {
        if let Err(error) = self.t.write(fra1260::CLEAR_ERRORS) {
            let during = format!("{} {after}", fra1260::CLEAR_ERRORS);
            self.report(during, error, true);
        }
    }

    /// Learn the output format and terminator from the instrument. The
    /// terminator is unknown here, so replies are read with EOS matching off
    /// and end on EOI or timeout. Failures are reported, not returned.
    fn probe_format(&mut self) -> R<()> {
        if let Err(e) = self.t.set_read_eos(None) {
            self.report("EOS off for the format probe".into(), e, true);
            return Ok(());
        }
        let keys = ["OP2", "OT"];
        let probed = keys.map(|key| self.probe_one(key));
        if let Err(e) = self.t.set_read_eos(Some(self.eos)) {
            self.report("EOS back on after the format probe".into(), e, true);
        }
        for (key, r) in keys.into_iter().zip(probed) {
            match r {
                Ok(change) => self.apply_io(change),
                Err(Fail::Break) => return Err(Fail::Break),
                Err(Fail::Bus { during, error }) => {
                    self.report(during, error, true);
                    self.emit(Event::Info(format!(
                        "{key} not known: results may not be read correctly"
                    )));
                }
            }
        }
        Ok(())
    }

    fn probe_one(&mut self, key: &str) -> R<IoChange> {
        let spec = fra1260::find(key).expect("OP2 and OT are in the catalogue");
        let cmd = Command {
            spec,
            arg: String::new(),
            query: true,
        };
        let w = cmd.wire();
        self.drain_pending()?;
        self.write(&w)?;
        self.emit(Event::Sent(w.clone()));
        let during = format!("probe reply to {w} ({})", secs(PROBE_TIMEOUT));
        let raw = self.read_line_within(PROBE_TIMEOUT, &during)?;
        let text = raw.trim_matches(['\r', '\n']).to_string();
        self.emit(Event::Reply {
            cmd: w,
            text: text.clone(),
        });
        fra1260::reply_to_arg(spec, &text)
            .and_then(|v| v.parse::<i64>().ok())
            .and_then(|v| fra1260::io_setting(key, v))
            .ok_or(Fail::Bus {
                during: format!("{during}: cannot parse '{text}'"),
                error: TransportError::Timeout,
            })
    }

    fn apply_io(&mut self, change: IoChange) {
        match change {
            IoChange::DumpLen(len) => self.dump_len = len,
            IoChange::Eos(eos) => {
                self.eos = eos;
                if let Err(e) = self.t.set_read_eos(Some(eos)) {
                    self.report(format!("set EOS to {eos:#04x}"), e, true);
                }
            }
            IoChange::SeparatorLines => self.emit(Event::Info(
                "warning: OS1 puts each field on its own line; the monitor expects OS0 (comma)"
                    .into(),
            )),
            // the caller probes
            IoChange::Unknown => self.dump_len = None,
        }
    }

    /// Follow commands that change how the instrument talks to us, and the
    /// pause some commands need.
    fn track(&mut self, cmd: &Command) {
        if let Some(change) = fra1260::io_change(cmd) {
            self.apply_io(change);
        }
        if let Some(d) = fra1260::settle(cmd) {
            self.busy_until = Some(Instant::now() + d);
        }
    }

    fn handle(&mut self, req: Request) {
        match req {
            Request::Commands { id, cmds, verify } => self.run_batch(id, cmds, verify),
            Request::Collect {
                id,
                cmd,
                title,
                file,
                max_lines,
            } => {
                self.emit(Event::BatchStarted { id });
                let r = self.collect(cmd, title, file, max_lines);
                let ok = self.absorb(r, true).unwrap_or(false);
                self.emit(Event::BatchFinished { id, ok });
            }
            Request::Clear => self.device_clear(true),
            Request::GoToLocal => match self.t.go_to_local() {
                Ok(()) => self.emit(Event::Info("go-to-local sent (front panel enabled)".into())),
                Err(e) => self.report("go to local".into(), e, true),
            },
            Request::LocalLockout => match self.t.local_lockout() {
                Ok(()) => self.emit(Event::Info("local lockout asserted".into())),
                Err(e) => self.report("local lockout".into(), e, true),
            },
            Request::RemoteEnable(on) => match self.t.remote_enable(on) {
                Ok(()) => self.emit(Event::Info(format!(
                    "REN {}",
                    if on {
                        "asserted"
                    } else {
                        "released (lockout cancelled)"
                    }
                ))),
                Err(e) => self.report(format!("REN {}", if on { "on" } else { "off" }), e, true),
            },
            Request::SetPolling(on) => self.polling = on,
            Request::Shutdown { .. } => unreachable!("handled by the main loop"),
        }
    }

    fn run_batch(&mut self, id: u64, cmds: Vec<Command>, verify: bool) {
        self.emit(Event::BatchStarted { id });
        let mut queue: VecDeque<Command> = cmds.into();
        let ok = loop {
            if self.break_requested() {
                break false;
            }
            let Some(cmd) = queue.pop_front() else {
                break true;
            };
            let r = self.run_command(cmd, verify);
            if !self.absorb(r, true).unwrap_or(false) {
                break false;
            }
        };
        if !queue.is_empty() {
            let skipped: Vec<String> = queue.iter().map(Command::wire).collect();
            self.emit(Event::Info(format!("not sent: {}", skipped.join("; "))));
        }
        self.emit(Event::BatchFinished { id, ok });
    }

    /// Send one command. `Ok(false)` when it was rejected or not verified.
    fn run_command(&mut self, cmd: Command, verify: bool) -> R<bool> {
        if cmd.is_query() {
            self.send_query(&cmd)?;
            return Ok(true);
        }
        let w = cmd.wire();
        self.write(&w)?;
        self.emit(Event::Sent(w.clone()));
        self.track(&cmd);
        if fra1260::resets_status(&cmd) {
            self.send_startup()?;
        }
        if fra1260::io_change(&cmd) == Some(IoChange::Unknown) {
            self.probe_format()?;
        }
        if !verify {
            self.emit(Event::Accepted(cmd));
            return Ok(true);
        }
        let after = format!("after {w}");
        let text = match self.query_error(&after) {
            Ok(text) => text,
            Err(Fail::Break) => {
                self.emit(Event::Unverified {
                    cmd,
                    reason: "BREAK before the error query".into(),
                });
                return Err(Fail::Break);
            }
            Err(Fail::Bus { during, error }) => {
                let reason = format!("{during}: {error}");
                self.report(during, error, true);
                self.emit(Event::Unverified { cmd, reason });
                return Ok(false);
            }
        };
        match status::parse_code(&text) {
            Some(0) => {
                self.emit(Event::Accepted(cmd));
                Ok(true)
            }
            Some(code) if status::is_command_error(code) => {
                self.clear_errors(&after);
                self.emit(Event::Rejected { cmd, code });
                Ok(false)
            }
            Some(code) => {
                self.clear_errors(&after);
                self.emit(Event::InstrumentError(code));
                self.emit(Event::Accepted(cmd));
                Ok(true)
            }
            None => {
                self.emit(Event::Unverified {
                    cmd,
                    reason: format!("no code in reply '{text}'"),
                });
                Ok(false)
            }
        }
    }

    /// `Ok(false)` when the instrument rejected the command.
    fn collect(
        &mut self,
        cmd: Command,
        title: String,
        file: bool,
        max_lines: Option<usize>,
    ) -> R<bool> {
        self.drain_pending()?;
        let w = cmd.wire();
        self.write(&w)?;
        self.emit(Event::Sent(w.clone()));
        let mut lines = Vec::new();
        let mut readings = Vec::new();
        let start = Instant::now();
        let quiet = self.cfg.quiet_time;
        let during = format!("output of {w}");
        while start.elapsed() < Duration::from_secs(120) {
            let l = match self.read_line_within(quiet, &during) {
                Ok(l) => l,
                // quiet for `quiet_time`: the output is complete
                Err(Fail::Bus {
                    error: TransportError::Timeout,
                    ..
                }) => break,
                Err(e) => return Err(e),
            };
            match readings::parse_ascii(&l) {
                Some(r) if file => readings.push(r),
                Some(r) => self.emit(Event::Reading(r)),
                None => {
                    lines.push(l);
                    if max_lines.is_some_and(|n| lines.len() >= n) {
                        break;
                    }
                }
            }
        }
        let after = format!("after {w}");
        let text = self.query_error(&after)?;
        let mut ok = true;
        if let Some(code) = status::parse_code(&text).filter(|c| *c != 0) {
            self.clear_errors(&after);
            if status::is_command_error(code) {
                ok = false;
                self.emit(Event::Rejected { cmd, code });
            } else {
                self.emit(Event::InstrumentError(code));
            }
        }
        self.emit(Event::Collected {
            title,
            lines,
            readings,
        });
        Ok(ok)
    }

    /// Read every output record that is waiting. A real 1260 discards unread
    /// output when it receives a new query, so this runs before each query.
    /// Returns the last status byte.
    fn drain_pending(&mut self) -> R<u8> {
        let mut stb = self.serial_poll()?;
        // Re-check the status byte after each record. A blind extra read
        // would time out, and the 1260 counts that as a query error (ESR
        // bit 4).
        for _ in 0..DRAIN_MAX {
            if stb & status::MAV == 0 {
                break;
            }
            if self.break_requested() {
                return Err(Fail::Break);
            }
            if !self.read_data()? {
                break;
            }
            stb = self.serial_poll()?;
        }
        Ok(stb)
    }

    fn poll(&mut self) -> R<()> {
        let stb = self.drain_pending()?;
        // ESB stays set until the event status register is read
        if stb & status::ESB != 0 {
            self.write("*ESR?")?;
            let timeout = self.cfg.reply_timeout;
            let during = format!("reply to *ESR? in poll ({})", secs(timeout));
            self.read_reply_within(timeout, &during)?;
            let text = self.query_error("in poll")?;
            if let Some(code) = status::parse_code(&text).filter(|c| *c != 0) {
                self.clear_errors("in poll");
                self.emit(Event::InstrumentError(code));
            }
        }
        Ok(())
    }

    /// Read one pending output record. Returns false when nothing was read.
    fn read_data(&mut self) -> R<bool> {
        let short = Duration::from_millis(150);
        match self.dump_len {
            Some(len) => match self.t.read_dump(len, short) {
                Ok(b) => match readings::decode_dump(&b) {
                    Some(r) => {
                        self.emit(Event::Reading(r));
                        Ok(true)
                    }
                    None => {
                        let hex: Vec<String> =
                            b.iter().take(16).map(|x| format!("{x:02x}")).collect();
                        self.emit(Event::Info(format!(
                            "dump record dropped: {} bytes, expected {len}: {}",
                            b.len(),
                            hex.join(" ")
                        )));
                        Ok(false)
                    }
                },
                Err(TransportError::Timeout) => Ok(false),
                Err(e) => Err(bus("read dump record")(e)),
            },
            None => match self.t.read_line(short) {
                Ok(l) => {
                    match readings::parse_ascii(&l) {
                        Some(r) => self.emit(Event::Reading(r)),
                        None if l.trim().is_empty() => {}
                        None => self.emit(Event::Unsolicited(l)),
                    }
                    Ok(true)
                }
                Err(TransportError::Timeout) => Ok(false),
                Err(e) => Err(bus("read pending output")(e)),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::command::parse_line;
    use crate::transport::sim1260::{Sim1260, SimHooks};

    fn wait_for<F: Fn(&Event) -> bool>(rx: &Receiver<Event>, f: F, secs: u64) -> Vec<Event> {
        let deadline = Instant::now() + Duration::from_secs(secs);
        let mut seen = Vec::new();
        while Instant::now() < deadline {
            if let Ok(e) = rx.recv_timeout(Duration::from_millis(20)) {
                let hit = f(&e);
                seen.push(e);
                if hit {
                    return seen;
                }
            }
        }
        panic!("event not seen; got {seen:?}");
    }

    fn start(sim: Sim1260, cfg: WorkerConfig) -> (WorkerHandle, Arc<SimHooks>) {
        let hooks = sim.hooks();
        let h = spawn(Box::new(sim), cfg);
        // requests wait until start-up is done
        h.req
            .send(Request::Commands {
                id: 0,
                cmds: Vec::new(),
                verify: false,
            })
            .unwrap();
        wait_for(
            &h.events,
            |e| matches!(e, Event::BatchFinished { id: 0, .. }),
            5,
        );
        (h, hooks)
    }

    fn send(h: &WorkerHandle, id: u64, line: &str, verify: bool) {
        h.req
            .send(Request::Commands {
                id,
                cmds: parse_line(line).unwrap(),
                verify,
            })
            .unwrap();
    }

    fn stop(h: WorkerHandle) {
        h.req
            .send(Request::Shutdown { break_first: false })
            .unwrap();
        wait_for(&h.events, |e| matches!(e, Event::Stopped { .. }), 5);
        h.thread.unwrap().join().unwrap();
    }

    #[test]
    fn fra_errors_readings_and_file() {
        let (h, _) = start(
            Sim1260::new(),
            WorkerConfig {
                quiet_time: Duration::from_millis(400),
                ..Default::default()
            },
        );
        let fr = fra1260::find("FR").unwrap();
        h.req
            .send(Request::Commands {
                id: 1,
                cmds: vec![Command::new(fr, "99E6")],
                verify: true,
            })
            .unwrap();
        wait_for(
            &h.events,
            |e| matches!(e, Event::Rejected { code: 3, .. }),
            3,
        );
        send(&h, 2, "FR?", true);
        wait_for(
            &h.events,
            |e| matches!(e, Event::Reply { cmd, text } if cmd == "FR?" && text.contains("E+02")),
            3,
        );
        send(&h, 3, "VA0.1;IS0.01;OP2,1;FR1000;RE", true);
        wait_for(
            &h.events,
            |e| matches!(e, Event::Reading(r) if r.variable == Some(1000.0)),
            5,
        );
        // dump mode readings come from the binary port
        send(&h, 4, "OP2,4;FR2000", true);
        wait_for(
            &h.events,
            |e| matches!(e, Event::Reading(r) if r.variable.is_some_and(|f| (f - 2000.0).abs() < 1e-3)),
            5,
        );
        // an instrument-side overload is reported through ESB
        send(&h, 5, "RA1,1;VA1", false);
        wait_for(&h.events, |e| matches!(e, Event::InstrumentError(81)), 5);
        send(&h, 6, "BK;RA1,0;OP2,1", true);
        h.req
            .send(Request::Collect {
                id: 7,
                cmd: Command::new(fra1260::find("FO").unwrap(), ""),
                title: "file".into(),
                file: true,
                max_lines: None,
            })
            .unwrap();
        let ev = wait_for(&h.events, |e| matches!(e, Event::Collected { .. }), 10);
        match ev.last().unwrap() {
            Event::Collected { readings, .. } => assert!(!readings.is_empty()),
            _ => unreachable!(),
        }
        stop(h);
    }

    /// A real 1260 drops unread output on a new query: the reading of a
    /// single overloaded measurement must be read before *ESR?/ER?.
    #[test]
    fn fra_overloaded_single_keeps_reading() {
        let (h, _) = start(Sim1260::new(), WorkerConfig::default());
        send(&h, 1, "IS0.01;OP2,1;RA1,1;VA1;FR1000", true);
        send(&h, 2, "SI", false);
        let ev = wait_for(&h.events, |e| matches!(e, Event::InstrumentError(81)), 5);
        assert!(
            ev.iter()
                .any(|e| matches!(e, Event::Reading(r) if r.err1 == 81)),
            "reading lost: {ev:?}"
        );
        stop(h);
    }

    fn sweep_readings(h: &WorkerHandle, during: impl Fn(usize)) -> Vec<f64> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut freqs = Vec::new();
        let mut done = false;
        while Instant::now() < deadline && !(done && freqs.len() >= 6) {
            match h.events.recv_timeout(Duration::from_millis(50)) {
                Ok(Event::Reading(r)) => {
                    freqs.extend(r.variable);
                    during(freqs.len());
                }
                Ok(Event::Status(s)) if s & status::END_SWEEP != 0 => done = true,
                _ => {}
            }
        }
        freqs
    }

    /// Every point of a sweep must arrive. Unread output is discarded by a
    /// new query, so the poller must not provoke *ESR?/ER? between results.
    #[test]
    fn fra_sweep_delivers_every_point() {
        let (h, hooks) = start(Sim1260::new(), WorkerConfig::default());
        let before = hooks.esr_queries.load(Ordering::Relaxed);
        send(&h, 1, "VA0.1;IS0.4;OP2,1;SW2;FM1E3;FX1E5;SF6;RE", true);
        let freqs = sweep_readings(&h, |_| {});
        assert_eq!(freqs.len(), 6, "got {} readings: {freqs:?}", freqs.len());
        // only the final "20 sweep complete" message may cause one *ESR?
        let n = hooks.esr_queries.load(Ordering::Relaxed) - before;
        assert!(n <= 1, "poller sent *ESR? {n} times during the sweep");
        stop(h);
    }

    /// A verified command during a sweep drains waiting results before ER?.
    #[test]
    fn verify_during_sweep_keeps_points() {
        let (h, _) = start(Sim1260::new(), WorkerConfig::default());
        send(&h, 1, "VA0.1;IS0.4;OP2,1;SW2;FM1E3;FX1E5;SF6;RE", true);
        let freqs = sweep_readings(&h, |n| send(&h, 10 + n as u64, "VA0.05", true));
        assert_eq!(freqs.len(), 6, "got {} readings: {freqs:?}", freqs.len());
        stop(h);
    }

    #[test]
    fn do_with_verify_produces_reading() {
        let (h, _) = start(Sim1260::new(), WorkerConfig::default());
        send(&h, 1, "VA0.1;IS0.01;OP2,1;FR1000;SI", true);
        wait_for(&h.events, |e| matches!(e, Event::Reading(_)), 5);
        send(&h, 2, "DO", true);
        let ev = wait_for(
            &h.events,
            |e| matches!(e, Event::Accepted(c) if c.key() == "DO"),
            5,
        );
        let sent = ev
            .iter()
            .position(|e| matches!(e, Event::Sent(s) if s == "DO"))
            .unwrap();
        assert!(
            ev[sent..].iter().any(|e| matches!(e, Event::Reading(_))),
            "{ev:?}"
        );
        stop(h);
    }

    #[test]
    fn er_timeout_is_unverified() {
        let (h, hooks) = start(
            Sim1260::new(),
            WorkerConfig {
                reply_timeout: Duration::from_millis(300),
                ..Default::default()
            },
        );
        hooks.mute_er.store(true, Ordering::Relaxed);
        send(&h, 1, "FR1234;VA0.2", true);
        let ev = wait_for(
            &h.events,
            |e| matches!(e, Event::BatchFinished { id: 1, .. }),
            5,
        );
        assert!(ev.iter().any(|e| matches!(e,
            Event::Unverified { cmd, reason } if cmd.wire() == "FR1234" && reason.contains("ER? after FR1234"))));
        assert!(
            !ev.iter().any(|e| matches!(e, Event::Accepted(_))),
            "{ev:?}"
        );
        assert!(matches!(
            ev.last(),
            Some(Event::BatchFinished { ok: false, .. })
        ));
        assert!(!hooks.traffic().contains(&"VA0.2".to_string()));
        stop(h);
    }

    #[test]
    fn rejected_command_stops_batch() {
        let (h, hooks) = start(Sim1260::new(), WorkerConfig::default());
        let fr = fra1260::find("FR").unwrap();
        let mut cmds = vec![Command::new(fr, "99E6")];
        cmds.extend(parse_line("FR1234;RE").unwrap());
        h.req
            .send(Request::Commands {
                id: 1,
                cmds,
                verify: true,
            })
            .unwrap();
        let ev = wait_for(
            &h.events,
            |e| matches!(e, Event::BatchFinished { id: 1, .. }),
            5,
        );
        assert!(matches!(
            ev.last(),
            Some(Event::BatchFinished { ok: false, .. })
        ));
        assert!(
            ev.iter()
                .any(|e| matches!(e, Event::Info(s) if s == "not sent: FR1234; RE"))
        );
        let traffic = hooks.traffic();
        assert!(
            !traffic.iter().any(|t| t == "FR1234" || t == "RE"),
            "{traffic:?}"
        );
        stop(h);
    }

    #[test]
    fn break_interrupts_self_test() {
        let sim = Sim1260::new().with_self_test_time(Duration::from_secs(10));
        let (h, hooks) = start(sim, WorkerConfig::default());
        send(&h, 1, "*TST?", false);
        send(&h, 2, "FR1234", false);
        wait_for(
            &h.events,
            |e| matches!(e, Event::Sent(s) if s == "*TST?"),
            3,
        );
        std::thread::sleep(Duration::from_millis(300));
        let t0 = Instant::now();
        h.break_flag.store(true, Ordering::SeqCst);
        let ev = wait_for(&h.events, |e| matches!(e, Event::BreakDone), 3);
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "{:?}",
            t0.elapsed()
        );
        assert!(
            ev.iter()
                .any(|e| matches!(e, Event::BatchFinished { id: 2, ok: false }))
        );
        let traffic = hooks.traffic();
        let tst = traffic.iter().position(|t| t == "*TST?").unwrap();
        assert_eq!(traffic[tst + 1], "BK", "{traffic:?}");
        assert!(!traffic.contains(&"FR1234".to_string()));
        stop(h);
    }

    #[test]
    fn shutdown_sends_break_then_local() {
        let (h, hooks) = start(Sim1260::new(), WorkerConfig::default());
        send(&h, 1, "VA0.1;IS0.01;OP2,1;RE", false);
        h.req.send(Request::Shutdown { break_first: true }).unwrap();
        let ev = wait_for(&h.events, |e| matches!(e, Event::Stopped { .. }), 5);
        assert!(matches!(
            ev.last(),
            Some(Event::Stopped {
                bk: Some(Ok(())),
                gtl: Ok(())
            })
        ));
        h.thread.unwrap().join().unwrap();
        let traffic = hooks.traffic();
        let n = traffic.len();
        assert_eq!(traffic[n - 2..], ["BK", "<GTL>"], "{traffic:?}");
    }

    #[test]
    fn startup_probe_finds_dump_mode() {
        let sim = Sim1260::new().with_setting("OP2,4");
        let (h, hooks) = start(sim, WorkerConfig::default());
        send(&h, 1, "VA0.1;IS0.01;FR2000;SI", true);
        wait_for(
            &h.events,
            |e| matches!(e, Event::Reading(r) if r.variable.is_some_and(|f| (f - 2000.0).abs() < 1e-3)),
            5,
        );
        let traffic = hooks.traffic();
        assert!(traffic.contains(&"OP2?".to_string()));
        assert!(
            !traffic.iter().any(|t| t.starts_with("OP2,")),
            "{traffic:?}"
        );
        stop(h);
    }

    #[test]
    fn eos_follows_ot_and_reset() {
        let (h, hooks) = start(Sim1260::new(), WorkerConfig::default());
        let last_eos = || {
            hooks
                .traffic()
                .into_iter()
                .rfind(|t| t.starts_with("<EOS"))
                .unwrap()
        };
        assert_eq!(last_eos(), "<EOS 0a>");
        send(&h, 1, "OT2", true);
        wait_for(
            &h.events,
            |e| matches!(e, Event::BatchFinished { id: 1, .. }),
            5,
        );
        assert_eq!(last_eos(), "<EOS 0d>");
        send(&h, 2, "FR?", true);
        wait_for(
            &h.events,
            |e| matches!(e, Event::Reply { cmd, text } if cmd == "FR?" && text == "+1.0000000E+02"),
            5,
        );
        send(&h, 3, "TT2", true);
        wait_for(
            &h.events,
            |e| matches!(e, Event::BatchFinished { id: 3, ok: true }),
            10,
        );
        assert_eq!(last_eos(), "<EOS 0a>");
        stop(h);
    }

    #[test]
    fn generator_fault_reported() {
        let (h, hooks) = start(Sim1260::new(), WorkerConfig::default());
        hooks.fault.store(22, Ordering::Relaxed);
        send(&h, 1, "VA0.1;IS0.01;OP2,1;SI", true);
        wait_for(&h.events, |e| matches!(e, Event::InstrumentError(22)), 5);
        stop(h);
    }
}
