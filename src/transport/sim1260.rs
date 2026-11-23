//! Behavioural simulator of a 1260 measuring a Randles test cell
//! (Rs 100 Ω in series with Rct 1 kΩ ∥ Cdl 1 µF).
//!
//! It accepts the 1260 command set (validated with the shared catalogue),
//! answers `XX?` queries, makes single / recycled measurements and frequency,
//! amplitude and bias sweeps, keeps a history file and set-up stores, and
//! drives the status byte and event status register like the instrument.

use super::{TResult, Transport, TransportError};
use crate::protocol::command::{Command, CommandError};
use crate::protocol::fra1260::parse_one;
use crate::protocol::fra1260::readings::{encode_dump, fmt_float, format_ascii};
use crate::protocol::fra1260::status::*;
use crate::protocol::readings::{DumpAll, Reading};
use crate::protocol::spec::ArgKind;
use crate::protocol::state::ShadowState;
use std::collections::VecDeque;
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RS: f64 = 100.0;
const RCT: f64 = 1000.0;
const CDL: f64 = 1e-6;
const MAX_QUEUE: usize = 400;
const FILE_SIZE: usize = 405;

#[derive(Clone, Copy, Debug, PartialEq)]
struct C(f64, f64);

impl C {
    fn mul(self, o: C) -> C {
        C(self.0 * o.0 - self.1 * o.1, self.0 * o.1 + self.1 * o.0)
    }
    fn inv(self) -> C {
        let d = self.0 * self.0 + self.1 * self.1;
        if d == 0.0 {
            return C(f64::INFINITY, 0.0);
        }
        C(self.0 / d, -self.1 / d)
    }
    fn div(self, o: C) -> C {
        self.mul(o.inv())
    }
    fn abs(self) -> f64 {
        self.0.hypot(self.1)
    }
    fn deg(self) -> f64 {
        self.1.atan2(self.0).to_degrees()
    }
    fn scale(self, k: f64) -> C {
        C(self.0 * k, self.1 * k)
    }
}

/// Impedance of the test cell at frequency `f`.
fn cell_z(f: f64) -> C {
    let w = 2.0 * PI * f;
    // Rct ∥ Cdl = 1 / (1/Rct + jωC)
    let y = C(1.0 / RCT, w * CDL);
    C(RS, 0.0).add(y.inv())
}

impl C {
    fn add(self, o: C) -> C {
        C(self.0 + o.0, self.1 + o.1)
    }
}

struct Run {
    recycle: bool,
    /// Sweep points still to measure (empty = no sweep).
    points: VecDeque<f64>,
    sweeping: bool,
    next_at: Instant,
}

/// Knobs and counters that tests reach after the simulator has moved into a
/// worker.
#[derive(Debug, Default)]
pub struct SimHooks {
    /// Number of `*ESR?` queries received.
    pub esr_queries: AtomicUsize,
    /// Error code raised with the next measurement (0 = none).
    pub fault: AtomicU32,
    /// Leave `ER?` unanswered.
    pub mute_er: AtomicBool,
    /// Everything written, plus `<GTL>` for go-to-local and `<EOS ..>` for
    /// terminator changes.
    pub traffic: Mutex<Vec<String>>,
}

impl SimHooks {
    #[cfg(test)]
    pub fn traffic(&self) -> Vec<String> {
        self.traffic.lock().expect("sim traffic lock").clone()
    }

    fn log(&self, s: &str) {
        self.traffic
            .lock()
            .expect("sim traffic lock")
            .push(s.to_string());
    }
}

pub struct Sim1260 {
    st: ShadowState,
    out: VecDeque<String>,
    dump: VecDeque<Vec<u8>>,
    /// End of file / plot / sweep / measure / program bits.
    events: u8,
    esr: u8,
    ese: u8,
    sre: u8,
    rqs: bool,
    last_error: u32,
    run: Option<Run>,
    hold: bool,
    file: Vec<Reading>,
    file_ptr: usize,
    last: Option<Reading>,
    taken: u64,
    accepted: u64,
    stores: Vec<Option<ShadowState>>,
    clock0: Instant,
    clock_offset: f64,
    rng: u64,
    hooks: Arc<SimHooks>,
    /// The reply to `*TST?` and when it is due.
    self_test: Option<(Instant, String)>,
    self_test_time: Duration,
    /// End-of-string byte the reader stops at (`None`: EOI or timeout only).
    read_eos: Option<u8>,
}

impl Default for Sim1260 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sim1260 {
    pub fn new() -> Self {
        Sim1260 {
            st: ShadowState::defaults(),
            out: VecDeque::new(),
            dump: VecDeque::new(),
            events: 0,
            esr: 128, // power on
            ese: 0,
            sre: 0,
            rqs: false,
            last_error: 0,
            run: None,
            hold: false,
            file: Vec::new(),
            file_ptr: 0,
            last: None,
            taken: 0,
            accepted: 0,
            stores: vec![None; 17],
            clock0: Instant::now(),
            clock_offset: 0.0,
            rng: 0x1260_5EED,
            hooks: Arc::default(),
            self_test: None,
            self_test_time: Duration::from_millis(200),
            read_eos: Some(b'\n'),
        }
    }

    #[cfg(test)]
    pub fn hooks(&self) -> Arc<SimHooks> {
        self.hooks.clone()
    }

    /// How long `*TST?` takes before it replies.
    #[cfg(test)]
    pub fn with_self_test_time(mut self, d: Duration) -> Self {
        self.self_test_time = d;
        self
    }

    /// Start with a setting other than its default, as left by an earlier session.
    #[cfg(test)]
    pub fn with_setting(mut self, cmd: &str) -> Self {
        self.execute(cmd);
        self
    }

    /// The output terminator the OT setting selects, and whether EOI comes with it.
    fn terminator(&self) -> (&'static str, bool) {
        match self.int("OT") {
            0 => ("\r\n", false),
            2 => ("\r", false),
            3 => ("\r", true),
            _ => ("\r\n", true),
        }
    }

    fn noise(&mut self) -> f64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % 20_001) as f64 / 10_000.0 - 1.0
    }

    fn int(&self, k: &str) -> i64 {
        self.st.get_int(k).unwrap_or(0)
    }

    fn float(&self, k: &str) -> Option<f64> {
        self.st.get_f64(k)
    }

    fn push_line(&mut self, s: String) {
        if self.out.len() < MAX_QUEUE {
            self.out.push_back(s);
        }
    }

    fn error(&mut self, code: u32) {
        self.last_error = code;
        self.esr |= match code {
            1 | 2 => 32,
            3 | 61 => 16,
            _ => 8,
        };
    }

    fn stb(&self) -> u8 {
        let mut s = self.events;
        if !self.out.is_empty() || !self.dump.is_empty() {
            s |= MAV;
        }
        if self.esr & self.ese != 0 {
            s |= ESB;
        }
        if self.rqs {
            s |= RQS;
        }
        s
    }

    fn update_rqs(&mut self) {
        if !self.rqs && self.stb() & self.sre & !RQS != 0 {
            self.rqs = true;
        }
    }

    fn clock(&self) -> f64 {
        self.clock0.elapsed().as_secs_f64() + self.clock_offset
    }

    /// Time one measurement takes (shortened from the real instrument).
    fn measure_time(&self, f: f64) -> Duration {
        let is = self.float("IS").unwrap_or(0.2).max(0.01);
        let ms = self.float("MS").unwrap_or(0.0);
        let t = is.min(1.0) + ms.min(2.0) + (1.0 / f.max(1e-6)).min(2.0) * 0.5 + 0.02;
        Duration::from_secs_f64(t)
    }

    fn current_freq(&self) -> f64 {
        self.float("FR").unwrap_or(100.0)
    }

    // ───────────────────────── measurement ─────────────────────────

    fn measure(&mut self) -> Reading {
        let f = self.current_freq();
        let z = cell_z(f);
        let current_drive = self.int("GT") == 1;
        let amp = if current_drive {
            self.float("IA").unwrap_or(0.0)
        } else {
            self.float("VA").unwrap_or(0.0)
        };
        let bias = if current_drive {
            self.float("IB").unwrap_or(0.0)
        } else {
            self.float("VB").unwrap_or(0.0)
        };
        // a 0 amplitude still measures the ratio, just noisily
        let a = amp.max(1e-4);
        let rel_noise = (1e-5 / a).clamp(1e-5, 0.05);
        let (v1, i) = if current_drive {
            (z.scale(a), C(a, 0.0))
        } else {
            (C(a, 0.0), C(a, 0.0).div(z))
        };
        let n1 = 1.0 + rel_noise * self.noise();
        let n2 = rel_noise * self.noise() * 0.5;
        let v1 = v1.mul(C(n1, n2));
        // V2 is wired across the cell, like V1 (docs/measuring.md)
        let v2 = v1;
        let mut err = 0u8;
        let v_range = |r: i64| match r {
            1 => 0.03,
            2 => 0.3,
            3 => 3.0,
            _ => f64::INFINITY,
        };
        let i_range = |r: i64| match r {
            1 => 6e-6,
            2 => 60e-6,
            3 => 600e-6,
            4 => 6e-3,
            5 => 60e-3,
            _ => f64::INFINITY,
        };
        if v1.abs() * 1.414 > v_range(self.int("RA1"))
            || v2.abs() * 1.414 > v_range(self.int("RA2"))
            || i.abs() * 1.414 > i_range(self.int("RA3"))
        {
            err = 81;
        }
        let w = 2.0 * PI * f;
        let source = self.st.get("SO").unwrap_or("1,3").to_string();
        let val = match source.as_str() {
            "1,0" => v1,
            "2,0" => v2,
            "1,2" => v1.div(v2),
            "2,1" => v2.div(v1),
            "3,0" => i,
            "3,1" => i.div(v1),
            "2,3" => v2.div(i),
            "3,2" => i.div(v2),
            _ => v1.div(i),
        };
        let polar = |c: i64, v: C| -> (f64, f64) {
            let t = -v.deg() / 360.0 / f.max(1e-9);
            match c {
                0 => (v.0, v.1),
                1 => (v.abs(), v.deg()),
                2 => (20.0 * v.abs().log10(), v.deg()),
                3 => (v.abs(), t),
                _ => (20.0 * v.abs().log10(), t),
            }
        };
        // L / C equivalent circuit from an impedance
        let lc = |c: i64, zz: C, circuit: i64| -> (f64, f64) {
            let y = zz.inv();
            let capacitive = zz.1 < 0.0;
            let circuit = if circuit == 4 {
                if capacitive { 3 } else { 2 }
            } else {
                circuit
            };
            let (main, r, q) = match circuit {
                0 => (zz.1 / w, zz.0, zz.1.abs() / zz.0),
                1 => (-1.0 / (w * zz.1), zz.0, zz.1.abs() / zz.0),
                2 => (-1.0 / (w * y.1), 1.0 / y.0, y.1.abs() / y.0),
                _ => (y.1 / w, 1.0 / y.0, y.1.abs() / y.0),
            };
            match c {
                0 => (main, r),
                1 => (main, q),
                _ => (main, 1.0 / q),
            }
        };
        let circuit = self.int("CC");
        let (p1, p2) = match source.as_str() {
            "1,0" | "2,0" | "1,2" | "2,1" => polar(self.int("CV"), val),
            "3,0" => polar(self.int("CI").min(1), val),
            "1,3" | "2,3" => match self.int("CZ") {
                0 => (val.0, val.1),
                1 => (val.abs(), val.deg()),
                c => lc(c - 2, val, circuit),
            },
            "3,1" | "3,2" => match self.int("CY") {
                0 => (val.0, val.1),
                1 => (val.abs(), val.deg()),
                c => lc(c - 2, val.inv(), circuit),
            },
            _ => match self.int("FV") {
                c @ 5..=7 => lc(c - 5, val, circuit),
                c => polar(c, val),
            },
        };
        let variable = match self.int("VI") {
            1 => amp,
            2 => bias,
            _ => f,
        };
        let limits = match self.int("LI") {
            0 => 0,
            item => {
                let v = if item == 1 { p1 } else { p2 };
                let lo = self.float("LV0").unwrap_or(f64::NEG_INFINITY);
                let hi = self.float("LV1").unwrap_or(f64::INFINITY);
                if v < lo {
                    -1
                } else if v > hi {
                    1
                } else {
                    0
                }
            }
        };
        Reading {
            variable: Some(variable),
            par1: p1,
            par2: p2,
            err1: err,
            limits: Some(limits),
            aux: Some(DumpAll {
                amplitude: amp,
                bias,
                v1: (v1.0, v1.1, err),
                v2: (v2.0, v2.1, 0),
                i: (i.0, i.1, err),
            }),
        }
    }

    fn output(&mut self, r: &Reading) {
        let pass = r.limits.unwrap_or(0) == 0;
        match self.int("OP2") {
            1 => self.push_line(format_ascii(r, self.sep())),
            2 if !pass => self.push_line(format_ascii(r, self.sep())),
            3 if pass => self.push_line(format_ascii(r, self.sep())),
            4 => self.dump.push_back(encode_dump(r, false)),
            5 => self.dump.push_back(encode_dump(r, true)),
            _ => {}
        }
    }

    fn sep(&self) -> &'static str {
        if self.int("OS") == 1 { "\n" } else { "," }
    }

    fn take_measurement(&mut self) {
        let fault = self.hooks.fault.swap(0, Ordering::Relaxed);
        if fault != 0 {
            self.error(fault);
        }
        let r = self.measure();
        self.taken += 1;
        let pass = r.limits.unwrap_or(0) == 0;
        let file_it = match self.int("OP3") {
            1 => true,
            2 => !pass,
            3 => pass,
            _ => false,
        };
        if file_it {
            if self.file.len() < FILE_SIZE {
                self.file.push(r);
                self.accepted += 1;
            } else {
                self.events |= END_FILE;
            }
        }
        if r.err1 != 0 {
            self.error(r.err1 as u32);
        }
        self.output(&r);
        self.last = Some(r);
        self.events |= END_MEASURE;
    }

    /// Points of the enabled sweep, or an error code.
    fn sweep_points(&self) -> Result<VecDeque<f64>, u32> {
        let sw = self.int("SW");
        let (lo, hi) = match sw {
            1 | 2 => (self.float("FM"), self.float("FX")),
            3 if self.int("GT") == 1 => (self.float("IM"), self.float("IX")),
            3 => (self.float("VM"), self.float("VX")),
            _ if self.int("GT") == 1 => (self.float("QM"), self.float("QX")),
            _ => (self.float("BM"), self.float("BX")),
        };
        let (Some(lo), Some(hi)) = (lo, hi) else {
            return Err(21);
        };
        if hi <= lo {
            return Err(21);
        }
        let mut pts: VecDeque<f64> = if sw == 2 {
            let n = self.float("SF").unwrap_or(200.0).round().max(2.0) as usize;
            (0..n)
                .map(|k| lo * (hi / lo).powf(k as f64 / (n - 1) as f64))
                .collect()
        } else if let Some(n) = self.float("LF") {
            let n = n.round().max(2.0) as usize;
            (0..n)
                .map(|k| lo + (hi - lo) * k as f64 / (n - 1) as f64)
                .collect()
        } else if let Some(step) = self.float("HF") {
            let n = (((hi - lo) / step).floor() as usize + 1).min(50_000);
            (0..n).map(|k| lo + step * k as f64).collect()
        } else {
            return Err(21);
        };
        if sw == 2 && lo <= 0.0 {
            return Err(21);
        }
        // a frequency sweep runs from high to low when "down" is chosen
        if self.int("SD") == 1 {
            pts = pts.into_iter().rev().collect();
        }
        Ok(pts)
    }

    fn set_sweep_value(&mut self, v: f64) {
        let key = match (self.int("SW"), self.int("GT")) {
            (1 | 2, _) => "FR",
            (3, 1) => "IA",
            (3, _) => "VA",
            (_, 1) => "IB",
            _ => "VB",
        };
        self.st.set(key, format!("{v}"));
    }

    fn start(&mut self, recycle: bool) {
        if let Some(r) = self.run.as_mut().filter(|r| r.sweeping) {
            // SINGLE / RECYCLE continue a sweep that is in progress
            r.recycle = recycle;
            r.next_at = Instant::now();
            return;
        }
        let mut points = VecDeque::new();
        let sweeping = self.int("SW") != 0;
        if sweeping {
            match self.sweep_points() {
                Ok(p) => points = p,
                Err(e) => return self.error(e),
            }
            if self.int("MC") == 0 {
                self.file.clear();
                self.file_ptr = 0;
            }
            self.events &= !(END_SWEEP | END_FILE);
        }
        self.events &= !END_MEASURE;
        self.hold = false;
        let f = points.front().copied().unwrap_or(self.current_freq());
        self.run = Some(Run {
            recycle,
            points,
            sweeping,
            next_at: Instant::now() + self.measure_time(f),
        });
        if sweeping && let Some(v) = self.run.as_ref().and_then(|r| r.points.front().copied()) {
            self.set_sweep_value(v);
        }
    }

    fn tick(&mut self) {
        let now = Instant::now();
        if self.self_test.as_ref().is_some_and(|(at, _)| now >= *at)
            && let Some((_, reply)) = self.self_test.take()
        {
            self.push_line(reply);
        }
        for _ in 0..20 {
            let Some(run) = self.run.as_ref() else {
                break;
            };
            if self.hold || now < run.next_at {
                break;
            }
            let sweeping = run.sweeping;
            if sweeping && let Some(v) = self.run.as_mut().and_then(|r| r.points.pop_front()) {
                self.set_sweep_value(v);
            }
            self.take_measurement();
            let run = self.run.as_mut().expect("run");
            let done_sweep = sweeping && run.points.is_empty();
            if done_sweep {
                self.run = None;
                self.events |= END_SWEEP;
                self.error(20); // 20. SWEEP COMPLETE
                break;
            }
            if !run.recycle {
                if sweeping {
                    // single-stepped sweep: wait for the next SI
                    run.next_at = now + Duration::from_secs(3600 * 24);
                } else {
                    self.run = None;
                }
                break;
            }
            let f = run.points.front().copied().unwrap_or(0.0);
            let f = if sweeping && self.int("SW") <= 2 {
                f
            } else {
                self.current_freq()
            };
            let t = self.measure_time(f);
            if let Some(r) = self.run.as_mut() {
                r.next_at = now.max(r.next_at) + t;
            }
        }
        self.update_rqs();
    }

    fn stop(&mut self) {
        self.run = None;
        self.hold = false;
    }

    // ───────────────────────── commands ─────────────────────────

    /// Like the real instrument, a new query discards output not yet read.
    fn new_query(&mut self) {
        self.out.clear();
    }

    fn reply_setting(&mut self, cmd: &Command) {
        let v = self.st.get(cmd.key()).unwrap_or("0").to_string();
        let s = match cmd.spec.kind {
            ArgKind::Float { .. } => {
                let x: f64 = v.parse().unwrap_or(0.0);
                fmt_float(x, if cmd.key() == "FR" { 7 } else { 4 })
            }
            _ => v,
        };
        self.push_line(s);
    }

    fn stats(&self) -> (f64, f64, f64, f64) {
        let col = self.int("SX");
        let v: Vec<f64> = self
            .file
            .iter()
            .map(|r| if col == 1 { r.par2 } else { r.par1 })
            .collect();
        if v.is_empty() {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let n = v.len() as f64;
        let mean = v.iter().sum::<f64>() / n;
        let var = v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n;
        let max = v.iter().copied().fold(f64::MIN, f64::max);
        let min = v.iter().copied().fold(f64::MAX, f64::min);
        (mean, var, max, min)
    }

    fn query(&mut self, cmd: &Command) {
        let (mean, var, max, min) = self.stats();
        let n = cmd.int_arg().unwrap_or(0);
        let s = match cmd.key() {
            "ER" if self.hooks.mute_er.load(Ordering::Relaxed) => return,
            "ER" => format!("{:02}", self.last_error),
            "VN" => "1260 SIMULATOR VERSION 1.0".into(),
            "*IDN?" => " 1260 IMPEDANCE ANALYZER, SOLARTRON, 0, 0".into(),
            "*STB?" => self.stb().to_string(),
            "*ESR?" => {
                self.hooks.esr_queries.fetch_add(1, Ordering::Relaxed);
                let e = self.esr;
                self.esr = 0;
                e.to_string()
            }
            "*ESE?" => self.ese.to_string(),
            "*SRE?" => self.sre.to_string(),
            "*TST?" => {
                self.self_test = Some((Instant::now() + self.self_test_time, "0".into()));
                return;
            }
            "*LRN?" => "SIMULATED SET-UP".into(),
            "NR" => self.taken.to_string(),
            "NA" => self.accepted.to_string(),
            "FP0" => self.file.len().to_string(),
            "FP1" => self.file_ptr.to_string(),
            "AR0" | "AR1" => "2".into(),
            "AR2" => "4".into(),
            "TS" => "0".into(),
            "AI" => fmt_float(self.float("IS").unwrap_or(0.2), 4),
            "PN" if n > 0 => "0".into(),
            "TM0" => ((self.clock() / 3600.0) as u64 % 24).to_string(),
            "TM1" => ((self.clock() / 60.0) as u64 % 60).to_string(),
            "TM2" => (self.clock() as u64 % 60).to_string(),
            "MU" => fmt_float(mean, 4),
            "VS" => fmt_float(var, 4),
            "DV" => fmt_float(var.sqrt(), 4),
            "MA" => fmt_float(max, 4),
            "MI" => fmt_float(min, 4),
            "WK" => "12".into(),
            "YR" => "1996".into(),
            "PC" => "SIMULATOR".into(),
            _ => return self.error(5),
        };
        self.push_line(s);
    }

    fn list_file(&mut self) {
        if self.run.is_some() {
            return self.error(45);
        }
        if self.file.is_empty() {
            return self.error(44);
        }
        let rs = self.file.clone();
        for r in &rs {
            self.output(r);
        }
        self.file_ptr = rs.len();
        self.events |= END_FILE;
    }

    fn execute(&mut self, text: &str) {
        let cmd = match parse_one(text) {
            Ok(c) => c,
            Err(CommandError::Unknown(_)) | Err(CommandError::Empty) => return self.error(1),
            Err(CommandError::BadArg { msg, .. }) => {
                return self.error(if msg.contains("index") || msg.contains("integer") {
                    2
                } else {
                    3
                });
            }
        };
        if cmd.query && cmd.spec.setting {
            self.new_query();
            return self.reply_setting(&cmd);
        }
        if cmd.is_query() {
            self.new_query();
            return self.query(&cmd);
        }
        let n = cmd.int_arg();
        match cmd.key() {
            "SI" => self.start(false),
            "RE" => self.start(true),
            "HS" => {
                if self.run.as_ref().is_some_and(|r| r.sweeping) {
                    self.hold = !self.hold;
                }
            }
            "BK" | "*RST" => {
                self.stop();
                self.events = 0;
                self.esr = 0;
                self.rqs = false;
            }
            "CE" | "CL" => self.last_error = 0,
            "*CLS" => {
                self.events = 0;
                self.esr = 0;
                self.rqs = false;
            }
            "*ESE" => {
                self.ese = n.unwrap_or(0) as u8;
            }
            "*SRE" => {
                self.sre = n.unwrap_or(0) as u8;
                self.rqs = false;
            }
            "*OPC" => self.esr |= 1,
            "DO" => {
                if let Some(r) = self.last {
                    self.output(&r);
                }
            }
            "FO" => self.list_file(),
            "FC" => {
                if self.run.is_some() {
                    return self.error(45);
                }
                self.file.clear();
                self.file_ptr = 0;
                self.error(40);
            }
            "FL" => {
                let k = n.unwrap_or(1) as usize;
                match self.file.get(k.saturating_sub(1)).copied() {
                    Some(r) => {
                        self.file_ptr = k;
                        self.output(&r);
                    }
                    None => self.error(44),
                }
            }
            "FD" => {}
            "FG" if !self.file.is_empty() => self.error(47),
            "TT" => {
                self.stop();
                match n {
                    Some(1) => {
                        self.st.reset_to_defaults();
                        self.file.clear();
                        self.stores.iter_mut().for_each(|s| *s = None);
                    }
                    Some(2) => self.st.reset_to_defaults(),
                    _ => {}
                }
                self.events = 0;
                self.esr = 0;
            }
            "TM" => {
                if let Some((h, m)) = cmd.arg.split_once(',') {
                    let t = h.parse::<f64>().unwrap_or(0.0) * 3600.0
                        + m.parse::<f64>().unwrap_or(0.0) * 60.0;
                    self.clock_offset = t - self.clock0.elapsed().as_secs_f64();
                }
            }
            "SS" | "*SAV" => {
                let k = n.unwrap_or(1) as usize;
                if self.stores[k].is_some() {
                    return self.error(94);
                }
                self.stores[k] = Some(self.st.clone());
                self.error(91);
            }
            "RS" | "*RCL" => {
                let k = n.unwrap_or(1) as usize;
                match self.stores[k].clone() {
                    Some(s) => {
                        self.st = s;
                        self.error(92);
                    }
                    None => self.error(90),
                }
            }
            "CS" => {
                let k = n.unwrap_or(1) as usize;
                if self.stores[k].take().is_some() {
                    self.error(93);
                } else {
                    self.error(90);
                }
            }
            "VA" | "VC"
                if self.current_freq() > 10e6 && cmd.arg.parse::<f64>().unwrap_or(0.0) > 1.0 =>
            {
                self.error(9)
            }
            "FR" if cmd.arg.parse::<f64>().unwrap_or(0.0) > 10e6
                && self.float("VA").unwrap_or(0.0) > 1.0 =>
            {
                self.error(9)
            }
            "PL" => {
                if self.run.is_some() {
                    return self.error(45);
                }
                self.events |= END_PLOT;
            }
            "EP" => self.events |= END_PROGRAM,
            _ => self.st.apply(&cmd),
        }
    }
}

impl Transport for Sim1260 {
    fn describe(&self) -> String {
        "simulated 1260 (Randles cell 100 Ω + 1 kΩ ∥ 1 µF)".into()
    }

    fn write(&mut self, cmd: &str) -> TResult<()> {
        self.hooks.log(cmd);
        self.tick();
        for part in cmd.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            self.execute(part);
        }
        self.update_rqs();
        Ok(())
    }

    /// A line ends where the reader's EOS byte matches the end of the OT
    /// terminator, or on EOI. Otherwise the read runs into the next lines
    /// and ends on timeout with whatever arrived, like linux-gpib does.
    fn read_line(&mut self, timeout: Duration) -> TResult<String> {
        let deadline = Instant::now() + timeout;
        let mut partial = String::new();
        loop {
            self.tick();
            let (term, eoi) = self.terminator();
            let ends = eoi
                || self
                    .read_eos
                    .is_some_and(|e| term.as_bytes().ends_with(&[e]));
            if let Some(l) = self.out.pop_front() {
                if ends {
                    partial.push_str(&l);
                    return Ok(partial);
                }
                partial.push_str(&l);
                partial.push_str(term);
                continue;
            }
            if Instant::now() >= deadline {
                if !partial.is_empty() {
                    return Ok(partial.trim_end_matches(['\r', '\n']).to_string());
                }
                // reading when there is nothing to read is a query error
                self.esr |= 4;
                return Err(TransportError::Timeout);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn read_dump(&mut self, len: usize, timeout: Duration) -> TResult<Vec<u8>> {
        let deadline = Instant::now() + timeout;
        loop {
            self.tick();
            if let Some(mut b) = self.dump.pop_front() {
                b.truncate(len);
                return Ok(b);
            }
            if Instant::now() >= deadline {
                return Err(TransportError::Timeout);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn serial_poll(&mut self) -> TResult<u8> {
        self.tick();
        let v = self.stb();
        if self.rqs {
            // reported once; *SRE must be sent again before the next request
            self.rqs = false;
            self.sre = 0;
        }
        Ok(v)
    }

    fn clear(&mut self) -> TResult<()> {
        self.out.clear();
        self.dump.clear();
        Ok(())
    }

    fn go_to_local(&mut self) -> TResult<()> {
        self.hooks.log("<GTL>");
        Ok(())
    }

    fn local_lockout(&mut self) -> TResult<()> {
        Ok(())
    }

    fn remote_enable(&mut self, _on: bool) -> TResult<()> {
        Ok(())
    }

    fn set_read_eos(&mut self, eos: Option<u8>) -> TResult<()> {
        self.hooks
            .log(&eos.map_or("<EOS none>".into(), |e| format!("<EOS {e:02x}>")));
        self.read_eos = eos;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::fra1260::readings::{decode_dump, parse_ascii};

    fn q(sim: &mut Sim1260, cmd: &str) -> String {
        sim.write(cmd).unwrap();
        sim.read_line(Duration::from_millis(200)).unwrap()
    }

    fn wait_reading(sim: &mut Sim1260) -> Reading {
        let l = sim.read_line(Duration::from_secs(5)).unwrap();
        parse_ascii(&l).unwrap_or_else(|| panic!("not a reading: {l}"))
    }

    #[test]
    fn identify_and_errors() {
        let mut s = Sim1260::new();
        assert!(q(&mut s, "*IDN?").contains("1260"));
        assert_eq!(q(&mut s, "ER?"), "00");
        s.write("ZZ").unwrap();
        assert_eq!(q(&mut s, "ER?"), "01");
        s.write("CE;*ESE60").unwrap();
        s.write("FR99E6").unwrap();
        assert_eq!(q(&mut s, "ER?"), "03");
        assert_ne!(s.stb() & ESB, 0);
        // power-on (128) + command error from ZZ (32) + execution error (16)
        assert_eq!(q(&mut s, "*ESR?"), "176");
        assert_eq!(s.stb() & ESB, 0);
        assert_eq!(q(&mut s, "FR?"), "+1.0000000E+02");
        s.write("FR1234.5").unwrap();
        assert_eq!(q(&mut s, "FR?"), "+1.2345000E+03");
        assert_eq!(q(&mut s, "RA1?"), "0");
    }

    #[test]
    fn single_measurement_impedance() {
        let mut s = Sim1260::new();
        s.write("VA0.1;SO1,3;CZ1;OP2,1;IS0.01;FR1E6").unwrap();
        s.write("SI").unwrap();
        let r = wait_reading(&mut s);
        assert_eq!(r.variable, Some(1e6));
        // at high frequency only Rs is left
        assert!((r.par1 - RS).abs() < 1.0, "{r:?}");
        assert!(r.par2.abs() < 2.0);
        assert_ne!(s.stb() & END_MEASURE, 0);
        s.write("FR0.01").unwrap();
        s.write("CZ0;SI").unwrap();
        let r = wait_reading(&mut s);
        // at low frequency Rs + Rct
        assert!((r.par1 - (RS + RCT)).abs() < 5.0, "{r:?}");
    }

    #[test]
    fn parallel_cr_default_display() {
        let mut s = Sim1260::new();
        s.write("VA0.1;OP2,1;IS0.01;FR1000;SI").unwrap();
        let r = wait_reading(&mut s);
        assert!(r.par1 > 0.0 && r.par1 < 1e-5, "Cp {r:?}");
        assert!(r.par2 > RS, "Rp {r:?}");
    }

    #[test]
    fn log_sweep_fills_file() {
        let mut s = Sim1260::new();
        s.write("VA0.01;OP2,0;IS0.01;SW2;FM1E3;FX1E5;SF5").unwrap();
        s.write("RE").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while s.stb() & END_SWEEP == 0 {
            assert!(Instant::now() < deadline, "sweep did not finish");
            std::thread::sleep(Duration::from_millis(20));
            s.tick();
        }
        assert_eq!(q(&mut s, "FP0?"), "5");
        assert_eq!(q(&mut s, "ER?"), "20");
        s.write("CE;OP2,1;FO").unwrap();
        let mut freqs = Vec::new();
        for _ in 0..5 {
            freqs.push(wait_reading(&mut s).variable.unwrap());
        }
        assert!((freqs[0] - 1e3).abs() < 1e-6 && (freqs[4] - 1e5).abs() < 1e-3);
        assert!((freqs[2] - 1e4).abs() < 1e-3);
        s.write("SW1;FM1E3;FX1E3").unwrap();
        s.write("RE").unwrap();
        assert_eq!(q(&mut s, "ER?"), "21");
    }

    #[test]
    fn dump_output() {
        let mut s = Sim1260::new();
        s.write("VA0.1;OP2,4;IS0.01;FR1E4;SI").unwrap();
        let b = s.read_dump(14, Duration::from_secs(3)).unwrap();
        let r = decode_dump(&b).unwrap();
        assert!((r.variable.unwrap() - 1e4).abs() < 1e-2);
        s.write("OP2,5;SI").unwrap();
        let b = s.read_dump(39, Duration::from_secs(3)).unwrap();
        assert_eq!(b.len(), 39);
        assert!(decode_dump(&b).unwrap().aux.is_some());
    }

    #[test]
    fn stores() {
        let mut s = Sim1260::new();
        s.write("FR5000;SS3").unwrap();
        assert_eq!(q(&mut s, "ER?"), "91");
        s.write("FR10;RS3").unwrap();
        assert_eq!(q(&mut s, "FR?"), "+5.0000000E+03");
        s.write("RS4").unwrap();
        assert_eq!(q(&mut s, "ER?"), "90");
    }
}
