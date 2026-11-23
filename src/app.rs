//! Application state, command interpreter and event handling.

use crate::impedance::{self, Kind, Sweep};
use crate::protocol::command::{Command, parse_line};
use crate::protocol::fra1260::readings::ParLabels;
use crate::protocol::fra1260::{self, catalog, status as fra_status};
use crate::protocol::readings::{Reading, fmt_si};
use crate::protocol::state::ShadowState;
use crate::recorder::{Recorder, SessionLog, local_time, write_readings};
use crate::worker::{Event, Request, WorkerHandle};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const MAX_LOG: usize = 2000;
const MAX_POINTS: usize = 20_000;
/// How long quitting waits for the worker to send BK and go to local.
const SHUTDOWN_WAIT: Duration = Duration::from_secs(5);

/// A failed command line: the message is logged, and a script aborts.
type CmdResult = Result<(), String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogKind {
    Sent,
    Reply,
    Info,
    Ok,
    Warn,
    Error,
    Data,
}

impl LogKind {
    fn tag(self) -> &'static str {
        match self {
            LogKind::Sent => ">>",
            LogKind::Reply => "<<",
            LogKind::Info => "info",
            LogKind::Ok => "ok",
            LogKind::Warn => "warn",
            LogKind::Error => "ERROR",
            LogKind::Data => "data",
        }
    }
}

pub struct LogLine {
    pub time: String,
    pub kind: LogKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChartMode {
    /// PAR1 / PAR2 against time.
    Time,
    /// PAR2 against PAR1 (Nyquist plot).
    Xy,
    /// PAR1 / PAR2 against the sweep variable, log frequency axis.
    Bode,
}

impl ChartMode {
    fn next(self) -> ChartMode {
        match self {
            ChartMode::Bode => ChartMode::Xy,
            ChartMode::Xy => ChartMode::Time,
            ChartMode::Time => ChartMode::Bode,
        }
    }
}

/// One plotted result.
#[derive(Debug, Clone, Copy)]
pub struct Point {
    pub t: f64,
    pub var: Option<f64>,
    pub p1: f64,
    pub p2: f64,
}

pub enum Action {
    Send(Vec<Command>),
    Quit { break_first: bool },
}

pub struct Confirm {
    pub prompt: String,
    pub yes: Action,
    /// Optional third choice: key, label, action.
    pub alt: Option<(char, String, Action)>,
}

/// Event counters a script wait compares against.
#[derive(Debug, Clone, Copy, Default)]
struct Mark {
    readings: u64,
    /// Rising edges per status bit, indexed by bit number.
    edges: [u64; 8],
}

#[derive(Debug, Clone, Copy)]
enum WaitFor {
    Reading,
    Status(u8),
}

#[derive(Debug, Clone, Copy)]
enum Wait {
    Idle,
    Until(Instant),
    For {
        what: WaitFor,
        deadline: Option<Instant>,
    },
}

pub struct Script {
    pub name: String,
    pub lines: VecDeque<String>,
    /// Run after the last line, and when the script aborts.
    cleanup: Vec<String>,
    is_cleanup: bool,
    wait: Wait,
    /// Batches queued by the current line that have not finished.
    pending: Vec<u64>,
    /// Counters when the script's latest batch started. A wait counts only
    /// what happened after it, so a reading queued earlier does not end it
    /// and one that arrives during the batch is not missed.
    mark: Mark,
}

impl Script {
    fn new(name: String, lines: VecDeque<String>, cleanup: Vec<String>, mark: Mark) -> Script {
        Script {
            name,
            lines,
            cleanup,
            is_cleanup: false,
            wait: Wait::Idle,
            pending: Vec::new(),
            mark,
        }
    }

    fn load(path: &str, mark: Mark) -> std::io::Result<Script> {
        let text = std::fs::read_to_string(path)?;
        let lines = text
            .lines()
            .map(|l| l.split('#').next().unwrap_or("").trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        Ok(Script::new(path.to_string(), lines, Vec::new(), mark))
    }
}

#[derive(Default)]
pub struct LineEditor {
    pub text: String,
    /// cursor position in chars
    pub cursor: usize,
    history: Vec<String>,
    hist_pos: Option<usize>,
}

impl LineEditor {
    fn byte_idx(&self, c: usize) -> usize {
        self.text
            .char_indices()
            .nth(c)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len())
    }

    fn insert(&mut self, ch: char) {
        let i = self.byte_idx(self.cursor);
        self.text.insert(i, ch);
        self.cursor += 1;
    }

    fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            let i = self.byte_idx(self.cursor);
            self.text.remove(i);
        }
    }

    fn delete(&mut self) {
        if self.cursor < self.text.chars().count() {
            let i = self.byte_idx(self.cursor);
            self.text.remove(i);
        }
    }

    fn set(&mut self, s: String) {
        self.cursor = s.chars().count();
        self.text = s;
    }

    fn take(&mut self) -> String {
        let s = std::mem::take(&mut self.text);
        self.cursor = 0;
        self.hist_pos = None;
        if !s.trim().is_empty() && self.history.last() != Some(&s) {
            self.history.push(s.clone());
        }
        s
    }

    fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let p = match self.hist_pos {
            None => self.history.len() - 1,
            Some(0) => 0,
            Some(p) => p - 1,
        };
        self.hist_pos = Some(p);
        self.set(self.history[p].clone());
    }

    fn history_next(&mut self) {
        match self.hist_pos {
            Some(p) if p + 1 < self.history.len() => {
                self.hist_pos = Some(p + 1);
                self.set(self.history[p + 1].clone());
            }
            _ => {
                self.hist_pos = None;
                self.set(String::new());
            }
        }
    }
}

pub const APP_COMMANDS: &[(&str, &str)] = &[
    (":help", "[mnemonic|group|keys]  show help"),
    (":state", "list all known (shadow) settings"),
    (":errors", "query last error"),
    (":status", "n  show status page n on the front panel (STn)"),
    (":idn", "identify the instrument"),
    (":sync", "read every setting back from the instrument (XX?)"),
    (
        ":zmeas",
        "kind [values] [name] [amp=V int=s range=f1:f2 points=N v1|v2 ac|dc]  impedance sweep to logs/name.csv (:help zmeas)",
    ),
    (
        ":zcal",
        "short|open [name]  lead calibration sweep, same set-up and range as the last :zmeas",
    ),
    (
        ":zpoint",
        "kind [values] [f=Hz] [amp=V int=s v1|v2 ac|dc]  one impedance point and its equivalent values",
    ),
    (":measure", "stream results: OP2,1, OS0, RE (recycle)"),
    (":single", "one measurement / next sweep point (SI)"),
    (":run", "recycle measurements / run the sweep (RE)"),
    (":hold", "sweep hold / continue (HS)"),
    (":stop", "stop measuring, generator off (BK)"),
    (":break", "BREAK: BK"),
    (":ack", "clear a latched generator fault (22, 31, 32)"),
    (
        ":sweep",
        "log|lin f1 f2 [points] | off  set up a frequency sweep (f1>f2 sweeps down); then :run",
    ),
    (":file", "read [file.csv]|plot|clear|info  history file"),
    (":selftest", "self test, about 2 min (*TST?: 0 = pass)"),
    (":reset", "TT2: all settings to defaults"),
    (":init", "TT1: defaults, erase file, stores and programs"),
    (":store", "n  store set-up n, 1..16 (SSn)"),
    (":recall", "n  recall set-up n (RSn)"),
    (":delstore", "n  clear set-up n (CSn)"),
    (":record", "start [file.csv]|stop  record readings to CSV"),
    (":chart", "time|xy|bode|clear  chart mode (F5 cycles)"),
    (":time", "[hh:mm]  set instrument clock (default: now)"),
    (":local", "GPIB go-to-local (front panel active)"),
    (":lockout", "assert GPIB local lockout"),
    (":unlock", "release REN (cancels lockout) and re-assert it"),
    (":clear", "GPIB selected device clear"),
    (":poll", "on|off  serial polling"),
    (
        ":verify",
        "on|off  check every command with the error query",
    ),
    (":script", "file  run commands from a text file"),
    (":wait", "seconds  (scripts) pause"),
    (
        ":waitfor",
        "sweep|measure|reading|file|plot|program [timeout s]  (scripts) wait for status bit / next reading",
    ),
    (":quit", "exit"),
];

/// What a `:zmeas` measures and how, so `:zcal` can repeat it.
#[derive(Debug, Clone, Copy)]
struct ZSetup {
    kind: Kind,
    sweep: Sweep,
    amp: f64,
    int: f64,
    ch: u8,
    ac: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ZRole {
    Dut,
    Short,
    Open,
}

/// The z sweep that is running.
struct ZRun {
    role: ZRole,
    setup: ZSetup,
    /// The CSV the sweep went to; set once the sweep ended.
    file: Option<PathBuf>,
}

/// The last finished `:zmeas` and the calibrations recorded for it.
struct ZLast {
    setup: ZSetup,
    dut: PathBuf,
    short: Option<PathBuf>,
    open: Option<PathBuf>,
}

/// Arguments shared by the z commands.
struct ZArgs<'a> {
    /// Words that are neither options nor values: kind, name.
    words: Vec<&'a str>,
    values: Vec<f64>,
    amp: f64,
    int: f64,
    ch: u8,
    ac: bool,
    range: Option<&'a str>,
    points: Option<u32>,
    f: Option<f64>,
}

impl<'a> ZArgs<'a> {
    /// `keys` are the `key=value` options the command accepts.
    fn parse(args: &[&'a str], keys: &[&str]) -> Result<ZArgs<'a>, String> {
        let mut z = ZArgs {
            words: Vec::new(),
            values: Vec::new(),
            amp: 1.0,
            int: 1.0,
            ch: 2,
            ac: false,
            range: None,
            points: None,
            f: None,
        };
        let positive = |k: &str, v: &str| {
            impedance::parse_si(v)
                .filter(|x| *x > 0.0)
                .ok_or(format!("{k}={v}: not a positive number"))
        };
        for a in args {
            match a.split_once('=') {
                Some((k, v)) if keys.contains(&k) => match k {
                    "amp" => z.amp = positive(k, v)?,
                    "int" => z.int = positive(k, v)?,
                    "f" => z.f = Some(positive(k, v)?),
                    "range" => z.range = Some(v),
                    "points" => {
                        z.points = Some(
                            v.parse::<u32>()
                                .ok()
                                .filter(|n| (2..=50_000).contains(n))
                                .ok_or(format!("points={v}: 2..50000"))?,
                        )
                    }
                    _ => unreachable!("keys holds only the options above"),
                },
                Some((k, _)) => return Err(format!("{k}= is not an option here")),
                None => match *a {
                    "v1" => z.ch = 1,
                    "v2" => z.ch = 2,
                    "ac" => z.ac = true,
                    "dc" => z.ac = false,
                    w => match impedance::parse_si(w) {
                        Some(v) => z.values.push(v),
                        None => z.words.push(w),
                    },
                },
            }
        }
        Ok(z)
    }

    fn setup(&self, kind: Kind, sweep: Sweep) -> ZSetup {
        ZSetup {
            kind,
            sweep,
            amp: self.amp,
            int: self.int,
            ch: self.ch,
            ac: self.ac,
        }
    }
}

/// `:help zmeas`: the kinds and their values.
fn zhelp() -> Vec<String> {
    let mut lines =
        vec!["kinds (values are optional, all or none, SI suffixes p n u m k M G):".into()];
    lines.extend(Kind::ALL.iter().map(|k| {
        format!(
            "    {:<8} {:<12} {}{}",
            k.name(),
            k.values().join(" "),
            k.describe(),
            if k.single_point() {
                ""
            } else {
                "  (no :zpoint)"
            }
        )
    }));
    lines.push(
        "default: 1 V rms, 1 s integration, V2 dc, 100 kHz → 10 Hz, 20 points; values narrow the range"
            .into(),
    );
    lines.push("guide: docs/measuring.md".into());
    lines
}

fn kind_names() -> String {
    Kind::ALL.map(Kind::name).join(" ")
}

/// Either all nominal values of a kind or none.
fn check_values(kind: Kind, values: &[f64]) -> CmdResult {
    let names = kind.values();
    if values.is_empty() || values.len() == names.len() {
        return Ok(());
    }
    Err(format!(
        "{} takes {} values ({}) or none; got {}",
        kind.name(),
        names.len(),
        names.join(" "),
        values.len()
    ))
}

/// A path for a shell command line, quoted when it needs it.
fn shell_path(p: &std::path::Path) -> String {
    let s = p.display().to_string();
    if s.chars()
        .any(|c| c.is_whitespace() || "'\"$`\\".contains(c))
    {
        format!("'{}'", s.replace('\'', "'\\''"))
    } else {
        s
    }
}

pub struct Options {
    pub no_confirm: bool,
    pub verify: bool,
    pub log_dir: PathBuf,
}

/// The connected 1260 and everything the UI knows about it.
pub struct Device {
    req: Sender<Request>,
    events: Receiver<Event>,
    break_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    pub state: ShadowState,
    pub stb: u8,
    pub connection: String,
    pub version: Option<String>,
    pub bus_ok: bool,
    pub polling: bool,
    pub last_error: Option<(u32, Instant)>,
    pub last_reading: Option<(Reading, Instant)>,
    pub reading_count: u64,
    /// Rising edges per status bit, indexed by bit number.
    edges: [u64; 8],
    /// Latched generator fault (22, 31, 32) until `:ack`.
    pub fault: Option<u32>,
    pub points: VecDeque<Point>,
    t0: Instant,
    pub chart_mode: ChartMode,
    pub group_idx: usize,
    pub recorder: Option<Recorder>,
    file_data: Vec<Reading>,
    file_csv: Option<PathBuf>,
}

impl Device {
    pub fn new(w: WorkerHandle) -> Device {
        Device {
            req: w.req,
            events: w.events,
            break_flag: w.break_flag,
            worker: w.thread,
            state: ShadowState::new(),
            stb: 0,
            connection: String::from("connecting…"),
            version: None,
            bus_ok: true,
            polling: true,
            last_error: None,
            last_reading: None,
            reading_count: 0,
            edges: [0; 8],
            fault: None,
            points: VecDeque::new(),
            t0: Instant::now(),
            chart_mode: ChartMode::Bode,
            group_idx: 0,
            recorder: None,
            file_data: Vec::new(),
            file_csv: None,
        }
    }

    pub fn labels(&self) -> ParLabels {
        fra1260::readings::labels(&self.state)
    }

    fn clear_chart(&mut self) {
        self.points.clear();
        self.t0 = Instant::now();
    }

    /// A recycle (RE) is running: readings stream in.
    fn recycling(&self) -> bool {
        self.state.get_int(fra1260::RECYCLE) == Some(1)
    }

    fn mark(&self) -> Mark {
        Mark {
            readings: self.reading_count,
            edges: self.edges,
        }
    }
}

pub struct App {
    pub dev: Device,
    pub log: VecDeque<LogLine>,
    pub log_scroll: usize,
    pub input: LineEditor,
    pub confirm: Option<Confirm>,
    pub show_help: bool,
    pub quit: bool,
    /// Send BK when quitting (the default); false keeps the generator state.
    pub quit_break: bool,
    /// `shutdown` has run.
    stopped: bool,
    esc_at: Option<Instant>,
    session: Option<SessionLog>,
    pub script: Option<Script>,
    pub opts: Options,
    next_id: u64,
    /// Batch ids queued by the line being submitted.
    queued: Vec<u64>,
    zrun: Option<ZRun>,
    zlast: Option<ZLast>,
    /// Kind and frequency of the running `:zpoint`.
    zpoint_kind: Option<(Kind, f64)>,
}

/// Shuts the worker down with BK when dropped, unless `App::shutdown`
/// already ran. Covers panics in the event loop.
pub struct ShutdownGuard(pub App);

impl Drop for ShutdownGuard {
    fn drop(&mut self) {
        if let Err(problems) = self.0.shutdown(true) {
            for p in problems {
                eprintln!("solartron: {p}");
            }
        }
    }
}

/// One reading as text, e.g. `freq +1.0000 kHz  V1 a +1.2 µV  V1 b -3.4 µV  error 81`.
fn reading_text(l: &ParLabels, r: &Reading) -> String {
    let mut s = String::new();
    if let Some(v) = r.variable {
        s.push_str(&format!("{} {}  ", l.var.0, fmt_si(v, l.var.1)));
    }
    s.push_str(&format!(
        "{} {}  {} {}",
        l.p1.0,
        fmt_si(r.par1, l.p1.1),
        l.p2.0,
        fmt_si(r.par2, l.p2.1)
    ));
    if r.err1 != 0 {
        s.push_str(&format!("  error {:02}", r.err1));
    }
    match r.limits {
        Some(1) => s.push_str("  limit HI"),
        Some(-1) => s.push_str("  limit LO"),
        _ => {}
    }
    s
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".into())
}

impl App {
    pub fn new(dev: Device, opts: Options) -> App {
        let session = SessionLog::open(&opts.log_dir);
        let mut app = App {
            dev,
            log: VecDeque::new(),
            log_scroll: 0,
            input: LineEditor::default(),
            confirm: None,
            show_help: false,
            quit: false,
            quit_break: true,
            stopped: false,
            esc_at: None,
            session: None,
            script: None,
            opts,
            next_id: 0,
            queued: Vec::new(),
            zrun: None,
            zlast: None,
            zpoint_kind: None,
        };
        match session {
            Ok(s) => {
                let p = s.path.display().to_string();
                app.session = Some(s);
                app.log(LogKind::Info, format!("session log: {p}"));
            }
            Err(e) => app.log(LogKind::Error, format!("no session log: {e}")),
        }
        app.log(
            LogKind::Info,
            "settings are unknown until set; :reset loads defaults, :sync reads them, F1 help"
                .into(),
        );
        app
    }

    pub fn log(&mut self, kind: LogKind, text: String) {
        match kind {
            LogKind::Error => tracing::error!("{text}"),
            LogKind::Warn => tracing::warn!("{text}"),
            _ => {}
        }
        self.session_line(kind.tag(), &text);
        self.log.push_back(LogLine {
            time: local_time("%H:%M:%S"),
            kind,
            text,
        });
        while self.log.len() > MAX_LOG {
            self.log.pop_front();
        }
    }

    /// Write to the session log file; the first failure is shown once.
    fn session_line(&mut self, tag: &str, text: &str) {
        let Some(s) = &mut self.session else {
            return;
        };
        if let Err(e) = s.line(tag, text) {
            let msg = format!("session log stopped: {e}");
            tracing::error!("{msg}");
            self.log.push_back(LogLine {
                time: local_time("%H:%M:%S"),
                kind: LogKind::Error,
                text: msg,
            });
        }
    }

    fn send(&mut self, r: Request) -> CmdResult {
        self.dev
            .req
            .send(r)
            .map_err(|_| "I/O worker has stopped".to_string())
    }

    fn batch_id(&mut self) -> u64 {
        self.next_id += 1;
        self.queued.push(self.next_id);
        self.next_id
    }

    fn send_batch(&mut self, cmds: Vec<Command>) -> CmdResult {
        if cmds.is_empty() {
            return Ok(());
        }
        let id = self.batch_id();
        self.send(Request::Commands {
            id,
            cmds,
            verify: self.opts.verify,
        })
    }

    /// Which commands produce multi-line output that must be collected.
    fn collect_kind(c: &Command) -> Option<(&'static str, bool, Option<usize>)> {
        (c.key() == "FO").then_some(("file", true, None))
    }

    /// Every instrument command goes through here.
    fn send_cmds(&mut self, cmds: Vec<Command>) -> CmdResult {
        if let Some(code) = self.dev.fault
            && cmds.iter().any(fra1260::switches_generator_on)
        {
            return Err(format!("generator fault {code:02} latched: :ack first"));
        }
        // route commands that produce multi-line output through Collect
        let mut batch = Vec::new();
        for c in cmds {
            match Self::collect_kind(&c) {
                Some((title, file, max_lines)) => {
                    self.send_batch(std::mem::take(&mut batch))?;
                    let id = self.batch_id();
                    self.send(Request::Collect {
                        id,
                        cmd: c,
                        title: title.into(),
                        file,
                        max_lines,
                    })?;
                }
                None => batch.push(c),
            }
        }
        self.send_batch(batch)
    }

    fn cmd_str(&mut self, text: &str) -> CmdResult {
        let cmds = parse_line(text).map_err(|e| e.to_string())?;
        self.send_cmds(cmds)
    }

    /// Execute one line typed by the user or read from a script. Stops at
    /// the first segment that fails.
    pub fn submit(&mut self, line: &str, from_script: bool) -> CmdResult {
        self.queued.clear();
        let r = self.submit_segments(line.trim(), from_script);
        if from_script && let Some(sc) = self.script.as_mut() {
            sc.pending.append(&mut self.queued);
        }
        r
    }

    fn submit_segments(&mut self, line: &str, from_script: bool) -> CmdResult {
        let mut batch: Vec<&str> = Vec::new();
        for seg in line.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if seg.starts_with(':') {
                if !batch.is_empty() {
                    self.cmd_str(&batch.join(";"))?;
                    batch.clear();
                }
                self.app_command(seg, from_script)?;
            } else {
                batch.push(seg);
            }
        }
        if batch.is_empty() {
            return Ok(());
        }
        self.cmd_str(&batch.join(";"))
    }

    fn submit_logged(&mut self, line: &str) {
        if let Err(e) = self.submit(line, false) {
            self.log(LogKind::Error, e);
        }
    }

    fn app_command(&mut self, seg: &str, from_script: bool) -> CmdResult {
        let name = seg.split_whitespace().next().unwrap_or("");
        // the rest of the segment, for commands that take a path
        let rest = seg[name.len()..].trim();
        let args: Vec<&str> = rest.split_whitespace().collect();
        let a0 = args.first().copied().unwrap_or("");
        match name {
            ":help" | ":h" | ":?" => self.help(a0),
            ":state" => {
                self.dump_state();
                Ok(())
            }
            ":errors" => self.cmd_str(fra1260::ERROR_QUERY),
            ":idn" => self.cmd_str(fra1260::IDENTIFY),
            ":break" => self.cmd_str(fra1260::BREAK),
            ":ack" => {
                match self.dev.fault.take() {
                    Some(code) => self.log(
                        LogKind::Ok,
                        format!("generator fault {code:02} acknowledged"),
                    ),
                    None => self.log(LogKind::Info, "no generator fault latched".into()),
                }
                Ok(())
            }
            ":record" => self.record_command(rest),
            ":chart" => {
                let dev = &mut self.dev;
                match a0 {
                    "xy" | "nyquist" => dev.chart_mode = ChartMode::Xy,
                    "time" => dev.chart_mode = ChartMode::Time,
                    "bode" => dev.chart_mode = ChartMode::Bode,
                    "clear" => dev.clear_chart(),
                    _ => return Err(":chart time|xy|bode|clear".into()),
                }
                Ok(())
            }
            ":time" => {
                let t = if a0.is_empty() {
                    local_time("%H,%M")
                } else {
                    a0.replace(':', ",")
                };
                self.cmd_str(&format!("TM{t}"))
            }
            ":local" => self.send(Request::GoToLocal),
            ":lockout" => self.send(Request::LocalLockout),
            ":unlock" => {
                self.send(Request::RemoteEnable(false))?;
                self.send(Request::RemoteEnable(true))
            }
            ":clear" => self.send(Request::Clear),
            ":poll" => {
                let on = a0 != "off";
                self.dev.polling = on;
                self.send(Request::SetPolling(on))?;
                let state = if on { "on" } else { "off" };
                self.log(LogKind::Info, format!("polling {state}"));
                Ok(())
            }
            ":verify" => {
                self.opts.verify = a0 != "off";
                let state = if self.opts.verify { "on" } else { "off" };
                self.log(LogKind::Info, format!("verify {state}"));
                Ok(())
            }
            ":script" => self.start_script(rest),
            ":wait" => self.wait(a0),
            ":waitfor" => self.waitfor(&args),
            ":quit" | ":q" | ":exit" => {
                self.request_quit();
                Ok(())
            }
            ":status" => {
                let n = if a0.is_empty() { "1" } else { a0 };
                self.cmd_str(&format!("ST{n}"))
            }
            ":sync" => self.sync(),
            ":zmeas" => self.zmeas(&args),
            ":zcal" => self.zcal(&args),
            ":zpoint" => self.zpoint(&args),
            // internal steps of the z macros, not in APP_COMMANDS
            ":_zswept" => {
                self.zswept();
                Ok(())
            }
            ":_zdone" => {
                self.zdone();
                Ok(())
            }
            ":_zpoint" => self.zpoint_result(),
            ":measure" => self.cmd_str("OP2,1;OS0;RE"),
            ":single" => self.cmd_str("SI"),
            ":run" => self.cmd_str("RE"),
            ":hold" => self.cmd_str("HS"),
            ":stop" => self.cmd_str("BK"),
            ":sweep" => self.sweep(&args),
            ":file" => match a0 {
                "read" => {
                    let path = rest["read".len()..].trim();
                    self.dev.file_csv = (!path.is_empty()).then(|| PathBuf::from(path));
                    // the history file is listed through the GPIB data output
                    let pre = if self.dev.state.get_int("OP2") == Some(1) {
                        ""
                    } else {
                        "OP2,1;"
                    };
                    self.cmd_str(&format!("{pre}FO"))
                }
                "plot" => {
                    self.plot_file();
                    Ok(())
                }
                "clear" => self.cmd_str("FC"),
                "info" => self.cmd_str("FP0?;FP1?;NR?;NA?"),
                _ => Err(":file read [csv]|plot|clear|info".into()),
            },
            ":selftest" => {
                self.log(
                    LogKind::Info,
                    "self test started (*TST?); it takes about 2 minutes and blocks other \
                     commands (BREAK stops waiting)"
                        .into(),
                );
                self.cmd_str(fra1260::SELF_TEST)
            }
            ":reset" => self.cmd_str("TT2"),
            ":init" => self.confirm_init(
                "TT1",
                "1260 initialise: reset all settings AND erase the history file, stores and programs?",
                from_script,
            ),
            ":store" => self.cmd_str(&format!("SS{a0}")),
            ":recall" => self.cmd_str(&format!("RS{a0}")),
            ":delstore" => self.cmd_str(&format!("CS{a0}")),
            _ => Err(format!("unknown command {name} (try :help)")),
        }
    }

    fn wait(&mut self, arg: &str) -> CmdResult {
        let d = arg
            .parse::<f64>()
            .ok()
            .and_then(|s| Duration::try_from_secs_f64(s).ok())
            .ok_or_else(|| format!(":wait seconds: '{arg}' is not a duration"))?;
        let sc = self
            .script
            .as_mut()
            .ok_or(":wait only works inside scripts")?;
        sc.wait = Wait::Until(Instant::now() + d);
        Ok(())
    }

    /// `:waitfor what [timeout_s]`. Without a timeout it waits until the
    /// event, a bus error, `:poll off`, BREAK or a generator fault.
    fn waitfor(&mut self, args: &[&str]) -> CmdResult {
        let usage = ":waitfor sweep|measure|reading|file|plot|program [timeout s]";
        let what = match args.first().copied() {
            Some("reading") => WaitFor::Reading,
            Some("sweep") => WaitFor::Status(fra_status::END_SWEEP),
            Some("measure") => WaitFor::Status(fra_status::END_MEASURE),
            Some("plot") => WaitFor::Status(fra_status::END_PLOT),
            Some("file") => WaitFor::Status(fra_status::END_FILE),
            Some("program") => WaitFor::Status(fra_status::END_PROGRAM),
            _ => return Err(usage.into()),
        };
        let deadline = match args.get(1) {
            None => None,
            Some(t) => {
                let d = t
                    .parse::<f64>()
                    .ok()
                    .and_then(|s| Duration::try_from_secs_f64(s).ok())
                    .ok_or_else(|| format!("{usage}: '{t}' is not a duration"))?;
                Some(Instant::now() + d)
            }
        };
        if args.len() > 2 {
            return Err(usage.into());
        }
        let sc = self
            .script
            .as_mut()
            .ok_or(":waitfor only works inside scripts")?;
        sc.wait = Wait::For { what, deadline };
        Ok(())
    }

    /// Run built-in script lines; `cleanup` runs after them and on abort.
    /// Inside a running script the lines (and the cleanup after them) are
    /// inserted where the script is, so macros work in scripts too.
    fn run_macro(&mut self, name: &str, lines: Vec<String>, cleanup: Vec<String>) {
        match self.script.as_mut() {
            Some(sc) => {
                for l in lines.iter().chain(&cleanup).rev() {
                    sc.lines.push_front(l.clone());
                }
                sc.cleanup.splice(0..0, cleanup);
            }
            None => {
                let mark = self.dev.mark();
                self.run_script(Script::new(name.to_string(), lines.into(), cleanup, mark));
            }
        }
    }

    /// The native set-up line every z command sends first.
    fn zprepare_line(&mut self, s: &ZSetup) -> String {
        let ch = s.ch;
        let coupling = u8::from(s.ac);
        self.log(
            LogKind::Info,
            format!(
                "impedance set-up: Z = V{ch}/I as R,X; V{ch} differential, {} coupled; \
                 auto ranges; {} V rms; {} s integration",
                if s.ac { "ac" } else { "dc" },
                s.amp,
                s.int
            ),
        );
        format!(
            "IP{ch},1;OU{ch},0;DC{ch},{coupling};RA{ch},0;RA3,0;SO{ch},3;CZ0;\
             GT0;VB0;VA{};IS{};OP2,1;OS0",
            s.amp, s.int
        )
    }

    /// `name` -> `:record start <log_dir>/name.csv`; a name with `/` or
    /// ending in `.csv` is a path.
    fn zrecord_line(&self, name: &str) -> String {
        let path = if name.contains('/') || name.ends_with(".csv") {
            PathBuf::from(name)
        } else {
            self.opts.log_dir.join(format!("{name}.csv"))
        };
        format!(":record start {}", path.display())
    }

    /// Record, sweep, wait, then stop and log the plot command.
    fn zrecord_macro(&mut self, name: &str, record: &str, setup: ZSetup, role: ZRole) {
        let s = setup.sweep;
        let lines = vec![
            self.zprepare_line(&setup),
            self.zrecord_line(record),
            format!(":sweep log {} {} {}", s.start, s.end, s.points),
            ":run".into(),
            ":waitfor sweep".into(),
            ":_zswept".into(),
        ];
        self.zrun = Some(ZRun {
            role,
            setup,
            file: None,
        });
        self.run_macro(
            name,
            lines,
            vec![
                ":record stop".into(),
                ":sweep off".into(),
                ":stop".into(),
                ":_zdone".into(),
            ],
        );
    }

    /// `:zmeas kind [values] [name] [options]`.
    fn zmeas(&mut self, args: &[&str]) -> CmdResult {
        let usage = format!(
            ":zmeas kind [values] [name] [amp=V int=s range=f1:f2 points=N v1|v2 ac|dc]; \
             kinds: {} (a name cannot be a number)",
            kind_names()
        );
        let z = ZArgs::parse(args, &["amp", "int", "range", "points"])?;
        let (kind, name) = match z.words[..] {
            [k] => (k, None),
            [k, n] => (k, Some(n)),
            _ => return Err(usage),
        };
        let kind = Kind::parse(kind).ok_or(usage)?;
        check_values(kind, &z.values)?;
        let (sweep, warning) = match z.range {
            Some(r) => impedance::parse_range(r, z.points)?,
            None => {
                let (mut s, w) = impedance::sweep_for(kind, &z.values);
                if let Some(n) = z.points {
                    s.points = n;
                }
                (s, w)
            }
        };
        if let Some(w) = warning {
            self.log(LogKind::Warn, w);
        }
        self.log(
            LogKind::Info,
            format!(
                ":zmeas {} ({}): {} → {}, {} points",
                kind.name(),
                kind.describe(),
                fmt_si(sweep.start, "Hz"),
                fmt_si(sweep.end, "Hz"),
                sweep.points
            ),
        );
        let record = name.map_or_else(
            || format!("{}-{}", kind.name(), local_time("%Y%m%d-%H%M%S")),
            str::to_string,
        );
        let setup = z.setup(kind, sweep);
        self.zrecord_macro(":zmeas", &record, setup, ZRole::Dut);
        Ok(())
    }

    /// `:zcal short|open [name]`: the last `:zmeas` again, with the leads
    /// shorted or open.
    fn zcal(&mut self, args: &[&str]) -> CmdResult {
        let usage = ":zcal short|open [name]   (repeats the last :zmeas set-up and range)";
        let (role, name) = match args {
            ["short"] => (ZRole::Short, None),
            ["open"] => (ZRole::Open, None),
            ["short", n] => (ZRole::Short, Some(*n)),
            ["open", n] => (ZRole::Open, Some(*n)),
            _ => return Err(usage.into()),
        };
        let setup = self
            .zlast
            .as_ref()
            .map(|l| l.setup)
            .ok_or(":zcal needs a finished :zmeas in this session first")?;
        let (word, connect) = match role {
            ZRole::Short => ("short", "connect the leads' HI and LO clips together"),
            _ => (
                "open",
                "leave the clips open, in the same position as with the DUT",
            ),
        };
        self.log(LogKind::Info, format!(":zcal {word}: {connect}"));
        let record = name.map_or_else(
            || format!("{word}-{}", local_time("%Y%m%d-%H%M%S")),
            str::to_string,
        );
        self.zrecord_macro(":zcal", &record, setup, role);
        Ok(())
    }

    /// `:_zswept`: the sweep ended; remember the file it went to.
    fn zswept(&mut self) {
        let file = self.dev.recorder.as_ref().map(|r| r.path.clone());
        if let Some(run) = self.zrun.as_mut() {
            run.file = file;
        }
    }

    /// `:_zdone`: after the recording stopped, log the plot command.
    fn zdone(&mut self) {
        // also runs a second time from an enclosing script's cleanup
        let Some(run) = self.zrun.take() else {
            return;
        };
        let Some(file) = run.file else {
            self.log(
                LogKind::Warn,
                "impedance sweep did not finish: nothing to plot".into(),
            );
            return;
        };
        match run.role {
            ZRole::Dut => {
                self.zlast = Some(ZLast {
                    setup: run.setup,
                    dut: file,
                    short: None,
                    open: None,
                });
            }
            ZRole::Short | ZRole::Open => {
                let Some(last) = self.zlast.as_mut() else {
                    return;
                };
                match run.role {
                    ZRole::Short => last.short = Some(file),
                    _ => last.open = Some(file),
                }
            }
        }
        let Some(last) = &self.zlast else {
            return;
        };
        let mut cmd = format!(
            "plot: uv run visualize/plot_impedance.py {} --model {}",
            shell_path(&last.dut),
            last.setup.kind.name()
        );
        for (flag, p) in [("--short", &last.short), ("--open", &last.open)] {
            if let Some(p) = p {
                cmd.push_str(&format!(" {flag} {}", shell_path(p)));
            }
        }
        self.log(LogKind::Ok, cmd);
    }

    /// `:zpoint kind [values] [f=Hz] [options]`: one measurement, then
    /// generator off; logs the equivalent values.
    fn zpoint(&mut self, args: &[&str]) -> CmdResult {
        let kinds: Vec<&str> = Kind::ALL
            .iter()
            .filter(|k| k.single_point())
            .map(|k| k.name())
            .collect();
        let usage = format!(
            ":zpoint kind [values] [f=Hz] [amp=V int=s v1|v2 ac|dc]; kinds: {}",
            kinds.join(" ")
        );
        let z = ZArgs::parse(args, &["amp", "int", "f"])?;
        let kind = match z.words[..] {
            [k] => Kind::parse(k).filter(|k| k.single_point()).ok_or(usage)?,
            _ => return Err(usage),
        };
        check_values(kind, &z.values)?;
        let f =
            z.f.unwrap_or_else(|| impedance::point_freq(kind, &z.values));
        let setup = z.setup(kind, Sweep::default_range());
        let lines = vec![
            self.zprepare_line(&setup),
            ":sweep off".into(),
            format!("FR{f}"),
            ":single".into(),
            ":waitfor reading".into(),
            ":_zpoint".into(),
        ];
        self.zpoint_kind = Some((kind, f));
        self.run_macro(":zpoint", lines, vec![":stop".into()]);
        Ok(())
    }

    /// `:_zpoint`: equivalent values of the reading that just arrived.
    fn zpoint_result(&mut self) -> CmdResult {
        let (kind, f) = self.zpoint_kind.take().ok_or(":_zpoint without :zpoint")?;
        let (r, _) = self.dev.last_reading.ok_or("no reading arrived")?;
        let l = self.dev.labels();
        if l.p1.0 != "Z'" || l.p2.0 != "Z\"" {
            return Err(format!(
                "the reading is {}, {}, not Z', Z\": the set-up did not take",
                l.p1.0, l.p2.0
            ));
        }
        if r.err1 != 0 {
            self.log(
                LogKind::Warn,
                format!(
                    "the reading carries error {:02}: values may be wrong",
                    r.err1
                ),
            );
        }
        let f = r.variable.unwrap_or(f);
        match impedance::equivalents(kind, f, r.par1, r.par2) {
            Ok(values) => self.log(
                LogKind::Ok,
                format!(
                    "{} at {}: {}",
                    kind.name(),
                    fmt_si(f, "Hz"),
                    values.join(", ")
                ),
            ),
            Err(e) => self.log(LogKind::Warn, e),
        }
        Ok(())
    }

    /// `:sweep log|lin f1 f2 [points]` / `:sweep off`.
    fn sweep(&mut self, args: &[&str]) -> CmdResult {
        let usage = ":sweep log|lin f1 f2 [points] | off";
        let mode = args.first().copied().unwrap_or("");
        if matches!(mode, "off" | "stop") {
            return self.cmd_str("SW0");
        }
        let sw = match mode {
            "log" => "SW2",
            "lin" => "SW1",
            _ => return Err(usage.into()),
        };
        if args.len() == 1 {
            return self.cmd_str(sw);
        }
        let f: Vec<f64> = args[1..]
            .iter()
            .filter_map(|s| s.parse::<f64>().ok())
            .collect();
        if f.len() < 2 || f.len() != args.len() - 1 {
            return Err(usage.into());
        }
        let (lo, hi, down) = if f[0] > f[1] {
            (f[1], f[0], 1)
        } else {
            (f[0], f[1], 0)
        };
        let mut cmd = format!("{sw};FM{lo};FX{hi};SD{down}");
        if let Some(n) = f.get(2) {
            let pts = if mode == "log" { "SF" } else { "LF" };
            cmd.push_str(&format!(";{pts}{n}"));
        }
        self.cmd_str(&cmd)
    }

    /// Query every setting; the replies update the shadow state.
    fn sync(&mut self) -> CmdResult {
        let cmds: Vec<Command> = catalog::CATALOG
            .iter()
            .filter(|s| s.setting)
            .map(|s| Command {
                spec: s,
                arg: String::new(),
                query: true,
            })
            .collect();
        self.log(
            LogKind::Info,
            format!("reading back {} settings…", cmds.len()),
        );
        let id = self.batch_id();
        self.send(Request::Commands {
            id,
            cmds,
            verify: false,
        })
    }

    fn confirm_init(&mut self, cmd: &str, prompt: &str, from_script: bool) -> CmdResult {
        if from_script || self.opts.no_confirm {
            return self.cmd_str(cmd);
        }
        let c = parse_line(cmd).map_err(|e| e.to_string())?;
        self.confirm = Some(Confirm {
            prompt: prompt.into(),
            yes: Action::Send(c),
            alt: None,
        });
        Ok(())
    }

    fn plot_file(&mut self) {
        let dev = &mut self.dev;
        if dev.file_data.is_empty() {
            self.log(LogKind::Warn, "no file data yet: use :file read".into());
            return;
        }
        dev.points = dev
            .file_data
            .iter()
            .enumerate()
            .map(|(i, r)| Point {
                t: i as f64,
                var: r.variable,
                p1: r.par1,
                p2: r.par2,
            })
            .collect();
        let n = dev.points.len();
        self.log(LogKind::Info, format!("chart shows {n} file results"));
    }

    /// `:record start [path]` (the path may contain spaces) or `:record stop`.
    fn record_command(&mut self, rest: &str) -> CmdResult {
        let (verb, path) = rest.split_once(' ').unwrap_or((rest, ""));
        match verb {
            "" | "start" => {
                if let Some(r) = self.dev.recorder.take() {
                    self.finish_recording(r);
                }
                let path = match path.trim() {
                    "" => self
                        .opts
                        .log_dir
                        .join(format!("readings-{}.csv", local_time("%Y%m%d-%H%M%S"))),
                    p => PathBuf::from(p),
                };
                let r = Recorder::create(&path, &self.dev.labels())
                    .map_err(|e| format!("cannot record: {e}"))?;
                if r.path != path {
                    self.log(
                        LogKind::Warn,
                        format!("{} exists: not overwritten", path.display()),
                    );
                }
                self.log(LogKind::Ok, format!("recording to {}", r.path.display()));
                self.dev.recorder = Some(r);
                Ok(())
            }
            "stop" => {
                match self.dev.recorder.take() {
                    Some(r) => self.finish_recording(r),
                    None => self.log(LogKind::Warn, "not recording".into()),
                }
                Ok(())
            }
            _ => Err(":record start [file]|stop".into()),
        }
    }

    fn finish_recording(&mut self, r: Recorder) {
        let p = r.path.display().to_string();
        match r.finish() {
            Ok(n) => self.log(
                LogKind::Ok,
                format!("recording stopped: {n} readings in {p}"),
            ),
            Err(e) => self.log(LogKind::Error, format!("recording: {e}")),
        }
    }

    /// Called after the shadow state changed. When the result labels change,
    /// the chart is cleared and a recording continues in a new file, so no
    /// row sits under the wrong header.
    fn labels_changed(&mut self, before: &ParLabels) {
        let now = self.dev.labels();
        if &now == before {
            return;
        }
        if !self.dev.points.is_empty() {
            self.dev.clear_chart();
            self.log(
                LogKind::Info,
                "output parameters changed: chart cleared".into(),
            );
        }
        let Some(rec) = self.dev.recorder.take() else {
            return;
        };
        let base = rec.base.clone();
        self.finish_recording(rec);
        match Recorder::create(&base, &now) {
            Ok(r) => {
                self.log(
                    LogKind::Warn,
                    format!(
                        "output parameters changed: recording continues in {}",
                        r.path.display()
                    ),
                );
                self.dev.recorder = Some(r);
            }
            Err(e) => self.log(LogKind::Error, format!("recording stopped: {e}")),
        }
    }

    pub fn start_script(&mut self, path: &str) -> CmdResult {
        if self.script.is_some() {
            return Err("a script is already running (Esc to abort)".into());
        }
        let s = Script::load(path, self.dev.mark()).map_err(|e| format!("script {path}: {e}"))?;
        self.run_script(s);
        Ok(())
    }

    fn run_script(&mut self, s: Script) {
        self.log(
            LogKind::Info,
            format!("running script {} ({} lines)", s.name, s.lines.len()),
        );
        self.script = Some(s);
    }

    /// Stop the script and run its cleanup lines.
    fn abort_script(&mut self, reason: &str) {
        let Some(sc) = self.script.take() else {
            return;
        };
        self.log(
            LogKind::Error,
            format!("script {} aborted: {reason}", sc.name),
        );
        if sc.is_cleanup {
            self.log(
                LogKind::Error,
                "cleanup did not finish: check the instrument".into(),
            );
            return;
        }
        self.run_cleanup(sc);
    }

    fn run_cleanup(&mut self, sc: Script) {
        if sc.cleanup.is_empty() {
            return;
        }
        let mut c = Script::new(
            format!("{} cleanup", sc.name),
            sc.cleanup.into(),
            Vec::new(),
            self.dev.mark(),
        );
        c.is_cleanup = true;
        self.run_script(c);
    }

    fn help(&mut self, topic: &str) -> CmdResult {
        if topic.is_empty() {
            self.show_help = true;
            return Ok(());
        }
        let upper = topic.to_ascii_uppercase();
        let mut specs: Vec<_> = catalog::CATALOG
            .iter()
            .filter(|s| s.typed() == upper)
            .collect();
        if specs.is_empty() {
            specs = fra1260::by_mnemonic(&upper);
        }
        if !specs.is_empty() {
            for spec in specs {
                let query = if spec.setting {
                    "   (append ? to query)"
                } else {
                    ""
                };
                self.log(
                    LogKind::Info,
                    format!("{}  {}  (§{})", spec.typed(), spec.desc, spec.section),
                );
                self.log(
                    LogKind::Info,
                    format!("    argument: {}{query}", spec.arg_help()),
                );
                if let Some(def) = spec.default {
                    self.log(
                        LogKind::Info,
                        format!("    default: {}", spec.describe_arg(def)),
                    );
                }
            }
            return Ok(());
        }
        let t = topic.to_ascii_lowercase();
        if let Some(g) = catalog::GROUPS
            .iter()
            .find(|g| g.to_ascii_lowercase().starts_with(&t))
        {
            self.log(LogKind::Info, format!("── {g} ──"));
            let lines: Vec<String> = catalog::CATALOG
                .iter()
                .filter(|s| s.group == *g)
                .map(|s| format!("{:<5} {}  [{}]", s.typed(), s.desc, s.arg_help()))
                .collect();
            for l in lines {
                self.log(LogKind::Info, l);
            }
            return Ok(());
        }
        let found: Vec<String> = APP_COMMANDS
            .iter()
            .filter(|(n, _)| n.trim_start_matches(':') == t.trim_start_matches(':'))
            .map(|(n, desc)| format!("{n} {desc}"))
            .collect();
        if !found.is_empty() {
            for l in found {
                self.log(LogKind::Info, l);
            }
            if matches!(t.trim_start_matches(':'), "zmeas" | "zpoint" | "zcal") {
                for l in zhelp() {
                    self.log(LogKind::Info, l);
                }
            }
            return Ok(());
        }
        Err(format!("no help for '{topic}'"))
    }

    fn dump_state(&mut self) {
        let dev = &self.dev;
        let mut lines = Vec::new();
        for g in catalog::GROUPS {
            let items: Vec<String> = catalog::CATALOG
                .iter()
                .filter(|s| s.group == g && s.setting)
                .filter_map(|s| {
                    dev.state
                        .get(s.key)
                        .map(|v| format!("{}={}", s.typed(), s.describe_arg(v)))
                })
                .collect();
            if !items.is_empty() {
                lines.push(format!("{g}: {}", items.join(", ")));
            }
        }
        if lines.is_empty() {
            lines.push("no settings known yet".into());
        }
        for l in lines {
            self.log(LogKind::Info, l);
        }
    }

    fn request_quit(&mut self) {
        if self.opts.no_confirm {
            return self.perform(Action::Quit { break_first: true });
        }
        self.confirm = Some(Confirm {
            prompt: "Quit: 1260 generator off (y), keep generator state (k), cancel (n)".into(),
            yes: Action::Quit { break_first: true },
            alt: Some((
                'k',
                "keep generator state".to_string(),
                Action::Quit { break_first: false },
            )),
        });
    }

    fn perform(&mut self, a: Action) {
        match a {
            Action::Send(c) => {
                if let Err(e) = self.send_cmds(c) {
                    self.log(LogKind::Error, e);
                }
            }
            Action::Quit { break_first } => {
                self.quit = true;
                self.quit_break = break_first;
            }
        }
    }

    // ───────────────────────── keyboard ─────────────────────────

    pub fn on_key(&mut self, k: KeyEvent) {
        if k.kind == KeyEventKind::Release {
            return;
        }
        if let Some(c) = self.confirm.take() {
            match k.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => self.perform(c.yes),
                KeyCode::Char(ch) if c.alt.as_ref().is_some_and(|(a, _, _)| *a == ch) => {
                    if let Some((_, _, a)) = c.alt {
                        self.perform(a);
                    }
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => {
                    self.log(LogKind::Info, "cancelled".into())
                }
                _ => self.confirm = Some(c),
            }
            return;
        }
        if self.show_help {
            if matches!(k.code, KeyCode::Esc | KeyCode::F(1) | KeyCode::Char('q')) {
                self.show_help = false;
            }
            return;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Char('c') if ctrl => self.request_quit(),
            KeyCode::Char('u') if ctrl => self.input.set(String::new()),
            KeyCode::Char('l') if ctrl => self.log.clear(),
            KeyCode::Char('b') if ctrl => self.emergency_break(),
            KeyCode::Esc => {
                let now = Instant::now();
                // a fast double Esc arrives as Alt+Esc in most terminals
                if k.modifiers.contains(KeyModifiers::ALT)
                    || self
                        .esc_at
                        .is_some_and(|t| now - t < Duration::from_millis(800))
                {
                    self.esc_at = None;
                    self.emergency_break();
                } else {
                    self.esc_at = Some(now);
                    if self.script.is_some() {
                        self.abort_script("Esc");
                    }
                }
            }
            KeyCode::F(1) => self.show_help = true,
            KeyCode::F(2) => self.submit_logged("SI"),
            KeyCode::F(3) => {
                // RE only when the generator is known to be off
                let off = self.dev.state.get_int(fra1260::RUN) == Some(0);
                self.submit_logged(if off { "RE" } else { "BK" })
            }
            KeyCode::F(4) => self.submit_logged("HS"),
            KeyCode::F(5) => self.dev.chart_mode = self.dev.chart_mode.next(),
            KeyCode::F(6) => {
                let dev = &mut self.dev;
                dev.group_idx = (dev.group_idx + 1) % catalog::GROUPS.len();
            }
            KeyCode::F(7) => {
                let dev = &mut self.dev;
                let n = catalog::GROUPS.len();
                dev.group_idx = (dev.group_idx + n - 1) % n;
            }
            KeyCode::PageUp => {
                self.log_scroll = (self.log_scroll + 5).min(self.log.len().saturating_sub(1))
            }
            KeyCode::PageDown => self.log_scroll = self.log_scroll.saturating_sub(5),
            KeyCode::Enter => {
                let line = self.input.take();
                self.log_scroll = 0;
                self.submit_logged(&line);
            }
            KeyCode::Tab => self.complete(),
            KeyCode::Backspace => self.input.backspace(),
            KeyCode::Delete => self.input.delete(),
            KeyCode::Left => self.input.cursor = self.input.cursor.saturating_sub(1),
            KeyCode::Right => {
                self.input.cursor = (self.input.cursor + 1).min(self.input.text.chars().count())
            }
            KeyCode::Home => self.input.cursor = 0,
            KeyCode::End => self.input.cursor = self.input.text.chars().count(),
            KeyCode::Up => self.input.history_prev(),
            KeyCode::Down => self.input.history_next(),
            KeyCode::Char(ch) => self.input.insert(ch),
            _ => {}
        }
    }

    /// The worker drops what it is doing and sends BK; the outcome arrives
    /// as `BreakDone` or `BreakFailed`.
    fn emergency_break(&mut self) {
        if let Some(sc) = self.script.take() {
            self.log(
                LogKind::Warn,
                format!("script {} stopped by BREAK", sc.name),
            );
        }
        self.dev.break_flag.store(true, Ordering::SeqCst);
        self.log(LogKind::Warn, "BREAK requested".into());
    }

    fn latch_fault(&mut self, code: u32) {
        if self.dev.fault.is_none() {
            self.log(
                LogKind::Error,
                format!(
                    "generator fault {code:02} {}: BREAK, SI/RE refused until :ack",
                    fra_status::error_text(code)
                ),
            );
        }
        self.dev.fault = Some(code);
        if let Some(sc) = self.script.take() {
            self.log(
                LogKind::Error,
                format!("script {} aborted: generator fault {code:02}", sc.name),
            );
        }
        self.emergency_break();
    }

    /// The token being typed: the text after the last `;`.
    fn input_token(&self) -> String {
        let seg = self.input.text.rsplit(';').next().unwrap_or("");
        seg.trim_start().to_string()
    }

    /// Candidate completions for the current token.
    pub fn candidates(&self) -> Vec<String> {
        let tok = self.input_token();
        if tok.starts_with(':') {
            if tok.contains(' ') {
                return vec![];
            }
            let mut out: Vec<String> = Vec::new();
            for (n, _) in APP_COMMANDS {
                if n.starts_with(tok.as_str()) && !out.iter().any(|o| o == n) {
                    out.push(n.to_string());
                }
            }
            return out;
        }
        if tok.is_empty() || tok.len() > 5 {
            return vec![];
        }
        fra1260::complete(&tok)
    }

    fn complete(&mut self) {
        let cands = self.candidates();
        if cands.is_empty() {
            return;
        }
        let tok = self.input_token();
        let common = cands.iter().skip(1).fold(cands[0].clone(), |acc, c| {
            acc.chars()
                .zip(c.chars())
                .take_while(|(a, b)| a.eq_ignore_ascii_case(b))
                .map(|(a, _)| a)
                .collect()
        });
        if common.len() >= tok.len() && self.input.text.ends_with(&tok) {
            let keep = self.input.text.len() - tok.len();
            let mut s = self.input.text[..keep].to_string();
            s.push_str(&common);
            if cands.len() == 1 && common.starts_with(':') {
                s.push(' ');
            }
            self.input.set(s);
        }
    }

    // ───────────────────────── worker events ─────────────────────────

    pub fn drain_events(&mut self) {
        while let Ok(e) = self.dev.events.try_recv() {
            self.on_event(e);
        }
    }

    fn on_event(&mut self, e: Event) {
        match e {
            Event::Connected(s) => {
                self.log(LogKind::Info, format!("connected: {s}"));
                self.dev.connection = s;
            }
            Event::Info(s) => self.log(LogKind::Info, s),
            Event::TransportError { during, error } => {
                self.log(LogKind::Error, format!("bus: {during}: {error}"))
            }
            Event::Bus(ok) => {
                self.dev.bus_ok = ok;
                if ok {
                    self.log(LogKind::Ok, "instrument responding again".into());
                } else {
                    self.log(LogKind::Warn, "bus: instrument not responding".into());
                }
            }
            Event::Sent(s) => self.log(LogKind::Sent, s),
            Event::Reply { cmd, text } => self.on_reply(cmd, text),
            Event::Accepted(c) => {
                let before = self.dev.labels();
                // a new sweep (RE with a sweep enabled) gets a clean chart
                let new_sweep = c.key() == "RE"
                    && self.dev.state.get_int("SW").is_some_and(|v| v != 0)
                    && !self.dev.recycling();
                self.dev.state.apply(&c);
                if new_sweep && !self.dev.points.is_empty() {
                    self.dev.clear_chart();
                    self.log(LogKind::Info, "new sweep: chart cleared".into());
                }
                self.labels_changed(&before);
                if c.mnemonic() == "BK" || c.mnemonic() == "TT" {
                    let what = if c.arg.is_empty() {
                        c.spec.desc.to_string()
                    } else {
                        c.spec.describe_arg(&c.arg)
                    };
                    self.log(LogKind::Ok, format!("{} done ({what})", c.wire()));
                }
            }
            Event::Rejected { cmd, code } => {
                self.dev.last_error = Some((code, Instant::now()));
                self.log(
                    LogKind::Error,
                    format!(
                        "{} rejected: error {code:02} {}",
                        cmd.wire(),
                        fra_status::error_text(code)
                    ),
                );
            }
            Event::Unverified { cmd, reason } => {
                // it may have been executed
                if fra1260::switches_generator_on(&cmd) {
                    self.dev.state.set(fra1260::RUN, "1");
                }
                self.log(
                    LogKind::Warn,
                    format!(
                        "{} not verified ({reason}): settings panel not updated",
                        cmd.wire()
                    ),
                );
            }
            Event::InstrumentError(code) => self.on_instrument_error(code),
            Event::Reading(r) => self.on_reading(r),
            Event::Status(s) => self.on_status(s),
            Event::Collected {
                title,
                lines,
                readings,
            } => self.on_collected(title, lines, readings),
            Event::Unsolicited(s) => self.log(LogKind::Reply, s),
            Event::BatchStarted { id } => {
                let mark = self.dev.mark();
                if let Some(sc) = self.script.as_mut()
                    && sc.pending.contains(&id)
                {
                    sc.mark = mark;
                }
            }
            Event::BatchFinished { id, ok } => {
                let Some(sc) = self.script.as_mut() else {
                    return;
                };
                if !sc.pending.contains(&id) {
                    return;
                }
                sc.pending.retain(|p| *p != id);
                if !ok {
                    self.abort_script("instrument command failed");
                }
            }
            Event::BreakDone => {
                let bk = fra1260::parse_one(fra1260::BREAK).expect("BK is in the catalogue");
                self.dev.state.apply(&bk);
                self.log(LogKind::Ok, "BREAK done: generator off".into());
            }
            Event::BreakFailed(e) => {
                self.dev.state.unset(fra1260::RUN);
                self.log(
                    LogKind::Error,
                    format!("BREAK failed: {e}: generator state unknown"),
                );
            }
            Event::Stopped { .. } => {
                self.log(LogKind::Error, "I/O worker stopped".into());
            }
        }
    }

    fn on_instrument_error(&mut self, code: u32) {
        if fra_status::is_generator_fault(code) {
            return self.latch_fault(code);
        }
        let text = fra_status::error_text(code);
        // a measurement error arrives both inside the reading and via
        // the error query: report it once
        let repeat = self
            .dev
            .last_error
            .is_some_and(|(c, at)| c == code && at.elapsed() < Duration::from_secs(5));
        if repeat {
            self.dev.last_error = Some((code, Instant::now()));
        } else if fra_status::is_info(code) {
            self.log(LogKind::Ok, format!("instrument: {code:02} {text}"));
        } else {
            self.dev.last_error = Some((code, Instant::now()));
            self.log(LogKind::Warn, format!("instrument: error {code:02} {text}"));
        }
    }

    fn on_reply(&mut self, cmd: String, text: String) {
        let mut extra = String::new();
        if cmd == fra1260::ERROR_QUERY {
            if let Some(c) = fra_status::parse_code(&text) {
                extra = format!("  ({})", fra_status::error_text(c));
            }
        } else if cmd == fra1260::IDENTIFY {
            self.dev.version = Some(text.trim().to_string());
        } else if cmd == fra1260::SELF_TEST {
            // The manual says 1 = pass, but a real 1260 that showed TEST PASSED
            // replied "00": it follows IEEE 488.2 (0 = no failures).
            let passed = text.trim().parse::<i64>() == Ok(0);
            extra = if passed {
                "  (self test PASSED)".into()
            } else {
                "  (self test reports a failure: check the front panel and TS?)".into()
            };
            if passed {
                self.log(LogKind::Ok, "self test passed".into());
            }
        } else if let Ok(c) = fra1260::parse_one(&cmd)
            && c.query
            && c.spec.setting
            && let Some(v) = fra1260::reply_to_arg(c.spec, &text)
        {
            // the 1260 reports its settings: keep the shadow state exact
            extra = format!("  ({})", c.spec.describe_arg(&v));
            let before = self.dev.labels();
            self.dev.state.set(c.spec.key, v);
            self.labels_changed(&before);
        }
        self.log(LogKind::Reply, format!("{cmd} → {}{extra}", text.trim()));
    }

    fn on_status(&mut self, s: u8) {
        let rising = s & !self.dev.stb;
        for (bit, n) in self.dev.edges.iter_mut().enumerate() {
            if rising & (1 << bit) != 0 {
                *n += 1;
            }
        }
        if rising & fra_status::END_SWEEP != 0 {
            fra1260::sweep_finished(&mut self.dev.state);
            self.log(LogKind::Ok, "end of sweep".into());
        }
        if rising & fra_status::END_PLOT != 0 {
            self.log(LogKind::Ok, "end of plot".into());
        }
        if rising & fra_status::RQS != 0 {
            self.log(
                LogKind::Info,
                format!("service request (STB {s:08b}); re-arm with *SREn"),
            );
        }
        self.dev.stb = s;
    }

    fn on_reading(&mut self, r: Reading) {
        if fra_status::is_generator_fault(r.err1 as u32) {
            self.latch_fault(r.err1 as u32);
        }
        let dev = &mut self.dev;
        dev.reading_count += 1;
        let t = dev.t0.elapsed().as_secs_f64();
        dev.points.push_back(Point {
            t,
            var: r.variable,
            p1: r.par1,
            p2: r.par2,
        });
        while dev.points.len() > MAX_POINTS {
            dev.points.pop_front();
        }
        let mut msg = None;
        if r.err1 != 0 {
            let code = r.err1 as u32;
            if dev
                .last_error
                .map(|(c, at)| c != code || at.elapsed() > Duration::from_secs(5))
                .unwrap_or(true)
            {
                msg = Some(format!(
                    "reading error {code:02} {}",
                    fra_status::error_text(code)
                ));
            }
            dev.last_error = Some((code, Instant::now()));
        }
        let mut rec_err = None;
        if let Some(rec) = &mut dev.recorder
            && let Err(e) = rec.record(&r, t)
        {
            dev.recorder = None;
            rec_err = Some(format!("recording stopped: {e}"));
        }
        dev.last_reading = Some((r, Instant::now()));
        // Every reading goes to the session log file. Single results are
        // also shown on screen; a recycle stream would flood it.
        let text = reading_text(&dev.labels(), &r);
        if dev.recycling() {
            self.session_line(LogKind::Data.tag(), &text);
        } else {
            self.log(LogKind::Data, text);
        }
        if let Some(m) = msg {
            self.log(LogKind::Warn, m);
        }
        if let Some(m) = rec_err {
            self.log(LogKind::Error, m);
        }
    }

    fn on_collected(&mut self, title: String, lines: Vec<String>, readings: Vec<Reading>) {
        self.log(LogKind::Info, format!("── {title} ──"));
        for l in lines {
            self.log(LogKind::Reply, l);
        }
        if readings.is_empty() {
            return;
        }
        let l = self.dev.labels();
        let (n1, u1) = (&l.p1.0, l.p1.1);
        let (n2, u2) = (&l.p2.0, l.p2.1);
        let rows: Vec<String> = readings
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let lead = r
                    .variable
                    .map(|v| format!("{} {:>14}", l.var.0, fmt_si(v, l.var.1)))
                    .unwrap_or_default();
                format!(
                    "{:>4}  {lead}  {n1} {:>14}  {n2} {:>14}",
                    i + 1,
                    fmt_si(r.par1, u1),
                    fmt_si(r.par2, u2)
                )
            })
            .collect();
        for row in rows {
            self.log(LogKind::Data, row);
        }
        self.log(
            LogKind::Ok,
            format!("{} file results (:file plot to chart them)", readings.len()),
        );
        if let Some(path) = self.dev.file_csv.take() {
            match write_readings(&path, &l, &readings) {
                Ok(p) => self.log(LogKind::Ok, format!("file saved to {}", p.display())),
                Err(e) => self.log(
                    LogKind::Error,
                    format!("cannot write {}: {e}", path.display()),
                ),
            }
        }
        self.dev.file_data = readings;
    }

    /// Periodic work: watch the worker, run script lines.
    pub fn tick(&mut self) {
        self.check_worker();
        if self.confirm.is_some() {
            return;
        }
        let now = Instant::now();
        let dev = &self.dev;
        let Some(sc) = self.script.as_mut() else {
            return;
        };
        if !sc.pending.is_empty() {
            return;
        }
        let ready = match sc.wait {
            Wait::Idle => Ok(true),
            Wait::Until(t) => Ok(now >= t),
            Wait::For { what, deadline } => {
                let done = match what {
                    WaitFor::Reading => dev.reading_count > sc.mark.readings,
                    WaitFor::Status(bit) => {
                        let i = bit.trailing_zeros() as usize;
                        dev.edges[i] > sc.mark.edges[i]
                    }
                };
                if done {
                    Ok(true)
                } else if !dev.bus_ok {
                    Err("bus error while waiting".to_string())
                } else if !dev.polling {
                    Err(":poll off: the wait cannot end".to_string())
                } else if deadline.is_some_and(|d| now >= d) {
                    Err(":waitfor timed out".to_string())
                } else {
                    Ok(false)
                }
            }
        };
        match ready {
            Ok(false) => return,
            Err(reason) => return self.abort_script(&reason),
            Ok(true) => sc.wait = Wait::Idle,
        }
        match sc.lines.pop_front() {
            Some(line) => {
                self.log(LogKind::Info, format!("script: {line}"));
                if let Err(e) = self.submit(&line, true) {
                    self.abort_script(&e);
                }
            }
            None => {
                let sc = self.script.take().expect("script is running");
                self.log(LogKind::Ok, format!("script {} finished", sc.name));
                self.run_cleanup(sc);
            }
        }
    }

    /// A worker that ended without `Stopped` leaves the generator state unknown.
    fn check_worker(&mut self) {
        if !self
            .dev
            .worker
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            return;
        }
        let t = self.dev.worker.take().expect("checked above");
        let why = match t.join() {
            Ok(()) => "it ended".to_string(),
            Err(p) => format!("panic: {}", panic_text(p.as_ref())),
        };
        self.dev.state.unset(fra1260::RUN);
        self.abort_script("I/O worker stopped");
        self.log(
            LogKind::Error,
            format!("I/O worker stopped unexpectedly ({why}): generator state unknown"),
        );
    }

    /// Context help for the input line.
    pub fn hint(&self) -> String {
        let tok = self.input_token();
        let dev = &self.dev;
        if tok.is_empty() {
            return "type a command (e.g. FR1000) or :help; Tab completes; Esc Esc = BREAK".into();
        }
        if tok.starts_with(':') {
            let word = tok.split_whitespace().next().unwrap_or("");
            if let Some((n, desc)) = APP_COMMANDS.iter().find(|(n, _)| *n == word) {
                return format!("{n} {desc}");
            }
            return self.candidates().join("  ");
        }
        match fra1260::spec_for_token(&tok) {
            Some(spec) => {
                let cur = if spec.setting {
                    format!("   now: {}", dev.state.display(spec))
                } else {
                    String::new()
                };
                format!(
                    "{}: {}  [{}]{cur}",
                    spec.typed(),
                    spec.desc,
                    spec.arg_help()
                )
            }
            None if tok.len() >= 2 => format!("unknown mnemonic '{tok}'"),
            None => self.candidates().join(" "),
        }
    }

    /// Stop the worker: with `break_first` it sends BK, then it goes to
    /// local. Waits up to 5 s. Returns what went wrong, if anything. Runs once.
    pub fn shutdown(&mut self, break_first: bool) -> Result<(), Vec<String>> {
        if self.stopped {
            return Ok(());
        }
        self.stopped = true;
        let mut problems = Vec::new();
        if let Some(r) = self.dev.recorder.take()
            && let Err(e) = r.finish()
        {
            problems.push(format!("recording: {e}"));
        }
        match self.stop_worker(break_first) {
            Ok(()) => {}
            Err(mut p) => problems.append(&mut p),
        }
        for p in &problems {
            self.log(LogKind::Error, p.clone());
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }

    fn stop_worker(&mut self, break_first: bool) -> Result<(), Vec<String>> {
        let unknown = |why: &str| format!("generator state unknown: {why}");
        if self.dev.worker.is_none() {
            return Err(vec![unknown("the I/O worker had already stopped")]);
        }
        if self
            .dev
            .req
            .send(Request::Shutdown { break_first })
            .is_err()
        {
            return Err(vec![unknown("the I/O worker has stopped")]);
        }
        // after the request, so the worker finds it when it drops its queue
        if break_first {
            self.dev.break_flag.store(true, Ordering::SeqCst);
        }
        let deadline = Instant::now() + SHUTDOWN_WAIT;
        let (bk, gtl) = loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.dev.events.recv_timeout(left) {
                Ok(Event::Stopped { bk, gtl }) => break (bk, gtl),
                Ok(e) => self.on_event(e),
                Err(RecvTimeoutError::Timeout) => {
                    return Err(vec![unknown("the I/O worker did not stop within 5 s")]);
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(vec![unknown("the I/O worker ended without stopping")]);
                }
            }
        };
        let mut problems = Vec::new();
        if let Some(Err(e)) = bk {
            problems.push(unknown(&format!("BK failed: {e}")));
        }
        if let Err(e) = gtl {
            problems.push(format!(
                "front panel may still be in remote: go-to-local failed: {e}"
            ));
        }
        let t = self.dev.worker.take().expect("checked above");
        if let Err(p) = t.join() {
            problems.push(format!("I/O worker panicked: {}", panic_text(p.as_ref())));
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(problems)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::sim1260::{Sim1260, SimHooks};
    use crate::worker::{self, WorkerConfig};

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("solartron-{name}-{}", std::process::id()));
        if d.exists() {
            std::fs::remove_dir_all(&d).unwrap();
        }
        d
    }

    fn app(name: &str) -> (App, Receiver<Request>) {
        let (tx, rx) = crossbeam_channel::unbounded();
        let (_ev_tx, ev_rx) = crossbeam_channel::unbounded();
        let app = App::new(
            Device::new(WorkerHandle {
                req: tx,
                events: ev_rx,
                break_flag: Arc::default(),
                thread: None,
            }),
            Options {
                no_confirm: true,
                verify: false,
                log_dir: temp_dir(name),
            },
        );
        (app, rx)
    }

    fn sim_app(sim: Sim1260, name: &str) -> (App, Arc<SimHooks>) {
        let hooks = sim.hooks();
        let h = worker::spawn(Box::new(sim), WorkerConfig::default());
        let mut a = App::new(
            Device::new(h),
            Options {
                no_confirm: true,
                verify: true,
                log_dir: temp_dir(name),
            },
        );
        // start-up ends with the format probe
        assert!(pump(&mut a, 5, |a| a.dev.state.get("OT").is_some()));
        (a, hooks)
    }

    fn pump(a: &mut App, secs: u64, until: impl Fn(&App) -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            a.drain_events();
            a.tick();
            if until(a) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    fn logged(a: &App, s: &str) -> bool {
        a.log.iter().any(|l| l.text.contains(s))
    }

    fn sent(h: &SimHooks, cmd: &str) -> bool {
        h.traffic().iter().any(|t| t == cmd)
    }

    fn wires(r: &Receiver<Request>) -> Vec<String> {
        let mut out = Vec::new();
        while let Ok(req) = r.try_recv() {
            match req {
                Request::Commands { cmds, .. } => out.extend(cmds.iter().map(Command::wire)),
                Request::Collect { cmd, .. } => out.push(format!("collect {}", cmd.wire())),
                _ => {}
            }
        }
        out
    }

    #[test]
    fn app_commands() {
        let (mut a, r) = app("commands");
        a.submit("FR1000; VA0.01", false).unwrap();
        assert_eq!(wires(&r), ["FR1000", "VA0.01"]);
        a.submit(":sweep log 1e5 1 30", false).unwrap();
        assert_eq!(wires(&r), ["SW2", "FM1", "FX100000", "SD1", "SF30"]);
        a.submit(":file read", false).unwrap();
        assert_eq!(wires(&r), ["OP2,1", "collect FO"]);
        assert!(a.submit(":nonsense", false).is_err());
        a.submit(":sync", false).unwrap();
        let w = wires(&r);
        assert!(w.contains(&"FR?".to_string()) && w.contains(&"RA1?".to_string()));
    }

    #[test]
    fn replies_update_state() {
        let (mut a, _r) = app("replies");
        a.on_event(Event::Reply {
            cmd: "FR?".into(),
            text: "+1.2340000E+03".into(),
        });
        assert_eq!(a.dev.state.get("FR"), Some("1234"));
        a.on_event(Event::Reply {
            cmd: "*IDN?".into(),
            text: " 1260 IMPEDANCE ANALYZER, SOLARTRON, 0, 0".into(),
        });
        assert!(a.dev.version.as_deref().unwrap().contains("1260"));
    }

    #[test]
    fn unverified_does_not_update_state() {
        let (mut a, _r) = app("unverified");
        a.on_event(Event::Unverified {
            cmd: fra1260::parse_one("FR1234").unwrap(),
            reason: "ER? after FR1234 (2 s): timeout".into(),
        });
        assert_eq!(a.dev.state.get("FR"), None);
        a.on_event(Event::Unverified {
            cmd: fra1260::parse_one("SI").unwrap(),
            reason: "timeout".into(),
        });
        assert_eq!(a.dev.state.get_int(fra1260::RUN), Some(1));
    }

    #[test]
    fn new_sweep_clears_chart() {
        let (mut a, _r) = app("chart");
        let point = Point {
            t: 0.0,
            var: Some(1000.0),
            p1: 0.1,
            p2: 0.0,
        };
        a.dev.points.push_back(point);
        let re = fra1260::parse_one("RE").unwrap();
        // RE without a sweep (plain recycle) keeps the chart
        a.on_event(Event::Accepted(re.clone()));
        assert_eq!(a.dev.points.len(), 1);
        a.on_event(Event::Accepted(fra1260::parse_one("BK").unwrap()));
        a.dev.state.set("SW", "2");
        a.on_event(Event::Accepted(re));
        assert!(a.dev.points.is_empty());
    }

    const ZSETUP: &str = "IP2,1;OU2,0;DC2,0;RA2,0;RA3,0;SO2,3;CZ0;GT0;VB0;VA1;IS1;OP2,1;OS0";

    fn script_lines(a: &App) -> Vec<String> {
        a.script.as_ref().unwrap().lines.iter().cloned().collect()
    }

    #[test]
    fn zmeas_queues_steps() {
        let (mut a, _r) = app("zmeas");
        a.submit(":zmeas rcp 1k 1u cellA", false).unwrap();
        let lines = script_lines(&a);
        assert_eq!(lines[0], ZSETUP);
        assert!(lines[1].starts_with(":record start") && lines[1].ends_with("cellA.csv"));
        let fc = 1.0 / (2.0 * std::f64::consts::PI * 1e3 * 1e-6);
        let (s, _) = impedance::sweep_for(Kind::Rcp, &[1e3, 1e-6]);
        assert!((s.start - fc * 100.0).abs() < 1e-6);
        assert_eq!(lines[2], format!(":sweep log {} 10 17", s.start));
        assert_eq!(&lines[3..], [":run", ":waitfor sweep", ":_zswept"]);
        assert_eq!(
            a.script.as_ref().unwrap().cleanup,
            [":record stop", ":sweep off", ":stop", ":_zdone"]
        );

        a.script = None;
        a.submit(
            ":zmeas c v1 ac amp=100m int=0.5 range=1k:100 points=7 cap",
            false,
        )
        .unwrap();
        let lines = script_lines(&a);
        assert_eq!(
            lines[0],
            "IP1,1;OU1,0;DC1,1;RA1,0;RA3,0;SO1,3;CZ0;GT0;VB0;VA0.1;IS0.5;OP2,1;OS0"
        );
        assert_eq!(lines[2], ":sweep log 1000 100 7");

        a.script = None;
        a.submit(":zmeas randles", false).unwrap();
        let lines = script_lines(&a);
        assert!(lines[1].contains("randles-"));
        assert_eq!(lines[2], ":sweep log 100000 10 20");

        for bad in [
            ":zmeas",
            ":zmeas x",
            ":zmeas rcp 1k",
            ":zmeas c a b",
            ":zmeas c f=1k",
            ":zmeas c amp=-1",
            ":zmeas c points=1",
            ":zmeas c range=1k",
        ] {
            assert!(a.submit(bad, false).is_err(), "{bad}");
        }
    }

    /// Pretend the running z sweep finished into `file`.
    fn finish_zrun(a: &mut App, file: &str) {
        a.zrun.as_mut().unwrap().file = Some(a.opts.log_dir.join(file));
        a.zdone();
        a.script = None;
    }

    #[test]
    fn zcal_repeats_the_last_zmeas() {
        let (mut a, _r) = app("zcal");
        let e = a.submit(":zcal short", false).unwrap_err();
        assert!(e.contains(":zmeas"), "{e}");
        assert!(a.submit(":zcal bogus", false).is_err());
        a.submit(":zmeas rcp 1k 1u amp=0.1 dut", false).unwrap();
        let dut = script_lines(&a);
        finish_zrun(&mut a, "dut.csv");
        let d = a.opts.log_dir.join("dut.csv").display().to_string();
        assert!(logged(
            &a,
            &format!("plot: uv run visualize/plot_impedance.py {d} --model rcp")
        ));
        a.submit(":zcal short s1", false).unwrap();
        assert!(logged(&a, "HI and LO clips together"));
        let cal = script_lines(&a);
        assert_eq!(cal[0], dut[0]);
        assert_eq!(cal[2], dut[2]);
        assert!(cal[1].ends_with("s1.csv"));
        finish_zrun(&mut a, "s1.csv");
        a.submit(":zcal open", false).unwrap();
        finish_zrun(&mut a, "o1.csv");
        let s = a.opts.log_dir.join("s1.csv").display().to_string();
        let o = a.opts.log_dir.join("o1.csv").display().to_string();
        assert!(logged(
            &a,
            &format!(
                "plot: uv run visualize/plot_impedance.py {d} --model rcp --short {s} --open {o}"
            )
        ));
    }

    #[test]
    fn zpoint_queues_steps() {
        let (mut a, _r) = app("zpoint");
        a.submit(":zpoint rcp 1k 1u", false).unwrap();
        let lines = script_lines(&a);
        assert_eq!(lines[0], ZSETUP);
        let fc = impedance::point_freq(Kind::Rcp, &[1e3, 1e-6]);
        assert_eq!(
            &lines[1..],
            [
                ":sweep off".to_string(),
                format!("FR{fc}"),
                ":single".into(),
                ":waitfor reading".into(),
                ":_zpoint".into()
            ]
        );
        a.script = None;
        a.submit(":zpoint c f=10k", false).unwrap();
        assert_eq!(script_lines(&a)[2], "FR10000");
        a.script = None;
        for bad in [":zpoint randles", ":zpoint rcp range=1:2", ":zpoint c x"] {
            assert!(a.submit(bad, false).is_err(), "{bad}");
        }
    }

    #[test]
    fn zpoint_against_the_simulator() {
        let (mut a, hooks) = sim_app(Sim1260::new(), "zpoint-sim");
        a.submit(":zpoint rcp int=0.01", false).unwrap();
        assert!(pump(&mut a, 10, |a| logged(
            a,
            "script :zpoint cleanup finished"
        )));
        assert!(!logged(&a, "aborted"));
        assert!(logged(&a, "rcp at"));
        // Randles cell 100 Ω + 1 kΩ ∥ 1 µF at 1 kHz, seen as one R ∥ C
        let (r, _) = a.dev.last_reading.unwrap();
        let w = 2.0 * std::f64::consts::PI * 1e3;
        let m = r.par1 * r.par1 + r.par2 * r.par2;
        let (rp, cp) = (m / r.par1, -r.par2 / m / w);
        let (g, b) = (1e-3, w * 1e-6);
        let d = g * g + b * b;
        let (zr, zx) = (100.0 + g / d, -b / d);
        let zm = zr * zr + zx * zx;
        assert!((rp / (zm / zr) - 1.0).abs() < 0.01, "Rp {rp}");
        assert!((cp / (-zx / zm / w) - 1.0).abs() < 0.01, "Cp {cp}");
        let t = hooks.traffic();
        let si = t.iter().position(|c| c == "SI").unwrap();
        assert!(t[si..].contains(&"BK".to_string()), "{t:?}");
        a.shutdown(true).unwrap();
    }

    #[test]
    fn zmeas_and_zcal_against_the_simulator() {
        let (mut a, _hooks) = sim_app(Sim1260::new(), "zmeas-sim");
        a.submit(":zmeas randles e2e int=0.01 range=10k:1k points=3", false)
            .unwrap();
        assert!(pump(&mut a, 20, |a| logged(a, "--model randles")));
        let dut = a.opts.log_dir.join("e2e.csv");
        let rows = std::fs::read_to_string(&dut).unwrap().lines().count();
        assert_eq!(rows, 4, "header and 3 points");
        assert!(pump(&mut a, 5, |a| a.script.is_none()));
        a.submit(":zcal short sh", false).unwrap();
        assert!(pump(&mut a, 20, |a| logged(a, "--short")));
        let sh = std::fs::read_to_string(a.opts.log_dir.join("sh.csv")).unwrap();
        assert_eq!(sh.lines().count(), 4);
        a.shutdown(true).unwrap();
    }

    #[test]
    fn aborted_zmeas_cleans_up() {
        let (mut a, hooks) = sim_app(Sim1260::new(), "zabort");
        a.submit(":zmeas r ab int=0.01", false).unwrap();
        assert!(pump(&mut a, 10, |_| sent(&hooks, "RE")));
        a.abort_script("Esc");
        assert!(pump(&mut a, 10, |a| logged(
            a,
            "script :zmeas cleanup finished"
        )));
        assert!(logged(&a, "did not finish: nothing to plot"));
        assert!(sent(&hooks, "BK") && sent(&hooks, "SW0"));
        assert!(a.dev.recorder.is_none() && a.zlast.is_none());
        a.shutdown(true).unwrap();
    }

    #[test]
    fn break_sets_flag_without_queueing() {
        let (mut a, r) = app("break");
        a.emergency_break();
        assert!(a.dev.break_flag.load(Ordering::SeqCst));
        assert!(wires(&r).is_empty());
    }

    #[test]
    fn wait_rejects_bad_durations() {
        let (mut a, _r) = app("wait");
        a.run_macro("w", vec![":wait 1".into()], Vec::new());
        for bad in ["inf", "-1", "1e30", "NaN", "x"] {
            assert!(a.submit(&format!(":wait {bad}"), true).is_err(), "{bad}");
        }
        a.submit(":wait 0.5", true).unwrap();
        assert!(a.submit(":waitfor sweep -1", true).is_err());
        a.submit(":waitfor sweep 2", true).unwrap();
    }

    #[test]
    fn record_path_may_contain_spaces() {
        let (mut a, _r) = app("spaces");
        let p = a.opts.log_dir.join("my data").join("x y.csv");
        a.submit(&format!(":record start {}", p.display()), false)
            .unwrap();
        assert_eq!(a.dev.recorder.as_ref().unwrap().path, p);
    }

    #[test]
    fn label_change_rotates_csv() {
        let (mut a, _r) = app("rotate");
        a.dev.state.set("SO", "1,3");
        a.dev.state.set("CZ", "0");
        let p = a.opts.log_dir.join("rot.csv");
        a.submit(&format!(":record start {}", p.display()), false)
            .unwrap();
        a.on_event(Event::Accepted(fra1260::parse_one("CZ1").unwrap()));
        let rotated = a.dev.recorder.as_ref().unwrap().path.clone();
        assert_eq!(rotated, a.opts.log_dir.join("rot-2.csv"));
        let first = std::fs::read_to_string(&p).unwrap();
        assert!(first.lines().next().unwrap().contains("Z'"));
        let second = std::fs::read_to_string(&rotated).unwrap();
        assert!(second.lines().next().unwrap().contains("|Z|"));
    }

    #[test]
    fn quit_without_confirm_sends_bk() {
        let (mut a, hooks) = sim_app(Sim1260::new(), "quit");
        a.submit("VA0.1;IS0.01;OP2,1;RE", false).unwrap();
        assert!(pump(&mut a, 5, |_| sent(&hooks, "RE")));
        a.request_quit();
        assert!(a.quit && a.quit_break);
        a.shutdown(a.quit_break).unwrap();
        let t = hooks.traffic();
        assert_eq!(t[t.len() - 2..], ["BK", "<GTL>"], "{t:?}");
    }

    #[test]
    fn guard_sends_bk_on_drop() {
        let (a, hooks) = sim_app(Sim1260::new(), "guard");
        drop(ShutdownGuard(a));
        let t = hooks.traffic();
        assert_eq!(t[t.len() - 2..], ["BK", "<GTL>"], "{t:?}");
    }

    #[test]
    fn waitfor_timeout_aborts() {
        let (mut a, hooks) = sim_app(Sim1260::new(), "timeout");
        a.run_macro("t", vec![":waitfor sweep 1".into()], vec![":stop".into()]);
        assert!(pump(&mut a, 5, |a| logged(a, "script t cleanup finished")));
        assert!(logged(&a, ":waitfor timed out"));
        assert!(sent(&hooks, "BK"));
        a.shutdown(true).unwrap();
    }

    #[test]
    fn generator_fault_latches() {
        let (mut a, hooks) = sim_app(Sim1260::new(), "fault");
        a.submit("VA0.1;IS0.01;OP2,1", false).unwrap();
        hooks.fault.store(22, Ordering::Relaxed);
        a.run_macro("f", vec![":single".into(), ":wait 30".into()], Vec::new());
        assert!(pump(&mut a, 5, |a| a.dev.fault == Some(22)
            && logged(a, "BREAK done")));
        assert!(logged(&a, "script f aborted: generator fault 22"));
        let t = hooks.traffic();
        let si = t.iter().position(|c| c == "SI").unwrap();
        assert!(t[si..].contains(&"BK".to_string()), "{t:?}");
        for cmd in ["RE", "SI", "NO2", ":run"] {
            let e = a.submit(cmd, false).unwrap_err();
            assert!(e.contains("latched"), "{cmd}: {e}");
        }
        pump(&mut a, 1, |_| false);
        assert!(!sent(&hooks, "RE"));
        a.submit(":ack", false).unwrap();
        a.submit("RE", false).unwrap();
        assert!(pump(&mut a, 5, |_| sent(&hooks, "RE")));
        a.shutdown(true).unwrap();
    }
}
