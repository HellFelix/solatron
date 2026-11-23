"""Every value of the house style (prototype a06)."""

FONT = "Manrope"
FONT_SIZE = 16
TITLE_SIZE = 24

BG = "#18181b"
TEXT = "#d0d4da"
AXIS = "#5a616b"
GRID = "#27272a"

# OKLCH hue 215, drift 55, chroma 0.085
PALETTE = ("#a1f8ee", "#4691ad", "#6dc4cf", "#2c6389", "#87dfe0", "#59acbf")
COLORSCALE = (
    (0.0, "#012c46"),
    (0.25, "#075c79"),
    (0.5, "#3c90a3"),
    (0.75, "#6fc6cc"),
    (1.0, "#a7fef5"),
)

WIDTH = 720
HEIGHT = 480
MARGIN = {"l": 70, "r": 30, "t": 120, "b": 60}
# legend entry size estimate, used to make room when the legend wraps
LEGEND_SYMBOL = 45
LEGEND_CHAR = 7
LEGEND_ROW = 32

LINE_WIDTH = 3.5
FAINT_OPACITY = 0.35
POINT_SIZE = 7
BAR_GAP = 0.25
BAR_RADIUS = 6
HIST_OPACITY = 0.75

CAMERA_EYE = {"x": 1.8, "y": -1.8, "z": 1.0}
SCENE_TICK_SIZE = 11
SCENE_TITLE_SIZE = 14

NOTE_SIZE = 14
DETAIL_SIZE = 13
REF_LINE = "rgba(255,255,255,0.45)"
SPAN_ALPHA = 0.07

# axes reaching this magnitude get SI suffixes (50k, 2M); below it plain decimals
SI_FROM = 1000


def color(i: int) -> str:
    return PALETTE[i % len(PALETTE)]


def rgba(hex_color: str, alpha: float) -> str:
    r, g, b = (int(hex_color[i : i + 2], 16) for i in (1, 3, 5))
    return f"rgba({r},{g},{b},{alpha})"


def ink(hex_color: str) -> str:
    """Dark or light text, whichever reads better on this fill."""
    r, g, b = (int(hex_color[i : i + 2], 16) / 255 for i in (1, 3, 5))
    return BG if 0.2126 * r + 0.7152 * g + 0.0722 * b > 0.45 else "#f4f4f5"
