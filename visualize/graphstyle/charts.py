"""One function per chart kind. Each returns a clean figure; notes come in save()."""

from collections.abc import Sequence
from typing import Literal, NamedTuple

import numpy as np
import numpy.typing as npt
import plotly.graph_objects as go

from graphstyle import style
from graphstyle.template import (
    Axis,
    axis,
    axis_props,
    colorbar,
    colorscale,
    scene_axis,
    ticks,
    title_props,
)

type Draw = Literal["line", "points", "faint"]


class Series(NamedTuple):
    name: str
    x: npt.ArrayLike
    y: npt.ArrayLike
    # "line": main series, "points": markers only, "faint": thin background line
    draw: Draw = "line"


def series_trace(s: Series, i: int) -> go.Scatter:
    match s.draw:
        case "faint":
            return go.Scatter(
                x=s.x,
                y=s.y,
                name=s.name,
                mode="lines",
                opacity=style.FAINT_OPACITY,
                line={"color": style.color(i), "width": style.LINE_WIDTH / 2},
            )
        case "points":
            return go.Scatter(
                x=s.x,
                y=s.y,
                name=s.name,
                mode="markers",
                marker={
                    "color": style.color(i),
                    "size": style.POINT_SIZE,
                    "symbol": "circle",
                },
            )
        case "line":
            return go.Scatter(
                x=s.x,
                y=s.y,
                name=s.name,
                mode="lines",
                line={"color": style.color(i), "width": style.LINE_WIDTH},
            )


def joined(arrays: Sequence[npt.ArrayLike]) -> npt.NDArray[np.generic]:
    return np.concatenate([np.ravel(np.asarray(a)) for a in arrays])


def lines(
    *,
    series: Sequence[Series],
    title: str,
    subtitle: str,
    x: Axis,
    y: Axis,
    log_x: bool = False,
    log_y: bool = False,
    zero: bool = False,
    equal_axes: bool = False,
) -> go.Figure:
    """Lines, scatter points, fits and faint raw data on shared axes."""
    fig = go.Figure([series_trace(s, i) for i, s in enumerate(series)])
    x_axis = axis(x, joined([s.x for s in series]))
    y_axis = axis(y, joined([s.y for s in series]))
    if log_x:
        x_axis["type"] = "log"
    if log_y:
        y_axis["type"] = "log"
    elif zero:
        y_axis["rangemode"] = "tozero"
    if equal_axes:
        y_axis["scaleanchor"] = "x"
    fig.update_layout(
        title=title_props(title, subtitle),
        showlegend=True,
        xaxis=x_axis,
        yaxis=y_axis,
        margin=legend_margin([s.name for s in series]),
    )
    return fig


def legend_margin(names: Sequence[str]) -> dict[str, int]:
    """Margins with room above the plot for every row of a wrapping legend."""
    # rough width of an entry: symbol plus text
    width = sum(style.LEGEND_SYMBOL + len(n) * style.LEGEND_CHAR for n in names)
    plot = style.WIDTH - style.MARGIN["l"] - style.MARGIN["r"]
    rows = max(1, -(-width // plot))
    return style.MARGIN | {"t": style.MARGIN["t"] + (rows - 1) * style.LEGEND_ROW}


def bars(
    *,
    categories: Sequence[str],
    groups: dict[str, Sequence[float]],
    title: str,
    subtitle: str,
    y: Axis,
    stacked: bool = False,
) -> go.Figure:
    fig = go.Figure(
        [
            go.Bar(
                x=list(categories),
                y=list(values),
                name=name,
                marker={"color": style.color(i), "line": {"width": 0}},
            )
            for i, (name, values) in enumerate(groups.items())
        ]
    )
    table = np.array([list(v) for v in groups.values()], dtype=np.float64)
    heights = table.sum(axis=0) if stacked else table
    fig.update_layout(
        title=title_props(title, subtitle),
        showlegend=True,
        barmode="stack" if stacked else "group",
        bargap=style.BAR_GAP,
        barcornerradius=style.BAR_RADIUS,
        xaxis=axis_props(False),
        yaxis=axis(y, np.append(heights, 0.0)),
    )
    return fig


def histogram(
    *,
    groups: dict[str, npt.ArrayLike],
    title: str,
    subtitle: str,
    x: Axis,
    bins: int = 60,
) -> go.Figure:
    """Overlaid distributions, one per group."""
    fig = go.Figure(
        [
            go.Histogram(
                x=values,
                name=name,
                nbinsx=bins,
                opacity=style.HIST_OPACITY,
                marker={"color": style.color(i)},
            )
            for i, (name, values) in enumerate(groups.items())
        ]
    )
    # plotly bins on its own; numpy's counts are close enough to pick a tick format
    counts = [
        np.histogram(np.asarray(v, dtype=np.float64), bins)[0] for v in groups.values()
    ]
    fig.update_layout(
        title=title_props(title, subtitle),
        showlegend=True,
        barmode="overlay",
        xaxis=axis(x, joined(list(groups.values()))),
        yaxis=axis_props(True) | ticks(joined(counts)) | {"title": {"text": "Count"}},
    )
    return fig


def pie(
    *, labels: Sequence[str], values: Sequence[float], title: str, subtitle: str
) -> go.Figure:
    colors = [style.color(i) for i in range(len(labels))]
    fig = go.Figure(
        go.Pie(
            labels=list(labels),
            values=list(values),
            hole=0.0,
            sort=False,
            direction="clockwise",
            marker={"colors": colors, "line": {"color": style.BG, "width": 2}},
            textinfo="percent",
            textfont={"color": [style.ink(c) for c in colors]},
        )
    )
    fig.update_layout(title=title_props(title, subtitle), showlegend=True)
    return fig


def scene(
    x: npt.ArrayLike,
    y: npt.ArrayLike,
    z: npt.ArrayLike,
    x_axis: Axis,
    y_axis: Axis,
    z_axis: Axis,
) -> dict[str, object]:
    return {
        "xaxis": scene_axis(x_axis, x),
        "yaxis": scene_axis(y_axis, y),
        "zaxis": scene_axis(z_axis, z),
        "camera": {"eye": style.CAMERA_EYE},
    }


def surface(
    *,
    x: npt.ArrayLike,
    y: npt.ArrayLike,
    z: npt.ArrayLike,
    title: str,
    subtitle: str,
    x_axis: Axis,
    y_axis: Axis,
    z_axis: Axis,
) -> go.Figure:
    """z = f(x, y) on a grid: z[i, j] is the value at (x[j], y[i])."""
    fig = go.Figure(
        go.Surface(x=x, y=y, z=z, colorscale=colorscale(), colorbar=colorbar(z_axis, z))
    )
    fig.update_layout(
        title=title_props(title, subtitle), scene=scene(x, y, z, x_axis, y_axis, z_axis)
    )
    return fig


def scatter3d(
    *,
    x: npt.ArrayLike,
    y: npt.ArrayLike,
    z: npt.ArrayLike,
    title: str,
    subtitle: str,
    x_axis: Axis,
    y_axis: Axis,
    z_axis: Axis,
) -> go.Figure:
    """Unstructured xyz points, colored by z."""
    fig = go.Figure(
        go.Scatter3d(
            x=x,
            y=y,
            z=z,
            mode="markers",
            marker={
                "size": 2.5,
                "color": z,
                "colorscale": colorscale(),
                "colorbar": colorbar(z_axis, z),
            },
        )
    )
    fig.update_layout(
        title=title_props(title, subtitle), scene=scene(x, y, z, x_axis, y_axis, z_axis)
    )
    return fig


def heatmap(
    *,
    x: npt.ArrayLike,
    y: npt.ArrayLike,
    z: npt.ArrayLike,
    title: str,
    subtitle: str,
    x_axis: Axis,
    y_axis: Axis,
    z_axis: Axis,
) -> go.Figure:
    """A grid seen from above, for when a surface hides detail. z[i, j] at (x[j], y[i])."""
    fig = go.Figure(
        go.Heatmap(x=x, y=y, z=z, colorscale=colorscale(), colorbar=colorbar(z_axis, z))
    )
    fig.update_layout(
        title=title_props(title, subtitle),
        xaxis=axis(x_axis, x, grid=False) | {"constrain": "domain"},
        yaxis=axis(y_axis, y, grid=False) | {"constrain": "domain"},
    )
    return fig
