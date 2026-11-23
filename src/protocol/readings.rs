//! Measurement results.

/// Extra values of a 1260 "dump all" record (manual §7.4.2).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DumpAll {
    pub amplitude: f64,
    pub bias: f64,
    /// in-phase / quadrature of V1, V2 and I, with each channel's error code
    pub v1: (f64, f64, u8),
    pub v2: (f64, f64, u8),
    pub i: (f64, f64, u8),
}

/// One set of readings as output by the instrument.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Reading {
    /// Sweep variable: frequency, amplitude or bias.
    pub variable: Option<f64>,
    pub par1: f64,
    pub par2: f64,
    pub err1: u8,
    /// Limits check: 0 pass, -1 low, +1 high.
    pub limits: Option<i8>,
    pub aux: Option<DumpAll>,
}

/// Format a value with an SI prefix, e.g. `+1.2345 mA`.
pub fn fmt_si(v: f64, unit: &str) -> String {
    if !v.is_finite() {
        return format!("{v} {unit}");
    }
    if unit.is_empty() {
        return format!("{v:+.5E}");
    }
    let a = v.abs();
    let prefixes = [
        (1e9, "G"),
        (1e6, "M"),
        (1e3, "k"),
        (1.0, ""),
        (1e-3, "m"),
        (1e-6, "µ"),
        (1e-9, "n"),
        (1e-12, "p"),
    ];
    let (scale, p) = if a == 0.0 {
        (1.0, "")
    } else {
        prefixes
            .iter()
            .copied()
            .find(|(s, _)| a >= *s * 0.99995)
            .unwrap_or((1e-12, "p"))
    };
    let x = v / scale;
    let decimals = if x.abs() >= 100.0 {
        2
    } else if x.abs() >= 10.0 {
        3
    } else {
        4
    };
    format!("{x:+.decimals$} {p}{unit}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn si_format() {
        assert_eq!(fmt_si(1.2345e-3, "A"), "+1.2345 mA");
        assert_eq!(fmt_si(-0.5, "V"), "-500.00 mV");
        assert_eq!(fmt_si(0.0, "V"), "+0.0000 V");
        assert_eq!(fmt_si(3.153e-9, "A"), "+3.1530 nA");
    }
}
