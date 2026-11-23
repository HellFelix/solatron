//! 1260 status byte (§7.2.5), event status register and messages (Chapter 9).

/// A status-byte bit shown as an LED: (mask, label, is an error indicator).
pub type Led = (u8, &'static str, bool);

pub const END_FILE: u8 = 128;
pub const RQS: u8 = 64;
/// Event status bit: set when ESR & ESE != 0 (errors, with `*ESE56`).
pub const ESB: u8 = 32;
/// Message available: output waiting to be read.
pub const MAV: u8 = 16;
pub const END_PLOT: u8 = 8;
pub const END_SWEEP: u8 = 4;
pub const END_MEASURE: u8 = 2;
pub const END_PROGRAM: u8 = 1;

pub const LEDS: &[Led] = &[
    (END_FILE, "EOF", false),
    (RQS, "RQS", false),
    (ESB, "ESB", true),
    (MAV, "MAV", false),
    (END_PLOT, "PLOT", false),
    (END_SWEEP, "SWEEP", false),
    (END_MEASURE, "MEAS", false),
    (END_PROGRAM, "PROG", false),
];

/// Message text for a 1260 error / message number.
pub fn error_text(code: u32) -> &'static str {
    match code {
        0 => "no error",
        1 => "Unknown command",
        2 => "Argument mismatch (wrong type or number of arguments)",
        3 => "Argument out of range",
        4 => "Floating point format error",
        5 => "Illegal request for parameter value",
        6 => "Invalid function (syntax error)",
        7 => "Number out of range (store or constant)",
        8 => "Invalid symbol in scaling function",
        9 => "Amplitude >1 V not allowed above 10 MHz",
        11 => "Illegal edit command",
        12 => "Command cannot be learnt",
        13 => "No such program",
        14 => "Program nesting error",
        15 => "Program running",
        16 => "Program checksum error",
        17 => "Program exists (clear it first)",
        18 => "Program cleared",
        19 => "Program copy complete",
        20 => "Sweep complete",
        21 => "Sweep not set up (limits / increment missing, or max < min)",
        22 => "Generator overloaded (peak ac+dc > 100 mA)",
        23 => "Null / normalize complete",
        24 => "Illegal null source (must be V1/I, V2/I, I/V1, I/V2)",
        25 => "Plotter limits error",
        27 => "GPIB / plotter conflict (GPIB data output must be off or plotter)",
        28 => "Null / normalize on: sweep parameters cannot change",
        29 => "Renull / renormalize: null data invalid",
        31 => "Generator killed (KILL input asserted)",
        32 => "Generator overload, or power fail",
        34 => "Generator restarted",
        40 => "File cleared",
        41 => "Line number not found (jump)",
        42 => "Illegal jump (not learning a program)",
        43 => "Vernier out of range",
        44 => "File empty",
        45 => "Illegal file access (analyzer running)",
        46 => "Sweep too large for file with null / normalize",
        47 => "File not empty (clear it before changing format)",
        48 => "Group delay / file format mismatch",
        49 => "Vernier not available (recycle or sweep running)",
        50 => "No such analyzer",
        52 => "No generator",
        53 => "No HF generator",
        54 => "No analyzer control",
        55 => "No synthesizer",
        56 => "No HF synthesizer",
        60 => "I/O device changed during learn",
        61 => "Device not enabled (e.g. local lockout)",
        62 => "Warning: V1 not differential",
        63 => "Warning: V2 not differential",
        64 => "Auto-clear off (set file CLEAR to auto for null / normalize)",
        65 => "Interlock negated: binsort suspended",
        66 => "Handler in open loop mode",
        67 => "Sorting finished",
        70 => "Out of memory",
        71 => "NV RAM corrupted (initialize in supervisor mode)",
        72 => "Not supervisor (rear keyswitch)",
        73 => "Calibration data cleared",
        74 => "Calibration input unreasonable",
        75 => "One copy of calibration data corrupt",
        76 => "Recalibrate: calibration data corrupt",
        77 => "Illegal range combination",
        78 => "Illegal calibration frequency",
        79 => "Illegal calibration source",
        81 => "Input overload",
        82 => "Auto integration failed",
        83 => "Overload + auto integration failed",
        84 => "Monitor failed (target not reached)",
        85 => "Overload + monitor failed",
        86 => "Monitor + auto integration failed",
        87 => "Overload, monitor + auto integration failed",
        88 => "Auto impedance error (CIRCUIT auto needs MODE auto impedance)",
        89 => "Group delay not set up",
        90 => "No such set-up",
        91 => "Set-up stored",
        92 => "Set-up recalled",
        93 => "Set-up cleared",
        94 => "Set-up exists (clear it first)",
        95 => "Result stored",
        98 => "Function exists (clear it first)",
        99 => "No such function",
        _ => "unknown message",
    }
}

/// Codes that mean "the command was not executed".
pub fn is_command_error(code: u32) -> bool {
    matches!(
        code,
        1..=17 | 21 | 24..=29 | 41..=49 | 50..=61 | 64 | 70..=72 | 74 | 77..=79 | 90 | 94 | 98 | 99
    )
}

/// Completion messages, not errors.
pub fn is_info(code: u32) -> bool {
    matches!(code, 18..=20 | 23 | 40 | 67 | 73 | 91..=93 | 95)
}

/// Generator overload (22), killed (31), overload or power fail (32).
pub fn is_generator_fault(code: u32) -> bool {
    matches!(code, 22 | 31 | 32)
}

/// Parse the first integer in an instrument reply (e.g. `ER?` -> "  31").
pub fn parse_code(reply: &str) -> Option<u32> {
    let digits: String = reply
        .trim()
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes() {
        assert!(is_command_error(1));
        assert!(is_command_error(3));
        assert!(!is_command_error(81));
        assert!(is_info(91));
        assert!(!is_info(34), "GEN RESTART is a warning");
        assert!(is_generator_fault(22) && is_generator_fault(31) && is_generator_fault(32));
        assert!(!is_generator_fault(34));
        assert!(!is_command_error(91));
        assert_eq!(error_text(9), "Amplitude >1 V not allowed above 10 MHz");
    }

    #[test]
    fn codes() {
        assert_eq!(parse_code(" 31\r\n"), Some(31));
        assert_eq!(parse_code("ER 05"), Some(5));
        assert_eq!(parse_code("xx"), None);
    }
}
