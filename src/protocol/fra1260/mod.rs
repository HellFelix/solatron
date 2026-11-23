//! Solartron 1260 Impedance / Gain-Phase Analyzer.

pub mod catalog;
pub mod readings;
pub mod status;

use super::command::{Command, CommandError, bad, normalize_arg, validate_arg};
use super::spec::{ArgKind, CmdSpec};
use super::state::ShadowState;
use readings::{DUMP_ALL_LEN, DUMP_LEN};
use std::time::Duration;

pub const NAME: &str = "1260 Impedance/Gain-Phase Analyzer";
pub const ERROR_QUERY: &str = "ER?";
pub const CLEAR_ERRORS: &str = "CE";
pub const IDENTIFY: &str = "*IDN?";
pub const BREAK: &str = "BK";
pub const SELF_TEST: &str = "*TST?";
/// Sent once after the identify query and again after commands that reset
/// the status registers.
///
/// `*ESE56`: command (32), execution (16) and device-dependent (8) errors set
/// ESB in the status byte, which the poller watches. Query errors (4) are
/// left out: they carry nothing for the user, and reacting to them with
/// `*ESR?`/`ER?` made a real 1260 discard measurement results.
pub const STARTUP: &[&str] = &["CE", "*CLS", "*ESE56"];
/// `*TST?` answers only when the self test has finished, which took about
/// 2 min 15 s on a real instrument.
pub const SELF_TEST_TIMEOUT: Duration = Duration::from_secs(300);

/// Look up a spec by its key (case-insensitive).
pub fn find(key: &str) -> Option<&'static CmdSpec> {
    catalog::CATALOG
        .iter()
        .find(|s| s.key.eq_ignore_ascii_case(key))
}

/// All specs with this wire mnemonic (case-insensitive).
pub fn by_mnemonic(m: &str) -> Vec<&'static CmdSpec> {
    catalog::CATALOG
        .iter()
        .filter(|s| s.mnemonic.eq_ignore_ascii_case(m))
        .collect()
}

/// Distinct typed forms starting with `prefix` (case-insensitive).
pub fn complete(prefix: &str) -> Vec<String> {
    let p = prefix.to_ascii_uppercase();
    let mut out: Vec<String> = Vec::new();
    for t in catalog::CATALOG.iter().map(CmdSpec::typed) {
        if t.starts_with(&p) && !out.contains(&t) {
            out.push(t);
        }
    }
    out
}

/// Split `text` into (mnemonic, rest): `*IDN?`→(`*IDN`,`?`), `#L1`→(`#L`,`1`), `FR1E3`→(`FR`,`1E3`).
fn split_mnemonic(text: &str) -> Option<(String, &str)> {
    let n = match text.strip_prefix('*') {
        Some(rest) => 1 + rest.chars().take_while(|c| c.is_ascii_alphabetic()).count(),
        None => 2,
    };
    let m = text.get(..n)?;
    if !m.chars().skip(1).all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some((m.to_ascii_uppercase(), &text[n..]))
}

/// Pick the spec for mnemonic `m` and the (query-stripped) rest of the command.
/// Returns the spec and the argument after any index.
fn resolve(m: &str, rest: &str, query: bool) -> Result<(&'static CmdSpec, String), CommandError> {
    let unknown = || CommandError::Unknown(format!("{m}{rest}"));
    let all = by_mnemonic(m);
    if all.is_empty() {
        return Err(unknown());
    }
    let cands: Vec<&'static CmdSpec> = all
        .iter()
        .copied()
        .filter(|s| query || !s.query_only)
        .collect();
    if cands.is_empty() {
        return Err(bad(all[0], "query only: append ?"));
    }
    let indexed: Vec<&'static CmdSpec> = cands
        .iter()
        .copied()
        .filter(|s| s.index.is_some())
        .collect();
    let plain = cands.iter().copied().find(|s| s.index.is_none());
    if indexed.is_empty() {
        return Ok((plain.expect("candidate"), rest.trim().to_string()));
    }
    let digits: String = rest
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    let after_idx = rest.trim_start()[digits.len()..].trim_start();
    let after = after_idx.strip_prefix(',').unwrap_or(after_idx).trim();
    if let Some(s) = indexed.iter().find(|s| s.index == Some(digits.as_str())) {
        // `RA1,2` needs the comma; `RA12` is not valid
        if !after_idx.is_empty() && !after_idx.starts_with(',') {
            return Err(bad(s, "expected ',' after the index"));
        }
        return Ok((s, after.to_string()));
    }
    if let Some(p) = plain {
        // e.g. `TM10,30` (set clock) vs the indexed queries `TM0?`
        return Ok((p, rest.trim().to_string()));
    }
    let valid: Vec<&str> = indexed.iter().filter_map(|s| s.index).collect();
    Err(bad(
        indexed[0],
        format!("index must be one of {}", valid.join(", ")),
    ))
}

/// Parse a single 1260 command: `FR1000`, `ra 1,2`, `FR?`, `RA1?`, `*IDN?`, `#L1`.
/// A `?` anywhere turns a setting into a query (manual §8.2).
pub fn parse_one(text: &str) -> Result<Command, CommandError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(CommandError::Empty);
    }
    let (m, rest) = split_mnemonic(text).ok_or_else(|| CommandError::Unknown(text.to_string()))?;
    let query = rest.contains('?');
    let rest_clean: String = rest.replacen('?', "", 1);
    if m.starts_with('*') {
        let key = if query { format!("{m}?") } else { m.clone() };
        let spec = find(&key).ok_or_else(|| CommandError::Unknown(text.to_string()))?;
        let arg = normalize_arg(spec, rest_clean.trim());
        validate_arg(spec, &arg)?;
        return Ok(Command::new(spec, arg));
    }
    let (spec, after) = resolve(&m, &rest_clean, query)?;
    let arg = normalize_arg(spec, &after);
    if query {
        if spec.query_only {
            validate_arg(spec, &arg)?;
        } else if !spec.setting {
            return Err(bad(spec, "not a setting: cannot be queried"));
        } else if !arg.is_empty() {
            return Err(bad(spec, "a query takes no argument"));
        }
        return Ok(Command {
            spec,
            arg,
            query: true,
        });
    }
    validate_arg(spec, &arg)?;
    Ok(Command::new(spec, arg))
}

/// The spec a partially typed token refers to (for hints).
pub fn spec_for_token(tok: &str) -> Option<&'static CmdSpec> {
    let (m, rest) = split_mnemonic(tok.trim())?;
    if m.starts_with('*') {
        return find(&format!("{m}?"))
            .filter(|_| rest.contains('?'))
            .or_else(|| find(&m))
            .or_else(|| find(&format!("{m}?")));
    }
    let query = rest.contains('?');
    resolve(&m, &rest.replacen('?', "", 1), query)
        .map(|(s, _)| s)
        .ok()
        .or_else(|| by_mnemonic(&m).first().copied())
}

/// Pause required after this command before the next one.
pub fn settle(c: &Command) -> Option<Duration> {
    match c.key() {
        // initialise / reset / self test keep the instrument busy for a while
        // (*TST? needs no pause: its reply only comes when the test is done)
        "TT" => Some(Duration::from_secs(3)),
        // a real 1260 stops listening briefly after BREAK: a write straight
        // after it fails with "no listener" (ENOL)
        "BK" | "*RST" => Some(Duration::from_secs(1)),
        _ => None,
    }
}

/// How a command changes the way the 1260 talks to us.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum IoChange {
    /// Results now come as binary records of this length, or as ASCII (`None`).
    DumpLen(Option<usize>),
    /// Output lines now end with this byte.
    Eos(u8),
    /// Each field on its own line: the monitor expects OS0.
    SeparatorLines,
    /// Output format and terminator may have changed: read them back.
    Unknown,
}

/// Dump record length and line terminator for an `OP2` / `OT` value.
pub fn io_setting(key: &str, value: i64) -> Option<IoChange> {
    match (key, value) {
        ("OP2", 4) => Some(IoChange::DumpLen(Some(DUMP_LEN))),
        ("OP2", 5) => Some(IoChange::DumpLen(Some(DUMP_ALL_LEN))),
        ("OP2", _) => Some(IoChange::DumpLen(None)),
        ("OT", v) => Some(IoChange::Eos(if v >= 2 { b'\r' } else { b'\n' })),
        _ => None,
    }
}

pub fn io_change(cmd: &Command) -> Option<IoChange> {
    match (cmd.key(), cmd.int_arg()) {
        ("OS", Some(1)) => Some(IoChange::SeparatorLines),
        ("TT", Some(1 | 2)) | ("RS" | "*RCL", _) => Some(IoChange::Unknown),
        (k @ ("OP2" | "OT"), Some(v)) => io_setting(k, v),
        _ => None,
    }
}

/// Commands after which the status registers must be set up again.
pub fn resets_status(cmd: &Command) -> bool {
    matches!(cmd.key(), "BK" | "*RST" | "TT" | "*CLS")
}

/// How long to wait for the reply to a query.
pub fn reply_timeout(cmd: &Command, normal: Duration) -> Duration {
    if cmd.key() == SELF_TEST {
        normal.max(SELF_TEST_TIMEOUT)
    } else {
        normal
    }
}

/// Pseudo-settings tracked for the front panel (not in the catalogue).
/// The generator may be on: SINGLE, RECYCLE, NULL and NORMALIZE switch it
/// on, and only BREAK, reset or initialise switch it off (manual 5.1.5,
/// p.3-14). Unknown at start-up.
pub const RUN: &str = "_RUN";
/// A recycle (RE) is running and results stream in.
pub const RECYCLE: &str = "_RECYCLE";
pub const HOLD: &str = "_HOLD";

/// True for commands that switch the generator on: SI, RE and the evaluate
/// forms of NORMALIZE and NULL (`NO2`, `NL2`).
pub fn switches_generator_on(cmd: &Command) -> bool {
    matches!(
        (cmd.key(), cmd.int_arg()),
        ("SI" | "RE", _) | ("NO" | "NL", Some(2))
    )
}

fn generator_off(s: &mut ShadowState) {
    s.set(RUN, "0");
    s.set(RECYCLE, "0");
    s.set(HOLD, "0");
}

/// Instrument-specific shadow-state side effects; true if handled.
pub fn side_effects(s: &mut ShadowState, cmd: &Command) -> bool {
    match (cmd.key(), cmd.int_arg()) {
        ("TT", Some(1 | 2)) => {
            s.reset_to_defaults();
            generator_off(s);
        }
        ("BK" | "*RST", _) => generator_off(s),
        ("SI", _) => s.set(RUN, "1"),
        ("RE", _) => {
            s.set(RUN, "1");
            s.set(RECYCLE, "1");
        }
        ("HS", _) => {
            let held = s.get_int(HOLD) == Some(1);
            s.set(HOLD, if held { "0" } else { "1" });
        }
        // a recalled set-up replaces the settings, not the generator state
        ("RS" | "*RCL", _) => {
            let keep: Vec<(&'static str, String)> = [RUN, RECYCLE, HOLD]
                .into_iter()
                .filter_map(|k| s.get(k).map(|v| (k, v.to_string())))
                .collect();
            s.clear();
            keep.into_iter().for_each(|(k, v)| s.set(k, v));
        }
        (k @ ("NO" | "NL"), Some(2)) => {
            s.set(k, "1");
            s.set(RUN, "1");
        }
        _ => return false,
    }
    true
}

/// Called on End of Sweep: a recycled sweep stops at the last point. The
/// generator stays on.
pub fn sweep_finished(s: &mut ShadowState) {
    if s.get_int("SW").is_some_and(|v| v != 0) {
        s.set(RECYCLE, "0");
    }
}

/// Does this spec take a numeric value the shadow state can parse from a reply?
pub fn reply_to_arg(spec: &CmdSpec, reply: &str) -> Option<String> {
    let r = reply.trim().trim_end_matches(['\r', '\n']);
    if r.is_empty() {
        return None;
    }
    // replies may echo the mnemonic: `FR +1.0000E+02`
    let r = r
        .strip_prefix(spec.typed().as_str())
        .unwrap_or(r)
        .trim_start_matches([' ', ','])
        .trim();
    match spec.kind {
        ArgKind::Choice(_) | ArgKind::Int { .. } => {
            super::spec::parse_lenient_int(r).map(|v| v.to_string())
        }
        ArgKind::Float { .. } => r.parse::<f64>().ok().map(|v| format!("{v}")),
        // a real 1260 pads each number: `SO?` -> `01,03` means `1,3`
        ArgKind::ChoiceStr(_) => r
            .split(',')
            .map(|p| p.trim().parse::<i64>().map(|v| v.to_string()))
            .collect::<Result<Vec<_>, _>>()
            .ok()
            .map(|v| v.join(",")),
        _ => Some(r.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::command::parse_line;

    #[test]
    fn parses() {
        assert_eq!(parse_one("FR1E3").unwrap().wire(), "FR1E3");
        assert_eq!(parse_one("fr 1000").unwrap().wire(), "FR1000");
        let c = parse_one("RA1,2").unwrap();
        assert_eq!((c.key(), c.wire().as_str()), ("RA1", "RA1,2"));
        assert_eq!(parse_one("ra 3, 5").unwrap().wire(), "RA3,5");
        assert_eq!(parse_one("OP2,1").unwrap().key(), "OP2");
        let q = parse_one("FR?").unwrap();
        assert!(q.query && q.is_query());
        assert_eq!(q.wire(), "FR?");
        assert_eq!(parse_one("RA1?").unwrap().wire(), "RA1?");
        assert_eq!(parse_one("ER?").unwrap().wire(), "ER?");
        assert_eq!(parse_one("FP0?").unwrap().wire(), "FP0?");
        assert_eq!(parse_one("AR2?").unwrap().wire(), "AR2?");
        assert_eq!(parse_one("PN3?").unwrap().wire(), "PN3?");
        assert_eq!(parse_one("TM10,30").unwrap().wire(), "TM10,30");
        assert_eq!(parse_one("TM1?").unwrap().wire(), "TM1?");
        assert_eq!(parse_one("SO1,3").unwrap().wire(), "SO1,3");
        assert_eq!(parse_one("XM0,1E3").unwrap().wire(), "XM0,1E3");
        assert_eq!(parse_one("*idn?").unwrap().wire(), "*IDN?");
        assert!(parse_one("*IDN?").unwrap().is_query());
        assert_eq!(parse_one("*ESE60").unwrap().wire(), "*ESE60");
        assert_eq!(parse_one("*ESE?").unwrap().wire(), "*ESE?");
        assert_eq!(parse_one("#L1").unwrap().wire(), "#L1");
        assert_eq!(parse_one("BK").unwrap().wire(), "BK");
        assert_eq!(parse_one("TI My cell").unwrap().wire(), "TIMy cell");
        assert_eq!(parse_line("FR1000;VA0.01;SI").unwrap().len(), 3);
    }

    #[test]
    fn rejects() {
        assert!(matches!(parse_one("ZZ1"), Err(CommandError::Unknown(_))));
        assert!(parse_one("RA4,0").is_err());
        assert!(parse_one("RA1,4").is_err());
        assert!(parse_one("RA3,6").is_err());
        assert!(parse_one("RA12").is_err());
        assert!(parse_one("FR40E6").is_err());
        assert!(parse_one("VA5").is_err());
        assert!(parse_one("ER").is_err());
        assert!(parse_one("SI?").is_err());
        assert!(parse_one("FR?100").is_err());
        assert!(parse_one("SO1,1").is_err());
        assert!(parse_one("TM24,00").is_err());
        assert!(parse_one("*XYZ").is_err());
    }

    #[test]
    fn catalogue_consistent() {
        let mut seen = std::collections::HashSet::new();
        for s in catalog::CATALOG {
            assert!(seen.insert(s.key), "duplicate {}", s.key);
            assert!(catalog::GROUPS.contains(&s.group), "{} group", s.key);
            if let Some(d) = s.default {
                validate_arg(s, d).unwrap_or_else(|e| panic!("{} default {d}: {e}", s.key));
            }
            // every spec can be reached by typing it
            let typed = if s.query_only {
                format!("{}?", s.typed())
            } else {
                s.typed()
            };
            if matches!(s.kind, ArgKind::NoArg) {
                assert_eq!(parse_one(&typed).unwrap().key(), s.key, "{typed}");
            }
        }
    }

    #[test]
    fn state_effects() {
        let mut s = ShadowState::new();
        s.apply(&parse_one("FR1000").unwrap());
        assert_eq!(s.get("FR"), Some("1000"));
        s.apply(&parse_one("FR?").unwrap());
        assert_eq!(s.get("FR"), Some("1000"));
        s.apply(&parse_one("RA1,2").unwrap());
        assert_eq!(s.get("RA1"), Some("2"));
        assert_eq!(s.get_int(RUN), None);
        s.apply(&parse_one("RE").unwrap());
        assert_eq!(s.get_int(RUN), Some(1));
        assert_eq!(s.get_int(RECYCLE), Some(1));
        s.set("SW", "2");
        sweep_finished(&mut s);
        assert_eq!(s.get_int(RECYCLE), Some(0));
        assert_eq!(
            s.get_int(RUN),
            Some(1),
            "the generator stays on after a sweep"
        );
        s.apply(&parse_one("BK").unwrap());
        assert_eq!(s.get_int(RUN), Some(0));
        for on in ["SI", "NO2", "NL2"] {
            s.apply(&parse_one("BK").unwrap());
            s.apply(&parse_one(on).unwrap());
            assert_eq!(s.get_int(RUN), Some(1), "{on}");
        }
        s.apply(&parse_one("RS3").unwrap());
        assert_eq!(s.get_int(RUN), Some(1));
        s.apply(&parse_one("TT2").unwrap());
        assert_eq!(s.get_int(RUN), Some(0));
        assert_eq!(s.get("FR"), Some("100"));
        assert_eq!(s.get("SO"), Some("1,3"));
    }

    #[test]
    fn pauses_after_break() {
        assert_eq!(
            settle(&parse_one("BK").unwrap()),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            settle(&parse_one("*RST").unwrap()),
            Some(Duration::from_secs(1))
        );
        assert_eq!(
            settle(&parse_one("TT2").unwrap()),
            Some(Duration::from_secs(3))
        );
        assert_eq!(settle(&parse_one("FR1000").unwrap()), None);
    }

    #[test]
    fn replies() {
        let fr = find("FR").unwrap();
        assert_eq!(
            reply_to_arg(fr, " +1.0000000E+03\r\n").as_deref(),
            Some("1000")
        );
        let ra = find("RA1").unwrap();
        assert_eq!(reply_to_arg(ra, "2").as_deref(), Some("2"));
        let so = find("SO").unwrap();
        assert_eq!(reply_to_arg(so, "1, 3").as_deref(), Some("1,3"));
        // as replied by a real instrument
        assert_eq!(reply_to_arg(so, "01,03").as_deref(), Some("1,3"));
        assert_eq!(reply_to_arg(ra, "00").as_deref(), Some("0"));
    }
}
