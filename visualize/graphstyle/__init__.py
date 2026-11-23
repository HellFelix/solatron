"""The house graph style. Importing it makes "graphstyle" the default plotly template.

Vendored from ~/.claude/skills/create-graph/graphstyle/src/graphstyle on 2026-11-26.
Local changes: font and Chrome paths point into visualize/ (output.py), and
lines() has log_x and equal_axes, and notes on log axes are placed at log10
of their position (notes.py), as plotly wants for annotations. Line and span
labels are added as plain annotations for the same reason. lines() makes room
above the plot when its legend wraps (charts.legend_margin).
"""

from graphstyle.charts import (
    Series,
    bars,
    heatmap,
    histogram,
    lines,
    pie,
    scatter3d,
    surface,
)
from graphstyle.notes import Note, Point, RefLine, Span
from graphstyle.output import save
from graphstyle.template import Axis

__all__ = [
    "Axis",
    "Note",
    "Point",
    "RefLine",
    "Series",
    "Span",
    "bars",
    "heatmap",
    "histogram",
    "lines",
    "pie",
    "save",
    "scatter3d",
    "surface",
]
