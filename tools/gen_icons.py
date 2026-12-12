#!/usr/bin/env python3
"""Generate `src/ui/icons_data.rs` from the lucide icon set Folio 1.1.0 uses.

Folio 1.1.0 drew its icons with `lucide-react` 0.546.0 (ISC licence). This
script reads that package's per-icon `__iconNode` lists, turns every SVG
shape into the small path language in `src/ui/icons.rs` (lines and cubic
Beziers only - arcs and quadratic curves are converted exactly), and writes
the Rust table.

The table is committed, so a normal build never needs Node or the network.
To regenerate it, install the pinned package somewhere outside the tree:

    npm install --no-save lucide-react@0.546.0
    python tools/gen_icons.py --lucide node_modules/lucide-react/dist/esm/icons

Every coordinate is in lucide's 24x24 view box. The renderer scales it to the
size the screen asks for and strokes it 2 units wide with round caps and
joins, exactly as lucide's default SVG attributes do.
"""

import argparse
import math
import pathlib
import re

# The icons 1.1.0 imports, in the order the screens use them. `FolderIcon` is
# `Folder` renamed at the import site.
ICONS = """
X Send HardDrive Zap Lock Trash2 Edit3 Info Pin PinOff FolderInput Copy Files
Download RotateCcw Edit2 Undo2 Redo2 Eye Columns Check Loader2 Sparkles Scissors
ClipboardPaste Maximize Minimize Upload AlertTriangle MoreHorizontal Bold Italic
Strikethrough Heading1 Heading2 Heading3 List ListOrdered ListChecks Quote Code
SquareCode Link2 Image Minus History Search ChevronUp ChevronDown Replace
RefreshCw FileWarning Folder FolderPlus Inbox Archive Plus Keyboard FileText
SearchX Wrench Moon Sun ZoomIn CheckCircle2 Palette FolderOpen Type Square
Settings HelpCircle ArrowUpDown
""".split()

KAPPA = 4.0 / 3.0 * math.tan(math.pi / 8.0)  # a quarter circle as one cubic


def kebab(name: str) -> str:
    """`CheckCircle2` -> `check-circle-2`, the file name lucide uses."""
    return re.sub(r"(?<=[a-z0-9])(?=[A-Z])|(?<=[A-Za-z])(?=[0-9])", "-", name).lower()


def elements(source: str) -> list[tuple[str, dict[str, str]]]:
    """The `["tag", { attrs }]` entries of one icon file."""
    body = re.search(r"__iconNode\s*=\s*\[(.*?)\]\s*;", source, re.S)
    if not body:
        raise ValueError("no __iconNode")
    found = []
    for entry in re.finditer(r'\[\s*"([a-z]+)",\s*\{(.*?)\}\s*\]', body.group(1), re.S):
        tag = entry.group(1)
        attrs = dict(re.findall(r'(\w+):\s*"([^"]*)"', entry.group(2)))
        found.append((tag, attrs))
    if not found:
        raise ValueError("empty __iconNode")
    return found


def icon_elements(path: pathlib.Path) -> list[tuple[str, dict[str, str]]]:
    """The shapes of one named icon, following lucide's renamed aliases."""
    for _ in range(4):
        source = path.read_text(encoding="utf-8")
        try:
            return elements(source)
        except ValueError:
            alias = re.search(r"export \{ default \} from '\./([^']+)\.js'", source)
            if not alias:
                raise
            path = path.parent / f"{alias.group(1)}.js"
    raise ValueError(f"{path}: too many alias hops")


# --- SVG path data ---------------------------------------------------------

COMMANDS = set("MmLlHhVvCcSsQqTtAaZz")
ARGS = {"M": 2, "L": 2, "H": 1, "V": 1, "C": 6, "S": 4, "Q": 4, "T": 2, "A": 7, "Z": 0}


class Path:
    """Builds the Rust segment list: move, line, cubic, close."""

    def __init__(self) -> None:
        self.segments: list[tuple] = []
        self.start = (0.0, 0.0)
        self.current = (0.0, 0.0)
        self.last_cubic: tuple[float, float] | None = None
        self.last_quad: tuple[float, float] | None = None

    def move(self, x: float, y: float) -> None:
        self.segments.append(("move", x, y))
        self.start = (x, y)
        self.current = (x, y)
        self.last_cubic = self.last_quad = None

    def line(self, x: float, y: float) -> None:
        self.segments.append(("line", x, y))
        self.current = (x, y)
        self.last_cubic = self.last_quad = None

    def cubic(self, x1: float, y1: float, x2: float, y2: float, x: float, y: float) -> None:
        self.segments.append(("cubic", x1, y1, x2, y2, x, y))
        self.current = (x, y)
        self.last_cubic = (x2, y2)

    def quad(self, x1: float, y1: float, x: float, y: float) -> None:
        # A quadratic is a cubic with the control point pulled two thirds of
        # the way towards each end.
        cx, cy = self.current
        self.cubic(
            cx + 2.0 / 3.0 * (x1 - cx),
            cy + 2.0 / 3.0 * (y1 - cy),
            x + 2.0 / 3.0 * (x1 - x),
            y + 2.0 / 3.0 * (y1 - y),
            x,
            y,
        )
        self.last_quad = (x1, y1)
        self.last_cubic = None

    def close(self) -> None:
        self.segments.append(("close",))
        self.current = self.start
        self.last_cubic = self.last_quad = None

    def arc(self, rx, ry, rotation, large, sweep, x, y) -> None:
        x1, y1 = self.current
        x2, y2 = x, y
        rx, ry = abs(rx), abs(ry)
        if rx == 0.0 or ry == 0.0 or (x1 == x2 and y1 == y2):
            self.line(x, y)
            return
        phi = math.radians(rotation % 360.0)
        cos_phi, sin_phi = math.cos(phi), math.sin(phi)
        dx, dy = (x1 - x2) / 2.0, (y1 - y2) / 2.0
        x1p = cos_phi * dx + sin_phi * dy
        y1p = -sin_phi * dx + cos_phi * dy
        scale = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry)
        if scale > 1.0:
            rx *= math.sqrt(scale)
            ry *= math.sqrt(scale)
        num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p
        den = rx * rx * y1p * y1p + ry * ry * x1p * x1p
        factor = math.sqrt(max(0.0, num / den))
        if large == sweep:
            factor = -factor
        cxp = factor * rx * y1p / ry
        cyp = -factor * ry * x1p / rx
        cx = cos_phi * cxp - sin_phi * cyp + (x1 + x2) / 2.0
        cy = sin_phi * cxp + cos_phi * cyp + (y1 + y2) / 2.0

        def angle(ux, uy, vx, vy):
            return math.atan2(ux * vy - uy * vx, ux * vx + uy * vy)

        theta = angle(1.0, 0.0, (x1p - cxp) / rx, (y1p - cyp) / ry)
        delta = angle(
            (x1p - cxp) / rx,
            (y1p - cyp) / ry,
            (-x1p - cxp) / rx,
            (-y1p - cyp) / ry,
        )
        if sweep == 0 and delta > 0.0:
            delta -= 2.0 * math.pi
        elif sweep == 1 and delta < 0.0:
            delta += 2.0 * math.pi

        # No arc in the set turns more than a half circle, but splitting into
        # pieces of at most a quarter keeps every cubic well conditioned.
        steps = max(1, math.ceil(abs(delta) / (math.pi / 2.0)))
        step = delta / steps
        alpha = 4.0 / 3.0 * math.tan(step / 4.0)
        for i in range(steps):
            a = theta + i * step
            b = a + step
            cos_a, sin_a = math.cos(a), math.sin(a)
            cos_b, sin_b = math.cos(b), math.sin(b)

            def point(ux, uy):
                return (
                    cx + cos_phi * rx * ux - sin_phi * ry * uy,
                    cy + sin_phi * rx * ux + cos_phi * ry * uy,
                )

            def tangent(ux, uy):
                return (
                    cos_phi * -rx * uy - sin_phi * ry * ux,
                    sin_phi * -rx * uy + cos_phi * ry * ux,
                )

            p1 = point(cos_a, sin_a)
            p2 = point(cos_b, sin_b)
            t1 = tangent(cos_a, sin_a)
            t2 = tangent(cos_b, sin_b)
            self.cubic(
                p1[0] + alpha * t1[0],
                p1[1] + alpha * t1[1],
                p2[0] - alpha * t2[0],
                p2[1] - alpha * t2[1],
                p2[0],
                p2[1],
            )
            # `cubic` moves the current point; the next piece starts there.
        self.current = (x2, y2)


def parse_path(data: str) -> Path:
    path = Path()
    tokens = re.findall(r"[MmLlHhVvCcSsQqTtAaZz]|[-+]?(?:\d*\.\d+|\d+\.?)(?:[eE][-+]?\d+)?", data)
    index = 0
    command = None
    while index < len(tokens):
        token = tokens[index]
        if token in COMMANDS:
            command = token
            index += 1
            if command in "Zz":
                path.close()
                continue
        elif command is None:
            raise ValueError(f"path starts without a command: {data!r}")
        absolute = command.isupper()
        kind = command.upper()
        count = ARGS[kind]
        args = []
        for _ in range(count):
            if index >= len(tokens) or tokens[index] in COMMANDS:
                raise ValueError(f"not enough arguments for {command} in {data!r}")
            args.append(float(tokens[index]))
            index += 1
        cx, cy = path.current
        if kind == "M":
            x, y = (args[0], args[1]) if absolute else (cx + args[0], cy + args[1])
            path.move(x, y)
            # Extra pairs after a moveto are implicit linetos.
            command = "L" if absolute else "l"
        elif kind == "L":
            x, y = (args[0], args[1]) if absolute else (cx + args[0], cy + args[1])
            path.line(x, y)
        elif kind == "H":
            x = args[0] if absolute else cx + args[0]
            path.line(x, cy)
        elif kind == "V":
            y = args[0] if absolute else cy + args[0]
            path.line(cx, y)
        elif kind == "C":
            if absolute:
                points = [(args[0], args[1]), (args[2], args[3]), (args[4], args[5])]
            else:
                points = [
                    (cx + args[0], cy + args[1]),
                    (cx + args[2], cy + args[3]),
                    (cx + args[4], cy + args[5]),
                ]
            path.cubic(*points[0], *points[1], *points[2])
        elif kind == "S":
            if path.last_cubic:
                x1 = 2.0 * cx - path.last_cubic[0]
                y1 = 2.0 * cy - path.last_cubic[1]
            else:
                x1, y1 = cx, cy
            if absolute:
                points = [(args[0], args[1]), (args[2], args[3])]
            else:
                points = [(cx + args[0], cy + args[1]), (cx + args[2], cy + args[3])]
            path.cubic(x1, y1, *points[0], *points[1])
        elif kind == "Q":
            if absolute:
                control = (args[0], args[1])
                end = (args[2], args[3])
            else:
                control = (cx + args[0], cy + args[1])
                end = (cx + args[2], cy + args[3])
            path.quad(*control, *end)
        elif kind == "T":
            if path.last_quad:
                control = (2.0 * cx - path.last_quad[0], 2.0 * cy - path.last_quad[1])
            else:
                control = (cx, cy)
            end = (args[0], args[1]) if absolute else (cx + args[0], cy + args[1])
            path.quad(*control, *end)
        elif kind == "A":
            rx, ry, rotation, large, sweep = args[0], args[1], args[2], int(args[3]), int(args[4])
            end = (args[5], args[6]) if absolute else (cx + args[5], cy + args[6])
            path.arc(rx, ry, rotation, large, sweep, *end)
    return path


# --- SVG elements ----------------------------------------------------------


def round_rect(x, y, w, h, rx, ry) -> Path:
    path = Path()
    rx = min(rx, w / 2.0)
    ry = min(ry, h / 2.0)
    if rx <= 0.0 or ry <= 0.0:
        path.move(x, y)
        path.line(x + w, y)
        path.line(x + w, y + h)
        path.line(x, y + h)
        path.close()
        return path

    def corner(cx, cy, from_angle, to_angle):
        # Angles in degrees, clockwise in screen coordinates (y grows down).
        def point(angle):
            a = math.radians(angle)
            return (cx + rx * math.cos(a), cy + ry * math.sin(a))

        def tangent(angle):
            a = math.radians(angle)
            return (-rx * math.sin(a), ry * math.cos(a))

        a, b = math.radians(from_angle), math.radians(to_angle)
        alpha = 4.0 / 3.0 * math.tan((b - a) / 4.0)
        p1, p2 = point(from_angle), point(to_angle)
        t1, t2 = tangent(from_angle), tangent(to_angle)
        path.cubic(
            p1[0] + alpha * t1[0], p1[1] + alpha * t1[1],
            p2[0] - alpha * t2[0], p2[1] - alpha * t2[1],
            p2[0], p2[1],
        )

    path.move(x + rx, y)
    path.line(x + w - rx, y)
    corner(x + w - rx, y + ry, -90, 0)
    path.line(x + w, y + h - ry)
    corner(x + w - rx, y + h - ry, 0, 90)
    path.line(x + rx, y + h)
    corner(x + rx, y + h - ry, 90, 180)
    path.line(x, y + ry)
    corner(x + rx, y + ry, 180, 270)
    path.close()
    return path


def circle(cx, cy, r) -> Path:
    path = Path()
    path.move(cx + r, cy)
    path.cubic(cx + r, cy + KAPPA * r, cx + KAPPA * r, cy + r, cx, cy + r)
    path.cubic(cx - KAPPA * r, cy + r, cx - r, cy + KAPPA * r, cx - r, cy)
    path.cubic(cx - r, cy - KAPPA * r, cx - KAPPA * r, cy - r, cx, cy - r)
    path.cubic(cx + KAPPA * r, cy - r, cx + r, cy - KAPPA * r, cx + r, cy)
    path.close()
    return path


def number(value: float) -> str:
    text = f"{value:.3f}".rstrip("0").rstrip(".")
    if text in ("", "-0"):
        text = "0"
    if "." not in text:
        text += ".0"
    return text


def point(x: float, y: float) -> str:
    return f"Point::new({number(x)}, {number(y)})"


def shape(name: str, tag: str, attrs: dict[str, str]) -> tuple[bool, Path]:
    attr = lambda key, default=0.0: float(attrs.get(key, default))
    filled = attrs.get("fill") not in (None, "none")
    if tag == "path":
        return filled, parse_path(attrs["d"])
    if tag == "circle":
        return filled, circle(attr("cx"), attr("cy"), attr("r"))
    if tag == "line":
        path = Path()
        path.move(attr("x1"), attr("y1"))
        path.line(attr("x2"), attr("y2"))
        return filled, path
    if tag == "rect":
        rx = attr("rx", None) if "rx" in attrs else attr("ry", 0.0)
        ry = attr("ry", rx)
        return filled, round_rect(
            attr("x"), attr("y"), attr("width"), attr("height"), rx, ry
        )
    if tag in ("polyline", "polygon"):
        values = [float(v) for v in re.findall(r"[-+]?(?:\d*\.\d+|\d+\.?)", attrs["points"])]
        path = Path()
        path.move(values[0], values[1])
        for i in range(2, len(values), 2):
            path.line(values[i], values[i + 1])
        if tag == "polygon":
            path.close()
        return filled, path
    raise ValueError(f"{name}: unsupported element <{tag}>")


def rust_icon(name: str, parts: list[tuple[bool, Path]]) -> str:
    lines = [f"pub static {name.upper()}: IconDef = IconDef {{"]
    lines.append(f'    name: "{name}",')
    lines.append("    parts: &[")
    for filled, path in parts:
        lines.append(f"        IconPart {{")
        lines.append(f"            filled: {str(filled).lower()},")
        lines.append("            segments: &[")
        for segment in path.segments:
            kind = segment[0]
            if kind == "move":
                lines.append(f"                Seg::Move({point(segment[1], segment[2])}),")
            elif kind == "line":
                lines.append(f"                Seg::Line({point(segment[1], segment[2])}),")
            elif kind == "cubic":
                controls = ", ".join(
                    [point(segment[1], segment[2]), point(segment[3], segment[4]), point(segment[5], segment[6])]
                )
                lines.append(f"                Seg::Cubic([{controls}]),")
            elif kind == "close":
                lines.append("                Seg::Close,")
        lines.append("            ],")
        lines.append("        },")
    lines.append("    ],")
    lines.append("};")
    return "\n".join(lines)


def main() -> None:
    here = pathlib.Path(__file__).resolve().parent.parent
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--lucide",
        type=pathlib.Path,
        required=True,
        help="lucide-react/dist/esm/icons directory",
    )
    parser.add_argument(
        "--out", type=pathlib.Path, default=here / "src" / "ui" / "icons_data.rs"
    )
    args = parser.parse_args()

    blocks = []
    for name in ICONS:
        source = args.lucide / f"{kebab(name)}.js"
        if not source.exists():
            raise SystemExit(f"missing icon source for {name}: {source}")
        parts = [shape(name, tag, attrs) for tag, attrs in icon_elements(source)]
        if not parts:
            raise SystemExit(f"{name}: no shapes")
        blocks.append(rust_icon(name, parts))

    header = """//! The path data of every icon Folio draws, generated by
//! `tools/gen_icons.py` from lucide 0.546.0 (ISC licence - see
//! `docs/icons.md`). Do not edit this file by hand; rerun the script.
//!
//! Coordinates are lucide's 24x24 view box. `filled` parts are painted with
//! the current colour instead of being stroked (the four dots of the palette
//! icon); every other part is a 2-unit round-capped stroke.

use crate::ui::geom::Point;
use crate::ui::icons::{IconDef, IconPart, Seg};
"""
    all_names = ", ".join(f"&{name.upper()}" for name in ICONS)
    body = header + "\n\n" + "\n\n".join(blocks) + "\n\n"
    body += "/// Every icon, in `Icon::ALL` order.\n"
    body += f"pub static ALL: &[&IconDef] = &[{all_names}];\n"
    args.out.write_text(body, encoding="utf-8", newline="\n")
    print(f"wrote {args.out} ({len(ICONS)} icons, {args.out.stat().st_size} bytes)")


if __name__ == "__main__":
    main()
