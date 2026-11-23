//! Description of a 1260 remote command.
//!
//! The static catalogue of [`CmdSpec`]s in `fra1260::catalog` drives
//! validation, the help system, tab completion and the shadow-state panel.

/// Argument shape of a command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ArgKind {
    /// No argument (e.g. `CE`, `SI`).
    NoArg,
    /// One of a fixed set of integer codes, each with a label.
    Choice(&'static [(u32, &'static str)]),
    /// One of a fixed set of argument strings (e.g. `1,3`), each with a label.
    ChoiceStr(&'static [(&'static str, &'static str)]),
    /// Integer in an inclusive range.
    Int { min: i64, max: i64 },
    /// Floating point value in an inclusive range, with a unit for display.
    Float {
        min: f64,
        max: f64,
        unit: &'static str,
    },
    /// Two integers `hh,mm`, hours up to `max_h`.
    TimePair { max_h: i64 },
    /// Free string of up to `max` printable ASCII characters.
    Text { max: usize },
    /// Free-form argument, only checked for printable ASCII (e.g. `CO1,0,1,0`).
    Raw,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CmdSpec {
    /// Unique key in the catalogue and the shadow state, e.g. `FR`, `RA1`, `ER?`.
    pub key: &'static str,
    /// Mnemonic as sent on the wire, e.g. `FR`, `RA`, `ER?`, `*IDN?`.
    pub mnemonic: &'static str,
    /// Fixed leading argument for indexed commands (`RA1,…` → `Some("1")`).
    pub index: Option<&'static str>,
    pub kind: ArgKind,
    /// Menu group (one of `catalog::GROUPS`).
    pub group: &'static str,
    /// Short label used in the state panel.
    pub label: &'static str,
    pub desc: &'static str,
    /// Default argument (the underlined / bracketed value in the manual), if any.
    pub default: Option<&'static str>,
    /// Whether the value is a persistent setting shown in the state panel.
    pub setting: bool,
    /// Only valid as a query (`ER?`, `AR0?`).
    pub query_only: bool,
    /// Manual section describing the command.
    pub section: &'static str,
}

impl CmdSpec {
    /// True if this spec is itself a query (`*IDN?`, `ER?`).
    pub fn is_query(&self) -> bool {
        self.query_only || self.mnemonic.starts_with('?') || self.mnemonic.ends_with('?')
    }

    /// What the user types to select this spec, e.g. `FR`, `RA1`, `*IDN?`.
    pub fn typed(&self) -> String {
        format!("{}{}", self.mnemonic, self.index.unwrap_or(""))
    }

    /// Human readable label for a given wire argument.
    pub fn describe_arg(&self, arg: &str) -> String {
        match self.kind {
            ArgKind::Choice(choices) => {
                if let Some(v) = parse_lenient_int(arg)
                    && let Some((_, l)) = choices.iter().find(|(c, _)| *c as i64 == v)
                {
                    return (*l).to_string();
                }
                arg.to_string()
            }
            ArgKind::ChoiceStr(choices) => {
                let a: String = arg.chars().filter(|c| !c.is_whitespace()).collect();
                choices
                    .iter()
                    .find(|(c, _)| *c == a)
                    .map(|(_, l)| (*l).to_string())
                    .unwrap_or_else(|| arg.to_string())
            }
            ArgKind::Float { unit, .. } => match arg.trim().parse::<f64>() {
                Ok(v) => crate::protocol::readings::fmt_si(v, unit),
                Err(_) => arg.to_string(),
            },
            _ => arg.to_string(),
        }
    }

    /// One-line summary of the accepted arguments.
    pub fn arg_help(&self) -> String {
        let mut s = match self.kind {
            ArgKind::NoArg => String::from("(no argument)"),
            ArgKind::Choice(c) => c
                .iter()
                .map(|(v, l)| format!("{v}={l}"))
                .collect::<Vec<_>>()
                .join("  "),
            ArgKind::ChoiceStr(c) => {
                let shown: Vec<String> =
                    c.iter().take(10).map(|(v, l)| format!("{v}={l}")).collect();
                let more = if c.len() > 10 { "  …" } else { "" };
                format!("{}{more}", shown.join("  "))
            }
            ArgKind::Int { min, max } => format!("integer {min}..{max}"),
            ArgKind::Float { min, max, unit } => format!("number {min:e}..{max:e} {unit}"),
            ArgKind::TimePair { .. } => String::from("hh,mm"),
            ArgKind::Text { max } => format!("text ≤{max} ASCII chars"),
            ArgKind::Raw => String::from("arguments as in the manual"),
        };
        if let Some(i) = self.index
            && !matches!(self.kind, ArgKind::NoArg)
        {
            s = format!("{}{i},<{s}>", self.mnemonic);
        }
        s
    }
}

/// Parse an integer reply such as ` 3`, `+3`, `3.0000E+00`.
pub fn parse_lenient_int(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Ok(v) = s.parse::<i64>() {
        return Some(v);
    }
    let f: f64 = s.parse().ok()?;
    (f.fract() == 0.0 && f.abs() < 1e9).then_some(f as i64)
}
