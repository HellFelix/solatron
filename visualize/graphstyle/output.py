"""save(): clean + annotated copies of a figure, each as self-contained HTML and PNG."""

import base64
import os
import subprocess
import tempfile
from collections.abc import Sequence
from typing import TYPE_CHECKING

import plotly.graph_objects as go
import plotly.io as pio

from graphstyle import style
from graphstyle.notes import Note, annotate

if TYPE_CHECKING:
    # write_images takes list[str | Path] (invariant); only the type is needed
    from pathlib import Path

# visualize/graphstyle/output.py -> visualize/
VIS_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FONT_DIR = os.path.join(VIS_DIR, "fonts")
FONT_FILE = os.path.join(FONT_DIR, "Manrope[wght].ttf")
CHROME_DIR = os.path.join(VIS_DIR, "chrome")
CHROME = os.path.join(CHROME_DIR, "chrome-linux64", "chrome")
OUT_DIR = "/tmp/graphs"
SETUP = "cd visualize && uv run python -m graphstyle.setup"


def fonts_conf(font_dir: str) -> str:
    """Write a fonts.conf that adds font_dir to the system fonts; return its path."""
    conf_dir = os.path.join(tempfile.gettempdir(), "graphstyle-fonts")
    os.makedirs(conf_dir, exist_ok=True)
    path = os.path.join(conf_dir, "fonts.conf")
    with open(path, "w") as f:
        f.write(
            '<?xml version="1.0"?>\n'
            '<!DOCTYPE fontconfig SYSTEM "fonts.dtd">\n'
            "<fontconfig>\n"
            '  <include ignore_missing="yes">/etc/fonts/fonts.conf</include>\n'
            f"  <dir>{font_dir}</dir>\n"
            f"  <cachedir>{os.path.join(conf_dir, 'cache')}</cachedir>\n"
            "</fontconfig>\n"
        )
    return path


def check_font(conf: str) -> None:
    """Plotly and Chrome fall back silently on a missing font, so check up front."""
    env = os.environ | {"FONTCONFIG_FILE": conf}
    found = subprocess.run(
        ["fc-match", "-f", "%{family}", style.FONT],
        env=env,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    if style.FONT not in found.split(","):
        raise RuntimeError(
            f"font check failed: fc-match {style.FONT} gives {found!r} under {conf}"
        )


def check_chrome(chrome: str) -> None:
    if not os.path.isfile(chrome):
        raise RuntimeError(f"Chrome for kaleido not found at {chrome}; run: {SETUP}")


def font_face(font_file: str) -> str:
    with open(font_file, "rb") as f:
        data = base64.b64encode(f.read()).decode("ascii")
    return (
        f"<style>@font-face{{font-family:'{style.FONT}';font-weight:100 900;"
        f"src:url(data:font/ttf;base64,{data}) format('truetype')}}</style>"
    )


def to_html(fig: go.Figure, face: str) -> str:
    page: str = fig.to_html(include_plotlyjs=True, config={"displaylogo": False})
    if "<head>" not in page:
        raise RuntimeError("plotly HTML has no <head> to put the font into")
    return page.replace("<head>", f"<head>{face}", 1)


def save_to(
    fig: go.Figure,
    name: str,
    notes: Sequence[Note],
    out_dir: str,
    chrome: str,
    font_dir: str,
) -> list[str]:
    conf = fonts_conf(font_dir)
    check_font(conf)
    check_chrome(chrome)
    annotated = annotate(fig, tuple(notes))
    os.makedirs(out_dir, exist_ok=True)
    base = os.path.join(out_dir, name)
    html = [f"{base}.html", f"{base}-clean.html"]
    png: list[str | Path] = [f"{base}.png", f"{base}-clean.png"]
    face = font_face(os.path.join(font_dir, os.path.basename(FONT_FILE)))
    for f, path in zip((annotated, fig), html):
        with open(path, "w") as out:
            out.write(to_html(f, face))
    os.environ["BROWSER_PATH"] = chrome
    os.environ["FONTCONFIG_FILE"] = conf
    # write_images ignores the layout size (unlike write_image) and falls back to 700x500
    pio.write_images(
        [annotated, fig], png, scale=2, width=style.WIDTH, height=style.HEIGHT
    )
    return [html[0], str(png[0]), html[1], str(png[1])]


def save(fig: go.Figure, name: str, notes: Sequence[Note]) -> None:
    """Write /tmp/graphs/<name>{,-clean}.{html,png}: annotated and clean."""
    for path in save_to(fig, name, notes, OUT_DIR, CHROME, FONT_DIR):
        print(path)
