import os
from collections.abc import Callable
from typing import Any, cast

import graphstyle as gs
import numpy as np
import plotly.graph_objects as go
import plotly.io as pio
import pytest
from graphstyle import output
from graphstyle.notes import annotate
from graphstyle.template import ticks

X = np.linspace(0.0, 10.0, 20)
GRID = np.outer(np.sin(X), np.cos(X))
AXIS = gs.Axis("Length", "m")
GRID_ARGS = {"x_axis": AXIS, "y_axis": AXIS, "z_axis": gs.Axis("Height", "m")}

CHARTS: dict[str, Callable[[], go.Figure]] = {
    "lines": lambda: gs.lines(
        series=[gs.Series("a", X, X**2), gs.Series("b", X, X, "points")],
        title="t",
        subtitle="s",
        x=AXIS,
        y=AXIS,
    ),
    "bars": lambda: gs.bars(
        categories=["Q1", "Q2"],
        groups={"A": [1.0, 2.0], "B": [3.0, 4.0]},
        title="t",
        subtitle="s",
        y=AXIS,
    ),
    "histogram": lambda: gs.histogram(
        groups={"A": np.random.default_rng(1).normal(size=500)},
        title="t",
        subtitle="s",
        x=AXIS,
    ),
    "pie": lambda: gs.pie(
        labels=["a", "b", "c"], values=[1.0, 2.0, 3.0], title="t", subtitle="s"
    ),
    "surface": lambda: gs.surface(
        x=X, y=X, z=GRID, title="t", subtitle="s", **GRID_ARGS
    ),
    "scatter3d": lambda: gs.scatter3d(
        x=X, y=X, z=X, title="t", subtitle="s", **GRID_ARGS
    ),
    "heatmap": lambda: gs.heatmap(
        x=X, y=X, z=GRID, title="t", subtitle="s", **GRID_ARGS
    ),
}

NOTES: dict[str, list[gs.Note]] = {
    "lines": [gs.Point(5.0, 25.0, "Mid", "25 m"), gs.Span(0, 2, "Start")],
    "bars": [gs.Point("Q2", 4.0, "Top", "4 m", "B"), gs.RefLine("y", 2.5, "Mean")],
    "histogram": [gs.RefLine("x", 0.0, "Zero")],
    "pie": [gs.Point("c", 0.0, "Largest", "50 %")],
    "surface": [gs.Point(5.0, 5.0, "Here", "z")],
    "scatter3d": [gs.Point(5.0, 5.0, "Here", "z")],
    "heatmap": [gs.Point(5.0, 5.0, "Here", "z"), gs.RefLine("x", 3.0, "Edge")],
}


def has_style(fig: go.Figure) -> bool:
    layout: Any = cast(Any, fig.layout)
    expected: Any = cast(Any, pio.templates)["graphstyle"]
    return bool(layout.template == expected)


@pytest.mark.parametrize("kind", CHARTS)
def test_chart_uses_template(kind: str) -> None:
    assert has_style(CHARTS[kind]())


@pytest.mark.parametrize("kind", CHARTS)
def test_annotate_adds_notes_and_keeps_clean(kind: str) -> None:
    fig = CHARTS[kind]()
    before = fig.to_json()
    annotated = annotate(fig, NOTES[kind])
    assert fig.to_json() == before
    assert annotated.to_json() != before


def test_plain_plotly_gets_style() -> None:
    assert has_style(go.Figure(go.Box(y=[1, 2, 3])))


@pytest.mark.parametrize(
    "values, si",
    [
        ([0.2, 0.8], False),
        ([0.0, 999.0], False),
        ([0.0, 1000.0], True),
        ([-2500.0, 10.0], True),
        (["a", "b"], False),
    ],
)
def test_ticks_switch_at_1000(values: list[float] | list[str], si: bool) -> None:
    assert (ticks(values) == {"tickformat": "~s"}) == si


def test_spans_rejected_on_3d() -> None:
    with pytest.raises(ValueError):
        annotate(CHARTS["surface"](), [gs.Span(0, 1, "x")])


def test_missing_font_raises(tmp_path: str) -> None:
    with pytest.raises(RuntimeError, match="font check failed"):
        output.save_to(
            CHARTS["lines"](), "g", [], str(tmp_path), output.CHROME, str(tmp_path)
        )


def test_missing_chrome_names_setup(tmp_path: str) -> None:
    with pytest.raises(RuntimeError, match="graphstyle.setup"):
        output.save_to(
            CHARTS["lines"](),
            "g",
            [],
            str(tmp_path),
            os.path.join(str(tmp_path), "nochrome"),
            output.FONT_DIR,
        )


def test_save_writes_four_files(tmp_path: str) -> None:
    paths = output.save_to(
        CHARTS["lines"](),
        "g",
        NOTES["lines"],
        str(tmp_path),
        output.CHROME,
        output.FONT_DIR,
    )
    names = sorted(os.path.basename(p) for p in paths)
    assert names == ["g-clean.html", "g-clean.png", "g.html", "g.png"]
    assert all(os.path.getsize(p) > 0 for p in paths)
    with open(paths[0]) as f:
        assert f.read().count("font/ttf;base64") == 1
