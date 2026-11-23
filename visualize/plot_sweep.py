"""Overlay one or more sweep CSV files written by solartron.

Usage:
    uv run visualize/plot_sweep.py NAME LABEL=FILE.csv [LABEL=FILE.csv ...]
                                   [--model KIND] [--out DIR]

Works with every CSV the program writes (:record and :file read). Column 3 is
the sweep variable, columns 4 and 5 are the two result parameters, with their
name and unit in the header.

Impedance files (Z', Z") get the same Bode, rx and Nyquist views as
plot_impedance.py. With --model KIND each of them is also fitted: the fitted
values are printed per file and drawn as a line and a note. Other files get
par1 and par2 against the sweep variable.

Figures are saved as NAME-<view>{,-clean}.{html,png} in --out, or next to the
first CSV.
"""

import csv
import os
import re
import sys
from typing import NamedTuple

import graphstyle as gs
import numpy as np
import plot_impedance as pi

VAR, PAR1, PAR2 = 2, 3, 4


class Column(NamedTuple):
    name: str
    unit: str


class Sweep(NamedTuple):
    label: str
    path: str
    var: Column
    par1: Column
    par2: Column
    x: pi.Floats
    p1: pi.Floats
    p2: pi.Floats


class Args(NamedTuple):
    name: str
    files: list[tuple[str, str]]
    kind: str | None
    out: str | None


def column(header: str) -> Column:
    """'|V2| [V]' -> Column('|V2|', 'V')"""
    m = re.match(r"(.*?)\s*\[(.*)\]$", header)
    return Column(m.group(1), m.group(2)) if m else Column(header, "")


def load(label: str, path: str) -> Sweep | pi.BadFile:
    with open(path, newline="") as f:
        rows = list(csv.reader(f))
    if not rows or len(rows[0]) <= PAR2:
        return pi.BadFile(path, "not a solartron CSV (fewer than 5 columns)")
    header, data = rows[0], [r for r in rows[1:] if len(r) > PAR2 and r[VAR]]
    if not data:
        return pi.BadFile(path, "no rows with a sweep variable")
    return Sweep(
        label,
        path,
        column(header[VAR]),
        column(header[PAR1]),
        column(header[PAR2]),
        *(np.array([float(r[i]) for r in data]) for i in (VAR, PAR1, PAR2)),
    )


def is_impedance(s: Sweep) -> bool:
    return s.var.unit == "Hz" and s.par1.name == "Z'" and s.par2.name == 'Z"'


def parse_args(argv: list[str]) -> Args | pi.UsageError:
    if len(argv) < 2 or "=" in argv[0] or argv[0].startswith("--"):
        return pi.UsageError("NAME and at least one LABEL=FILE.csv are required")
    files: list[tuple[str, str]] = []
    opts: dict[str, str] = {}
    rest = argv[1:]
    while rest:
        a = rest.pop(0)
        if a in ("--model", "--out"):
            if not rest:
                return pi.UsageError(f"{a} needs a value")
            opts[a] = rest.pop(0)
        elif "=" in a and not a.startswith("--"):
            label, path = a.split("=", 1)
            files.append((label, path))
        else:
            return pi.UsageError(f"unknown argument {a}")
    if not files:
        return pi.UsageError("at least one LABEL=FILE.csv is required")
    kind = opts.get("--model")
    if kind is not None and kind not in pi.MODELS:
        return pi.UsageError(f"--model must be one of {' '.join(pi.MODELS)}")
    return Args(argv[0], files, kind, opts.get("--out"))


def title(sweeps: list[Sweep]) -> str:
    return ", ".join(os.path.basename(s.path) for s in sweeps)


def range_text(s: Sweep) -> str:
    lo, hi = float(s.x.min()), float(s.x.max())
    return f"{s.var.name} {pi.eng(lo, s.var.unit, 3)} to {pi.eng(hi, s.var.unit, 3)}"


def fitted(s: Sweep, kind: str) -> pi.Fit | None:
    match pi.load(s.path):
        case pi.BadFile(p, why):
            print(f"{p}: {why}", file=sys.stderr)
            return None
        case z:
            pass
    good = pi.usable(z)
    match pi.fit(kind, z.f[good], z.z[good]):
        case pi.TooFewPoints(n):
            print(f"{s.label}: {n} usable points, nothing to fit", file=sys.stderr)
            return None
        case r:
            return r


def impedance_figures(a: Args, sweeps: list[Sweep], out_dir: str) -> None:
    fits = [fitted(s, a.kind) for s in sweeps] if a.kind else [None for _ in sweeps]
    for s, r in zip(sweeps, fits):
        if r is None:
            continue
        print(f"{s.label} ({s.path}):")
        for line in pi.report(r)[1:-1]:
            print(f"  {line}")
    if any(r is not None for r in fits):
        print(pi.NOTICE)
    zs = [s.p1 + 1j * s.p2 for s in sweeps]
    sub = range_text(sweeps[0]) + (f", fit {a.kind}" if a.kind else "")
    for view in pi.VIEWS:
        series = [
            *(
                x
                for s, z in zip(sweeps, zs)
                for x in pi.view_series(view, s.label, s.x, z, "points")
            ),
            *(
                x
                for s, r in zip(sweeps, fits)
                if r is not None
                for x in pi.view_series(
                    view,
                    f"{s.label} fit",
                    *pi.model_line(r.kind, r.values, s.x),
                    "line",
                )
            ),
        ]
        fr = pi.frame(view, series)
        taken: list[pi.Placed] = []
        notes: list[gs.Note] = []
        for s, r in zip(sweeps, fits):
            if r is None:
                continue
            spot = pi.place(
                view,
                r.kind,
                r.values,
                pi.candidates(r, s.x),
                fr,
                len(taken) + 1,
                taken,
            )
            taken.append(spot)
            notes.append(gs.Point(spot.x, spot.y, *pi.headline(r, f"{s.label}: ")))
        pi.save(
            pi.figure(view, series, title(sweeps), sub),
            f"{a.name}-{view}",
            notes,
            out_dir,
        )


def other_figures(a: Args, sweeps: list[Sweep], out_dir: str) -> None:
    first = sweeps[0]
    log_x = all(float(s.x.min()) > 0 for s in sweeps) and first.var.unit == "Hz"
    for par, col in (("par1", first.par1), ("par2", first.par2)):
        series = [
            gs.Series(s.label, s.x, s.p1 if par == "par1" else s.p2, "points")
            for s in sweeps
        ]
        fig = gs.lines(
            series=series,
            title=title(sweeps),
            subtitle=range_text(first),
            x=gs.Axis(first.var.name, first.var.unit),
            y=gs.Axis(col.name, col.unit),
            log_x=log_x,
        )
        pi.save(fig, f"{a.name}-{par}", [], out_dir)


def main() -> None:
    match parse_args(sys.argv[1:]):
        case pi.UsageError(why):
            print(f"{why}\n{__doc__}", file=sys.stderr)
            sys.exit(2)
        case a:
            pass
    loaded = [load(label, path) for label, path in a.files]
    bad = [b for b in loaded if isinstance(b, pi.BadFile)]
    for b in bad:
        print(f"{b.path}: {b.why}", file=sys.stderr)
    if bad:
        sys.exit(1)
    sweeps = [s for s in loaded if isinstance(s, Sweep)]
    out_dir = a.out or os.path.dirname(os.path.abspath(sweeps[0].path))
    if all(is_impedance(s) for s in sweeps):
        impedance_figures(a, sweeps, out_dir)
        return
    if a.kind:
        print("--model needs Z', Z\" files (recorded with :zmeas)", file=sys.stderr)
        sys.exit(2)
    mixed = {(s.par1, s.par2) for s in sweeps}
    if len(mixed) > 1:
        print(
            "the files hold different result parameters; plotting them on the "
            "axes of the first",
            file=sys.stderr,
        )
    other_figures(a, sweeps, out_dir)


if __name__ == "__main__":
    main()
