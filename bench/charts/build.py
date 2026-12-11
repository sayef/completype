"""Benchmark charts for docs/benchmarks.md from the raw results, as light, dark, wide and narrow SVGs.

Run: uv run --no-project --with fonttools --with brotli python bench/charts/build.py"""

from __future__ import annotations

import base64
import html
import io
import json
import math
import re
from dataclasses import dataclass, field
from pathlib import Path

from fontTools import subset
from fontTools.ttLib import TTFont

ROOT = Path(__file__).resolve().parents[2]
RESULTS = ROOT / "bench" / "results"
FTS = ROOT / "research" / "completype-fts"
OUT = ROOT / "docs" / "assets" / "charts"
DOC = ROOT / "docs" / "benchmarks.md"
FONT = Path(__file__).resolve().parent / "instrument-sans-latin-var.woff2"

ENGINES = ("completype", "tantivy", "typesense", "meilisearch")
NAMES = {"completype": "completype", "tantivy": "tantivy", "typesense": "Typesense",
         "meilisearch": "Meilisearch"}
CORPORA = [("hn", "Hacker News"), ("wiki", "Wikipedia"), ("music", "MusicBrainz"),
           ("qac", "AmazonQAC"), ("books", "Open Library")]
SETS = [("prefix", "Prefixes as typed"), ("typo1", "One-edit typos"), ("typo2", "Two-edit typos"),
        ("multiword", "Multi-word")]
TARGETS = [("popular", "Popular targets"), ("uniform", "Uniform targets"),
           ("misspelled", "Real misspellings")]

# Validated with the dataviz skill's validate_palette.js, --pairs all, against each ground.
THEMES = {
    "light": {"surface": "#faf9f5", "band": "#f1f0e9", "ink": "#121210", "ink2": "#3b3a35",
              "muted": "#5e5d56", "grid": "#e3e1d8", "axis": "#8a897f",
              "completype": "#4f7d00", "tantivy": "#5e9ee6", "typesense": "#1f4f8f",
              "meilisearch": "#d0457f"},
    "dark": {"surface": "#121210", "band": "#1c1b18", "ink": "#f5f4ee", "ink2": "#d6d5cd",
             "muted": "#a3a29a", "grid": "#2d2c27", "axis": "#6d6c64",
             "completype": "#84ab14", "tantivy": "#5c9ae4", "typesense": "#4b60d4",
             "meilisearch": "#df6799"},
}

WIDE, NARROW = 760, 400
PAD = 16
FS, FS_SMALL, FS_TITLE = 14, 13, 15


# ---- numbers -------------------------------------------------------------------------------

def fmt(v: float) -> str:
    """Three significant figures, with thousands separators."""
    if v == 0:
        return "0"
    a = abs(v)
    if a >= 1000:
        return f"{v:,.0f}"
    decimals = max(0, 2 - math.floor(math.log10(a)))
    s = f"{v:.{min(decimals, 3)}f}"
    return s.rstrip("0").rstrip(".") if "." in s else s


def fmt_ratio(r: float) -> str:
    return f"{r:,.0f}" if r >= 10 else f"{r:.1f}" if r >= 2 else f"{r:.2f}"


def nice_max(v: float) -> float:
    exp = math.floor(math.log10(v))
    for m in (1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10):
        if m * 10**exp >= v:
            return m * 10**exp
    return 10 ** (exp + 1)


def linear_ticks(vmax: float, n: int = 4) -> list[float]:
    raw = vmax / n
    exp = math.floor(math.log10(raw))
    step = min(m * 10**exp for m in (1, 2, 2.5, 5, 10) if m * 10**exp >= raw)
    ticks, t = [], 0.0
    while t <= vmax * 1.0001:
        ticks.append(round(t, 10))
        t += step
    return ticks


LOG_STEPS = [k * 10**e for e in range(-3, 7) for k in (1, 2, 5)]


# ---- fonts and SVG -------------------------------------------------------------------------

_FONT_BYTES = FONT.read_bytes()
_METRIC = TTFont(io.BytesIO(_FONT_BYTES))
_CMAP, _HMTX, _UPM = _METRIC.getBestCmap(), _METRIC["hmtx"], _METRIC["head"].unitsPerEm


def text_width(s: str, size: float = FS, weight: int = 400) -> float:
    total = sum(_HMTX[_CMAP[ord(c)]][0] if ord(c) in _CMAP else 550 for c in s)
    return total / _UPM * size * (1.045 if weight >= 600 else 1.0)


def font_face(chars: str) -> str:
    font = TTFont(io.BytesIO(_FONT_BYTES), recalcTimestamp=False)
    options = subset.Options()
    options.flavor = "woff2"
    options.layout_features = ["*"]
    options.name_IDs = []
    options.notdef_outline = True
    sub = subset.Subsetter(options)
    sub.populate(text="".join(sorted(set(chars + "0123456789"))))
    sub.subset(font)
    buf = io.BytesIO()
    font.flavor = "woff2"
    font.save(buf, reorderTables=True)
    data = base64.b64encode(buf.getvalue()).decode()
    return ('@font-face{font-family:"Instrument Sans";font-weight:400 700;'
            f'src:url(data:font/woff2;base64,{data}) format("woff2")}}')


def n(v: float) -> str:
    s = f"{v:.2f}".rstrip("0").rstrip(".")
    return "0" if s == "-0" else s


class Svg:
    def __init__(self, width: int, theme: str):
        self.w, self.t = width, THEMES[theme]
        self.parts: list[str] = []
        self.chars: list[str] = []

    def color(self, c: str) -> str:
        return self.t.get(c, c)

    def text(self, x, y, s, size=FS, weight=400, fill="ink2", anchor="start"):
        self.chars.append(s)
        attrs = f'x="{n(x)}" y="{n(y)}" font-size="{size}" fill="{self.color(fill)}"'
        if weight != 400:
            attrs += f' font-weight="{weight}"'
        if anchor != "start":
            attrs += f' text-anchor="{anchor}"'
        self.parts.append(f"<text {attrs}>{html.escape(s)}</text>")

    def line(self, x1, y1, x2, y2, stroke="grid", width=1):
        self.parts.append(f'<line x1="{n(x1)}" y1="{n(y1)}" x2="{n(x2)}" y2="{n(y2)}" '
                          f'stroke="{self.color(stroke)}" stroke-width="{width}"/>')

    def rect(self, x, y, w, h, fill, rx=0):
        r = f' rx="{rx}"' if rx else ""
        self.parts.append(f'<rect x="{n(x)}" y="{n(y)}" width="{n(w)}" height="{n(h)}"{r} '
                          f'fill="{self.color(fill)}"/>')

    def bar(self, x0, x1, y, h, fill, title, hit=None, outline=False):
        """A horizontal bar from x0 to x1, rounded at the tip; outlined is a wash with an edge."""
        length = abs(x1 - x0)
        r = min(4.0, length, h / 2)
        s = 1 if x1 >= x0 else -1
        if length < 0.5:
            d = f"M{n(x0)} {n(y)}h{n(s * 0.5)}v{n(h)}h{n(-s * 0.5)}Z"
        else:
            sweep = 1 if s > 0 else 0
            d = (f"M{n(x0)} {n(y)}H{n(x1 - s * r)}A{n(r)} {n(r)} 0 0 {sweep} {n(x1)} {n(y + r)}"
                 f"V{n(y + h - r)}A{n(r)} {n(r)} 0 0 {sweep} {n(x1 - s * r)} {n(y + h)}H{n(x0)}Z")
        hx, hy, hw, hh = hit or (min(x0, x1), y - 3, max(length, 1), h + 6)
        c = self.color(fill)
        mark = (f'<path d="{d}" fill="{c}" fill-opacity="0.16" stroke="{c}" stroke-width="1.5" '
                f'stroke-linejoin="round"/>' if outline else f'<path d="{d}" fill="{c}"/>')
        self.parts.append(f"<g><title>{html.escape(title)}</title><rect x=\"{n(hx)}\" y=\"{n(hy)}\" "
                          f'width="{n(hw)}" height="{n(hh)}" fill="transparent"/>{mark}</g>')

    def dot(self, x, y, fill, title, hollow=False):
        c = self.color(fill)
        mark = (f'<circle cx="{n(x)}" cy="{n(y)}" r="4" fill="{self.t["surface"]}" stroke="{c}" '
                f'stroke-width="2"/>' if hollow else
                f'<circle cx="{n(x)}" cy="{n(y)}" r="5" fill="{c}" stroke="{self.t["surface"]}" '
                f'stroke-width="2"/>')
        self.parts.append(f"<g><title>{html.escape(title)}</title><circle cx=\"{n(x)}\" "
                          f'cy="{n(y)}" r="12" fill="transparent"/>{mark}</g>')

    def legend(self, x, y, entries):
        """entries: (key, label, kind); wraps to the width. Returns the y below it."""
        cx = x
        for key, label, kind in entries:
            w = 15 + text_width(label, FS_SMALL) + 16
            if cx + w > self.w - PAD and cx > x:
                cx, y = x, y + 20
            if kind == "rect":
                self.rect(cx, y - 9, 10, 10, key, rx=2)
            elif kind == "dot":
                self.parts.append(f'<circle cx="{n(cx + 5)}" cy="{n(y - 4)}" r="5" '
                                  f'fill="{self.color(key)}"/>')
            else:
                self.parts.append(f'<circle cx="{n(cx + 5)}" cy="{n(y - 4)}" r="4" fill="none" '
                                  f'stroke="{self.color(key)}" stroke-width="2"/>')
            self.text(cx + 15, y, label, size=FS_SMALL)
            cx += w
        return y + 14

    def render(self, height: float, title: str, desc: str) -> str:
        style = (font_face("".join(self.chars) + title + desc)
                 + 'text{font-family:"Instrument Sans",ui-sans-serif,system-ui,sans-serif;'
                 "font-variant-numeric:tabular-nums}")
        h = math.ceil(height)
        return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{self.w}" height="{h}" '
                f'viewBox="0 0 {self.w} {h}" role="img" aria-labelledby="t d">'
                f'<title id="t">{html.escape(title)}</title><desc id="d">{html.escape(desc)}</desc>'
                f'<style>{style}</style><rect width="{self.w}" height="{h}" '
                f'fill="{self.t["surface"]}"/>' + "".join(self.parts) + "</svg>\n")


def engine_legend(svg: Svg, y: float, keys=ENGINES, extra=()) -> float:
    return svg.legend(PAD, y + 12, [(k, NAMES[k], "rect") for k in keys] + list(extra))


# ---- the results ---------------------------------------------------------------------------

def load(corpus: str) -> dict:
    d = RESULTS / corpus
    out = {}
    for e in ENGINES:
        f = d / f"{e}.json"
        if f.exists():
            r = json.loads(f.read_text())
            if r["build"].get("status") == "ok":
                out[e] = r
    return out


def latency(r: dict, key: str) -> dict:
    lat = r["latency"][key]
    return lat.get("in_process_ms") or lat["round_trip_ms"]


@dataclass
class Measure:
    title: str
    get: object  # (result) -> value or None
    lower: bool
    unit: str
    good: str
    bad: str


def mrr(target, kind):
    return lambda r: r.get("quality", {}).get(target, {}).get(kind, {}).get("mrr_over_prefixes")


MEASURES = [
    Measure("Median latency, prefixes", lambda r: latency(r, "prefix")["p50"], True, "ms",
            "faster", "slower"),
    Measure("p99 latency, prefixes", lambda r: latency(r, "prefix")["p99"], True, "ms",
            "faster", "slower"),
    Measure("Queries per second, 8 threads", lambda r: r.get("throughput", {}).get("qps"), False,
            "queries/s", "the throughput of", "the throughput of"),
    Measure("Index time", lambda r: r["build"]["index_s"], True, "s", "faster", "slower"),
    Measure("Index size", lambda r: r["build"]["disk_bytes"] / 1e6, True, "MB", "smaller",
            "larger"),
    Measure("Ranking, popular targets (MRR)", mrr("popular", "clean"), False, "", "higher",
            "lower"),
    Measure("Ranking with a typo (MRR)", mrr("popular", "typo"), False, "", "higher", "lower"),
]


@dataclass
class Row:
    measure: Measure
    corpus: str
    ours: float
    rival: str
    theirs: float

    @property
    def ratio(self) -> float:
        """How many times better completype is; below 1 is behind."""
        return self.theirs / self.ours if self.measure.lower else self.ours / self.theirs

    @property
    def win(self) -> bool:
        return self.ratio >= 1

    def verdict(self) -> str:
        m, r = self.measure, self.ratio
        if m.good.startswith("the "):
            return f"{fmt_ratio(r)}× {m.good} {NAMES[self.rival]}"
        return (f"{fmt_ratio(r)}× {m.good}" if r >= 1 else f"{fmt_ratio(1 / r)}× {m.bad}") + \
            f" than {NAMES[self.rival]}"

    def short(self) -> str:
        if self.measure.good.startswith("the "):
            return f"{fmt_ratio(self.ratio)}× {NAMES[self.rival]}'s rate"
        return self.verdict()


def summary_rows() -> list[Row]:
    rows = []
    for m in MEASURES:
        for corpus, label in CORPORA:
            res = load(corpus)
            ours = m.get(res["completype"])
            rivals = [(e, m.get(r)) for e, r in res.items() if e != "completype"]
            rivals = [(e, v) for e, v in rivals if v is not None]
            if ours is None or not rivals:
                continue
            e, v = (min if m.lower else max)(rivals, key=lambda p: p[1])
            rows.append(Row(m, label, ours, e, v))
    return rows


# ---- summary: completype against the best other engine, log ratio ----------------------------

def chart_summary(rows: list[Row], theme: str, width: int):
    svg = Svg(width, theme)
    narrow = width == NARROW
    lo = min(min(r.ratio for r in rows) / 1.2, 0.7)
    hi = min(t for t in LOG_STEPS if t >= max(r.ratio for r in rows))
    label_w = 0 if narrow else max(text_width(r.corpus, FS) for r in rows) + 20
    verdict_w = max(text_width(r.short() if narrow else r.verdict(), FS, 600) for r in rows)
    x0, x1 = PAD + label_w, width - PAD - verdict_w - 10

    def x(v):
        return x0 + (math.log10(v) - math.log10(lo)) / (math.log10(hi) - math.log10(lo)) * (x1 - x0)

    one = x(1)
    y, kx = PAD + 4, PAD
    for outline, label in ((False, "completype ahead"), (True, "completype behind")):
        svg.bar(kx, kx + 22, y, 12, "completype", label, outline=outline)
        svg.text(kx + 30, y + 11, label, size=FS_SMALL)
        kx += 30 + text_width(label, FS_SMALL) + 22
    y += 26
    behind_w = text_width("← behind", FS_SMALL)
    if one - 8 - behind_w >= PAD:
        svg.text(one - 8, y + 10, "← behind", size=FS_SMALL, fill="muted", anchor="end")
    svg.text(one + 8, y + 10, "ahead →", size=FS_SMALL, fill="muted")
    y += 24
    top, bar_h = y, 16
    row_h = 44 if narrow else 28
    marks = []
    for m in MEASURES:
        rs = [r for r in rows if r.measure is m]
        if not rs:
            continue
        svg.text(PAD, y + 16, m.title, size=FS_TITLE, weight=600, fill="ink")
        y += 28
        for r in rs:
            if narrow:
                svg.text(PAD, y + 12, r.corpus)
                by = y + 18
            else:
                svg.text(PAD, y + 13, r.corpus)
                by = y + 2
            marks.append((r, by))
            y += row_h
        y += 6
    bottom = y
    ticks = [1.0]
    for side in ([t for t in LOG_STEPS if 1 < t <= hi], [t for t in reversed(LOG_STEPS) if lo <= t < 1]):
        last = 1.0
        for t in side:
            need = (text_width(f"{t:,g}×", FS_SMALL) + text_width(f"{last:,g}×", FS_SMALL)) / 2 + 12
            if abs(x(t) - x(last)) >= need:
                ticks.append(t)
                last = t
    under = Svg(width, theme)
    spans = [(by - 4, by + bar_h + 4) for _, by in marks] if narrow else [(top, bottom)]
    for ya, yb in spans:
        under.rect(x0, ya, one - x0, yb - ya, "band")
        for t in ticks:
            under.line(x(t), ya, x(t), yb)
        under.line(one, ya, one, yb, stroke="axis")
    svg.parts[:0] = under.parts
    for t in sorted(ticks):
        svg.text(x(t), bottom + 16, f"{t:,g}×", size=FS_SMALL, fill="muted", anchor="middle")
    for r, by in marks:
        unit = f" {r.measure.unit}" if r.measure.unit else ""
        title = (f"{r.measure.title}, {r.corpus}: {r.verdict()}. completype {fmt(r.ours)}{unit}, "
                 f"{NAMES[r.rival]} {fmt(r.theirs)}{unit}")
        tip = x(r.ratio)
        svg.bar(one, tip, by, bar_h, "completype", title, outline=not r.win)
        svg.text(max(tip, one) + 8, by + 12.5, r.short() if narrow else r.verdict(), weight=600,
                 fill="ink")
    height = bottom + 38
    note = ("Log scale, against the best other engine." if narrow else
            "Logarithmic scale; each bar compares completype with the best other engine on that measure.")
    svg.text(PAD, height - 4, note, size=FS_SMALL, fill="muted")
    svg.text(PAD, height + 14, "Typesense and Meilisearch latency includes a localhost HTTP round trip.",
             size=FS_SMALL, fill="muted")
    height += 26
    losses = [r for r in rows if not r.win]
    desc = (f"Bar chart, logarithmic axis centred on 1×: how many times better completype is than the "
            f"best other engine, {len(rows)} measures over five corpora. completype is ahead on "
            f"{len(rows) - len(losses)} and behind on {len(losses)}: "
            + "; ".join(f"{r.measure.title} on {r.corpus}, {r.verdict()}" for r in losses) + ".")
    return svg.render(height, "completype against the best other engine", desc), height


# ---- small multiples of bars ----------------------------------------------------------------

@dataclass
class Bar:
    name: str
    value: float | None
    key: str
    title: str


@dataclass
class Panel:
    title: str
    subtitle: str
    unit: str
    bars: list[Bar] = field(default_factory=list)
    digits: int | None = None


def draw_bar_panel(svg: Svg, p: Panel, x: float, y: float, w: float) -> float:
    svg.text(x, y + 14, p.title, size=FS_TITLE, weight=600, fill="ink")
    y += 20
    if p.subtitle:
        svg.text(x, y + 13, p.subtitle, size=FS_SMALL, fill="muted")
        y += 20
    y += 6

    def label(b: Bar) -> str:
        v = f"{b.value:.{p.digits}f}" if p.digits is not None else fmt(b.value)
        return f"{v} {p.unit}".strip()

    name_w = max(text_width(b.name, FS) for b in p.bars) + 10
    val_w = max(text_width(label(b), FS) for b in p.bars) + 8
    bx0, bx1 = x + name_w, x + w - val_w
    vmax = max(b.value for b in p.bars)
    for b in p.bars:
        svg.text(x, y + 12, b.name)
        tip = bx0 + max(b.value / vmax * (bx1 - bx0), 1)
        svg.bar(bx0, tip, y, 14, b.key, b.title, hit=(bx0, y - 3, bx1 - bx0, 20))
        svg.text(tip + 6, y + 12, label(b), fill="ink")
        y += 22
    svg.line(bx0, y - 22 * len(p.bars) - 3, bx0, y - 5, stroke="axis")
    return y


def bar_chart(panels: list[Panel], keys, theme: str, width: int, title: str, desc: str, notes=()):
    svg = Svg(width, theme)
    y = engine_legend(svg, PAD - 4, keys) + 8
    cols = 1 if width == NARROW or len(panels) == 1 else 2
    gap = 32
    col_w = (width - 2 * PAD - gap * (cols - 1)) / cols
    for i in range(0, len(panels), cols):
        y = max(draw_bar_panel(svg, p, PAD + j * (col_w + gap), y, col_w)
                for j, p in enumerate(panels[i:i + cols])) + 22
    for note in notes:
        svg.text(PAD, y, note, size=FS_SMALL, fill="muted")
        y += 18
    return svg.render(y - 6, title, desc), y


def resource_panels(res: dict) -> list[Panel]:
    def panel(title, sub, unit, get, digits=None):
        p = Panel(title, sub, unit, digits=digits)
        for e, r in res.items():
            v = get(r)
            if v is not None:
                p.bars.append(Bar(NAMES[e], v, e, f"{NAMES[e]}: {fmt(v)} {unit}".strip()))
        return p

    build_mem = lambda r: r["build"].get("build_rss_bytes", r["build"].get("peak_rss_bytes"))
    return [
        panel("Index time", "one build thread; lower is better", "s", lambda r: r["build"]["index_s"]),
        panel("Index size", "on disk; lower is better", "MB", lambda r: r["build"]["disk_bytes"] / 1e6),
        panel("Memory while indexing", "peak; lower is better", "MB", lambda r: build_mem(r) / 1e6),
    ]


def throughput_panels(res: dict) -> list[Panel]:
    p = Panel("Queries per second", "8 clients on the prefix set; higher is better", "")
    for e, r in res.items():
        if "throughput" in r:
            v = r["throughput"]["qps"]
            p.bars.append(Bar(NAMES[e], v, e, f"{NAMES[e]}: {v:,.0f} queries per second"))
    return [p]


def labelled_panels(res: dict) -> list[Panel]:
    panels = []
    for key, sub in (("s@1", "the searched term first (S@1)"), ("s@10", "the searched term in the top 10 (S@10)")):
        p = Panel("Prefixes users typed", f"{sub}; higher is better", "", digits=3)
        for e, r in res.items():
            v = r["labelled"][key]
            p.bars.append(Bar(NAMES[e], v, e, f"{NAMES[e]}: {key.upper()} {v:.3f}"))
        panels.append(p)
    return panels


def quality_panels(res: dict, target: str, label: str) -> list[Panel]:
    panels = []
    for kind, sub in (("clean", "typed cleanly"), ("typo", "typed with a typo")):
        p = Panel(f"MRR, {sub}", "higher is better", "", digits=3)
        for e, r in res.items():
            v = r.get("quality", {}).get(target, {}).get(kind, {}).get("mrr_over_prefixes")
            if v is not None:
                p.bars.append(Bar(NAMES[e], v, e, f"{NAMES[e]}: MRR {v:.3f}, {label.lower()}, {sub}"))
        if len(p.bars) > 1:
            panels.append(p)
    return panels


# ---- ranges: p50 to p99 ----------------------------------------------------------------------

@dataclass
class Span:
    name: str
    key: str
    a: float  # the dot
    b: float  # the ring
    label: str
    tip: str


def draw_span_panel(svg: Svg, title: str, spans: list[Span], x, y, w, log=True, lo=None, hi=None):
    svg.text(x, y + 14, title, size=FS_TITLE, weight=600, fill="ink")
    y += 28
    name_w = max(text_width(s.name, FS) for s in spans) + 12
    val_w = max(text_width(s.label, FS) for s in spans) + 12
    bx0, bx1 = x + name_w, x + w - val_w
    values = [v for s in spans for v in (s.a, s.b)]
    if log:
        lo = lo or max(t for t in LOG_STEPS if t <= min(values))
        hi = hi or min(t for t in LOG_STEPS if t >= max(values))
        ticks = [t for t in LOG_STEPS if lo <= t <= hi]
        if len(ticks) > 7:
            ticks = [t for t in ticks if f"{t:g}".lstrip("0.").startswith("1")]
        pos = lambda v: bx0 + (math.log10(v) - math.log10(lo)) / (math.log10(hi) - math.log10(lo)) * (bx1 - bx0)
    else:
        lo, hi = lo or 0.0, hi or nice_max(max(values))
        ticks = linear_ticks(hi, 4 if w > 300 else 3)
        hi = ticks[-1]
        pos = lambda v: bx0 + (v - lo) / (hi - lo) * (bx1 - bx0)
    rows_h = 24 * len(spans)
    for t in ticks:
        svg.line(pos(t), y - 4, pos(t), y + rows_h - 4, stroke="axis" if t == lo else "grid")
        svg.text(pos(t), y + rows_h + 10, fmt(t), size=FS_SMALL, fill="muted", anchor="middle")
    if lo not in ticks:
        svg.line(bx0, y - 4, bx0, y + rows_h - 4, stroke="axis")
    for s in spans:
        cy = y + 8
        svg.text(x, cy + 4.5, s.name)
        svg.line(pos(s.a), cy, pos(s.b), cy, stroke=s.key, width=2)
        svg.dot(pos(s.b), cy, s.key, s.tip, hollow=True)
        svg.dot(pos(s.a), cy, s.key, s.tip)
        svg.text(bx1 + 10, cy + 4.5, s.label, fill="ink")
        y += 24
    return y + 18


def span_chart(groups, keys, theme, width, title, desc, dot, ring, log=True, notes=(), lo=None, hi=None):
    svg = Svg(width, theme)
    y = engine_legend(svg, PAD - 4, keys, [("ink2", dot, "dot"), ("ink2", ring, "ring")]) + 10
    for gt, spans in groups:
        y = draw_span_panel(svg, gt, spans, PAD, y, width - 2 * PAD, log, lo, hi) + 12
    for note in notes:
        svg.text(PAD, y, note, size=FS_SMALL, fill="muted")
        y += 18
    return svg.render(y - 6, title, desc), y


def latency_groups(res: dict):
    groups = []
    for key, label in SETS:
        spans = []
        for e, r in res.items():
            lat = latency(r, key)
            how = "in process" if "in_process_ms" in r["latency"][key] else "round trip over HTTP"
            spans.append(Span(NAMES[e], e, lat["p50"], lat["p99"], f"{fmt(lat['p50'])} / {fmt(lat['p99'])} ms",
                              f"{NAMES[e]}, {label.lower()}: p50 {fmt(lat['p50'])} ms, p99 "
                              f"{fmt(lat['p99'])} ms, {how}"))
        n_queries = latency(res["completype"], key)["n"]
        groups.append((f"{label} ({n_queries:,} queries)", spans))
    return groups


# ---- full-text search -------------------------------------------------------------------------

FTS_SETS = [("scifact", "SciFact"), ("nfcorpus", "NFCorpus"), ("fiqa", "FiQA"),
            ("trec-covid", "TREC-COVID"), ("quora", "Quora"), ("nq", "Natural Questions"),
            ("dbpedia-entity", "DBpedia")]


def fts_latency_groups():
    """p50 and p99 at k = 10 from the in-process run, reordered and plain completype-fts and tantivy."""
    text = (FTS / "results-v2-latency.txt").read_text()
    groups = []
    for key, label in FTS_SETS:
        m = re.search(rf"^## {re.escape(key)}\n(.*?)(?=^## |\Z)", text, re.S | re.M)
        if not m:
            continue
        docs = re.search(r"^(\d+) documents", m.group(1), re.M).group(1)
        rows = {}
        for k, engine, p50, p95, p99 in re.findall(
                r"^\| (\d+) \| ([^|]+?) \| ([\d.]+) \| ([\d.]+) \| ([\d.]+) \|", m.group(1), re.M):
            if k == "10":
                rows[engine] = (float(p50) / 1000, float(p99) / 1000)
        spans = []
        for engine, name, colour in (("completype-fts reordered", "completype-fts, reordered", "completype"),
                                     ("completype-fts", "completype-fts", "completype"),
                                     ("tantivy 0.27", "tantivy", "tantivy")):
            if engine in rows:
                a, b = rows[engine]
                spans.append(Span(name, colour, a, b, f"{fmt(a)} / {fmt(b)} ms",
                                  f"{name}, {label}, top 10: p50 {fmt(a)} ms, p99 {fmt(b)} ms"))
        groups.append((f"{label} ({int(docs):,} documents)", spans))
    return groups


def fts_relevance_groups():
    rows = {}
    for line in (FTS / "results-v2-e2e.jsonl").read_text().splitlines():
        d = json.loads(line)
        rows[(d["engine"], d["dataset"])] = d["variants"]
    groups = []
    for key, label in FTS_SETS:
        spans = []
        for engine, colour in (("fts-v2", "completype"), ("tantivy", "tantivy"),
                               ("typesense", "typesense"), ("meilisearch", "meilisearch")):
            v = rows.get((engine, key))
            if not v:
                continue
            name = "completype-fts" if colour == "completype" else NAMES[colour]
            clean, typo = v["clean"]["ndcg10"], v["synthetic"]["ndcg10"]
            spans.append(Span(name, colour, clean, typo, f"{clean:.3f} → {typo:.3f}",
                              f"{name}, {label}: nDCG@10 {clean:.3f} clean, {typo:.3f} with synthetic typos"))
        if spans:
            groups.append((label, spans))
    return groups


# ---- the page ---------------------------------------------------------------------------------

def figure_html(name: str, sizes: dict, alt: str) -> str:
    (ww, wh), (nw, nh) = sizes["wide"], sizes["narrow"]
    a = html.escape(alt, quote=True)
    parts = ['<figure class="cp-chart">']
    for theme in ("light", "dark"):
        wide, narrow = f"../assets/charts/{name}-{theme}.svg", f"../assets/charts/{name}-narrow-{theme}.svg"
        parts.append(f'<a class="cp-chart__{theme}" href="{wide}" title="Open the chart on its own: '
                     f'hover a mark for its exact value"><picture><source media="(max-width: 40em)" '
                     f'srcset="{narrow}" width="{nw}" height="{nh}"><img src="{wide}" alt="{a}" '
                     f'width="{ww}" height="{wh}" loading="lazy"></picture></a>')
    parts.append("</figure>")
    return "\n".join(parts) + "\n"


def replace_region(text: str, name: str, body: str) -> str:
    pattern = re.compile(rf"(<!-- chart:{re.escape(name)} -->\n).*?(<!-- /chart:{re.escape(name)} -->)", re.S)
    if not pattern.search(text):
        raise SystemExit(f"{DOC.name} has no <!-- chart:{name} -->")
    return pattern.sub(lambda m: m.group(1) + "\n" + body + "\n" + m.group(2), text)


def write(path: Path, content: str):
    if not path.exists() or path.read_text() != content:
        path.write_text(content)


def main():
    charts = {}
    rows = summary_rows()
    charts["summary"] = lambda t, w: chart_summary(rows, t, w)
    for corpus, label in CORPORA:
        res = load(corpus)
        keys = tuple(res)
        servers = [NAMES[e] for e in res if e in ("typesense", "meilisearch")]
        charts[f"{corpus}-latency"] = lambda t, w, res=res, keys=keys, label=label, servers=servers: span_chart(
            latency_groups(res), keys, t, w, f"Query latency, {label}",
            f"Range plots, one per query set on {label}: p50 and p99 latency in milliseconds, on a "
            f"logarithmic axis, for {', '.join(NAMES[k] for k in keys)}.", "p50", "p99",
            notes=["Logarithmic scale. " + (f"{' and '.join(servers)} include a localhost HTTP round trip."
                                             if servers else "")])
        engines = ", ".join(NAMES[k] for k in keys)
        charts[f"{corpus}-index"] = lambda t, w, res=res, keys=keys, label=label, engines=engines: bar_chart(
            resource_panels(res), keys, t, w, f"Indexing, {label}",
            f"Small multiples for {label}, each with its own axis: index time, index size and peak memory "
            f"while indexing for {engines}; lower is better.")
        if any("throughput" in r for r in res.values()):
            charts[f"{corpus}-throughput"] = lambda t, w, res=res, keys=keys, label=label: bar_chart(
                throughput_panels(res), keys, t, w, f"Throughput, {label}",
                f"Bar chart for {label}: queries per second with 8 clients on the prefix set; higher is better.")
        if all("labelled" in r for r in res.values()):
            charts[f"{corpus}-labelled"] = lambda t, w, res=res, keys=keys, label=label: bar_chart(
                labelled_panels(res), keys, t, w, f"Prefixes users typed, {label}",
                f"Bar charts for {label}: the share of real typed prefixes whose searched term came first "
                f"and in the top 10; higher is better.")
        for target, tlabel in TARGETS:
            panels = quality_panels(res, target, tlabel)
            if panels:
                charts[f"{corpus}-quality-{target}"] = (
                    lambda t, w, panels=panels, keys=keys, label=label, tlabel=tlabel: bar_chart(
                        panels, keys, t, w, f"Ranking quality, {label}, {tlabel.lower()}",
                        f"Bar charts for {label}, {tlabel.lower()}: mean reciprocal rank of the wanted "
                        f"title over its prefixes, typed cleanly and with a typo; higher is better."))
    charts["fts-latency"] = lambda t, w: span_chart(
        fts_latency_groups(), ("completype", "tantivy"), t, w, "Full-text query latency",
        "Range plots, one per BEIR corpus: p50 and p99 latency in milliseconds for the top 10, in "
        "process on one thread, for completype-fts with and without reordered segments and for tantivy.",
        "p50", "p99", notes=["Logarithmic scale; BM25 disjunctions, top 10, one thread, warm."])
    charts["fts-relevance"] = lambda t, w: span_chart(
        fts_relevance_groups(), ENGINES, t, w, "Full-text relevance, clean and with typos",
        "Dumbbells, one per BEIR corpus: nDCG@10 on clean queries (dot) and on the same queries with "
        "synthetic typos (ring), for completype-fts, tantivy, Typesense and Meilisearch.",
        "clean", "with typos", log=False, lo=0.0, hi=0.8,
        notes=["nDCG@10; Lucene scores the same BM25 as tantivy, so its marks would coincide."])

    # Only the charts the page has a place for.
    text = DOC.read_text()
    charts = {k: v for k, v in charts.items() if f"<!-- chart:{k} -->" in text}
    OUT.mkdir(parents=True, exist_ok=True)
    sizes, alts, expected = {}, {}, set()
    for name, render in charts.items():
        for theme in THEMES:
            for layout, width in (("wide", WIDE), ("narrow", NARROW)):
                svg, height = render(theme, width)
                fname = f"{name}-{theme}.svg" if layout == "wide" else f"{name}-narrow-{theme}.svg"
                expected.add(fname)
                write(OUT / fname, svg)
                sizes.setdefault(name, {})[layout] = (width, math.ceil(height))
                alts[name] = html.unescape(re.search(r'<desc id="d">(.*?)</desc>', svg).group(1))
    for stale in OUT.glob("*.svg"):
        if stale.name not in expected:
            stale.unlink()
    for name in charts:
        text = replace_region(text, name, figure_html(name, sizes[name], alts[name]))
    write(DOC, text)


if __name__ == "__main__":
    main()
