//! Validated instrument commands.

use super::fra1260;
use super::spec::{ArgKind, CmdSpec};
use std::fmt;

#[derive(Debug, PartialEq)]
pub enum CommandError {
    Empty,
    Unknown(String),
    BadArg {
        mnemonic: String,
        msg: String,
        expects: String,
    },
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CommandError::Empty => write!(f, "empty command"),
            CommandError::Unknown(c) => write!(f, "unknown command '{c}' (try :help)"),
            CommandError::BadArg {
                mnemonic,
                msg,
                expects,
            } => write!(f, "{mnemonic}: {msg}  [expects {expects}]"),
        }
    }
}

impl std::error::Error for CommandError {}

/// A validated instrument command.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub spec: &'static CmdSpec,
    /// Argument text exactly as it will be sent (may be empty), without the index.
    pub arg: String,
    /// Query of a setting (`FR?`, `RA1?`).
    pub query: bool,
}

impl Command {
    pub fn new(spec: &'static CmdSpec, arg: impl Into<String>) -> Command {
        Command {
            spec,
            arg: arg.into(),
            query: false,
        }
    }

    pub fn wire(&self) -> String {
        let mut s = String::from(self.spec.mnemonic);
        if let Some(i) = self.spec.index {
            s.push_str(i);
            if !self.arg.is_empty() {
                s.push(',');
            }
        }
        s.push_str(&self.arg);
        if self.query {
            s.push('?');
        }
        s
    }

    /// Wire mnemonic (without index), e.g. `FR`, `RA`.
    pub fn mnemonic(&self) -> &'static str {
        self.spec.mnemonic
    }

    /// Catalogue / state key, e.g. `FR`, `RA1`.
    pub fn key(&self) -> &'static str {
        self.spec.key
    }

    /// True if the instrument replies to this command.
    pub fn is_query(&self) -> bool {
        self.query || self.spec.is_query()
    }

    /// Integer value of the argument, if it has one.
    pub fn int_arg(&self) -> Option<i64> {
        self.arg.trim().parse().ok()
    }
}

/// Split a user line on ';' and parse each part.
pub fn parse_line(line: &str) -> Result<Vec<Command>, CommandError> {
    let parts: Vec<&str> = line
        .split(';')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return Err(CommandError::Empty);
    }
    parts.into_iter().map(fra1260::parse_one).collect()
}

pub fn bad(spec: &CmdSpec, msg: impl Into<String>) -> CommandError {
    CommandError::BadArg {
        mnemonic: spec.typed(),
        msg: msg.into(),
        expects: spec.arg_help(),
    }
}

/// Normalise what the user typed into what is sent.
pub fn normalize_arg(spec: &CmdSpec, arg: &str) -> String {
    match spec.kind {
        ArgKind::Text { .. } | ArgKind::Raw => arg.to_string(),
        ArgKind::TimePair { .. } | ArgKind::ChoiceStr(_) => arg.replace(' ', ""),
        _ => arg.to_string(),
    }
}

fn parse_int(spec: &CmdSpec, s: &str, min: i64, max: i64) -> Result<i64, CommandError> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || digits.len() > 5 || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(bad(spec, format!("'{s}' is not an integer")));
    }
    let v: i64 = s.parse().map_err(|_| bad(spec, "bad integer"))?;
    if v < min || v > max {
        return Err(bad(spec, format!("{v} out of range")));
    }
    Ok(v)
}

fn check_text(spec: &CmdSpec, t: &str, max: usize) -> Result<(), CommandError> {
    if t.len() > max {
        return Err(bad(spec, format!("text longer than {max} characters")));
    }
    if !t
        .chars()
        .all(|c| c.is_ascii() && !c.is_ascii_control() && c != ';')
    {
        return Err(bad(spec, "text must be printable ASCII"));
    }
    Ok(())
}

/// Parse a number in the instrument's floating point syntax.
pub fn parse_float(spec: &CmdSpec, arg: &str) -> Result<f64, CommandError> {
    let ok_chars = arg
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '+' | '-' | '.' | 'e' | 'E'));
    if ok_chars { arg.parse().ok() } else { None }
        .filter(|v: &f64| v.is_finite())
        .ok_or_else(|| bad(spec, format!("'{arg}' is not a number")))
}

/// Validate an argument against a spec.
pub fn validate_arg(spec: &CmdSpec, arg: &str) -> Result<(), CommandError> {
    match spec.kind {
        ArgKind::NoArg => {
            if !arg.is_empty() {
                return Err(bad(spec, "takes no argument"));
            }
        }
        ArgKind::Choice(choices) => {
            let v = parse_int(spec, arg, 0, 99_999)?;
            if !choices.iter().any(|(c, _)| *c as i64 == v) {
                return Err(bad(spec, format!("{v} is not a valid choice")));
            }
        }
        ArgKind::ChoiceStr(choices) => {
            if !choices.iter().any(|(c, _)| *c == arg) {
                return Err(bad(spec, format!("'{arg}' is not a valid choice")));
            }
        }
        ArgKind::Int { min, max } => {
            parse_int(spec, arg, min, max)?;
        }
        ArgKind::Float { min, max, .. } => {
            let v = parse_float(spec, arg)?;
            // each bound gets its own tolerance: one scaled to the larger
            // bound would let FR0 through (HZ is 10e-6..32e6)
            let lo_tol = 1e-9 * min.abs().max(1e-30);
            let hi_tol = 1e-9 * max.abs().max(1e-30);
            if v < min - lo_tol || v > max + hi_tol {
                return Err(bad(spec, format!("{v:e} out of range")));
            }
        }
        ArgKind::TimePair { max_h } => {
            let (h, m) = arg
                .split_once(',')
                .ok_or_else(|| bad(spec, "expected hh,mm"))?;
            parse_int(spec, h, 0, max_h)?;
            parse_int(spec, m, 0, 59)?;
        }
        ArgKind::Text { max } => check_text(spec, arg, max)?,
        ArgKind::Raw => {
            if arg.is_empty() {
                return Err(bad(spec, "argument required"));
            }
            check_text(spec, arg, 80)?
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_bounds() {
        let p = fra1260::parse_one;
        assert!(p("FR0").is_err());
        assert!(p("FR-0.02").is_err());
        assert!(p("FR10e-6").is_ok());
        assert!(p("FR32e6").is_ok());
        assert!(p("FR32.00001e6").is_err());
    }
}
