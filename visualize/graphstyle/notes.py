"""Points of interest, regions and reference lines, drawn in the headline style."""

import math
from typing import Any, Literal, NamedTuple, cast

import numpy as np
import numpy.typing as npt
import plotly.graph_objects as go

from graphstyle import style


class Point(NamedTuple):
    """A point of interest.

    bars: series picks the bar in its group. pies: x is the slice label, y unused.
    3D: z is the height; looked up from the data when None.
    """

    x: float | str
    y: float
    title: str
    detail: str
    series: str = ""
    z: float | None = None


class Span(NamedTuple):
    """Shaded vertical region from x0 to x1."""

    x0: float
    x1: float
    label: str


class RefLine(NamedTuple):
    """Dotted line: vertical at x=value for axis "x", horizontal at y=value for "y"."""

    axis: Literal["x", "y"]
    value: float
    label: str


type Note = Point | Span | RefLine


def label(p: Point) -> str:
    return (
        f"<b>{p.title}</b><br>"
        f"<span style='font-size:{style.DETAIL_SIZE}px;opacity:0.7'>{p.detail}</span>"
    )


def point_annotation(p: Point, ax: int, ay: int) -> dict[str, Any]:
    return {
        "text": label(p),
        "showarrow": True,
        "arrowhead": 2,
        "arrowwidth": 1,
        "arrowcolor": style.TEXT,
        "ax": ax,
        "ay": ay,
        "font": {"color": style.TEXT, "size": style.NOTE_SIZE},
        "align": "left",
    }


def numeric(values: Any) -> npt.NDArray[np.float64] | None:
    if values is None:
        return None
    arr = np.ravel(np.asarray(values))
    return arr.astype(np.float64) if arr.dtype.kind in "iuf" and arr.size else None


def fraction(value: float, values: npt.NDArray[np.float64] | None) -> float:
    """Where value sits inside the data range, 0..1; 0.5 when there's no range."""
    if values is None:
        return 0.5
    return (value - float(values.min())) / (float(np.ptp(values)) or 1.0)


def offsets(rx: float, ry: float, n: int) -> tuple[int, int]:
    """Label offset away from the data edge."""
    ay = 45 if ry > 0.75 else -45
    # second, fourth, ... note flips vertically so neighbours don't collide
    return (-70 if rx > 0.6 else 70), (-ay if n % 2 == 0 else ay)


def bar_x(
    trace_names: list[str], categories: list[str], p: Point, stacked: bool
) -> float:
    """Category index plus the group offset for grouped bars."""
    i = categories.index(str(p.x))
    if stacked or len(trace_names) == 1:
        return float(i)
    k, n = trace_names.index(p.series), len(trace_names)
    return i + ((k + 0.5) / n - 0.5) * (1 - style.BAR_GAP)


def pie_target(
    labels: list[str], values: list[float], name: str
) -> tuple[float, float]:
    """Paper coordinates of a slice's middle, about 3/4 of the way out."""
    i = labels.index(name)
    total = sum(values)
    mid = (sum(values[:i]) + values[i] / 2) / total
    angle = math.radians(90 - 360 * mid)
    m = style.MARGIN
    w = style.WIDTH - m["l"] - m["r"]
    h = style.HEIGHT - m["t"] - m["b"]
    r = min(w, h) / 2 * 0.75
    return 0.5 + r * math.cos(angle) / w, 0.5 + r * math.sin(angle) / h


def line_and_span(fig: go.Figure, note: Span | RefLine, n: int, logs: Logs) -> None:
    font = {"color": style.TEXT, "size": style.DETAIL_SIZE}
    line = {"color": style.REF_LINE, "dash": "dot", "width": 1.5}
    # plotly.py puts these labels at the raw value, which a log axis reads as
    # 10**value, so the labels are added here at the axis position instead
    label: dict[str, Any] = {"text": "", "font": font, "showarrow": False}
    match note:
        case Span():
            fig.add_vrect(
                x0=note.x0,
                x1=note.x1,
                fillcolor=style.rgba(style.PALETTE[0], style.SPAN_ALPHA),
                line_width=0,
                layer="below",
            )
            label |= {
                "text": note.label,
                "x": axis_pos(note.x0, logs.x),
                "y": 1,
                "yref": "y domain",
                "xanchor": "left",
                "yanchor": "top",
                "yshift": -20,
            }
        case RefLine(axis="x"):
            fig.add_vline(x=note.value, line=line)
            # alternate sides so neighbouring vertical lines keep their labels apart
            label |= {
                "text": note.label,
                "x": axis_pos(note.value, logs.x),
                "y": 1,
                "yref": "y domain",
                "xanchor": "left" if n % 2 else "right",
                "yanchor": "top",
            }
        case RefLine():
            fig.add_hline(y=note.value, line=line)
            label |= {
                "text": note.label,
                "x": 0,
                "xref": "x domain",
                "y": axis_pos(note.value, logs.y),
                "xanchor": "left",
                "yanchor": "bottom",
            }
    fig.add_annotation(label)


def height_3d(trace: Any, p: Point) -> float:
    """z under a point: nearest grid cell for surfaces, nearest xy point otherwise."""
    if p.z is not None:
        return p.z
    x, y = np.ravel(np.asarray(trace.x)), np.ravel(np.asarray(trace.y))
    z = np.asarray(trace.z)
    if trace.type == "surface":
        j = int(np.argmin(np.abs(x - float(p.x))))
        i = int(np.argmin(np.abs(y - p.y)))
        return float(z[i, j])
    k = int(np.argmin((x - float(p.x)) ** 2 + (y - p.y) ** 2))
    return float(np.ravel(z)[k])


def annotate_3d(fig: go.Figure, trace: Any, points: list[tuple[int, Point]]) -> None:
    xs, ys = numeric(trace.x), numeric(trace.y)
    scene = [
        point_annotation(p, *offsets(fraction(float(p.x), xs), fraction(p.y, ys), n))
        | {"x": float(p.x), "y": p.y, "z": height_3d(trace, p)}
        for n, p in points
    ]
    fig.update_layout(scene={"annotations": scene})


def annotate_pie(fig: go.Figure, trace: Any, points: list[tuple[int, Point]]) -> None:
    labels: list[str] = [str(v) for v in trace.labels]
    values: list[float] = [float(v) for v in trace.values]
    picked = {str(p.x) for _, p in points}
    fig.update_traces(pull=[0.08 if name in picked else 0.0 for name in labels])
    for _, p in points:
        x, y = pie_target(labels, values, str(p.x))
        ax, ay = (80 if x >= 0.5 else -80), (-60 if y >= 0.5 else 60)
        fig.add_annotation(
            point_annotation(p, ax, ay)
            | {"x": x, "y": y, "xref": "paper", "yref": "paper"}
        )


def annotate_bars(
    fig: go.Figure, traces: list[Any], points: list[tuple[int, Point]]
) -> None:
    categories: list[str] = [str(c) for c in traces[0].x]
    names: list[str] = [str(t.name) for t in traces]
    stacked: bool = cast(Any, fig.layout).barmode == "stack"
    xs = np.arange(len(categories), dtype=np.float64)
    ys = np.concatenate([[0.0], *(np.asarray(t.y, dtype=np.float64) for t in traces)])
    for n, p in points:
        x = bar_x(names, categories, p, stacked)
        fig.add_annotation(
            point_annotation(p, *offsets(fraction(x, xs), fraction(p.y, ys), n))
            | {"x": x, "y": p.y}
        )


class Logs(NamedTuple):
    x: bool
    y: bool


def axis_pos(v: float, log: bool) -> float:
    """Annotation coordinate: plotly wants log10 of the value on a log axis."""
    return math.log10(v) if log else v


def log_scaled(
    values: npt.NDArray[np.float64] | None,
) -> npt.NDArray[np.float64] | None:
    if values is None:
        return None
    positive = values[values > 0]
    return np.log10(positive) if positive.size else None


def log_axes(fig: go.Figure) -> Logs:
    layout: Any = cast(Any, fig.layout)
    return Logs(layout.xaxis.type == "log", layout.yaxis.type == "log")


def annotate_2d(
    fig: go.Figure, traces: list[Any], points: list[tuple[int, Point]]
) -> None:
    log_x, log_y = log_axes(fig)
    xs = [a for a in (numeric(getattr(t, "x", None)) for t in traces) if a is not None]
    ys = [a for a in (numeric(getattr(t, "y", None)) for t in traces) if a is not None]
    all_x = np.concatenate(xs) if xs else None
    all_y = np.concatenate(ys) if ys else None
    if log_x:
        all_x = log_scaled(all_x)
    if log_y:
        all_y = log_scaled(all_y)
    for n, p in points:
        x = p.x if isinstance(p.x, str) else axis_pos(p.x, log_x)
        y = axis_pos(p.y, log_y)
        rx = fraction(float(x), all_x) if not isinstance(x, str) else 0.5
        fig.add_annotation(
            point_annotation(p, *offsets(rx, fraction(y, all_y), n)) | {"x": x, "y": y}
        )


def annotate(fig: go.Figure, notes: list[Note] | tuple[Note, ...]) -> go.Figure:
    """Annotated copy of a clean figure. Note numbers (from 1) drive the alternation."""
    fig = go.Figure(fig)
    traces: list[Any] = list(cast(Any, fig.data))
    kind: str = traces[0].type if traces else ""
    points = [(n, p) for n, p in enumerate(notes, 1) if isinstance(p, Point)]
    for n, note in enumerate(notes, 1):
        if isinstance(note, Span | RefLine):
            if kind in ("surface", "scatter3d", "pie"):
                raise ValueError(
                    f"{type(note).__name__} doesn't work on a {kind} chart"
                )
            line_and_span(fig, note, n, log_axes(fig))
    match kind:
        case "surface" | "scatter3d":
            annotate_3d(fig, traces[0], points)
        case "pie":
            annotate_pie(fig, traces[0], points)
        case "bar":
            annotate_bars(fig, traces, points)
        case _:
            annotate_2d(fig, traces, points)
    return fig
