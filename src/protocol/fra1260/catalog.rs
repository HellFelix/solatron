//! Static catalogue of the 1260 remote commands (Operating Manual, Chapter 8).
//!
//! Defaults are the bracketed settings of the Chapter 4 menu summary
//! ("the absence of a default value generally indicates zero").
//! Calibration commands (§8.3 "Calibration commands") are left out: they
//! only work in calibration mode.

pub use crate::protocol::spec::{ArgKind, CmdSpec};
use ArgKind::*;

const GEN: &str = "Generator";
const MON: &str = "Monitor";
const ANA: &str = "Analysis";
const INP: &str = "Inputs";
const SWP: &str = "Sweep";
const DSP: &str = "Display";
const PLT: &str = "Plotter";
const AXS: &str = "Plot Axes";
const OUT: &str = "Data Output";
const IFC: &str = "Interface";
const FIL: &str = "File";
const SCL: &str = "Scale/Limits";
const BIN: &str = "Binsort";
const STO: &str = "Store/Program";
const SYS: &str = "System";

pub static GROUPS: [&str; 15] = [
    GEN, MON, ANA, INP, SWP, DSP, PLT, AXS, OUT, IFC, FIL, SCL, BIN, STO, SYS,
];

const OFF_ON: &[(u32, &str)] = &[(0, "off"), (1, "on")];
const V_RANGE: &[(u32, &str)] = &[(0, "auto"), (1, "30 mV"), (2, "300 mV"), (3, "3 V")];
const I_RANGE: &[(u32, &str)] = &[
    (0, "auto"),
    (1, "6 µA"),
    (2, "60 µA"),
    (3, "600 µA"),
    (4, "6 mA"),
    (5, "60 mA"),
];
const COUPLING: &[(u32, &str)] = &[(0, "dc"), (1, "ac")];
const INPUT: &[(u32, &str)] = &[(0, "single"), (1, "differential")];
const OUTER: &[(u32, &str)] = &[(0, "grounded"), (1, "floating")];
const DATA_OUT: &[(u32, &str)] = &[
    (0, "off"),
    (1, "all"),
    (2, "fail"),
    (3, "pass"),
    (4, "dump"),
    (5, "dump all"),
];
const GPIB_OUT: &[(u32, &str)] = &[
    (0, "off"),
    (1, "all"),
    (2, "fail"),
    (3, "pass"),
    (4, "dump"),
    (5, "dump all"),
    (6, "plotter"),
];
const FILE_OUT: &[(u32, &str)] = &[(0, "off"), (1, "all"), (2, "fail"), (3, "pass")];
const AXIS_ITEM: &[(u32, &str)] = &[(0, "variable"), (1, "par 1"), (2, "par 2")];
const AUTO_MAN: &[(u32, &str)] = &[(0, "auto"), (1, "manual")];
const LIN_LOG: &[(u32, &str)] = &[(0, "auto"), (1, "linear"), (2, "log")];
const OFF_ON_EVAL: &[(u32, &str)] = &[(0, "off"), (1, "on"), (2, "evaluate")];
const LC: [&str; 3] = ["L (or C),R", "L (or C),Q", "L (or C),D"];
const POLAR: &[(u32, &str)] = &[
    (0, "a,b"),
    (1, "r,θ"),
    (2, "r(dB),θ"),
    (3, "r,t"),
    (4, "r(dB),t"),
];

/// Display source `SO i,j` (manual §8.3 DISPLAY).
pub const SOURCES: &[(&str, &str)] = &[
    ("1,0", "V1"),
    ("2,0", "V2"),
    ("1,2", "V1/V2"),
    ("2,1", "V2/V1"),
    ("3,0", "I"),
    ("1,3", "Z1=V1/I"),
    ("3,1", "Y1=I/V1"),
    ("2,3", "Z2=V2/I"),
    ("3,2", "Y2=I/V2"),
    ("0,1", "function 1"),
    ("0,2", "function 2"),
    ("0,3", "function 3"),
    ("0,4", "function 4"),
    ("0,5", "function 5"),
    ("0,6", "function 6"),
    ("0,7", "function 7"),
    ("0,8", "function 8"),
    ("0,9", "function 9"),
    ("0,10", "function 10"),
    ("0,11", "function 11"),
    ("0,12", "function 12"),
    ("0,13", "function 13"),
    ("0,14", "function 14"),
    ("0,15", "function 15"),
    ("0,16", "function 16"),
    ("0,17", "function 17"),
    ("0,18", "function 18"),
];

const HZ: ArgKind = Float {
    min: 10e-6,
    max: 32e6,
    unit: "Hz",
};
const VAMPL: ArgKind = Float {
    min: 0.0,
    max: 3.0,
    unit: "V",
};
const VBIAS: ArgKind = Float {
    min: -40.95,
    max: 40.95,
    unit: "V",
};
const IAMPL: ArgKind = Float {
    min: 0.0,
    max: 60e-3,
    unit: "A",
};
const IBIAS: ArgKind = Float {
    min: -100e-3,
    max: 100e-3,
    unit: "A",
};
const PCT50: ArgKind = Float {
    min: 0.0,
    max: 50.0,
    unit: "%",
};
const PLOT_UNITS: ArgKind = Float {
    min: 0.0,
    max: 32000.0,
    unit: "",
};
const AXIS_LIM: ArgKind = Float {
    min: -999e15,
    max: 999e15,
    unit: "",
};
const BIG: ArgKind = Float {
    min: -999e12,
    max: 999e12,
    unit: "",
};
const PEN: ArgKind = Int { min: 1, max: 9 };
const SETUP_STORE: ArgKind = Int { min: 1, max: 16 };
const PROG: ArgKind = Int { min: 1, max: 18 };

/// A persistent setting.
macro_rules! set {
    ($key:expr, $m:expr, $idx:expr, $k:expr, $g:expr, $label:expr, $desc:expr, $def:expr) => {
        CmdSpec {
            key: $key,
            mnemonic: $m,
            index: $idx,
            kind: $k,
            group: $g,
            label: $label,
            desc: $desc,
            default: $def,
            setting: true,
            query_only: false,
            section: "8.3",
        }
    };
}

/// An action (not remembered as a setting).
macro_rules! act {
    ($key:expr, $m:expr, $idx:expr, $k:expr, $g:expr, $desc:expr) => {
        CmdSpec {
            key: $key,
            mnemonic: $m,
            index: $idx,
            kind: $k,
            group: $g,
            label: "",
            desc: $desc,
            default: None,
            setting: false,
            query_only: false,
            section: "8.3",
        }
    };
}

/// A query that only exists in `XX?` form.
macro_rules! qry {
    ($key:expr, $m:expr, $idx:expr, $k:expr, $g:expr, $desc:expr) => {
        CmdSpec {
            key: $key,
            mnemonic: $m,
            index: $idx,
            kind: $k,
            group: $g,
            label: "",
            desc: $desc,
            default: None,
            setting: false,
            query_only: true,
            section: "8.3",
        }
    };
}

pub static CATALOG: &[CmdSpec] = &[
    // ── GENERATOR ──
    set!(
        "GT",
        "GT",
        None,
        Choice(&[(0, "voltage"), (1, "current")]),
        GEN,
        "Type",
        "Generator type: constant voltage or constant current drive",
        Some("0")
    ),
    set!(
        "FR",
        "FR",
        None,
        HZ,
        GEN,
        "Freq",
        "Generator frequency (10 µHz..32 MHz)",
        Some("100")
    ),
    set!(
        "VA",
        "VA",
        None,
        VAMPL,
        GEN,
        "V ampl",
        "Generator ac voltage amplitude, V rms (max 1 V above 10 MHz)",
        Some("0")
    ),
    set!(
        "VB",
        "VB",
        None,
        VBIAS,
        GEN,
        "V bias",
        "Generator dc voltage bias",
        Some("0")
    ),
    set!(
        "IA",
        "IA",
        None,
        IAMPL,
        GEN,
        "I ampl",
        "Generator ac current amplitude, A rms (max 20 mA above 10 MHz)",
        Some("0")
    ),
    set!(
        "IB",
        "IB",
        None,
        IBIAS,
        GEN,
        "I bias",
        "Generator dc current bias",
        Some("0")
    ),
    // ── MONITOR ──
    set!(
        "ME",
        "ME",
        None,
        Choice(&[(0, "off"), (1, "monitor V1"), (2, "monitor I")]),
        MON,
        "Enable",
        "Monitor: hold V1 (target V AMPL) or I (target I AMPL) constant",
        Some("0")
    ),
    set!(
        "VC",
        "VC",
        None,
        VAMPL,
        MON,
        "V limit",
        "Monitor: maximum generator voltage",
        Some("3")
    ),
    set!(
        "IC",
        "IC",
        None,
        IAMPL,
        MON,
        "I limit",
        "Monitor: maximum generator current",
        Some("0.06")
    ),
    set!(
        "AE",
        "AE",
        None,
        Float {
            min: 1.0,
            max: 50.0,
            unit: "%"
        },
        MON,
        "Error %",
        "Monitor: allowed error between target and measured value",
        Some("5")
    ),
    // ── ANALYSIS ──
    set!(
        "IS",
        "IS",
        None,
        Float {
            min: 0.01,
            max: 1e5,
            unit: "s"
        },
        ANA,
        "∫ time",
        "Integration time",
        Some("0.2")
    ),
    set!(
        "MS",
        "MS",
        None,
        Float {
            min: 0.0,
            max: 1e5,
            unit: "s"
        },
        ANA,
        "Delay",
        "Measurement delay before integration",
        Some("0")
    ),
    set!(
        "AU",
        "AU",
        None,
        Choice(&[
            (0, "off"),
            (1, "long ∫ on V1"),
            (2, "short ∫ on V1"),
            (3, "long ∫ on V2"),
            (4, "short ∫ on V2"),
            (5, "long ∫ on I"),
            (6, "short ∫ on I"),
        ]),
        ANA,
        "Auto ∫",
        "Auto integration",
        Some("0")
    ),
    set!(
        "MD",
        "MD",
        None,
        Choice(&[(0, "normal"), (1, "group delay"), (2, "auto impedance")]),
        ANA,
        "Mode",
        "Analyzer mode",
        Some("0")
    ),
    set!(
        "GP",
        "GP",
        None,
        PCT50,
        ANA,
        "+ΔF %",
        "Group delay: + % of frequency",
        Some("0")
    ),
    set!(
        "GN",
        "GN",
        None,
        PCT50,
        ANA,
        "−ΔF %",
        "Group delay: − % of frequency",
        Some("0")
    ),
    // ── INPUTS ──
    set!(
        "RA1",
        "RA",
        Some("1"),
        Choice(V_RANGE),
        INP,
        "V1 range",
        "Input V1 range",
        Some("0")
    ),
    set!(
        "RA2",
        "RA",
        Some("2"),
        Choice(V_RANGE),
        INP,
        "V2 range",
        "Input V2 range",
        Some("0")
    ),
    set!(
        "RA3",
        "RA",
        Some("3"),
        Choice(I_RANGE),
        INP,
        "I range",
        "Current input range",
        Some("0")
    ),
    set!(
        "DC1",
        "DC",
        Some("1"),
        Choice(COUPLING),
        INP,
        "V1 coupl",
        "Input V1 coupling",
        Some("0")
    ),
    set!(
        "DC2",
        "DC",
        Some("2"),
        Choice(COUPLING),
        INP,
        "V2 coupl",
        "Input V2 coupling",
        Some("0")
    ),
    set!(
        "DC3",
        "DC",
        Some("3"),
        Choice(COUPLING),
        INP,
        "I coupl",
        "Current input coupling",
        Some("0")
    ),
    set!(
        "IP1",
        "IP",
        Some("1"),
        Choice(INPUT),
        INP,
        "V1 input",
        "Input V1 single-ended / differential",
        Some("1")
    ),
    set!(
        "IP2",
        "IP",
        Some("2"),
        Choice(INPUT),
        INP,
        "V2 input",
        "Input V2 single-ended / differential",
        Some("0")
    ),
    set!(
        "OU1",
        "OU",
        Some("1"),
        Choice(OUTER),
        INP,
        "V1 outer",
        "Input V1 BNC outer grounded / floating",
        Some("0")
    ),
    set!(
        "OU2",
        "OU",
        Some("2"),
        Choice(OUTER),
        INP,
        "V2 outer",
        "Input V2 BNC outer grounded / floating",
        Some("0")
    ),
    // ── SWEEP ──
    set!(
        "SW",
        "SW",
        None,
        Choice(&[
            (0, "off"),
            (1, "lin freq"),
            (2, "log freq"),
            (3, "amplitude"),
            (4, "bias"),
        ]),
        SWP,
        "Enable",
        "Sweep enable (SINGLE/RECYCLE then step through it)",
        Some("0")
    ),
    set!(
        "SD",
        "SD",
        None,
        Choice(&[(0, "up"), (1, "down")]),
        SWP,
        "Direction",
        "Sweep up / down",
        Some("0")
    ),
    set!(
        "SF",
        "SF",
        None,
        Float {
            min: 2.0,
            max: 50e3,
            unit: "pts"
        },
        SWP,
        "Δ log",
        "Log sweep: points per sweep",
        Some("200")
    ),
    set!(
        "LF",
        "LF",
        None,
        Float {
            min: 2.0,
            max: 50e3,
            unit: "pts"
        },
        SWP,
        "Δ lin pts",
        "Linear sweep: points per sweep",
        None
    ),
    set!(
        "HF",
        "HF",
        None,
        Float {
            min: 1e-5,
            max: 20e6,
            unit: ""
        },
        SWP,
        "Δ lin step",
        "Linear sweep: units per step",
        None
    ),
    set!(
        "FM",
        "FM",
        None,
        HZ,
        SWP,
        "F min",
        "Sweep limits: minimum frequency",
        Some("100")
    ),
    set!(
        "FX",
        "FX",
        None,
        HZ,
        SWP,
        "F max",
        "Sweep limits: maximum frequency",
        Some("1000000")
    ),
    set!(
        "VM",
        "VM",
        None,
        VAMPL,
        SWP,
        "V ampl min",
        "Sweep limits: minimum voltage amplitude",
        None
    ),
    set!(
        "VX",
        "VX",
        None,
        VAMPL,
        SWP,
        "V ampl max",
        "Sweep limits: maximum voltage amplitude",
        None
    ),
    set!(
        "BM",
        "BM",
        None,
        VBIAS,
        SWP,
        "V bias min",
        "Sweep limits: minimum voltage bias",
        None
    ),
    set!(
        "BX",
        "BX",
        None,
        VBIAS,
        SWP,
        "V bias max",
        "Sweep limits: maximum voltage bias",
        None
    ),
    set!(
        "IM",
        "IM",
        None,
        IAMPL,
        SWP,
        "I ampl min",
        "Sweep limits: minimum current amplitude",
        None
    ),
    set!(
        "IX",
        "IX",
        None,
        IAMPL,
        SWP,
        "I ampl max",
        "Sweep limits: maximum current amplitude",
        None
    ),
    set!(
        "QM",
        "QM",
        None,
        IBIAS,
        SWP,
        "I bias min",
        "Sweep limits: minimum current bias",
        None
    ),
    set!(
        "QX",
        "QX",
        None,
        IBIAS,
        SWP,
        "I bias max",
        "Sweep limits: maximum current bias",
        None
    ),
    // ── DISPLAY ──
    set!(
        "VI",
        "VI",
        None,
        Choice(&[(0, "frequency"), (1, "amplitude"), (2, "bias")]),
        DSP,
        "Variable",
        "Display variable",
        Some("0")
    ),
    set!(
        "SO",
        "SO",
        None,
        ChoiceStr(SOURCES),
        DSP,
        "Source",
        "Display source i,j (e.g. 1,3 = Z1 = V1/I)",
        Some("1,3")
    ),
    set!(
        "CV",
        "CV",
        None,
        Choice(POLAR),
        DSP,
        "V coords",
        "Coordinates for V1, V2, V1/V2, V2/V1",
        Some("2")
    ),
    set!(
        "FV",
        "FV",
        None,
        Choice(&[
            (0, "a,b"),
            (1, "r,θ"),
            (2, "r(dB),θ"),
            (3, "r,t"),
            (4, "r(dB),t"),
            (5, LC[0]),
            (6, LC[1]),
            (7, LC[2]),
        ]),
        DSP,
        "Func coords",
        "Coordinates for scaling functions",
        Some("1")
    ),
    set!(
        "CI",
        "CI",
        None,
        Choice(&[(0, "a,b"), (1, "r,θ")]),
        DSP,
        "I coords",
        "Coordinates for I",
        Some("1")
    ),
    set!(
        "CZ",
        "CZ",
        None,
        Choice(&[(0, "R,X"), (1, "Z,θ"), (2, LC[0]), (3, LC[1]), (4, LC[2]),]),
        DSP,
        "Z coords",
        "Coordinates for impedance Z1, Z2",
        Some("2")
    ),
    set!(
        "CY",
        "CY",
        None,
        Choice(&[(0, "G,B"), (1, "Y,θ"), (2, LC[0]), (3, LC[1]), (4, LC[2]),]),
        DSP,
        "Y coords",
        "Coordinates for admittance Y1, Y2",
        Some("2")
    ),
    set!(
        "UW",
        "UW",
        None,
        Choice(&[(0, "normal"), (1, "unwrapped")]),
        DSP,
        "Phase",
        "Phase normal / unwrapped",
        Some("0")
    ),
    set!(
        "CC",
        "CC",
        None,
        Choice(&[
            (0, "series L,R"),
            (1, "series C,R"),
            (2, "parallel L,R"),
            (3, "parallel C,R"),
            (4, "auto"),
        ]),
        DSP,
        "Circuit",
        "Equivalent circuit for L/C display",
        Some("3")
    ),
    set!(
        "BP",
        "BP",
        None,
        Choice(OFF_ON),
        DSP,
        "Err beep",
        "Error beep",
        Some("1")
    ),
    act!(
        "CL",
        "CL",
        None,
        NoArg,
        DSP,
        "Clear the displayed error message"
    ),
    // ── PLOTTER ──
    set!(
        "VE",
        "VE",
        None,
        Choice(&[(0, "point"), (1, "vector")]),
        PLT,
        "Mode",
        "Plotter mode",
        Some("1")
    ),
    set!(
        "PT",
        "PT",
        None,
        Choice(OFF_ON),
        PLT,
        "Text",
        "Plotter text",
        Some("1")
    ),
    set!(
        "GD",
        "GD",
        None,
        Choice(OFF_ON),
        PLT,
        "Grid",
        "Plotter grid",
        Some("0")
    ),
    set!(
        "PA",
        "PA",
        None,
        Choice(OFF_ON),
        PLT,
        "Axes",
        "Plotter axes",
        Some("1")
    ),
    set!(
        "PD",
        "PD",
        None,
        Choice(&[(0, "HPGL"), (1, "ESGL")]),
        PLT,
        "Device",
        "Plotter language",
        Some("0")
    ),
    set!(
        "AA",
        "AA",
        None,
        Choice(&[(0, "A4"), (1, "A3"), (2, "scaled")]),
        PLT,
        "Size",
        "Plot size",
        Some("0")
    ),
    set!(
        "XB",
        "XB",
        None,
        PLOT_UNITS,
        PLT,
        "X-min",
        "Scaled plot size: X min",
        Some("1404")
    ),
    set!(
        "XT",
        "XT",
        None,
        PLOT_UNITS,
        PLT,
        "X-max",
        "Scaled plot size: X max",
        Some("8920")
    ),
    set!(
        "YB",
        "YB",
        None,
        PLOT_UNITS,
        PLT,
        "Y-min",
        "Scaled plot size: Y min",
        Some("1368")
    ),
    set!(
        "YT",
        "YT",
        None,
        PLOT_UNITS,
        PLT,
        "Y-max",
        "Scaled plot size: Y max",
        Some("6984")
    ),
    set!(
        "TI",
        "TI",
        None,
        Text { max: 40 },
        PLT,
        "Title",
        "Plotter title",
        None
    ),
    act!("PL", "PL", None, NoArg, PLT, "Plot the history file"),
    // ── PLOT AXES ──
    set!(
        "XI",
        "XI",
        None,
        Choice(AXIS_ITEM),
        AXS,
        "X item",
        "Plotter X axis item",
        Some("0")
    ),
    set!(
        "XL",
        "XL",
        None,
        Choice(AUTO_MAN),
        AXS,
        "X limits",
        "Plotter X axis limits",
        Some("0")
    ),
    set!(
        "XM0",
        "XM",
        Some("0"),
        AXIS_LIM,
        AXS,
        "X min",
        "Plotter X axis minimum",
        None
    ),
    set!(
        "XM1",
        "XM",
        Some("1"),
        AXIS_LIM,
        AXS,
        "X max",
        "Plotter X axis maximum",
        None
    ),
    set!(
        "XZ",
        "XZ",
        None,
        Choice(LIN_LOG),
        AXS,
        "X lin/log",
        "Plotter X axis lin/log",
        Some("0")
    ),
    set!(
        "XP",
        "XP",
        None,
        PEN,
        AXS,
        "X pen",
        "Plotter X axis pen",
        Some("3")
    ),
    set!(
        "YI",
        "YI",
        None,
        Choice(AXIS_ITEM),
        AXS,
        "Y item",
        "Plotter Y axis (main) item",
        Some("1")
    ),
    set!(
        "YL",
        "YL",
        None,
        Choice(AUTO_MAN),
        AXS,
        "Y limits",
        "Plotter Y axis limits",
        Some("0")
    ),
    set!(
        "YM0",
        "YM",
        Some("0"),
        AXIS_LIM,
        AXS,
        "Y min",
        "Plotter Y axis minimum",
        None
    ),
    set!(
        "YM1",
        "YM",
        Some("1"),
        AXIS_LIM,
        AXS,
        "Y max",
        "Plotter Y axis maximum",
        None
    ),
    set!(
        "YZ",
        "YZ",
        None,
        Choice(LIN_LOG),
        AXS,
        "Y lin/log",
        "Plotter Y axis lin/log",
        Some("0")
    ),
    set!(
        "YP",
        "YP",
        None,
        PEN,
        AXS,
        "Y pen",
        "Plotter Y axis pen",
        Some("1")
    ),
    set!(
        "OI",
        "OI",
        None,
        Choice(&[(0, "off"), (1, "variable"), (2, "par 1"), (3, "par 2")]),
        AXS,
        "Ovl item",
        "Plotter overlay Y axis item",
        Some("3")
    ),
    set!(
        "OL",
        "OL",
        None,
        Choice(&[(0, "auto"), (1, "manual"), (2, "same as main")]),
        AXS,
        "Ovl limits",
        "Plotter overlay limits",
        Some("0")
    ),
    set!(
        "OM0",
        "OM",
        Some("0"),
        AXIS_LIM,
        AXS,
        "Ovl min",
        "Plotter overlay minimum",
        None
    ),
    set!(
        "OM1",
        "OM",
        Some("1"),
        AXIS_LIM,
        AXS,
        "Ovl max",
        "Plotter overlay maximum",
        None
    ),
    set!(
        "OZ",
        "OZ",
        None,
        Choice(LIN_LOG),
        AXS,
        "Ovl lin/log",
        "Plotter overlay lin/log",
        Some("0")
    ),
    set!(
        "VP",
        "VP",
        None,
        PEN,
        AXS,
        "Ovl pen",
        "Plotter overlay pen",
        Some("2")
    ),
    // ── DATA OUTPUT ──
    set!(
        "OP1",
        "OP",
        Some("1"),
        Choice(DATA_OUT),
        OUT,
        "RS423",
        "Data output to RS423",
        Some("0")
    ),
    set!(
        "OP2",
        "OP",
        Some("2"),
        Choice(GPIB_OUT),
        OUT,
        "GPIB",
        "Data output to GPIB (1 = all ASCII, 4 = dump, 5 = dump all)",
        Some("0")
    ),
    set!(
        "OP3",
        "OP",
        Some("3"),
        Choice(FILE_OUT),
        OUT,
        "File",
        "Data output to history file",
        Some("1")
    ),
    set!(
        "RH",
        "RH",
        None,
        Choice(OFF_ON),
        OUT,
        "Heading",
        "Output column headings",
        Some("1")
    ),
    // ── INTERFACE (GPIB, IEEE 488, RS423) ──
    set!(
        "OT",
        "OT",
        None,
        Choice(&[(0, "cr lf"), (1, "cr lf+EOI"), (2, "cr"), (3, "cr+EOI")]),
        IFC,
        "GPIB term",
        "GPIB output terminator",
        Some("1")
    ),
    set!(
        "OS",
        "OS",
        None,
        Choice(&[(0, "comma"), (1, "terminator")]),
        IFC,
        "GPIB sep",
        "GPIB output separator (the monitor expects comma)",
        Some("0")
    ),
    set!(
        "PP",
        "PP",
        None,
        Int { min: 0, max: 8 },
        IFC,
        "Par poll",
        "Parallel poll line (0 = unconfigure)",
        Some("0")
    ),
    set!(
        "PS",
        "PS",
        None,
        Choice(&[(0, "false"), (1, "true")]),
        IFC,
        "P sense",
        "Parallel poll sense",
        Some("0")
    ),
    act!(
        "SV",
        "SV",
        None,
        Int { min: 0, max: 255 },
        IFC,
        "Serial poll configure (GPIB)"
    ),
    set!(
        "RR",
        "RR",
        None,
        Choice(&[(0, "controller"), (1, "printer")]),
        IFC,
        "RS mode",
        "RS423 output mode",
        Some("1")
    ),
    set!(
        "EC",
        "EC",
        None,
        Choice(OFF_ON),
        IFC,
        "RS echo",
        "RS423 echo",
        Some("1")
    ),
    set!(
        "RT",
        "RT",
        None,
        Choice(&[
            (0, "cr lf"),
            (1, "cr lf + null"),
            (2, "cr"),
            (3, "cr + null"),
        ]),
        IFC,
        "RS term",
        "RS423 output terminator",
        Some("0")
    ),
    set!(
        "RP",
        "RP",
        None,
        Choice(&[(0, "comma"), (1, "terminator")]),
        IFC,
        "RS sep",
        "RS423 output separator",
        Some("0")
    ),
    set!(
        "XO",
        "XO",
        None,
        Choice(&[(0, "enable"), (1, "disable")]),
        IFC,
        "XON/XOFF",
        "RS423 XON/XOFF handshake",
        Some("0")
    ),
    act!(
        "*CLS",
        "*CLS",
        None,
        NoArg,
        IFC,
        "Clear status byte and event status register"
    ),
    act!(
        "*ESE",
        "*ESE",
        None,
        Int { min: 0, max: 255 },
        IFC,
        "Set event status enable register"
    ),
    act!(
        "*ESE?",
        "*ESE?",
        None,
        NoArg,
        IFC,
        "Query event status enable register"
    ),
    act!(
        "*ESR?",
        "*ESR?",
        None,
        NoArg,
        IFC,
        "Query (and clear) event status register"
    ),
    act!("*IDN?", "*IDN?", None, NoArg, IFC, "Identification string"),
    act!("*LRN?", "*LRN?", None, NoArg, IFC, "Learn device set-up"),
    act!(
        "*OPC",
        "*OPC",
        None,
        NoArg,
        IFC,
        "Set operation complete bit when next idle"
    ),
    act!(
        "*RCL",
        "*RCL",
        None,
        SETUP_STORE,
        IFC,
        "Recall set-up (as RS)"
    ),
    act!(
        "*RST",
        "*RST",
        None,
        NoArg,
        IFC,
        "Reset (equivalent to BREAK)"
    ),
    act!(
        "*SAV",
        "*SAV",
        None,
        SETUP_STORE,
        IFC,
        "Store set-up (as SS)"
    ),
    act!(
        "*SRE",
        "*SRE",
        None,
        Int { min: 0, max: 255 },
        IFC,
        "Set service request enable register"
    ),
    act!(
        "*SRE?",
        "*SRE?",
        None,
        NoArg,
        IFC,
        "Query service request enable register"
    ),
    act!("*STB?", "*STB?", None, NoArg, IFC, "Query status byte"),
    act!(
        "*TST?",
        "*TST?",
        None,
        NoArg,
        IFC,
        "Self test, about 2 min (0 = pass; see the front panel)"
    ),
    // ── FILE ──
    set!(
        "FG",
        "FG",
        None,
        Choice(&[(0, "normal"), (1, "group delay")]),
        FIL,
        "Format",
        "History file format (file must be empty to change)",
        Some("0")
    ),
    set!(
        "MC",
        "MC",
        None,
        Choice(&[(0, "auto"), (1, "manual")]),
        FIL,
        "Clear",
        "File clear at start of sweep",
        Some("0")
    ),
    set!(
        "SX",
        "SX",
        None,
        Choice(&[(0, "par 1"), (1, "par 2")]),
        FIL,
        "Stats",
        "Statistics on par 1 / par 2",
        Some("0")
    ),
    act!(
        "FD",
        "FD",
        None,
        Choice(&[
            (0, "beginning of file"),
            (1, "end of file"),
            (2, "next line"),
            (3, "previous line"),
        ]),
        FIL,
        "Display file position"
    ),
    act!(
        "FO",
        "FO",
        None,
        NoArg,
        FIL,
        "Output (list) the history file"
    ),
    act!("FC", "FC", None, NoArg, FIL, "Clear the history file"),
    act!(
        "FL",
        "FL",
        None,
        Int { min: 1, max: 405 },
        FIL,
        "Output file line n"
    ),
    qry!("NR", "NR", None, NoArg, FIL, "Readings taken"),
    qry!("NA", "NA", None, NoArg, FIL, "Readings accepted"),
    qry!(
        "FP0",
        "FP",
        Some("0"),
        NoArg,
        FIL,
        "Number of readings filed"
    ),
    qry!("FP1", "FP", Some("1"), NoArg, FIL, "File pointer"),
    qry!(
        "DV",
        "DV",
        None,
        NoArg,
        FIL,
        "Statistics: standard deviation"
    ),
    qry!("MA", "MA", None, NoArg, FIL, "Statistics: maximum"),
    qry!("MI", "MI", None, NoArg, FIL, "Statistics: minimum"),
    qry!("MU", "MU", None, NoArg, FIL, "Statistics: mean"),
    qry!("VS", "VS", None, NoArg, FIL, "Statistics: variance"),
    // ── SCALING / LIMITS ──
    set!(
        "NO",
        "NO",
        None,
        Choice(OFF_ON_EVAL),
        SCL,
        "Normalize",
        "Normalization",
        Some("0")
    ),
    set!(
        "NL",
        "NL",
        None,
        Choice(OFF_ON_EVAL),
        SCL,
        "Null",
        "Nulling",
        Some("0")
    ),
    act!(
        "CO",
        "CO",
        None,
        Raw,
        SCL,
        "Scaling constant n,coord(0=r,θ 1=a,b),v1,v2"
    ),
    act!(
        "FU",
        "FU",
        None,
        Raw,
        SCL,
        "Scaling function n,text (n = 1..18)"
    ),
    act!("CF", "CF", None, PROG, SCL, "Clear scaling function n"),
    set!(
        "DE",
        "DE",
        None,
        Choice(&[(0, "off"), (1, "Δ"), (2, "Δ%")]),
        SCL,
        "Dev Δ",
        "Deviation from stored result",
        Some("0")
    ),
    set!(
        "DS",
        "DS",
        None,
        Int { min: 1, max: 9 },
        SCL,
        "Dev store",
        "Deviation result store",
        Some("1")
    ),
    set!(
        "LI",
        "LI",
        None,
        Choice(&[(0, "off"), (1, "par 1"), (2, "par 2")]),
        SCL,
        "Limit item",
        "Limits check item",
        Some("0")
    ),
    set!(
        "LV0",
        "LV",
        Some("0"),
        BIG,
        SCL,
        "Lower lim",
        "Limits check lower limit",
        None
    ),
    set!(
        "LV1",
        "LV",
        Some("1"),
        BIG,
        SCL,
        "Upper lim",
        "Limits check upper limit",
        None
    ),
    // ── BINSORT ──
    set!(
        "BN",
        "BN",
        None,
        Choice(&[
            (0, "off"),
            (1, "continuous"),
            (2, "fixed count"),
            (3, "random")
        ]),
        BIN,
        "Enable",
        "Binsort A enable",
        Some("0")
    ),
    set!(
        "BC",
        "BC",
        None,
        Int { min: 0, max: 255 },
        BIN,
        "Step size",
        "Binsort step size",
        None
    ),
    set!(
        "BI",
        "BI",
        None,
        Choice(&[(0, "par 1"), (1, "par 2")]),
        BIN,
        "Item",
        "Binsort item",
        Some("0")
    ),
    set!(
        "BZ",
        "BZ",
        None,
        Int { min: 1, max: 32 },
        BIN,
        "Bins",
        "Bin number",
        Some("1")
    ),
    set!(
        "VF",
        "VF",
        None,
        BIG,
        BIN,
        "Par1 value",
        "Binsort base value, par 1",
        None
    ),
    set!(
        "VL",
        "VL",
        None,
        BIG,
        BIN,
        "Par2 value",
        "Binsort base value, par 2",
        None
    ),
    set!(
        "BL",
        "BL",
        None,
        BIG,
        BIN,
        "Min %",
        "Bin lower tolerance %",
        None
    ),
    set!(
        "BU",
        "BU",
        None,
        BIG,
        BIN,
        "Max %",
        "Bin upper tolerance %",
        None
    ),
    set!(
        "BS",
        "BS",
        None,
        Choice(&[(0, "no stop"), (1, "stop after n")]),
        BIN,
        "Stop",
        "Binsort stop after n components",
        Some("0")
    ),
    set!(
        "BF",
        "BF",
        None,
        Float {
            min: 0.0,
            max: 999e12,
            unit: ""
        },
        BIN,
        "n",
        "Number of components to test",
        None
    ),
    set!(
        "BR",
        "BR",
        None,
        Int { min: 0, max: 255 },
        BIN,
        "Retries",
        "Binsort B retries",
        Some("0")
    ),
    set!(
        "BV",
        "BV",
        None,
        Choice(&[(0, "0V/+5V"), (1, "0V/+18V")]),
        BIN,
        "Levels",
        "Binsort B logic levels",
        Some("0")
    ),
    set!(
        "BG",
        "BG",
        None,
        Choice(&[(0, "negative"), (1, "positive")]),
        BIN,
        "Logic",
        "Binsort B logic sense",
        Some("0")
    ),
    // ── STORE / PROGRAM ──
    act!(
        "SS",
        "SS",
        None,
        SETUP_STORE,
        STO,
        "Store set-up n (1..9 volatile, 10..16 non-volatile)"
    ),
    act!("RS", "RS", None, SETUP_STORE, STO, "Recall set-up n"),
    act!("CS", "CS", None, SETUP_STORE, STO, "Clear set-up n"),
    act!(
        "SR",
        "SR",
        None,
        Int { min: 1, max: 9 },
        STO,
        "Store present result in store n"
    ),
    act!(
        "#L",
        "#L",
        None,
        Int { min: 1, max: 9 },
        STO,
        "Learn program n"
    ),
    act!("#Q", "#Q", None, NoArg, STO, "Quit learn / edit"),
    act!(
        "#E",
        "#E",
        None,
        Int { min: 1, max: 9 },
        STO,
        "Edit program n"
    ),
    act!("#I", "#I", None, NoArg, STO, "Edit: insert"),
    act!("#D", "#D", None, NoArg, STO, "Edit: delete"),
    act!("#F", "#F", None, NoArg, STO, "Edit: next line"),
    act!("#B", "#B", None, NoArg, STO, "Edit: previous line"),
    act!("#C", "#C", None, PROG, STO, "Clear program n"),
    act!("#K", "#K", None, Raw, STO, "Copy program n,m"),
    act!("#P", "#P", None, PROG, STO, "List program n"),
    act!(
        "JP",
        "JP",
        None,
        Int { min: 1, max: 99 },
        STO,
        "Jump to program line n"
    ),
    act!("EP", "EP", None, PROG, STO, "Execute program n"),
    qry!(
        "PN",
        "PN",
        None,
        PROG,
        STO,
        "Number of instructions in program n"
    ),
    // ── SYSTEM / DIRECT ACTIONS ──
    act!(
        "SI",
        "SI",
        None,
        NoArg,
        SYS,
        "Single measurement (advances a sweep one point)"
    ),
    act!(
        "RE",
        "RE",
        None,
        NoArg,
        SYS,
        "Recycle: repetitive measurements / run the sweep"
    ),
    act!(
        "HS",
        "HS",
        None,
        NoArg,
        SYS,
        "Sweep hold (again to continue)"
    ),
    act!(
        "BK",
        "BK",
        None,
        NoArg,
        SYS,
        "BREAK: stop measurements, generator off"
    ),
    act!("CP", "CP", None, NoArg, SYS, "Pause / continue program"),
    act!("DO", "DO", None, NoArg, SYS, "Output last result again"),
    act!("CE", "CE", None, NoArg, SYS, "Clear error code"),
    act!("LL", "LL", None, NoArg, SYS, "Local"),
    act!("RM", "RM", None, NoArg, SYS, "Remote"),
    act!(
        "TT",
        "TT",
        None,
        Choice(&[(0, "self test"), (1, "initialize"), (2, "reset")]),
        SYS,
        "Self test / initialize (clears file, stores, programs) / reset"
    ),
    act!(
        "TM",
        "TM",
        None,
        TimePair { max_h: 23 },
        SYS,
        "Set clock hh,mm"
    ),
    qry!("TM0", "TM", Some("0"), NoArg, SYS, "Clock hours"),
    qry!("TM1", "TM", Some("1"), NoArg, SYS, "Clock minutes"),
    qry!("TM2", "TM", Some("2"), NoArg, SYS, "Clock seconds"),
    act!(
        "ST",
        "ST",
        None,
        Int { min: 0, max: 8 },
        SYS,
        "Status page on front panel: 0 program 1 µP 2 interface 3 store 4 file 5 function 6 const 7 results 8 stats"
    ),
    act!(
        "PG",
        "PG",
        None,
        Choice(&[(0, "next"), (1, "previous")]),
        SYS,
        "Status: next / previous page"
    ),
    act!(
        "SM",
        "SM",
        None,
        Choice(&[(0, "next"), (1, "previous")]),
        SYS,
        "Mini-status page"
    ),
    act!(
        "VR",
        "VR",
        None,
        Int { min: 0, max: 6 },
        SYS,
        "Vernier: 0 freq 1 ampl 2 bias 3 X-min 4 Y-min 5 X-max 6 Y-max"
    ),
    act!(
        "SP",
        "SP",
        None,
        Float {
            min: -20e6,
            max: 20e6,
            unit: ""
        },
        SYS,
        "Step vernier by value"
    ),
    qry!("AI", "AI", None, NoArg, SYS, "Auto-integration time used"),
    qry!(
        "AR0",
        "AR",
        Some("0"),
        NoArg,
        SYS,
        "Autorange: actual V1 range (1 30mV, 2 300mV, 3 3V)"
    ),
    qry!(
        "AR1",
        "AR",
        Some("1"),
        NoArg,
        SYS,
        "Autorange: actual V2 range"
    ),
    qry!(
        "AR2",
        "AR",
        Some("2"),
        NoArg,
        SYS,
        "Autorange: actual current range"
    ),
    qry!("TS", "TS", None, NoArg, SYS, "Self test results"),
    qry!("ER", "ER", None, NoArg, SYS, "Last error"),
    qry!("VN", "VN", None, NoArg, SYS, "Firmware version"),
    qry!("WK", "WK", None, NoArg, SYS, "Week of last calibration"),
    qry!("YR", "YR", None, NoArg, SYS, "Year of last calibration"),
    qry!("PC", "PC", None, NoArg, SYS, "Place of last calibration"),
];

/// Label of a display source argument (`1,3` → `Z1=V1/I`).
pub fn source_name(arg: &str) -> Option<&'static str> {
    SOURCES.iter().find(|(c, _)| *c == arg).map(|(_, l)| *l)
}
