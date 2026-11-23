"""Layout pieces shared by the charts, and the plotly template built from them."""

from typing import Any, NamedTuple

import numpy as np
import numpy.typing as npt
import plotly.graph_objects as go
import plotly.io as pio

from graphstyle import style


class Axis(NamedTuple):
    label: str
    unit: str


def axis_title(axis: Axis) -> str:
    return f"{axis.label} ({axis.unit})"


def ticks(values: npt.ArrayLike) -> dict[str, Any]:
    arr = np.asarray(values)
    if arr.dtype.kind not in "iuf" or arr.size == 0:
        return {}
    top = float(np.nanmax(np.abs(arr)))
    return {"tickformat": "~s"} if top >= style.SI_FROM else {}


def axis_props(grid: bool) -> dict[str, Any]:
    return {
        "showgrid": grid,
        "gridcolor": style.GRID,
        "griddash": "dash",
        "zeroline": False,
        "showline": True,
        "linecolor": style.AXIS,
        "mirror": False,
        "ticks": "outside",
        "tickcolor": style.AXIS,
        "title": {"standoff": 8},
        "minor": {"showgrid": grid, "gridcolor": style.GRID, "griddash": "dot"},
    }


def axis(title: Axis, values: npt.ArrayLike, grid: bool = True) -> dict[str, Any]:
    return axis_props(grid) | ticks(values) | {"title": {"text": axis_title(title)}}


def title_props(text: str, subtitle: str) -> dict[str, Any]:
    return {"text": text, "subtitle": {"text": subtitle}}


def colorscale() -> list[list[float | str]]:
    return [[pos, c] for pos, c in style.COLORSCALE]


def colorbar(z_axis: Axis, z: npt.ArrayLike) -> dict[str, Any]:
    return {
        "title": {"text": axis_title(z_axis), "side": "right"},
        "outlinewidth": 0,
    } | ticks(z)


def scene_axis(title: Axis, values: npt.ArrayLike) -> dict[str, Any]:
    return {
        "title": {"text": axis_title(title), "font": {"size": style.SCENE_TITLE_SIZE}},
        "backgroundcolor": style.BG,
        "gridcolor": style.GRID,
        "showbackground": True,
        "zerolinecolor": style.AXIS,
        "tickfont": {"size": style.SCENE_TICK_SIZE},
    } | ticks(values)


def template() -> go.layout.Template:
    return go.layout.Template(
        layout={
            "width": style.WIDTH,
            "height": style.HEIGHT,
            "paper_bgcolor": style.BG,
            "plot_bgcolor": style.BG,
            "font": {
                "family": style.FONT,
                "size": style.FONT_SIZE,
                "color": style.TEXT,
            },
            "hoverlabel": {"font": {"family": style.FONT}},
            "colorway": list(style.PALETTE),
            "colorscale": {"sequential": colorscale()},
            "xaxis": axis_props(True),
            "yaxis": axis_props(True),
            "legend": {
                "bgcolor": "rgba(0,0,0,0)",
                "font": {"color": style.TEXT},
                "orientation": "h",
                "x": 0.0,
                "y": 1.02,
                "xanchor": "left",
                "yanchor": "bottom",
            },
            # pinned to the container top, or title + subtitle + legend collide
            "title": {
                "font": {"size": style.TITLE_SIZE},
                "subtitle": {"font": {"size": style.FONT_SIZE - 1}},
                "x": 0.5,
                "xref": "container",
                "xanchor": "center",
                "y": 0.98,
                "yref": "container",
                "yanchor": "top",
            },
            "margin": style.MARGIN,
        }
    )


pio.templates["graphstyle"] = template()
pio.templates.default = "graphstyle"
