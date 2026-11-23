//! Impedance presets for `:zmeas`, `:zcal` and `:zpoint`: component kinds,
//! nominal values, the sweep range they imply and single-point equivalents.

use crate::protocol::readings::fmt_si;
use std::f64::consts::PI;

/// The default window, as used in the logged hardware runs.
pub const F_LO: f64 = 10.0;
pub const F_HI: f64 = 1e5;
pub const DEFAULT_POINTS: u32 = 20;
pub const POINT_FREQ: f64 = 1e3;
/// Points per decade of the default sweep (20 points over 4 decades).
const PER_DECADE: f64 = 5.0;
/// Sweep limits from the catalogue (FM/FX).
const F_MIN: f64 = 10e-6;
const F_MAX: f64 = 32e6;
/// Above this the leads need 50 Ω matching (manual §6.3).
const F_MATCHED: f64 = 1e6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    R,
    C,
    L,
    Rcs,
    Rcp,
    Rls,
    Rlp,
    Rlcs,
    Rlcp,
    Randles,
}

impl Kind {
    pub const ALL: [Kind; 10] = [
        Kind::R,
        Kind::C,
        Kind::L,
        Kind::Rcs,
        Kind::Rcp,
        Kind::Rls,
        Kind::Rlp,
        Kind::Rlcs,
        Kind::Rlcp,
        Kind::Randles,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Kind::R => "r",
            Kind::C => "c",
            Kind::L => "l",
            Kind::Rcs => "rcs",
            Kind::Rcp => "rcp",
            Kind::Rls => "rls",
            Kind::Rlp => "rlp",
            Kind::Rlcs => "rlcs",
            Kind::Rlcp => "rlcp",
            Kind::Randles => "randles",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.name() == s)
    }

    /// Names of the nominal values, in the order they are typed.
    pub fn values(self) -> &'static [&'static str] {
        match self {
            Kind::R => &["R"],
            Kind::C => &["C"],
            Kind::L => &["L"],
            Kind::Rcs | Kind::Rcp => &["R", "C"],
            Kind::Rls | Kind::Rlp => &["R", "L"],
            Kind::Rlcs | Kind::Rlcp => &["R", "L", "C"],
            Kind::Randles => &["Rs", "Rct", "Cdl"],
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Kind::R => "resistor",
            Kind::C => "capacitor (C + ESR)",
            Kind::L => "inductor (L + R)",
            Kind::Rcs => "R + C in series",
            Kind::Rcp => "R ∥ C",
            Kind::Rls => "R + L in series",
            Kind::Rlp => "R ∥ L",
            Kind::Rlcs => "R + L + C in series",
            Kind::Rlcp => "R ∥ L ∥ C",
            Kind::Randles => "Rs + (Rct ∥ Cdl)",
        }
    }

    /// `:zpoint` has equivalents only for one- and two-element kinds.
    pub fn single_point(self) -> bool {
        !matches!(self, Kind::Rlcs | Kind::Rlcp | Kind::Randles)
    }

    /// Corner or resonance frequency from the nominal values.
    pub fn corner(self, v: &[f64]) -> Option<f64> {
        match (self, v) {
            (Kind::Rcs | Kind::Rcp, [r, c]) => Some(1.0 / (2.0 * PI * r * c)),
            (Kind::Rls | Kind::Rlp, [r, l]) => Some(r / (2.0 * PI * l)),
            (Kind::Rlcs | Kind::Rlcp, [_, l, c]) => Some(1.0 / (2.0 * PI * (l * c).sqrt())),
            (Kind::Randles, [_, rct, cdl]) => Some(1.0 / (2.0 * PI * rct * cdl)),
            _ => None,
        }
    }

    /// Where the parts matter, before clamping to the default window.
    fn window(self, v: &[f64]) -> Option<(f64, f64)> {
        match (self, v) {
            // 1 Ω ≤ 1/(2πfC) ≤ 1 MΩ
            (Kind::C, [c]) => Some((1.0 / (2.0 * PI * c * 1e6), 1.0 / (2.0 * PI * c))),
            // 1 Ω ≤ 2πfL ≤ 1 MΩ
            (Kind::L, [l]) => Some((1.0 / (2.0 * PI * l), 1e6 / (2.0 * PI * l))),
            _ => self.corner(v).map(|f| (f / 100.0, f * 100.0)),
        }
    }
}

/// `1u`, `4.7k`, `10m`, `1e-6`. Suffixes are case-sensitive: `m` milli, `M` mega.
pub fn parse_si(s: &str) -> Option<f64> {
    let (i, c) = s.char_indices().last()?;
    let (num, scale) = match c {
        'p' => (&s[..i], 1e-12),
        'n' => (&s[..i], 1e-9),
        'u' | 'µ' => (&s[..i], 1e-6),
        'm' => (&s[..i], 1e-3),
        'k' => (&s[..i], 1e3),
        'M' => (&s[..i], 1e6),
        'G' => (&s[..i], 1e9),
        _ => (s, 1.0),
    };
    num.parse::<f64>()
        .ok()
        .map(|v| v * scale)
        .filter(|v| v.is_finite())
}

/// A log sweep from `start` to `end` (start > end sweeps down).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sweep {
    pub start: f64,
    pub end: f64,
    pub points: u32,
}

impl Sweep {
    pub fn default_range() -> Sweep {
        Sweep {
            start: F_HI,
            end: F_LO,
            points: DEFAULT_POINTS,
        }
    }
}

/// Points for a log range at the default density.
fn points_for(lo: f64, hi: f64) -> u32 {
    let decades = (hi / lo).log10();
    ((decades * PER_DECADE).round() as u32 + 1).max(5)
}

/// The sweep for a kind and its nominal values (empty: none given), and a
/// warning when the interesting part lies outside the default window.
pub fn sweep_for(kind: Kind, values: &[f64]) -> (Sweep, Option<String>) {
    let Some((lo, hi)) = (!values.is_empty()).then(|| kind.window(values)).flatten() else {
        return (Sweep::default_range(), None);
    };
    let warning = match kind.corner(values) {
        Some(fc) if !(F_LO..=F_HI).contains(&fc) => Some(format!(
            "{} {} is outside {}..{}: use range=f1:f2 to see it",
            if matches!(kind, Kind::Rlcs | Kind::Rlcp) {
                "resonance"
            } else {
                "corner"
            },
            fmt_si(fc, "Hz"),
            fmt_si(F_LO, "Hz"),
            fmt_si(F_HI, "Hz"),
        )),
        _ => None,
    };
    let (lo, hi) = (lo.max(F_LO), hi.min(F_HI));
    if lo >= hi * 0.999 {
        let why = format!(
            "{} {} matters outside {}..{}: sweeping the default range; use range=f1:f2",
            kind.name(),
            values
                .iter()
                .zip(kind.values())
                .map(|(v, n)| format!("{n}={v:e}"))
                .collect::<Vec<_>>()
                .join(" "),
            fmt_si(F_LO, "Hz"),
            fmt_si(F_HI, "Hz"),
        );
        return (Sweep::default_range(), Some(why));
    }
    let sweep = Sweep {
        start: hi,
        end: lo,
        points: points_for(lo, hi),
    };
    (sweep, warning)
}

/// `range=f1:f2` (f1 > f2 sweeps down). Returns the sweep and an optional
/// warning above 1 MHz.
pub fn parse_range(s: &str, points: Option<u32>) -> Result<(Sweep, Option<String>), String> {
    let usage = format!("range=f1:f2 with f1, f2 in {F_MIN:e}..{F_MAX:e} Hz");
    let (a, b) = s.split_once(':').ok_or(usage.clone())?;
    let (start, end) = match (parse_si(a), parse_si(b)) {
        (Some(a), Some(b)) => (a, b),
        _ => return Err(usage),
    };
    if [start, end].iter().any(|f| !(F_MIN..=F_MAX).contains(f)) || start == end {
        return Err(usage);
    }
    let (lo, hi) = (start.min(end), start.max(end));
    let warning = (hi > F_MATCHED).then(|| {
        format!(
            "sweeping above {}: the leads need 50 Ω matching (manual §6.3)",
            fmt_si(F_MATCHED, "Hz")
        )
    });
    let sweep = Sweep {
        start,
        end,
        points: points.unwrap_or_else(|| points_for(lo, hi)),
    };
    Ok((sweep, warning))
}

/// `:zpoint` frequency: the corner of the kind when it lies in the default
/// window, else 1 kHz.
pub fn point_freq(kind: Kind, values: &[f64]) -> f64 {
    kind.corner(values)
        .filter(|f| (F_LO..=F_HI).contains(f))
        .unwrap_or(POINT_FREQ)
}

/// Equivalent component values at one frequency from R, X. Err when the
/// reactance has the wrong sign for the kind.
pub fn equivalents(kind: Kind, f: f64, r: f64, x: f64) -> Result<Vec<String>, String> {
    let w = 2.0 * PI * f;
    let mag2 = r * r + x * x;
    // Y = 1/Z = G + jB
    let (g, b) = (r / mag2, -x / mag2);
    let wrong = |want: &str| {
        Err(format!(
            "X = {} at {} is not {want}: check the wiring and the kind",
            fmt_si(x, "Ω"),
            fmt_si(f, "Hz")
        ))
    };
    match kind {
        Kind::R => Ok(vec![
            format!("R = {}", fmt_si(r, "Ω")),
            format!("X = {}", fmt_si(x, "Ω")),
        ]),
        Kind::C | Kind::Rcs if x >= 0.0 => wrong("capacitive"),
        Kind::C | Kind::Rcs => Ok(vec![
            format!("Cs = {}", fmt_si(-1.0 / (w * x), "F")),
            format!("ESR = {}", fmt_si(r, "Ω")),
            format!("D = {:.4}", r / x.abs()),
        ]),
        Kind::L | Kind::Rls if x <= 0.0 => wrong("inductive"),
        Kind::L | Kind::Rls => Ok(vec![
            format!("Ls = {}", fmt_si(x / w, "H")),
            format!("Rs = {}", fmt_si(r, "Ω")),
            format!("Q = {:.4}", x / r),
        ]),
        Kind::Rcp if b <= 0.0 => wrong("capacitive"),
        Kind::Rcp => Ok(vec![
            format!("Rp = {}", fmt_si(1.0 / g, "Ω")),
            format!("Cp = {}", fmt_si(b / w, "F")),
        ]),
        Kind::Rlp if b >= 0.0 => wrong("inductive"),
        Kind::Rlp => Ok(vec![
            format!("Rp = {}", fmt_si(1.0 / g, "Ω")),
            format!("Lp = {}", fmt_si(-1.0 / (w * b), "H")),
        ]),
        Kind::Rlcs | Kind::Rlcp | Kind::Randles => {
            Err(format!(":zpoint has no equivalents for {}", kind.name()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, rel: f64) -> bool {
        (a - b).abs() <= rel * b.abs()
    }

    #[test]
    fn si_values() {
        for (s, want) in [
            ("1u", 1e-6),
            ("1µ", 1e-6),
            ("4.7k", 4.7e3),
            ("10m", 10e-3),
            ("2M", 2e6),
            ("100", 100.0),
            ("1e-6", 1e-6),
            ("3p", 3e-12),
            ("22n", 22e-9),
            ("1G", 1e9),
        ] {
            let v = parse_si(s).unwrap();
            assert!(close(v, want, 1e-12), "{s}: {v}");
        }
        for bad in ["", "k", "cap1", "1x", "inf", "u1", "NaN"] {
            assert_eq!(parse_si(bad), None, "{bad}");
        }
    }

    #[test]
    fn ranges_per_kind() {
        let fc = 1.0 / (2.0 * PI * 1e3 * 1e-6);
        // (kind, values, start, end, points)
        let table: &[(Kind, &[f64], f64, f64, u32)] = &[
            (Kind::R, &[1e3], 1e5, 10.0, 20),
            (Kind::Randles, &[], 1e5, 10.0, 20),
            (Kind::Rcp, &[], 1e5, 10.0, 20),
            // fc ≈ 159 Hz: 1.59 Hz..15.9 kHz, clamped below
            (Kind::Rcp, &[1e3, 1e-6], fc * 100.0, 10.0, 17),
            (Kind::Rcs, &[1e3, 1e-6], fc * 100.0, 10.0, 17),
            (Kind::Randles, &[100.0, 1e3, 1e-6], fc * 100.0, 10.0, 17),
            // 1 µF: 0.159 Hz..159 kHz, all of the default window
            (Kind::C, &[1e-6], 1e5, 10.0, 21),
            // 1 nF: 159 Hz..159 MHz -> 159 Hz..100 kHz
            (Kind::C, &[1e-9], 1e5, 1.0 / (2.0 * PI * 1e-9 * 1e6), 15),
            // 10 mH: 15.9 Hz..15.9 MHz -> 15.9 Hz..100 kHz
            (Kind::L, &[10e-3], 1e5, 1.0 / (2.0 * PI * 10e-3), 20),
            // 100 Ω, 10 mH: fc ≈ 1.59 kHz, 15.9 Hz..100 kHz
            (
                Kind::Rls,
                &[100.0, 10e-3],
                1e5,
                100.0 / (2.0 * PI * 10e-3) / 100.0,
                20,
            ),
            // 10 mH, 1 µF: f0 ≈ 1.59 kHz
            (
                Kind::Rlcs,
                &[10.0, 10e-3, 1e-6],
                1e5,
                1.0 / (2.0 * PI * (10e-3f64 * 1e-6).sqrt()) / 100.0,
                20,
            ),
        ];
        for &(kind, values, start, end, points) in table {
            let (s, _) = sweep_for(kind, values);
            assert!(
                close(s.start, start, 1e-9) && close(s.end, end, 1e-9),
                "{kind:?} {values:?}: {s:?}"
            );
            assert_eq!(s.points, points, "{kind:?} {values:?}");
        }
    }

    #[test]
    fn corner_outside_window_warns() {
        // 1 kΩ ∥ 1 nF: fc ≈ 159 kHz
        let (s, w) = sweep_for(Kind::Rcp, &[1e3, 1e-9]);
        assert!(w.unwrap().contains("range="));
        assert!(close(s.start, 1e5, 1e-9));
        // 1 pF has nothing in the window
        let (s, w) = sweep_for(Kind::C, &[1e-12]);
        assert_eq!(s, Sweep::default_range());
        assert!(w.unwrap().contains("default range"));
        let (_, w) = sweep_for(Kind::Rcp, &[1e3, 1e-6]);
        assert_eq!(w, None);
    }

    #[test]
    fn range_override() {
        let (s, w) = parse_range("1M:100", None).unwrap();
        assert_eq!((s.start, s.end, s.points), (1e6, 100.0, 21));
        assert_eq!(w, None);
        let (s, w) = parse_range("10:2M", Some(7)).unwrap();
        assert_eq!((s.start, s.end, s.points), (10.0, 2e6, 7));
        assert!(w.unwrap().contains("50 Ω"));
        for bad in ["1k", "1k:1k", "0:100", "1k:40M", "a:b"] {
            assert!(parse_range(bad, None).is_err(), "{bad}");
        }
    }

    #[test]
    fn point_frequency() {
        assert_eq!(point_freq(Kind::C, &[]), 1e3);
        assert_eq!(point_freq(Kind::C, &[1e-6]), 1e3);
        let f = point_freq(Kind::Rcp, &[1e3, 1e-6]);
        assert!(close(f, 159.15, 1e-3));
        // 159 kHz is outside the window
        assert_eq!(point_freq(Kind::Rcp, &[1e3, 1e-9]), 1e3);
    }

    #[test]
    fn equivalent_values() {
        let f = 1e3;
        let w = 2.0 * PI * f;
        // 1 µF with 0.5 Ω ESR
        let x = -1.0 / (w * 1e-6);
        let e = equivalents(Kind::C, f, 0.5, x).unwrap();
        assert_eq!(e[0], format!("Cs = {}", fmt_si(1e-6, "F")));
        assert!(equivalents(Kind::C, f, 0.5, -x).is_err());
        // 10 mH
        let e = equivalents(Kind::L, f, 2.0, w * 10e-3).unwrap();
        assert_eq!(e[0], format!("Ls = {}", fmt_si(10e-3, "H")));
        assert!(equivalents(Kind::Rls, f, 2.0, -1.0).is_err());
        // 1 kΩ ∥ 1 µF
        let y_b = w * 1e-6;
        let (g, b) = (1e-3, y_b);
        let m = g * g + b * b;
        let (r, x) = (g / m, -b / m);
        let e = equivalents(Kind::Rcp, f, r, x).unwrap();
        assert_eq!(e[0], format!("Rp = {}", fmt_si(1e3, "Ω")));
        assert_eq!(e[1], format!("Cp = {}", fmt_si(1e-6, "F")));
        assert!(equivalents(Kind::Rlp, f, r, x).is_err());
        assert!(equivalents(Kind::Randles, f, r, x).is_err());
    }
}
