"""Fit a component model to one impedance sweep written by solartron, and plot it.

Usage:
    uv run visualize/plot_impedance.py FILE.csv --model KIND [options]

KIND is the :zmeas kind: r c l rcs rcp rls rlp rlcs rlcp randles, or cpe:
a capacitor whose C and loss change with frequency (Rs + CPE).

Options:
    --short S.csv        short-circuit sweep of the leads (:zcal short)
    --open O.csv         open-circuit sweep of the leads (:zcal open)
    --out DIR            where the figures go (default: next to FILE.csv)
    --title TEXT         figure title
    --write-corrected F  save the corrected sweep as CSV
    --ref OHMS           reference resistance line (e.g. a multimeter reading)
    --ref-label TEXT     label for the reference line

The CSV must hold Z', Z" against frequency (CZ0, as :zmeas records it).
Calibration sweeps must have the same frequencies as FILE.csv, which they do
when :zcal runs after the :zmeas it calibrates.

Prints the fitted values with their 1 sigma fit uncertainty, writes
<stem>-fit.csv next to FILE.csv, and saves the bode-mag, bode-phase, rx and
nyquist figures as <stem>-<view>{,-clean}.{html,png}.
"""

import csv
import math
import os
import sys
from collections.abc import Callable, Sequence
from typing import Any, Literal, NamedTuple, cast

import graphstyle as gs
import numpy as np
import numpy.typing as npt
import plotly.graph_objects as go
import scipy.optimize
from graphstyle import output, style
from graphstyle.charts import Draw
from graphstyle.notes import fraction, offsets

type Floats = npt.NDArray[np.floating[Any]]
type Complexes = npt.NDArray[np.complexfloating[Any, Any]]
type View = Literal["bode-mag", "bode-phase", "rx", "nyquist"]

VIEWS: tuple[View, ...] = ("bode-mag", "bode-phase", "rx", "nyquist")
VAR, PAR1, PAR2, ERR = 2, 3, 4, 5
OPTIONS = (
    "--model",
    "--short",
    "--open",
    "--out",
    "--title",
    "--write-corrected",
    "--ref",
    "--ref-label",
)
FIT_POINTS = 200
# the cpe model quotes its capacitance at this frequency
CPE_REF_HZ = 1e3
# scipy has no type stubs
least_squares = cast(Callable[..., Any], scipy.optimize.least_squares)
NOTICE = "uncertainty is the statistical fit uncertainty (1σ), not the 1260's accuracy"


# ───────────────────────── data ─────────────────────────


class Sweep(NamedTuple):
    path: str
    f: Floats
    z: Complexes
    # nonzero: the 1260 flagged the point (e.g. 81 input overload)
    err: npt.NDArray[np.int64]


class BadFile(NamedTuple):
    path: str
    why: str


class Mismatch(NamedTuple):
    cal: str
    why: str


class UsageError(NamedTuple):
    why: str


def load(path: str) -> Sweep | BadFile:
    """R, X rows of a solartron CSV, in file order."""
    with open(path, newline="") as f:
        rows = list(csv.reader(f))
    if not rows or len(rows[0]) <= PAR2:
        return BadFile(path, "not a solartron CSV (fewer than 5 columns)")
    header = rows[0]
    if not header[VAR].startswith("freq"):
        return BadFile(path, f"the sweep variable is '{header[VAR]}', not frequency")
    if not (header[PAR1].startswith("Z'") and header[PAR2].startswith('Z"')):
        return BadFile(
            path,
            f"columns are '{header[PAR1]}', '{header[PAR2]}', not Z', Z\": "
            "record impedance with :zmeas",
        )
    data = [r for r in rows[1:] if len(r) > PAR2 and r[VAR]]
    if not data:
        return BadFile(path, "no rows with a frequency")
    has_err = len(header) > ERR and header[ERR] == "error"
    return Sweep(
        path,
        np.array([float(r[VAR]) for r in data]),
        np.array([complex(float(r[PAR1]), float(r[PAR2])) for r in data]),
        np.array(
            [int(r[ERR] or 0) if has_err and len(r) > ERR else 0 for r in data],
            dtype=np.int64,
        ),
    )


def usable(s: Sweep) -> npt.NDArray[np.bool_]:
    """Points to fit; says on stderr why any are left out."""
    flagged = s.err != 0
    empty = ~flagged & ~(np.isfinite(s.z) & (np.abs(s.z) > 0))
    for n, why in (
        (np.count_nonzero(flagged), "flagged with an instrument error"),
        (np.count_nonzero(empty), "with |Z| = 0 (after correction)"),
    ):
        if n:
            print(f"warning: {s.path}: {n} points {why} are left out", file=sys.stderr)
    return ~flagged & ~empty


def same_points(dut: Sweep, cal: Sweep) -> Mismatch | None:
    if len(dut.f) != len(cal.f):
        return Mismatch(
            cal.path,
            f"{len(cal.f)} points, the DUT sweep has {len(dut.f)}: "
            "record it with :zcal right after the :zmeas",
        )
    differ = np.flatnonzero(~np.isclose(dut.f, cal.f, rtol=1e-4, atol=0.0))
    if differ.size:
        i = int(differ[0])
        return Mismatch(
            cal.path,
            f"point {i + 1} is at {eng(float(cal.f[i]), 'Hz')}, the DUT's at "
            f"{eng(float(dut.f[i]), 'Hz')}: record it with :zcal right after the :zmeas",
        )
    return None


def corrected(dut: Sweep, short: Sweep | None, open_: Sweep | None) -> Sweep:
    """Lead compensation. Frequencies must already match point for point."""
    zm = dut.z
    err = dut.err.copy()
    match short, open_:
        case None, None:
            return dut
        case Sweep() as s, None:
            z = zm - s.z
            err |= s.err
        case None, Sweep() as o:
            z = zm * o.z / (o.z - zm)
            err |= o.err
        case Sweep() as s, Sweep() as o:
            z = (zm - s.z) / (1 - (zm - s.z) / (o.z - s.z))
            err |= s.err | o.err
    return Sweep(dut.path, dut.f, z, err)


# ───────────────────────── models ─────────────────────────


class Model(NamedTuple):
    describe: str
    # (name, unit) per parameter
    params: tuple[tuple[str, str], ...]
    z: Callable[[Floats, Floats], Complexes]
    guess: Callable[[Floats, Complexes], Floats]
    # corner/resonance: f = k * prod(p ** exponent); None if the kind has none
    corner: tuple[float, tuple[float, ...]] | None


def jw(f: Floats) -> Complexes:
    return 2j * math.pi * f


def res(r: float, f: Floats) -> Complexes:
    return r + 0j * f


def ind(inductance: float, f: Floats) -> Complexes:
    return jw(f) * inductance


def cap(c: float, f: Floats) -> Complexes:
    return 1 / (jw(f) * c)


def parallel(*zs: Complexes) -> Complexes:
    return 1 / np.sum(np.stack([1 / z for z in zs]), axis=0)


def z_r(p: Floats, f: Floats) -> Complexes:
    return res(p[0], f)


def z_rc_series(p: Floats, f: Floats) -> Complexes:
    return res(p[0], f) + cap(p[1], f)


def z_rl_series(p: Floats, f: Floats) -> Complexes:
    return res(p[0], f) + ind(p[1], f)


def z_rc_parallel(p: Floats, f: Floats) -> Complexes:
    return parallel(res(p[0], f), cap(p[1], f))


def z_rl_parallel(p: Floats, f: Floats) -> Complexes:
    return parallel(res(p[0], f), ind(p[1], f))


def z_rlc_series(p: Floats, f: Floats) -> Complexes:
    return res(p[0], f) + ind(p[1], f) + cap(p[2], f)


def z_rlc_parallel(p: Floats, f: Floats) -> Complexes:
    return parallel(res(p[0], f), ind(p[1], f), cap(p[2], f))


def z_randles(p: Floats, f: Floats) -> Complexes:
    return res(p[0], f) + parallel(res(p[1], f), cap(p[2], f))


def cpe(n: float, c_ref: float, f: Floats) -> Complexes:
    """1 / (Q (jω)^n), with Q chosen so |Z| = 1 / (ωC) at CPE_REF_HZ."""
    w_ref = 2 * math.pi * CPE_REF_HZ
    return 1 / (c_ref * w_ref ** (1 - n) * jw(f) ** n)


def z_cpe(p: Floats, f: Floats) -> Complexes:
    return res(p[0], f) + cpe(p[1], p[2], f)


def lowest(f: Floats, v: Floats) -> float:
    return float(v[int(np.argmin(f))])


def highest(f: Floats, v: Floats) -> float:
    return float(v[int(np.argmax(f))])


def positive(v: float, floor: float) -> float:
    return max(floor, abs(v))


def median_c(f: Floats, z: Complexes) -> float:
    """C from the reactance, where it is capacitive."""
    x = z.imag
    c = -1 / (2 * math.pi * f[x < 0] * x[x < 0])
    return float(np.median(c)) if c.size else 1e-6


def median_l(f: Floats, z: Complexes) -> float:
    x = z.imag
    ls = x[x > 0] / (2 * math.pi * f[x > 0])
    return float(np.median(ls)) if ls.size else 1e-3


def scale(z: Complexes) -> float:
    return float(np.median(np.abs(z)))


def guess_r(_f: Floats, z: Complexes) -> Floats:
    return np.array([positive(float(np.median(z.real)), 1e-6 * scale(z))])


def guess_series_c(f: Floats, z: Complexes) -> Floats:
    return np.array(
        [positive(highest(f, z.real), 1e-6 * scale(z)), positive(median_c(f, z), 1e-15)]
    )


def guess_series_l(f: Floats, z: Complexes) -> Floats:
    return np.array(
        [positive(lowest(f, z.real), 1e-6 * scale(z)), positive(median_l(f, z), 1e-12)]
    )


def guess_rcp(f: Floats, z: Complexes) -> Floats:
    y = 1 / z
    c = y.imag / (2 * math.pi * f)
    return np.array(
        [positive(lowest(f, z.real), 1e-6), positive(float(np.median(c)), 1e-15)]
    )


def guess_rlp(f: Floats, z: Complexes) -> Floats:
    y = 1 / z
    b = y.imag
    ls = -1 / (2 * math.pi * f[b < 0] * b[b < 0])
    return np.array(
        [
            positive(highest(f, z.real), 1e-6),
            positive(float(np.median(ls)) if ls.size else 1e-3, 1e-12),
        ]
    )


def guess_rlcs(f: Floats, z: Complexes) -> Floats:
    i = int(np.argmin(np.abs(z)))
    w0 = 2 * math.pi * float(f[i])
    w_lo = 2 * math.pi * float(np.min(f))
    c = positive(-1 / (w_lo * lowest(f, z.imag)), 1e-15)
    return np.array([positive(float(z.real[i]), 1e-6), 1 / (w0**2 * c), c])


def guess_rlcp(f: Floats, z: Complexes) -> Floats:
    i = int(np.argmax(np.abs(z)))
    w0 = 2 * math.pi * float(f[i])
    w_lo = 2 * math.pi * float(np.min(f))
    y_lo = 1 / z[int(np.argmin(f))]
    inductance = positive(-1 / (w_lo * float(y_lo.imag)), 1e-12)
    return np.array(
        [positive(float(z.real[i]), 1e-6), inductance, 1 / (w0**2 * inductance)]
    )


def guess_cpe(f: Floats, z: Complexes) -> Floats:
    """n from the slope of log|X| against log f, C from X at each point."""
    x = z.imag
    cap_ = x < 0
    if np.count_nonzero(cap_) < 2:
        return np.array([positive(highest(f, z.real), 1e-6 * scale(z)), 1.0, 1e-6])
    fc, xc = f[cap_], -x[cap_]
    slope = float(np.polyfit(np.log(fc), np.log(xc), 1)[0])
    n = min(max(-slope, 0.3), 1.0)
    # X = -sin(nπ/2) / (Q ω^n)
    q = np.sin(n * math.pi / 2) / (xc * (2 * math.pi * fc) ** n)
    c_ref = float(np.median(q)) * (2 * math.pi * CPE_REF_HZ) ** (n - 1)
    return np.array([positive(highest(f, z.real), 1e-6 * scale(z)), n, c_ref])


def guess_randles(f: Floats, z: Complexes) -> Floats:
    rs = positive(highest(f, z.real), 1e-6)
    rct = positive(lowest(f, z.real) - rs, 1e-6)
    peak = float(f[int(np.argmax(-z.imag))])
    return np.array([rs, rct, 1 / (2 * math.pi * peak * rct)])


MODELS: dict[str, Model] = {
    "r": Model("R", (("R", "Ω"),), z_r, guess_r, None),
    "c": Model(
        "C in series with ESR",
        (("ESR", "Ω"), ("C", "F")),
        z_rc_series,
        guess_series_c,
        None,
    ),
    "l": Model(
        "L in series with R",
        (("R", "Ω"), ("L", "H")),
        z_rl_series,
        guess_series_l,
        None,
    ),
    "rcs": Model(
        "R + C in series",
        (("R", "Ω"), ("C", "F")),
        z_rc_series,
        guess_series_c,
        (1 / (2 * math.pi), (-1.0, -1.0)),
    ),
    "rcp": Model(
        "R ∥ C",
        (("R", "Ω"), ("C", "F")),
        z_rc_parallel,
        guess_rcp,
        (1 / (2 * math.pi), (-1.0, -1.0)),
    ),
    "rls": Model(
        "R + L in series",
        (("R", "Ω"), ("L", "H")),
        z_rl_series,
        guess_series_l,
        (1 / (2 * math.pi), (1.0, -1.0)),
    ),
    "rlp": Model(
        "R ∥ L",
        (("R", "Ω"), ("L", "H")),
        z_rl_parallel,
        guess_rlp,
        (1 / (2 * math.pi), (1.0, -1.0)),
    ),
    "rlcs": Model(
        "R + L + C in series",
        (("R", "Ω"), ("L", "H"), ("C", "F")),
        z_rlc_series,
        guess_rlcs,
        (1 / (2 * math.pi), (0.0, -0.5, -0.5)),
    ),
    "rlcp": Model(
        "R ∥ L ∥ C",
        (("R", "Ω"), ("L", "H"), ("C", "F")),
        z_rlc_parallel,
        guess_rlcp,
        (1 / (2 * math.pi), (0.0, -0.5, -0.5)),
    ),
    "randles": Model(
        "Rs + (Rct ∥ Cdl)",
        (("Rs", "Ω"), ("Rct", "Ω"), ("Cdl", "F")),
        z_randles,
        guess_randles,
        (1 / (2 * math.pi), (0.0, -1.0, -1.0)),
    ),
    "cpe": Model(
        "Rs + CPE (C and loss vary with f)",
        (("Rs", "Ω"), ("n", ""), (f"C@{CPE_REF_HZ / 1e3:g}kHz", "F")),
        z_cpe,
        guess_cpe,
        None,
    ),
}


# ───────────────────────── fit ─────────────────────────


class Param(NamedTuple):
    name: str
    unit: str
    value: float
    # 1 sigma; None when the fit cannot tell
    sigma: float | None


class Fit(NamedTuple):
    kind: str
    values: Floats
    params: tuple[Param, ...]
    corner: Param | None
    # rms of |Zfit - Z| / |Z| over the fitted points, in %
    residual_pct: float
    worst_f: float
    worst_pct: float
    points: int


class TooFewPoints(NamedTuple):
    points: int


def corner_name(kind: str) -> str:
    return "f0" if kind in ("rlcs", "rlcp") else "fc"


def fit(kind: str, f: Floats, z: Complexes) -> Fit | TooFewPoints:
    model = MODELS[kind]
    if f.size == 0:
        return TooFewPoints(0)

    def residual(lp: Floats) -> Floats:
        rel = (model.z(np.exp(lp), f) - z) / np.abs(z)
        return np.concatenate([rel.real, rel.imag])

    start = np.log(model.guess(f, z))
    result: Any = least_squares(residual, start, xtol=1e-12, ftol=1e-12, gtol=1e-12)
    lp: Floats = np.asarray(result.x, dtype=np.float64)
    jac: Floats = np.asarray(result.jac, dtype=np.float64)
    res: Floats = np.asarray(result.fun, dtype=np.float64)
    values = np.exp(lp)
    m, n = res.size, lp.size
    cov = log_covariance(jac, res, m, n)
    sig = None if cov is None else np.sqrt(np.diag(cov))
    params = tuple(
        Param(name, unit, float(v), None if sig is None else float(v * sig[i]))
        for i, ((name, unit), v) in enumerate(zip(model.params, values))
    )
    rel = np.abs(model.z(values, f) - z) / np.abs(z)
    worst = int(np.argmax(rel))
    return Fit(
        kind,
        values,
        params,
        corner_param(kind, values, cov),
        float(np.sqrt(np.mean(rel**2)) * 100),
        float(f[worst]),
        float(rel[worst] * 100),
        int(f.size),
    )


def log_covariance(jac: Floats, res: Floats, m: int, n: int) -> Floats | None:
    """s² (JᵀJ)⁻¹ of the log parameters; None when singular or m ≤ n."""
    if m <= n:
        return None
    jtj = jac.T @ jac
    if not np.all(np.isfinite(jtj)) or np.linalg.cond(jtj) > 1e14:
        return None
    s2 = float(res @ res) / (m - n)
    return s2 * np.linalg.inv(jtj)


def corner_param(kind: str, values: Floats, cov: Floats | None) -> Param | None:
    c = MODELS[kind].corner
    if c is None:
        return None
    k, exps = c
    g = np.array(exps)
    fc = k * float(np.prod(values**g))
    sigma = None if cov is None else fc * math.sqrt(float(g @ cov @ g))
    return Param(corner_name(kind), "Hz", fc, sigma)


def model_line(kind: str, values: Floats, f: Floats) -> tuple[Floats, Complexes]:
    """The fitted model on a dense log grid over the measured range."""
    grid = np.logspace(math.log10(f.min()), math.log10(f.max()), FIT_POINTS)
    return grid, MODELS[kind].z(values, grid)


# ───────────────────────── text ─────────────────────────

PREFIXES = {
    -15: "f",
    -12: "p",
    -9: "n",
    -6: "µ",
    -3: "m",
    0: "",
    3: "k",
    6: "M",
    9: "G",
}


def exponent(v: float, unit: str, digits: int = 5) -> int:
    """Engineering exponent of v as shown with `digits` significant digits."""
    # no prefix on a bare number: n = 0.95, not 950 m
    if v == 0 or not math.isfinite(v) or not unit:
        return 0
    # 999.998e-9 at 5 digits is 1.0000e-6, so µ, not n
    shown = float(f"{v:.{digits - 1}e}")
    return min(max(math.floor(math.log10(abs(shown)) / 3) * 3, -15), 9)


def suffix(e: int, unit: str) -> str:
    return f" {PREFIXES[e]}{unit}" if unit else ""


def eng(v: float, unit: str, digits: int = 5) -> str:
    e = exponent(v, unit, digits)
    m = v / 10**e
    shown = float(f"{m:.{digits - 1}e}")
    lead = math.floor(math.log10(abs(shown))) if shown else 0
    decimals = max(0, digits - 1 - lead)
    return f"{m:.{decimals}f}{suffix(e, unit)}"


def percent(v: float) -> str:
    return f"{v:.2f}" if v >= 0.01 else f"{v:.1e}"


def with_sigma(p: Param) -> str:
    """'C = 1.0312 µF ± 0.0041 µF (0.40 %)'"""
    if p.sigma is None:
        return f"{p.name} = {eng(p.value, p.unit)} (uncertainty unavailable)"
    e = exponent(p.value, p.unit)
    m, s = p.value / 10**e, p.sigma / 10**e
    decimals = max(0, 4 - (math.floor(math.log10(abs(m))) if m else 0))
    # enough decimals to show two digits of sigma
    if s > 0:
        decimals = min(max(decimals, 1 - math.floor(math.log10(s))), 9)
    unit = suffix(e, p.unit)
    return (
        f"{p.name} = {m:.{decimals}f}{unit} ± {s:.{decimals}f}{unit} "
        f"({percent(p.sigma / p.value * 100)} %)"
    )


def short_sigma(p: Param) -> str:
    """'C = 1.0312 µF ± 0.40 %' for figure notes."""
    pct = "σ n/a" if p.sigma is None else f"± {percent(p.sigma / p.value * 100)} %"
    return f"{p.name} = {eng(p.value, p.unit, 4)} {pct}"


def report(r: Fit) -> list[str]:
    lines = [
        f"model: {r.kind} ({MODELS[r.kind].describe}), {r.points} points fitted",
        *(with_sigma(p) for p in r.params),
    ]
    if r.corner:
        lines.append(with_sigma(r.corner))
    lines.append(
        f"fit residual = {percent(r.residual_pct)} % rms "
        f"(worst {percent(r.worst_pct)} % at {eng(r.worst_f, 'Hz', 4)})"
    )
    lines.append(NOTICE)
    return lines


def write_fit(path: str, r: Fit) -> None:
    rows = [
        [p.name, f"{p.value:.6e}", "" if p.sigma is None else f"{p.sigma:.6e}", p.unit]
        for p in (*r.params, *([r.corner] if r.corner else []))
    ]
    rows += [
        ["residual_rms", f"{r.residual_pct:.4f}", "", "%"],
        ["worst_residual", f"{r.worst_pct:.4f}", "", "%"],
        ["worst_residual_freq", f"{r.worst_f:.6e}", "", "Hz"],
        ["points", str(r.points), "", ""],
    ]
    with open(path, "w", newline="") as fh:
        w = csv.writer(fh)
        w.writerow(["parameter", "value", "sigma", "unit"])
        w.writerows(rows)


def write_corrected(path: str, s: Sweep) -> None:
    """Same columns as a :record file, so both plot scripts read it back."""
    with open(path, "w", newline="") as fh:
        w = csv.writer(fh)
        w.writerow(["host_time", "elapsed_s", "freq [Hz]", "Z' [Ω]", 'Z" [Ω]', "error"])
        w.writerows(
            ("", "", f"{f:e}", f"{z.real:e}", f"{z.imag:e}", str(e))
            for f, z, e in zip(s.f, s.z, s.err)
        )


# ───────────────────────── figures ─────────────────────────


class ViewAxes(NamedTuple):
    x: gs.Axis
    y: gs.Axis
    log_x: bool
    log_y: bool
    equal: bool


FREQ = gs.Axis("Frequency", "Hz")
AXES: dict[View, ViewAxes] = {
    "bode-mag": ViewAxes(FREQ, gs.Axis("|Z|", "Ω"), True, True, False),
    "bode-phase": ViewAxes(FREQ, gs.Axis("Phase θ", "°"), True, False, False),
    "rx": ViewAxes(FREQ, gs.Axis("Z′, Z″", "Ω"), True, False, False),
    "nyquist": ViewAxes(gs.Axis("Z′", "Ω"), gs.Axis("−Z″", "Ω"), False, False, True),
}


def view_xy(view: View, f: Floats, z: Complexes) -> list[tuple[str, Floats, Floats]]:
    """(name suffix, x, y) per series a view draws for one data set."""
    match view:
        case "bode-mag":
            return [("", f, np.abs(z))]
        case "bode-phase":
            return [("", f, np.degrees(np.angle(z)))]
        case "rx":
            return [(" Z′", f, z.real), (" Z″", f, z.imag)]
        case "nyquist":
            return [("", z.real, -z.imag)]


def view_series(
    view: View, name: str, f: Floats, z: Complexes, draw: Draw
) -> list[gs.Series]:
    return [gs.Series(f"{name}{s}", x, y, draw) for s, x, y in view_xy(view, f, z)]


def note_at(view: View, f: float, z: complex) -> tuple[float, float]:
    """Where a note about the point (f, z) sits in a view (rx: on Z′)."""
    _, x, y = view_xy(view, np.array([f]), np.array([z]))[0]
    return float(x[0]), float(y[0])


def figure(view: View, series: Sequence[gs.Series], title: str, sub: str) -> go.Figure:
    a = AXES[view]
    return gs.lines(
        series=series,
        title=title,
        subtitle=sub,
        x=a.x,
        y=a.y,
        log_x=a.log_x,
        log_y=a.log_y,
        equal_axes=a.equal,
    )


# plot area in px, and note text boxes as fractions of it
PLOT_W = style.WIDTH - style.MARGIN["l"] - style.MARGIN["r"]
PLOT_H = style.HEIGHT - style.MARGIN["t"] - style.MARGIN["b"]
BIG = (260 / PLOT_W, 75 / PLOT_H)
SMALL = (110 / PLOT_W, 40 / PLOT_H)


class Placed(NamedTuple):
    """A note already on the figure: anchor in data units, note number, box size."""

    x: float
    y: float
    n: int
    size: tuple[float, float]


class Frame(NamedTuple):
    """A view's data in axis units (log10 on log axes), for placing notes."""

    log_x: bool
    log_y: bool
    xs: npt.NDArray[np.float64]
    ys: npt.NDArray[np.float64]


def frame(view: View, series: Sequence[gs.Series]) -> Frame:
    a = AXES[view]

    def axis_units(vals: list[npt.ArrayLike], log: bool) -> npt.NDArray[np.float64]:
        v = np.concatenate([np.ravel(np.asarray(x, dtype=np.float64)) for x in vals])
        return np.log10(v[v > 0]) if log else v

    return Frame(
        a.log_x,
        a.log_y,
        axis_units([s.x for s in series], a.log_x),
        axis_units([s.y for s in series], a.log_y),
    )


def rel(fr: Frame, x: float, y: float) -> tuple[float, float] | None:
    """(x, y) as fractions of the data range; None where a log axis cannot go."""
    if (fr.log_x and x <= 0) or (fr.log_y and y <= 0):
        return None
    px = math.log10(x) if fr.log_x else x
    py = math.log10(y) if fr.log_y else y
    return fraction(px, fr.xs), fraction(py, fr.ys)


def text_box(fr: Frame, note: Placed) -> tuple[float, float, float, float] | None:
    """Centre and size of a note's text in plot fractions, as graphstyle offsets it."""
    r = rel(fr, note.x, note.y)
    if r is None:
        return None
    ox, oy = offsets(r[0], r[1], note.n)
    return r[0] + ox / PLOT_W, r[1] - oy / PLOT_H, *note.size


def clutter(fr: Frame, note: Placed, taken: Sequence[Placed]) -> float:
    """Data points under the note's text, plus overlap with notes already placed."""
    box = text_box(fr, note)
    if box is None:
        return math.inf
    cx, cy, w, h = box
    # plotly pads the axes a little beyond the data
    if abs(cx - 0.5) + w / 2 > 0.6 or abs(cy - 0.5) + h / 2 > 0.6:
        return math.inf
    fx = (fr.xs - fr.xs.min()) / (float(np.ptp(fr.xs)) or 1.0)
    fy = (fr.ys - fr.ys.min()) / (float(np.ptp(fr.ys)) or 1.0)
    hits = np.count_nonzero((np.abs(fx - cx) < w / 2) & (np.abs(fy - cy) < h / 2))
    overlap = 0.0
    for other in taken:
        ob = text_box(fr, other)
        if ob is None:
            continue
        dx = max(0.0, (w + ob[2]) / 2 - abs(cx - ob[0]))
        dy = max(0.0, (h + ob[3]) / 2 - abs(cy - ob[1]))
        # one shared box area is worth as much as the whole data set
        overlap += dx * dy / (w * h) * fr.xs.size
    return float(hits) + overlap


def place(
    view: View,
    kind: str,
    values: Floats,
    freqs: Sequence[float],
    fr: Frame,
    n: int,
    taken: Sequence[Placed],
) -> Placed:
    """The spot on the fitted curve, among freqs, whose note covers the least."""
    z = MODELS[kind].z(values, np.array(freqs))
    spots = [Placed(*note_at(view, f, complex(zi)), n, BIG) for f, zi in zip(freqs, z)]
    return min(spots, key=lambda p: clutter(fr, p, taken))


def candidates(r: Fit, f: Floats) -> list[float]:
    fmin, fmax = float(f.min()), float(f.max())
    corner = [r.corner.value] if r.corner and fmin <= r.corner.value <= fmax else []
    return [*corner, *(float(x) for x in np.geomspace(fmin, fmax, 13))]


def corner_label(view: View, r: Fit, fr: Frame) -> list[Placed]:
    """The corner's line label at the top of the plot, as a note to keep clear of."""
    if r.corner is None or view == "nyquist":
        return []
    top = float(10 ** fr.ys.max()) if fr.log_y else float(fr.ys.max())
    return [Placed(r.corner.value, top, 2, (40 / PLOT_W, 20 / PLOT_H))]


def headline(r: Fit, label: str = "") -> tuple[str, str]:
    """Note title and detail lines with the fitted values ± σ."""
    head = r.params[-1]
    last = f"residual {percent(r.residual_pct)} % rms"
    if r.corner:
        last = f"{short_sigma(r.corner)} · {last}"
    detail = [*(short_sigma(p) for p in r.params[:-1]), last]
    return f"{label}{short_sigma(head)}", "<br>".join(detail)


def fit_notes(
    view: View, r: Fit, f: Floats, series: Sequence[gs.Series]
) -> list[gs.Note]:
    """Headline with the fitted values, the worst point, the corner."""
    fr = frame(view, series)
    wz = complex(MODELS[r.kind].z(r.values, np.array([r.worst_f]))[0])
    worst = Placed(*note_at(view, r.worst_f, wz), 2, SMALL)
    head = place(
        view,
        r.kind,
        r.values,
        candidates(r, f),
        fr,
        1,
        [worst, *corner_label(view, r, fr)],
    )
    # note order matters: graphstyle flips every second note vertically
    notes: list[gs.Note] = [
        gs.Point(head.x, head.y, *headline(r)),
        gs.Point(
            worst.x,
            worst.y,
            f"Worst fit {percent(r.worst_pct)} %",
            f"at {eng(r.worst_f, 'Hz', 3)}",
        ),
    ]
    if r.corner and view != "nyquist":
        notes.append(gs.RefLine("x", r.corner.value, r.corner.name))
    return notes


def save(fig: go.Figure, name: str, notes: Sequence[gs.Note], out_dir: str) -> None:
    for path in output.save_to(
        fig, name, notes, out_dir, output.CHROME, output.FONT_DIR
    ):
        print(path)


# ───────────────────────── main ─────────────────────────


class Args(NamedTuple):
    csv: str
    kind: str
    short: str | None
    open: str | None
    out: str | None
    title: str
    write_corrected: str | None
    ref: float | None
    ref_label: str


def parse_args(argv: list[str]) -> Args | UsageError:
    if not argv or argv[0].startswith("--"):
        return UsageError("FILE.csv is required")
    flags, values = argv[1::2], argv[2::2]
    if len(flags) != len(values):
        return UsageError(f"{flags[-1]} needs a value")
    unknown = [f for f in flags if f not in OPTIONS]
    if unknown:
        return UsageError(f"unknown option {unknown[0]}")
    opts = dict(zip(flags, values))
    kind = opts.get("--model")
    if kind not in MODELS:
        return UsageError(f"--model must be one of {' '.join(MODELS)}")
    ref = opts.get("--ref")
    try:
        ref_ohms = None if ref is None else float(ref)
    except ValueError:
        return UsageError(f"--ref {ref}: not a number")
    stem = os.path.splitext(os.path.basename(argv[0]))[0]
    return Args(
        csv=argv[0],
        kind=kind,
        short=opts.get("--short"),
        open=opts.get("--open"),
        out=opts.get("--out"),
        title=opts.get("--title", f"{stem}: {MODELS[kind].describe}"),
        write_corrected=opts.get("--write-corrected"),
        ref=ref_ohms,
        ref_label=opts.get("--ref-label", "reference"),
    )


def load_or_exit(path: str) -> Sweep:
    match load(path):
        case BadFile(p, why):
            print(f"{p}: {why}", file=sys.stderr)
            sys.exit(1)
        case s:
            return s


def calibration(dut: Sweep, path: str | None) -> Sweep | None:
    if path is None:
        return None
    cal = load_or_exit(path)
    match same_points(dut, cal):
        case Mismatch(p, why):
            print(f"{p}: {why}", file=sys.stderr)
            sys.exit(1)
        case None:
            return cal


def main() -> None:
    match parse_args(sys.argv[1:]):
        case UsageError(why):
            print(f"{why}\n{__doc__}", file=sys.stderr)
            sys.exit(2)
        case a:
            pass
    meas = load_or_exit(a.csv)
    short, open_ = calibration(meas, a.short), calibration(meas, a.open)
    data = corrected(meas, short, open_)
    if a.write_corrected:
        write_corrected(a.write_corrected, data)
        print(a.write_corrected)
    good = usable(data)
    flagged = data.err != 0
    bad = int(np.count_nonzero(flagged))
    match fit(a.kind, data.f[good], data.z[good]):
        case TooFewPoints(n):
            print(f"{a.csv}: {n} usable points, nothing to fit", file=sys.stderr)
            sys.exit(1)
        case r:
            pass
    for line in report(r):
        print(line)
    stem = os.path.splitext(a.csv)[0]
    write_fit(f"{stem}-fit.csv", r)
    print(f"{stem}-fit.csv")

    fit_f, fit_z = model_line(a.kind, r.values, data.f[good])
    has_cal = short is not None or open_ is not None
    cal_names = " + ".join(
        n for n, c in (("short", short), ("open", open_)) if c is not None
    )
    sub = f"{len(data.f)} points" + (f", {cal_names} corrected" if has_cal else "")
    out_dir = a.out or os.path.dirname(os.path.abspath(a.csv))
    base = os.path.basename(stem)
    for view in VIEWS:
        series = [
            *(
                view_series(view, "as measured", meas.f, meas.z, "points")
                if has_cal
                else []
            ),
            *view_series(
                view,
                "corrected" if has_cal else "measured",
                data.f[good],
                data.z[good],
                "points",
            ),
            *(
                view_series(
                    view, "instrument error", data.f[flagged], data.z[flagged], "points"
                )
                if bad
                else []
            ),
            *view_series(view, f"fit {a.kind}", fit_f, fit_z, "line"),
        ]
        notes = fit_notes(view, r, data.f[good], series)
        if a.ref is not None and view in ("bode-mag", "rx"):
            notes.append(gs.RefLine("y", a.ref, f"{a.ref_label}: {eng(a.ref, 'Ω')}"))
        save(figure(view, series, a.title, sub), f"{base}-{view}", notes, out_dir)


if __name__ == "__main__":
    main()
