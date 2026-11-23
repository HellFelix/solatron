//! 1260 result formats (§7.2.4.2 ASCII, §7.4 dump) and parameter labels.

use crate::protocol::readings::{DumpAll, Reading};
use crate::protocol::state::ShadowState;

/// Names and units of the two result parameters and the sweep variable.
#[derive(Debug, Clone, PartialEq)]
pub struct ParLabels {
    pub var: (String, &'static str),
    pub p1: (String, &'static str),
    pub p2: (String, &'static str),
    /// Plot -par2 in X-Y mode (impedance: -X / -θ so the arc points up).
    pub negate_y: bool,
}

/// A reading's error field carries only the last digit of a group 8 code.
fn group8(d: u8) -> u8 {
    if d == 0 || d >= 10 { d } else { 80 + d }
}

/// Parse an ASCII result: `variable,par1,par2,error,limits`
/// (`±f.fffffffE±ff,±a.aaaaE±ff,±b.bbbbE±ff,e,ll`).
pub fn parse_ascii(line: &str) -> Option<Reading> {
    let fields: Vec<&str> = line
        .split(',')
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .collect();
    if fields.len() < 3 {
        return None;
    }
    // Values are in exponent notation, which separates them from query replies.
    let is_value = |s: &str| s.contains(['E', 'e']) && s.parse::<f64>().is_ok();
    if !fields[..3].iter().all(|f| is_value(f)) {
        return None;
    }
    let num = |i: usize| fields.get(i).and_then(|s| s.parse::<i64>().ok());
    Some(Reading {
        variable: fields[0].parse().ok(),
        par1: fields[1].parse().ok()?,
        par2: fields[2].parse().ok()?,
        err1: group8(num(3).unwrap_or(0).clamp(0, 99) as u8),
        limits: num(4).map(|l| l.clamp(-1, 1) as i8),
        ..Default::default()
    })
}

/// `±n.nnnnE±nn` with `digits` decimals.
pub fn fmt_float(v: f64, digits: usize) -> String {
    let s = format!("{:.digits$E}", v.abs());
    let (mant, exp) = s.split_once('E').unwrap_or((&s, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    format!(
        "{}{}E{}{:02}",
        if v < 0.0 { '-' } else { '+' },
        mant,
        if exp < 0 { '-' } else { '+' },
        exp.abs()
    )
}

/// Format a result the way the instrument does (used by the simulator).
pub fn format_ascii(r: &Reading, sep: &str) -> String {
    format!(
        "{}{sep}{}{sep}{}{sep}{}{sep}{:+03}",
        fmt_float(r.variable.unwrap_or(0.0), 7),
        fmt_float(r.par1, 4),
        fmt_float(r.par2, 4),
        r.err1 % 10,
        r.limits.unwrap_or(0)
    )
}

fn f32_at(b: &[u8], i: usize) -> f64 {
    f32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as f64
}

pub const DUMP_LEN: usize = 14;
pub const DUMP_ALL_LEN: usize = 39;

/// Decode a binary dump record: 14 bytes (dump) or 39 bytes (dump all).
pub fn decode_dump(b: &[u8]) -> Option<Reading> {
    if b.len() >= DUMP_ALL_LEN {
        let v1 = (f32_at(b, 12), f32_at(b, 16), b[20]);
        let aux = DumpAll {
            amplitude: f32_at(b, 4),
            bias: f32_at(b, 8),
            v1,
            v2: (f32_at(b, 21), f32_at(b, 25), b[29]),
            i: (f32_at(b, 30), f32_at(b, 34), b[38]),
        };
        let err = [aux.v1.2, aux.v2.2, aux.i.2]
            .into_iter()
            .find(|e| *e != 0)
            .unwrap_or(0);
        return Some(Reading {
            variable: Some(f32_at(b, 0)),
            par1: v1.0,
            par2: v1.1,
            err1: group8(err),
            aux: Some(aux),
            ..Default::default()
        });
    }
    if b.len() < DUMP_LEN {
        return None;
    }
    Some(Reading {
        variable: Some(f32_at(b, 0)),
        par1: f32_at(b, 4),
        par2: f32_at(b, 8),
        err1: group8(b[12]),
        limits: Some(b[13] as i8),
        ..Default::default()
    })
}

/// Encode a dump / dump-all record (simulator and tests).
pub fn encode_dump(r: &Reading, all: bool) -> Vec<u8> {
    let mut v = Vec::with_capacity(DUMP_ALL_LEN);
    let f = |x: f64, v: &mut Vec<u8>| v.extend_from_slice(&(x as f32).to_be_bytes());
    f(r.variable.unwrap_or(0.0), &mut v);
    match (all, r.aux) {
        (true, Some(a)) => {
            f(a.amplitude, &mut v);
            f(a.bias, &mut v);
            for (x, y, e) in [a.v1, a.v2, a.i] {
                f(x, &mut v);
                f(y, &mut v);
                v.push(e);
            }
        }
        _ => {
            f(r.par1, &mut v);
            f(r.par2, &mut v);
            v.push(r.err1);
            v.push(r.limits.unwrap_or(0) as u8);
        }
    }
    v
}

/// Names / units of the displayed result (DISPLAY menu, §8.3).
pub fn labels(s: &ShadowState) -> ParLabels {
    let gen_unit = if s.get_int("GT") == Some(1) { "A" } else { "V" };
    let var = match s.get_int("VI") {
        Some(1) => ("ampl".to_string(), gen_unit),
        Some(2) => ("bias".to_string(), gen_unit),
        _ => ("freq".to_string(), "Hz"),
    };
    let l = |n: &str, u: &'static str| (n.to_string(), u);
    if s.get_int("OP2") == Some(5) {
        return ParLabels {
            var,
            p1: l("V1 a", "V"),
            p2: l("V1 b", "V"),
            negate_y: false,
        };
    }
    let lc = || match s.get_int("CC") {
        Some(0) => l("Ls", "H"),
        Some(1) => l("Cs", "F"),
        Some(2) => l("Lp", "H"),
        Some(3) => l("Cp", "F"),
        _ => l("L/C", ""),
    };
    let polar = |coord: Option<i64>, n: &str, u: &'static str| match coord {
        Some(0) => (l(&format!("{n} a"), u), l(&format!("{n} b"), u)),
        Some(1) => (l(&format!("|{n}|"), u), l("θ", "°")),
        Some(2) => (l(&format!("|{n}|"), "dB"), l("θ", "°")),
        Some(3) => (l(&format!("|{n}|"), u), l("t", "s")),
        Some(4) => (l(&format!("|{n}|"), "dB"), l("t", "s")),
        _ => (l(n, u), l(&format!("{n} 2"), "")),
    };
    let lc_pair = |c: i64| -> ((String, &'static str), (String, &'static str)) {
        let second = match c {
            0 => l("R", "Ω"),
            1 => l("Q", ""),
            _ => l("D", ""),
        };
        (lc(), second)
    };
    let source = s.get("SO").unwrap_or("").replace(' ', "");
    let (p1, p2, negate_y) = match source.as_str() {
        "1,0" | "2,0" => {
            let n = if source.starts_with('1') { "V1" } else { "V2" };
            let (a, b) = polar(s.get_int("CV"), n, "V");
            (a, b, false)
        }
        "1,2" | "2,1" => {
            let n = if source == "1,2" { "V1/V2" } else { "V2/V1" };
            let (a, b) = polar(s.get_int("CV"), n, "");
            (a, b, false)
        }
        "3,0" => {
            let (a, b) = polar(s.get_int("CI"), "I", "A");
            (a, b, false)
        }
        "1,3" | "2,3" => match s.get_int("CZ") {
            Some(0) => (l("Z'", "Ω"), l("Z\"", "Ω"), true),
            Some(1) => (l("|Z|", "Ω"), l("θ", "°"), true),
            Some(c @ 2..=4) => {
                let (a, b) = lc_pair(c - 2);
                (a, b, false)
            }
            _ => (l("Z par1", ""), l("Z par2", ""), false),
        },
        "3,1" | "3,2" => match s.get_int("CY") {
            Some(0) => (l("G", "S"), l("B", "S"), false),
            Some(1) => (l("|Y|", "S"), l("θ", "°"), false),
            Some(c @ 2..=4) => {
                let (a, b) = lc_pair(c - 2);
                (a, b, false)
            }
            _ => (l("Y par1", ""), l("Y par2", ""), false),
        },
        f if f.starts_with("0,") => {
            let n = format!("F{}", &f[2..]);
            match s.get_int("FV") {
                Some(c @ 5..=7) => {
                    let (a, b) = lc_pair(c - 5);
                    (a, b, false)
                }
                c => {
                    let (a, b) = polar(c, &n, "");
                    (a, b, false)
                }
            }
        }
        _ => (l("PAR1", ""), l("PAR2", ""), false),
    };
    ParLabels {
        var,
        p1,
        p2,
        negate_y,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_float_example() {
        // §7.4.3: 0x41 0xC0 0x00 0x00 = +24
        assert_eq!(f32_at(&[0x41, 0xC0, 0, 0], 0), 24.0);
    }

    #[test]
    fn ascii() {
        let r = parse_ascii("+1.0000000E+03,+1.2345E+02,-4.5000E+01,1,-1\r\n").unwrap();
        assert_eq!(r.variable, Some(1000.0));
        assert_eq!(r.par1, 123.45);
        assert_eq!(r.par2, -45.0);
        assert_eq!(r.err1, 81);
        assert_eq!(r.limits, Some(-1));
        assert!(parse_ascii("+1.0000E+00").is_none());
        assert!(parse_ascii("1260 IMPEDANCE ANALYZER, SOLARTRON, 0, 0").is_none());
        let s = format_ascii(&r, ",");
        assert_eq!(s, "+1.0000000E+03,+1.2345E+02,-4.5000E+01,1,-01");
        assert_eq!(parse_ascii(&s).unwrap(), r);
    }

    #[test]
    fn dumps() {
        let r = Reading {
            variable: Some(1000.0),
            par1: 0.5,
            par2: -0.25,
            err1: 0,
            limits: Some(1),
            ..Default::default()
        };
        let b = encode_dump(&r, false);
        assert_eq!(b.len(), DUMP_LEN);
        assert_eq!(decode_dump(&b).unwrap(), r);
        let all = Reading {
            aux: Some(DumpAll {
                amplitude: 0.01,
                bias: 0.0,
                v1: (0.5, -0.25, 0),
                v2: (0.1, 0.2, 0),
                i: (1e-3, 2e-4, 1),
            }),
            ..r
        };
        let b = encode_dump(&all, true);
        assert_eq!(b.len(), DUMP_ALL_LEN);
        let d = decode_dump(&b).unwrap();
        assert_eq!(d.err1, 81);
        assert_eq!(d.par1, 0.5);
        assert!((d.aux.unwrap().i.0 - 1e-3).abs() < 1e-9);
    }

    #[test]
    fn label_mapping() {
        let mut s = ShadowState::defaults();
        let l = labels(&s);
        assert_eq!(l.p1, ("Cp".to_string(), "F"));
        assert_eq!(l.p2, ("R".to_string(), "Ω"));
        s.set("CZ", "1");
        let l = labels(&s);
        assert_eq!(l.p1, ("|Z|".to_string(), "Ω"));
        assert_eq!(l.p2, ("θ".to_string(), "°"));
        assert!(l.negate_y);
        s.set("SO", "1,0");
        s.set("CV", "2");
        assert_eq!(labels(&s).p1, ("|V1|".to_string(), "dB"));
        assert_eq!(labels(&s).var, ("freq".to_string(), "Hz"));
    }
}
