#!/usr/bin/env python3
"""Rustash logo concepts — generator for SVG masters + comparison page.

Implements Nova's spec (openbrain handoff 2026-12-03-rustash-logo-spec).
Run:  python3 design/logo/build.py
Writes design/logo/concepts/concept-{a,b,c}/*.svg and design/logo/index.html.

Wordmark outlines come from a locally installed Inter SemiBold (text cut,
v4.001, SIL OFL 1.1) if found; Inter Display is not installed on this
machine, so final outlining with Inter Display happens at export time.
"""
from __future__ import annotations

import html
import json
import os
from pathlib import Path

ROOT = Path(__file__).resolve().parent
OUT = ROOT / "concepts"

GRAD_START, GRAD_END = "#5b6df2", "#3b45c8"
GRAD_START_DARKTAB, GRAD_END_DARKTAB = "#6474f5", "#4b5fe0"
ACCENT_L, ACCENT_D = "#4b5fe0", "#7d8cff"
INK_L, INK_D = "#16181d", "#eceef2"
SYMBOLIC = "#2e3436"
WHITE = "#ffffff"

_uid = 0


def uid(prefix="u"):
    global _uid
    _uid += 1
    return f"{prefix}{_uid}"


# ---------------------------------------------------------------- glyphs
# Each glyph function: (color, id_prefix) -> inner SVG markup in its own grid.
# Stroke defaults: round caps/joins, no fill (spec §0).

RS = 'fill="none" stroke-linecap="round" stroke-linejoin="round"'


def a64(c, p):
    return (
        f'<g {RS} stroke="{c}" stroke-width="5">'
        '<path d="M12 30V44A10 10 0 0 0 22 54H42A10 10 0 0 0 52 44V30"/>'
        '<path d="M32 9V36"/><path d="M23 27L32 36L41 27"/></g>'
        f'<rect x="21" y="44.5" width="22" height="4" rx="2" fill="{c}"/>'
    )


def a32(c, p):
    # 0.375 x 64-master + translate 4, then snapped: walls x=8/24 (cols 7-8, 23-24),
    # floor y=24 (rows 23-24), shaft x=16 (cols 15-16), bar 8x2 at rows 20-21.
    return (
        f'<g {RS} stroke="{c}" stroke-width="2">'
        '<path d="M8 15V20A4 4 0 0 0 12 24H20A4 4 0 0 0 24 20V15"/>'
        '<path d="M16 7V17"/><path d="M12 13L16 17L20 13"/></g>'
        f'<rect x="12" y="20" width="8" height="2" fill="{c}" shape-rendering="crispEdges"/>'
    )


def a24(c, p):
    # Deviation from spec: walls at x=6/18 (cols 5-6, 17-18) instead of 6.5/17.5.
    # With 2 px head strokes the spec's 10 px-wide vessel let the arrowhead arms
    # fuse with the rim; widening by 1 px each side gives a clean 2 px channel.
    # Head raised 0.5 so the tip still enters below the rim but clears the bar.
    return (
        f'<g {RS} stroke="{c}" stroke-width="2">'
        '<path d="M6 12V16A3 3 0 0 0 9 19H15A3 3 0 0 0 18 16V12"/>'
        '<path d="M12 4V12.5"/><path d="M9 9.5L12 12.5L15 9.5"/></g>'
        f'<rect x="9" y="15" width="6" height="2" fill="{c}" shape-rendering="crispEdges"/>'
    )


def a16(c, p):
    return (
        f'<path d="M4.5 8V11Q4.5 12.5 6 12.5H10Q11.5 12.5 11.5 11V8" {RS} stroke="{c}" stroke-width="1"/>'
        f'<path d="M8 3V9" fill="none" stroke="{c}" stroke-width="2" stroke-linecap="butt" shape-rendering="crispEdges"/>'
        f'<path d="M5.5 6.5L8 9L10.5 6.5" fill="none" stroke="{c}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="miter"/>'
    )


def b64(c, p):
    return (
        f'<g transform="translate(-0.5 0)" {RS} stroke="{c}" stroke-width="6">'
        '<path d="M19 10V53"/><path d="M19 10H33A11 11 0 0 1 33 32H19"/>'
        '<path d="M29 32L46 49"/><path d="M46 37V49H34"/></g>'
    )


def b32(c, p):
    # stroke 3, stem on columns 9-11 (x=10.5), horizontals on .5 rows.
    return (
        f'<g {RS} stroke="{c}" stroke-width="3">'
        '<path d="M10.5 7.5V24.5"/><path d="M10.5 7.5H16A4.5 4.5 0 0 1 16 16.5H10.5"/>'
        '<path d="M14.5 16.5L22.5 24.5"/><path d="M22.5 20.5V24.5H18.5"/></g>'
    )


def b24(c, p):
    # Spec's 24 coords (x 7.5, y 4.5/12.5 at stroke 2) sit on half pixels;
    # snapped to integer centrelines so 2 px strokes fill whole pixels.
    return (
        f'<g {RS} stroke="{c}" stroke-width="2">'
        '<path d="M8 5V19"/><path d="M8 5H12.5A4 4 0 0 1 12.5 13H8"/>'
        '<path d="M11 13L17 19"/><path d="M17 15V19H13"/></g>'
    )


def b16_plain(c, p):
    """Phase-1 16 px master (spec): plain R, arrowhead dropped. Kept for before/after."""
    return (
        f'<path d="M5 3V13" fill="none" stroke="{c}" stroke-width="2" stroke-linecap="butt" shape-rendering="crispEdges"/>'
        f'<path d="M5 4H8.5A2.5 2.5 0 0 1 8.5 9H5" fill="none" stroke="{c}" stroke-width="2" stroke-linecap="butt"/>'
        f'<path d="M8 9L12 13" fill="none" stroke="{c}" stroke-width="2" stroke-linecap="round"/>'
    )


def b16(c, p):
    """Final 16 px master: bowl tightened to 2 px radius (rows 3-8) to free room for an
    open-corner arrow foot made of whole-pixel rects (cols 11-12 rows 9-12, cols 9-12
    rows 11-12). Only the short diagonal leg anti-aliases."""
    return (
        f'<rect x="4" y="3" width="2" height="10" fill="{c}" shape-rendering="crispEdges"/>'
        f'<path d="M5 4H8.5A2 2 0 0 1 8.5 8H5" fill="none" stroke="{c}" stroke-width="2" stroke-linecap="butt"/>'
        f'<path d="M8 8.5L11.5 12" fill="none" stroke="{c}" stroke-width="2" stroke-linecap="butt"/>'
        f'<path d="M11 9H13V13H9V11H11Z" fill="{c}" shape-rendering="crispEdges"/>'
    )


# Dedicated edge-to-edge tray glyphs (B only). Same construction as the master
# (stem, bowl, 45 deg leg into an open-corner arrowhead) but filling the slot.
def b_tray16(c, p):
    return (
        f'<rect x="2" y="1" width="2" height="14" fill="{c}" shape-rendering="crispEdges"/>'
        f'<path d="M3 2H9A3 3 0 0 1 9 8H3" fill="none" stroke="{c}" stroke-width="2" stroke-linecap="butt"/>'
        f'<path d="M8.5 8.5L13.5 13.5" fill="none" stroke="{c}" stroke-width="2" stroke-linecap="butt"/>'
        f'<path d="M13 9H15V15H9V13H13Z" fill="{c}" shape-rendering="crispEdges"/>'
    )


def b_tray24(c, p):
    return (
        f'<g {RS} stroke="{c}" stroke-width="3">'
        '<path d="M4.5 3.5V20.5"/><path d="M4.5 3.5H13A4.5 4.5 0 0 1 13 12.5H4.5"/>'
        '<path d="M12.5 12.5L20.5 20.5"/><path d="M20.5 14V20.5H14"/></g>'
    )


def b_tray32(c, p):
    return (
        f'<g {RS} stroke="{c}" stroke-width="4">'
        '<path d="M6 5V27"/><path d="M6 5H17A6 6 0 0 1 17 17H6"/>'
        '<path d="M17 17L27 27"/><path d="M27 18V27H18"/></g>'
    )


B_TRAY = {16: b_tray16, 24: b_tray24, 32: b_tray32}


def _c(c, p, back, gap, front, arrow, sw_back, sw_arrow, grid):
    # back/gap/front: (x, y, w, h, rx); arrow: list of path d's (knocked out).
    mb, mf = f"{p}-mb", f"{p}-mf"
    arr = "".join(f'<path d="{d}"/>' for d in arrow)
    return (
        f'<mask id="{mb}" maskUnits="userSpaceOnUse" x="0" y="0" width="{grid}" height="{grid}">'
        f'<rect width="{grid}" height="{grid}" fill="#fff"/>'
        f'<rect x="{gap[0]}" y="{gap[1]}" width="{gap[2]}" height="{gap[3]}" rx="{gap[4]}" fill="#000"/></mask>'
        f'<mask id="{mf}" maskUnits="userSpaceOnUse" x="0" y="0" width="{grid}" height="{grid}">'
        f'<rect width="{grid}" height="{grid}" fill="#fff"/>'
        f'<g {RS} stroke="#000" stroke-width="{sw_arrow}">{arr}</g></mask>'
        f'<rect x="{back[0]}" y="{back[1]}" width="{back[2]}" height="{back[3]}" rx="{back[4]}" '
        f'fill="none" stroke="{c}" stroke-width="{sw_back}" mask="url(#{mb})"/>'
        f'<rect x="{front[0]}" y="{front[1]}" width="{front[2]}" height="{front[3]}" rx="{front[4]}" '
        f'fill="{c}" mask="url(#{mf})"/>'
    )


def c64(c, p):
    return _c(c, p, (11, 11, 30, 30, 8), (21.5, 21.5, 37, 37, 11.5), (25, 25, 30, 30, 8),
              ["M33 33L45 45", "M45 35V45H35"], 5, 4.5, 64)


def c32(c, p):
    return _c(c, p, (6, 6, 15, 15, 4), (10, 10, 19, 19, 6), (12, 12, 15, 15, 4),
              ["M16 16L22 22", "M22 17V22H17"], 2, 2, 32)


def c24(c, p):
    # back stroke 1.5 snapped to 2 (integer centreline); gap 1.5 -> 2 so the
    # front plate and gap stay on whole pixels.
    return _c(c, p, (4, 4, 11, 11, 3), (7, 7, 15, 15, 5), (9, 9, 11, 11, 3),
              ["M12 12L17 17", "M17 13.5V17H13.5"], 2, 2, 24)


def c16(c, p):
    return _c(c, p, (2.5, 2.5, 7, 7, 1.5), (5, 5, 10, 10, 2.5), (6, 6, 8, 8, 1.5),
              ["M8 8L11.5 11.5"], 1, 1.5, 16)


# Linux symbolic 16: filled paths only (strokes converted to outlines by hand).
SYMBOLIC16 = {
    "a": [
        "M4 8V11Q4 13 6 13H10Q12 13 12 11V8H11V11Q11 12 10 12H6Q5 12 5 11V8Z",
        "M7 3H9V9H7Z",
        "M4.97 7.03L8 10.06L11.03 7.03L9.97 5.97L8 7.94L6.03 5.97Z",
    ],
    "b": [
        "M4 3H6V13H4Z",
        "M5 3H8.5A3 3 0 0 1 8.5 9H5V7H8.5A1 1 0 0 0 8.5 5H5Z",
        "M7.293 9.207L10.793 12.707L12.207 11.293L8.707 7.793Z",
        "M11 9H13V13H9V11H11Z",
    ],
    "c": [
        "M2 4A2 2 0 0 1 4 2H8A2 2 0 0 1 10 4V5H9V4A1 1 0 0 0 8 3H4A1 1 0 0 0 3 4V8A1 1 0 0 0 4 9H5V10H4A2 2 0 0 1 2 8Z",
        # front plate with the arrow slot cut (evenodd)
        "M7.5 6H12.5A1.5 1.5 0 0 1 14 7.5V12.5A1.5 1.5 0 0 1 12.5 14H7.5A1.5 1.5 0 0 1 6 12.5V7.5A1.5 1.5 0 0 1 7.5 6Z"
        "M7.47 8.53L10.97 12.03A0.75 0.75 0 0 0 12.03 10.97L8.53 7.47A0.75 0.75 0 0 0 7.47 8.53Z",
    ],
}

CONCEPTS = {
    "a": dict(name="Drop Stash", g={64: a64, 32: a32, 24: a24, 16: a16}, pick=False, nova=True,
              idea="A deep, open-top vessel with a heavy one-way arrow dropping into it; the bar at the "
                   "bottom is what's already stashed. Things go in, they don't come back out.",
              distinct="Dropbox: isometric open box with flaps — ours is front-on, flapless, no isometry. "
                       "Generic download/inbox: those use a shallow tray under an arrow — ours is a deep "
                       "vessel, the arrow tip enters inside the rim, and the stash bar is unique.",
              risk="At 16 px it is closest to a download glyph; container colour and rounded vessel carry identity."),
    "b": dict(name="R-Forward", g={64: b64, 32: b32, 24: b24, 16: b16}, pick=True, nova=False,
              idea="A monoline geometric “R” whose leg is a one-way arrow heading down-right — Rust-native "
                   "name, forward-only motion. Most brand-like, least literal.",
              distinct="Rust's logo (slab-serif R in a toothed cogwheel): no gear, no ring, no serif, monoline. "
                       "Never put it in a circle. Not Reddit/Revolut (no circle, no geometric cut-R).",
              risk="R-monograms are crowded; “Rust + R” invites the Rust-trademark comparison. "
                   "Arrowhead is dropped at 16 px, so the meaning goes with it."),
    "c": dict(name="Mirror Plates", g={64: c64, 32: c32, 24: c24, 16: c16}, pick=False, nova=False,
              idea="Two identical rounded plates: the source behind (outline), the mirror in front (solid), "
                   "with a one-way arrow cut through the copy. Copy of a folder, direction fixed.",
              distinct="Time Machine (clock + arrow), OneDrive (cloud), Dropbox (box). But without the arrow, "
                       "two overlapping squares = the universal UI “copy” glyph.",
              risk="At 16 px the arrow loses its head and it degrades to almost-copy-icon."),
}


# ---------------------------------------------------------------- builders
def grad(gid, s0=GRAD_START, s1=GRAD_END):
    return (f'<linearGradient id="{gid}" x1="0" y1="0" x2="1" y2="1">'
            f'<stop offset="0" stop-color="{s0}"/><stop offset="1" stop-color="{s1}"/></linearGradient>')


def svg(vb, body, w=None, h=None, extra="", title=None):
    wh = f' width="{w}" height="{h}"' if w else ""
    t = f"<title>{html.escape(title)}</title>" if title else ""
    return f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {vb} {vb}"{wh}{extra}>{t}{body}</svg>'


def icon(key, size, px=None, p=None, dark_tab=False, title=None):
    """size: 1024 (master, scaled) or 32/24/16 (hand-tuned, native grid)."""
    p = p or uid(key)
    s0, s1 = (GRAD_START_DARKTAB, GRAD_END_DARKTAB) if dark_tab else (GRAD_START, GRAD_END)
    g = CONCEPTS[key]["g"]
    if size == 1024:
        body = (f'<defs>{grad(p + "-g", s0, s1)}</defs>'
                f'<rect x="80" y="80" width="864" height="864" rx="192" fill="url(#{p}-g)"/>'
                f'<g transform="translate(192 192) scale(10)">{g[64](WHITE, p)}</g>')
    else:
        n = size
        rx = round(n * 0.19)
        body = (f'<defs>{grad(p + "-g", s0, s1)}</defs>'
                f'<rect x="1" y="1" width="{n - 2}" height="{n - 2}" rx="{rx}" fill="url(#{p}-g)"/>'
                f'{g[n](WHITE, p)}')
    return svg(size, body, px, px, title=title)


def glyph(key, grid, color, px=None, p=None, title=None):
    p = p or uid(key)
    return svg(grid, CONCEPTS[key]["g"][grid](color, p), px, px, title=title)


def symbolic(key, px=None, color=SYMBOLIC):
    paths = "".join(f'<path d="{d}"/>' for d in SYMBOLIC16[key])
    return svg(16, f'<g fill="{color}" fill-rule="evenodd">{paths}</g>', px, px)


# ---------------------------------------------------------------- wordmark
FONT_CANDIDATES = [
    os.environ.get("RUSTASH_WORDMARK_FONT", ""),
    str(ROOT / "fonts" / "InterDisplay-SemiBold.ttf"),
    "/usr/share/fonts/inter/InterDisplay-SemiBold.otf",
    "/usr/share/fonts/inter/Inter-SemiBold.otf",
    "/opt/nordvpn-gui/data/flutter_assets/assets/fonts/Inter-SemiBold.ttf",
]


class Wordmark:
    def __init__(self, path=None, tracking=None):
        from fontTools.ttLib import TTFont
        path = path or next((f for f in FONT_CANDIDATES if f and Path(f).exists()), None)
        if not path:
            raise SystemExit("No Inter SemiBold found; set RUSTASH_WORDMARK_FONT")
        self.path = path
        self.font = TTFont(path)
        self.display = "Display" in self.font["name"].getDebugName(4)
        self.tracking = tracking if tracking is not None else (-0.02 if self.display else -0.025)
        self.upm = self.font["head"].unitsPerEm
        self.cap = self.font["OS/2"].sCapHeight
        self.gs = self.font.getGlyphSet()
        self.cmap = self.font.getBestCmap()
        self.version = self.font["name"].getDebugName(5)
        self.fullname = self.font["name"].getDebugName(4)

    def kern(self, left, right):
        if "GPOS" not in self.font:
            return 0
        gpos = self.font["GPOS"].table
        idx = set()
        for fr in gpos.FeatureList.FeatureRecord:
            if fr.FeatureTag == "kern":
                idx.update(fr.Feature.LookupListIndex)
        total = 0
        for li in sorted(idx):
            lk = gpos.LookupList.Lookup[li]
            for st in lk.SubTable:
                if lk.LookupType == 9:
                    st = st.ExtSubTable
                if getattr(st, "LookupType", 2) != 2 or left not in st.Coverage.glyphs:
                    continue
                if st.Format == 1:
                    ps = st.PairSet[st.Coverage.glyphs.index(left)]
                    for r in ps.PairValueRecord:
                        if r.SecondGlyph == right:
                            total += getattr(r.Value1, "XAdvance", 0) or 0
                            break
                    else:
                        continue
                    break
                else:
                    c1 = st.ClassDef1.classDefs.get(left, 0)
                    c2 = st.ClassDef2.classDefs.get(right, 0)
                    v = st.Class1Record[c1].Class2Record[c2].Value1
                    total += getattr(v, "XAdvance", 0) or 0
                    break
        return total

    def paths(self, text="Rustash", ta_extra=0):  # noqa: C901
        """Return (path_d, width, xmin_of_first) in font units, y-up flipped to y-down at baseline 0."""
        from fontTools.pens.svgPathPen import SVGPathPen
        from fontTools.pens.transformPen import TransformPen
        from fontTools.pens.boundsPen import BoundsPen
        names = [self.cmap[ord(ch)] for ch in text]
        x = 0
        d = []
        first_xmin = None
        for i, n in enumerate(names):
            pen = SVGPathPen(self.gs)
            self.gs[n].draw(TransformPen(pen, (1, 0, 0, -1, x, 0)))
            d.append(pen.getCommands())
            if i == 0:
                bp = BoundsPen(self.gs)
                self.gs[n].draw(bp)
                first_xmin = bp.bounds[0]
            x += self.gs[n].width
            if i + 1 < len(names):
                x += self.kern(n, names[i + 1]) + self.tracking * self.upm
                if n == "t" and names[i + 1] == "a":
                    x += ta_extra * self.upm / 1000
        last = names[-1]
        bp = BoundsPen(self.gs)
        self.gs[last].draw(bp)
        width = x - self.gs[last].width + bp.bounds[2]
        return "".join(d), width, first_xmin


WM = None
TA_EXTRA = 0  # +8/1000 t–a tweak, only if the crossbar collides (checked visually: it doesn't)


def lockup(key, H, ink, small=None, mark="icon", accent=None):
    """Mark + outlined wordmark. H = container body height in px.
    small: use hand-tuned icon of that size (body = size-2) instead of the master."""
    d, wwidth, xmin = WM.paths(ta_extra=TA_EXTRA)
    p = uid(key)
    if small:
        n = small
        body = n - 2
        H = body
        markup = f'<svg x="-1" y="-1" width="{n}" height="{n}" viewBox="0 0 {n} {n}">{icon_inner(key, n, p)}</svg>'
    else:
        s = H / 864
        markup = f'<g transform="translate({-80 * s:.4f} {-80 * s:.4f}) scale({s:.6f})">{icon_inner(key, 1024, p)}</g>'
    fs = 0.60 * H
    k = fs / WM.upm
    x0 = 1.28 * H - xmin * k
    base = H / 2 + WM.cap * k / 2
    W = 1.28 * H + (wwidth - xmin) * k
    wm = f'<path transform="translate({x0:.3f} {base:.3f}) scale({k:.6f})" fill="{ink}" d="{d}"/>'
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W:.2f} {H}" width="{W:.2f}" height="{H}">'
            f'<title>Rustash</title>{markup}{wm}</svg>')


def icon_inner(key, size, p):
    full = icon(key, size, p=p)
    return full[full.index(">") + 1: full.rindex("</svg>")]


# ---------------------------------------------------------------- write masters
def pretty(s):
    return '<?xml version="1.0" encoding="UTF-8"?>\n' + s + "\n"


def write_masters():
    for key in CONCEPTS:
        d = OUT / f"concept-{key}"
        d.mkdir(parents=True, exist_ok=True)
        nm = f"Rustash concept {key.upper()} — {CONCEPTS[key]['name']}"
        files = {
            "glyph-64.svg": glyph(key, 64, WHITE, p="g", title=nm + " glyph"),
            "glyph-32.svg": glyph(key, 32, WHITE, p="g", title=nm + " glyph 32"),
            "glyph-24.svg": glyph(key, 24, WHITE, p="g", title=nm + " glyph 24"),
            "glyph-16.svg": glyph(key, 16, WHITE, p="g", title=nm + " glyph 16"),
            "icon-1024.svg": icon(key, 1024, 1024, p="i", title=nm),
            "icon-32.svg": icon(key, 32, 32, p="i", title=nm),
            "icon-24.svg": icon(key, 24, 24, p="i", title=nm),
            "icon-16.svg": icon(key, 16, 16, p="i", title=nm),
            "mono.svg": glyph(key, 64, "currentColor", p="m", title=nm + " mono"),
            "tray-32.svg": glyph(key, 32, "currentColor", 32, p="t", title=nm + " tray 32"),
            "tray-24.svg": glyph(key, 24, "currentColor", 24, p="t", title=nm + " tray 24"),
            "tray-16.svg": glyph(key, 16, "currentColor", 16, p="t", title=nm + " tray 16"),
            "symbolic-16.svg": symbolic(key, 16),
            "favicon.svg": favicon(key),
            "lockup-light.svg": lockup(key, 128, INK_L),
            "lockup-dark.svg": lockup(key, 128, INK_D),
        }
        for name, content in files.items():
            (d / name).write_text(pretty(content))


def favicon(key):
    s = icon(key, 32, p="f")
    css = ('<style>@media (prefers-color-scheme: dark){'
           f'#f-g stop:first-child{{stop-color:{GRAD_START_DARKTAB}}}'
           f'#f-g stop:last-child{{stop-color:{GRAD_END_DARKTAB}}}}}</style>')
    i = s.index(">") + 1
    return s[:i] + css + s[i:]


# ---------------------------------------------------------------- contrast
def lum(hexc):
    h = hexc.lstrip("#")
    rgb = [int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)]
    lin = [c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4 for c in rgb]
    return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]


def contrast(a, b):
    la, lb = sorted((lum(a), lum(b)), reverse=True)
    return (la + 0.05) / (lb + 0.05)


CONTRAST_ROWS = [
    ("Glyph on container (light stop)", WHITE, GRAD_START, 3.0, "non-text ≥3"),
    ("Glyph on accent", WHITE, ACCENT_L, 3.0, "non-text ≥3"),
    ("Glyph on container (dark stop)", WHITE, GRAD_END, 3.0, "non-text ≥3"),
    ("Accent mono on light bg", ACCENT_L, "#f7f8fa", 3.0, "non-text ≥3"),
    ("Accent mono on dark bg", ACCENT_D, "#15171c", 3.0, "non-text ≥3"),
    ("Wordmark ink on light", INK_L, "#f7f8fa", 4.5, "text ≥4.5"),
    ("Wordmark ink on dark", INK_D, "#15171c", 4.5, "text ≥4.5"),
    ("Container light stop vs dark bg", GRAD_START, "#15171c", 3.0, "non-text ≥3"),
    ("Container dark stop vs dark bg", GRAD_END, "#15171c", 0, "info (silhouette carried by light stop)"),
    ("Container light stop vs Win dark taskbar", GRAD_START, "#202020", 3.0, "non-text ≥3"),
    ("Tray white on Win dark taskbar", WHITE, "#202020", 3.0, "non-text ≥3"),
    ("Tray ink on Win light taskbar", INK_L, "#f3f3f3", 3.0, "non-text ≥3"),
]

PALETTE = [
    ("logo-grad-start", GRAD_START, "container gradient stop 0"),
    ("logo-grad-end", GRAD_END, "container gradient stop 1"),
    ("accent (light)", ACCENT_L, "mono glyph on light UI"),
    ("accent (dark)", ACCENT_D, "mono glyph on dark UI"),
    ("ink (light)", INK_L, "wordmark on light"),
    ("ink (dark)", INK_D, "wordmark on dark"),
    ("on-accent", WHITE, "glyph inside container"),
    ("favicon dark-tab stops", f"{GRAD_START_DARKTAB} → {GRAD_END_DARKTAB}", "site favicon only, prefers-color-scheme: dark"),
]


# ---------------------------------------------------------------- page
def placeholder(px, shade, label=None):
    r = round(px * 0.22)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{px}" height="{px}" viewBox="0 0 {px} {px}" aria-hidden="true">'
            f'<rect x="{px * 0.08:.1f}" y="{px * 0.08:.1f}" width="{px * 0.84:.1f}" height="{px * 0.84:.1f}" rx="{r}" fill="{shade}"/></svg>')


def section(key):
    c = CONCEPTS[key]
    K = key.upper()
    badge = ('<span class="badge">★ Nova\'s pick</span>' if c["nova"] else "") + \
            ('<span class="badge chosen">✓ Athy\'s pick — exported</span>' if c["pick"] else "")

    def ladder(bg, cls):
        items = []
        for px in (512, 128, 48):
            items.append(f'<figure>{icon(key, 1024, px)}<figcaption>{px}</figcaption></figure>')
        for px in (32, 24, 16):
            items.append(f'<figure class="native">{icon(key, px, px)}<figcaption>{px}*</figcaption></figure>')
        return f'<div class="panel ladder {cls}" style="background:{bg}">{"".join(items)}</div>'

    loupes = []
    for n in (16, 24):
        for bg, lab in (("#f7f8fa", "light"), ("#15171c", "dark")):
            loupes.append(f'<figure><canvas class="loupe" data-svg="{key}-{n}" data-bg="{bg}" data-n="{n}"></canvas>'
                          f'<figcaption>{n} px · {lab} · 8×</figcaption></figure>')
    for bg, fg, lab in (("#202020", WHITE, "tray dark"), ("#f3f3f3", INK_L, "tray light")):
        loupes.append(f'<figure><canvas class="loupe" data-svg="{key}-t16-{lab.split()[1]}" data-bg="{bg}" data-n="16"></canvas>'
                      f'<figcaption>16 px · {lab} · 8×</figcaption></figure>')

    def taskbar(dark):
        bar = "#202020" if dark else "#f3f3f3"
        shade = "#5d5d5d" if dark else "#b9bcc2"
        pill = ACCENT_D if dark else ACCENT_L
        trayc = WHITE if dark else INK_L
        txt = "#ffffff" if dark else "#1b1b1b"
        btns = []
        for i in range(5):
            if i == 2:
                btns.append(f'<div class="tb-btn active" title="Rustash">{icon(key, 24, 24)}<i style="background:{pill}"></i></div>')
            else:
                btns.append(f'<div class="tb-btn">{placeholder(24, shade)}</div>')
        return (f'<div class="taskbar" style="background:{bar};color:{txt}">'
                f'<div class="tb-center">{"".join(btns)}</div>'
                f'<div class="tb-tray" style="color:{trayc}">{glyph(key, 16, "currentColor", 16)}'
                f'<span class="clock">10:42 AM<br>12/3/2026</span></div></div>')

    def launcher(dark):
        bg = "#242424" if dark else "#fafafa"
        fg = "#ffffff" if dark else "#242424"
        shade = "#5e5e5e" if dark else "#c0bfbc"
        names = ["Files", "Terminal", "Rustash", "Settings", "Text Editor", "Calculator"]
        cells = []
        for n in names:
            ic = icon(key, 1024, 64) if n == "Rustash" else placeholder(64, shade)
            cells.append(f'<div class="app">{ic}<span>{n}</span></div>')
        dock = []
        for i in range(5):
            dock.append(icon(key, 1024, 48) if i == 3 else placeholder(48, shade))
        dbg = "#363636" if dark else "#ebebeb"
        return (f'<div class="panel launcher" style="background:{bg};color:{fg}">'
                f'<div class="grid">{"".join(cells)}</div>'
                f'<div class="dock" style="background:{dbg}">{"".join(dock)}</div></div>')

    def tray_row():
        out = []
        for bg, fg in (("#000000", WHITE), ("#ffffff", INK_L)):
            items = "".join(f'<figure>{glyph(key, n, fg, n)}<figcaption>{n}</figcaption></figure>' for n in (16, 24, 32))
            out.append(f'<div class="panel tray" style="background:{bg};color:{fg}">{items}</div>')
        out.append(f'<div class="panel tray" style="background:#f6f5f4;color:{SYMBOLIC}">'
                   f'<figure>{symbolic(key, 16)}<figcaption>symbolic 16</figcaption></figure>'
                   f'<figure>{symbolic(key, 32)}<figcaption>symbolic @2×</figcaption></figure></div>')
        return "".join(out)

    def lockups():
        out = []
        for bg, ink, acc, lab in (("#f7f8fa", INK_L, ACCENT_L, "light"), ("#15171c", INK_D, ACCENT_D, "dark")):
            out.append(f'<div class="panel lockups" style="background:{bg};color:{ink}">'
                       f'<figure>{lockup(key, 48, ink)}<figcaption>H = 48</figcaption></figure>'
                       f'<figure>{lockup(key, 24, ink, small=24)}<figcaption>H = 22 (24 px tuned icon)</figcaption></figure>'
                       f'<figure class="acc">{glyph(key, 64, acc, 48)}{glyph(key, 24, acc, 24)}'
                       f'<figcaption>glyph-only accent {acc}</figcaption></figure></div>')
        return "".join(out)

    def tabs(dark):
        strip = "#202124" if dark else "#dee1e6"
        tab = "#35363a" if dark else "#ffffff"
        fg = "#e8eaed" if dark else "#1f1f1f"
        mute = "#9aa0a6" if dark else "#5f6368"
        shade = "#5f6368" if dark else "#9aa0a6"
        return (f'<div class="tabstrip" style="background:{strip};color:{fg}">'
                f'<div class="tab on" style="background:{tab}">{icon(key, 32, 16, dark_tab=dark)}<span>Rustash</span><b style="color:{mute}">×</b></div>'
                f'<div class="tab" style="color:{mute}">{placeholder(16, shade)}<span>New Tab</span><b>×</b></div>'
                f'<div class="plus" style="color:{mute}">+</div></div>')

    return f'''
<section class="concept" id="concept-{key}" data-key="{key}">
  <header class="c-head"><h2><span class="letter">{K}</span> {html.escape(c["name"])} {badge}</h2>
    <p class="idea">{html.escape(c["idea"])}</p>
    <button class="pick-this" data-pick="{key}">Pick concept {K}</button></header>
  <h3>Size ladder <small>512 · 128 · 48 from the 1024 master; * = hand-tuned 32 · 24 · 16 master at native size</small></h3>
  <div class="pair">{ladder("#f7f8fa", "light")}{ladder("#15171c", "dark")}</div>
  <h3>Pixel loupe <small>native raster, 8×, 1 px grid — hinting should read as whole pixels</small></h3>
  <div class="loupes">{"".join(loupes)}</div>
  <h3>Windows 11 taskbar <small>48 px bar · 40 px buttons · 24 px icon · 16 px tray glyph</small></h3>
  <div class="stack">{taskbar(True)}{taskbar(False)}</div>
  <h3>Linux app launcher <small>GNOME-style grid 64 px · dock 48 px</small></h3>
  <div class="pair">{launcher(True)}{launcher(False)}</div>
  <h3>Tray &amp; symbolic <small>mono glyph, one colour, real transparency</small></h3>
  <div class="row">{tray_row()}</div>
  <h3>Wordmark lockup</h3>
  <div class="pair">{lockups()}</div>
  <h3>Favicon <small>icon-32 geometry at 16 px; dark tab strip uses the lifted stops</small></h3>
  <div class="pair">{tabs(False)}{tabs(True)}</div>
</section>'''


CSS = r"""
:root{
  --font:-apple-system,BlinkMacSystemFont,"Segoe UI","Inter",Roboto,"Helvetica Neue","Noto Sans","Ubuntu","Cantarell",Arial,sans-serif;
  --mono:ui-monospace,"SF Mono","Cascadia Code","JetBrains Mono",Menlo,Consolas,"DejaVu Sans Mono","Liberation Mono",monospace;
  --radius:10px;--radius-sm:7px;--radius-lg:14px;
  --backdrop:#dfe3ea;--bg:#f7f8fa;--panel:#ffffff;--sunken:#f1f3f6;--hover:#eef0f4;--border:#e3e6eb;--border-strong:#cfd4dc;
  --text:#16181d;--text-2:#4a5160;--text-3:#6f7785;--accent:#4b5fe0;--accent-hover:#3d50cf;--accent-soft:#ebeefe;--accent-text:#3446c4;--on-accent:#ffffff;
  --ok:#18864b;--ok-soft:#e5f5ec;--err:#c8372d;
  --focus:0 0 0 3px color-mix(in srgb,var(--accent) 35%,transparent);
  --shadow-sm:0 1px 2px rgba(16,24,40,.06);--shadow:0 8px 24px rgba(16,24,40,.10),0 2px 6px rgba(16,24,40,.06);
  color-scheme:light;
}
[data-theme="dark"]{
  --backdrop:#07080b;--bg:#15171c;--panel:#1b1e24;--sunken:#121418;--hover:#23272f;--border:#2a2e37;--border-strong:#3a3f4a;
  --text:#eceef2;--text-2:#b4bac6;--text-3:#8a91a0;--accent:#7d8cff;--accent-hover:#919eff;--accent-soft:#252a4a;--accent-text:#a9b3ff;--on-accent:#0d1020;
  --ok:#4cc584;--ok-soft:#173325;--err:#f0776d;
  --shadow-sm:0 1px 2px rgba(0,0,0,.4);--shadow:0 10px 30px rgba(0,0,0,.45),0 2px 6px rgba(0,0,0,.3);
  color-scheme:dark;
}
*{box-sizing:border-box}
body{margin:0;font:14px/1.45 var(--font);color:var(--text);background:var(--bg);-webkit-font-smoothing:antialiased}
button{font:inherit;color:inherit;cursor:pointer}
:focus-visible{outline:none;box-shadow:var(--focus)}
code{font-family:var(--mono);font-size:.92em;background:var(--sunken);border:1px solid var(--border);border-radius:5px;padding:0 .35em}
.top{position:sticky;top:0;z-index:10;background:color-mix(in srgb,var(--bg) 92%,transparent);backdrop-filter:blur(8px);border-bottom:1px solid var(--border)}
.top-in{max-width:1920px;margin:0 auto;padding:12px 28px;display:flex;gap:20px;align-items:center;flex-wrap:wrap}
.top h1{font-size:18px;margin:0;font-weight:650;letter-spacing:-.01em;margin-right:auto}
.seg{display:inline-flex;border:1px solid var(--border-strong);border-radius:8px;overflow:hidden}
.seg button{border:0;background:transparent;padding:5px 12px;color:var(--text-2)}
.seg button[aria-pressed="true"]{background:var(--accent-soft);color:var(--accent-text);font-weight:600}
.picks{display:flex;gap:8px}
.pickcard{display:flex;align-items:center;gap:8px;border:1px solid var(--border-strong);border-radius:10px;padding:6px 12px 6px 8px;background:var(--panel)}
.pickcard input{accent-color:var(--accent);margin:0}
.pickcard svg{display:block}
.pickcard:has(input:checked){border-color:var(--accent);box-shadow:0 0 0 1px var(--accent)}
.echo{color:var(--text-2);min-width:280px}
.echo strong{color:var(--text)}
.btn{border:1px solid var(--border-strong);background:var(--panel);border-radius:8px;padding:5px 12px}
.btn.primary{background:var(--accent);border-color:var(--accent);color:var(--on-accent);font-weight:600}
.btn[disabled]{opacity:.45;cursor:not-allowed}
main{max-width:1920px;margin:0 auto;padding:8px 28px 60px}
.intro{color:var(--text-2);max-width:900px}
.concept{border-top:1px solid var(--border);padding:28px 0 12px;scroll-margin-top:70px}
.concept.picked .c-head h2 .letter{background:var(--accent);color:var(--on-accent)}
.c-head{display:flex;flex-wrap:wrap;align-items:center;gap:6px 18px}
.c-head h2{margin:0;font-size:24px;letter-spacing:-.015em;display:flex;align-items:center;gap:10px}
.letter{display:inline-grid;place-items:center;width:34px;height:34px;border-radius:9px;background:var(--sunken);border:1px solid var(--border);font-size:18px}
.badge.chosen{background:var(--ok-soft);color:var(--ok)}
.exp .tile{background:var(--panel);border:1px solid var(--border);border-radius:12px;padding:16px;display:flex;flex-direction:column;gap:10px;align-items:flex-start}
.exp .tile img{display:block;image-rendering:auto}
.exp .tile code{font-size:11px}
.expgrid{display:flex;flex-wrap:wrap;gap:14px;align-items:stretch}
.badge{font-size:12px;font-weight:600;color:var(--accent-text);background:var(--accent-soft);border-radius:99px;padding:2px 10px}
.idea{flex-basis:100%;margin:2px 0 0;color:var(--text-2);max-width:900px}
.pick-this{margin-left:auto}
.pick-this{border:1px solid var(--border-strong);background:var(--panel);border-radius:8px;padding:5px 12px}
h3{font-size:13px;text-transform:uppercase;letter-spacing:.06em;color:var(--text-3);margin:26px 0 10px;font-weight:600}
h3 small{text-transform:none;letter-spacing:0;font-weight:400;margin-left:8px}
.pair{display:grid;grid-template-columns:repeat(auto-fit,minmax(800px,1fr));gap:14px}
.stack{display:grid;gap:10px}
.row{display:flex;gap:14px;flex-wrap:wrap}
.panel{border-radius:12px;border:1px solid var(--border);padding:20px 24px}
figure{margin:0;display:flex;flex-direction:column;align-items:center;gap:8px}
figcaption{font:11px/1.2 var(--mono);opacity:.7}
.ladder{display:flex;align-items:flex-end;gap:18px;padding:20px;overflow-x:auto}
figcaption{white-space:nowrap}
.ladder.light figcaption{color:#4a5160}.ladder.dark figcaption{color:#b4bac6}
.ladder svg{display:block}
.native svg{shape-rendering:auto}
.loupes{display:flex;gap:18px;flex-wrap:wrap}
.loupe{display:block;border-radius:6px;border:1px solid var(--border)}
.taskbar{height:48px;border-radius:10px;position:relative;display:flex;align-items:center;justify-content:center;border:1px solid var(--border)}
.tb-center{display:flex;gap:4px}
.tb-btn{width:40px;height:40px;border-radius:5px;display:grid;place-items:center;position:relative}
.tb-btn svg{display:block}
.tb-btn.active{background:rgba(127,127,127,.16)}
.tb-btn i{position:absolute;left:12px;top:34px;width:16px;height:3px;border-radius:2px}
.tb-tray{position:absolute;right:14px;top:0;bottom:0;display:flex;align-items:center;gap:12px;font:12px/1.25 "Segoe UI",var(--font);text-align:right}
.tb-tray svg{display:block}
.clock{color:inherit}
.launcher{display:flex;flex-direction:column;align-items:center;gap:22px}
.launcher .grid{display:grid;grid-template-columns:repeat(3,112px);row-gap:18px}
.app{display:flex;flex-direction:column;align-items:center;gap:8px;font:12px/1.2 "Cantarell","Adwaita Sans",var(--font)}
.app svg{display:block}
.dock{display:flex;gap:10px;padding:8px 12px;border-radius:18px}
.dock svg{display:block}
.tray{display:flex;gap:22px;align-items:flex-end}
.tray svg{display:block}
.lockups{display:flex;gap:40px;align-items:center;flex-wrap:wrap}
.lockups svg{display:block}
.lockups .acc{flex-direction:row;align-items:center;gap:14px;flex-wrap:wrap}
.lockups .acc figcaption{flex-basis:100%;text-align:center}
.tabstrip{height:44px;border-radius:10px;display:flex;align-items:flex-end;padding:0 10px;gap:2px;border:1px solid var(--border);overflow:hidden}
.tab{height:36px;width:220px;border-radius:9px 9px 0 0;display:flex;align-items:center;gap:8px;padding:0 10px 0 12px;font:12px/1 var(--font)}
.tab svg{display:block;flex:none}
.tab span{flex:1}
.tab b{font-weight:400;font-size:15px}
.plus{height:36px;display:grid;place-items:center;width:28px;font-size:18px}
footer{border-top:1px solid var(--border);margin-top:20px;padding-top:24px;display:grid;gap:30px}
.swatches{display:flex;flex-wrap:wrap;gap:12px}
.sw{width:200px;border:1px solid var(--border);border-radius:10px;overflow:hidden;background:var(--panel)}
.sw i{display:block;height:56px}
.sw div{padding:8px 10px;font-size:12px}
.sw code{font-size:11px}
table{border-collapse:collapse;font-size:13px}
td,th{padding:6px 14px 6px 0;border-bottom:1px solid var(--border);text-align:left;vertical-align:middle}
th{color:var(--text-3);font-weight:600}
.chip{display:inline-flex;align-items:center;justify-content:center;width:56px;height:24px;border-radius:5px;font:600 11px var(--mono)}
.pass{color:var(--ok)}.fail{color:var(--err)}
.notes{display:grid;grid-template-columns:repeat(auto-fit,minmax(380px,1fr));gap:14px}
.note{background:var(--panel);border:1px solid var(--border);border-radius:12px;padding:14px 18px}
.note h4{margin:0 0 6px}
.note p{margin:6px 0;color:var(--text-2)}
.toast{position:fixed;bottom:20px;left:50%;transform:translateX(-50%);background:var(--text);color:var(--bg);padding:8px 14px;border-radius:8px;opacity:0;transition:opacity .2s;pointer-events:none}
.toast.on{opacity:1}
"""

JS = r"""
(function(){
  const LS_THEME='rustash-logo-theme', LS_PICK='rustash-logo-pick';
  const NAMES={a:'Drop Stash',b:'R-Forward',c:'Mirror Plates'};
  const store={get(k){try{return localStorage.getItem(k)}catch(e){return null}},set(k,v){try{localStorage.setItem(k,v)}catch(e){}}};
  const mq=window.matchMedia('(prefers-color-scheme: dark)');
  const hash=new URLSearchParams(location.hash.slice(1));
  function applyTheme(mode){
    const dark=mode==='dark'||(mode==='system'&&mq.matches);
    document.documentElement.dataset.theme=dark?'dark':'light';
    document.querySelectorAll('[data-theme-btn]').forEach(b=>b.setAttribute('aria-pressed',String(b.dataset.themeBtn===mode)));
  }
  let mode=hash.get('theme')||store.get(LS_THEME)||'system';
  applyTheme(mode);
  mq.addEventListener('change',()=>{if(mode==='system')applyTheme(mode)});
  document.querySelectorAll('[data-theme-btn]').forEach(b=>b.addEventListener('click',()=>{mode=b.dataset.themeBtn;store.set(LS_THEME,mode);applyTheme(mode)}));

  const echo=document.getElementById('echo'), copyBtn=document.getElementById('copy');
  function setPick(k,save){
    if(!NAMES[k])k=null;
    if(save&&k)store.set(LS_PICK,k);
    document.querySelectorAll('input[name=pick]').forEach(i=>{i.checked=i.value===k});
    document.querySelectorAll('.concept').forEach(s=>s.classList.toggle('picked',s.dataset.key===k));
    echo.innerHTML=k?`Athy's pick: <strong>Concept ${k.toUpperCase()} — ${NAMES[k]}</strong>`:'No pick yet — choose A, B or C';
    copyBtn.disabled=!k; copyBtn.dataset.k=k||'';
  }
  setPick(hash.get('pick')||store.get(LS_PICK)||'b',false);
  document.querySelectorAll('input[name=pick]').forEach(i=>i.addEventListener('change',()=>setPick(i.value,true)));
  document.querySelectorAll('[data-pick]').forEach(b=>b.addEventListener('click',()=>setPick(b.dataset.pick,true)));
  const toast=document.getElementById('toast');
  function flash(t){toast.textContent=t;toast.classList.add('on');setTimeout(()=>toast.classList.remove('on'),1600)}
  copyBtn.addEventListener('click',async()=>{
    const text='rustash-logo: concept-'+copyBtn.dataset.k;
    try{await navigator.clipboard.writeText(text);flash('Copied: '+text)}
    catch(e){const ta=document.createElement('textarea');ta.value=text;document.body.appendChild(ta);ta.select();
      let ok=false;try{ok=document.execCommand('copy')}catch(_){}
      ta.remove();flash(ok?'Copied: '+text:'Copy this: '+text)}
  });

  // Pixel loupes: rasterise the SVG at native size, then blow up 8x without smoothing.
  const SVGS=window.LOUPE_SVGS, Z=8;
  document.querySelectorAll('canvas.loupe').forEach(cv=>{
    const n=+cv.dataset.n, dpr=Math.max(1,Math.round(window.devicePixelRatio||1)), css=n*Z;
    cv.width=css*dpr; cv.height=css*dpr; cv.style.width=css+'px'; cv.style.height=css+'px';
    const src=document.createElement('canvas'); src.width=n; src.height=n;
    const sctx=src.getContext('2d');
    sctx.fillStyle=cv.dataset.bg; sctx.fillRect(0,0,n,n);
    const img=new Image();
    img.onload=()=>{
      sctx.drawImage(img,0,0,n,n);
      const ctx=cv.getContext('2d'); ctx.imageSmoothingEnabled=false;
      ctx.drawImage(src,0,0,cv.width,cv.height);
      const light=cv.dataset.bg.toLowerCase()>'#8';
      ctx.strokeStyle=light?'rgba(0,0,0,.14)':'rgba(255,255,255,.12)'; ctx.lineWidth=1;
      ctx.beginPath();
      for(let i=0;i<=n;i++){const p=Math.round(i*Z*dpr)+.5; ctx.moveTo(p,0);ctx.lineTo(p,cv.height);ctx.moveTo(0,p);ctx.lineTo(cv.width,p)}
      ctx.stroke();
    };
    img.onerror=()=>{throw new Error('loupe image failed: '+cv.dataset.svg)};
    img.src='data:image/svg+xml;charset=utf-8,'+encodeURIComponent(SVGS[cv.dataset.svg]);
  });
  document.documentElement.dataset.ready='1';
  document.documentElement.dataset.h=document.documentElement.scrollHeight;
})();
"""


def _datauri(path):
    import base64
    return "data:image/png;base64," + base64.b64encode(Path(path).read_bytes()).decode()


def export_section(loupe_svgs):
    if not (EXPORT / "png" / "icon-16.png").exists():
        return ""
    png = EXPORT / "png"

    def lo(key, n, bg, cap):
        return (f'<figure><canvas class="loupe" data-svg="{key}" data-bg="{bg}" data-n="{n}"></canvas>'
                f'<figcaption>{cap}</figcaption></figure>')

    ladder = "".join(
        f'<figure><img src="{_datauri(png / f"icon-{n}.png")}" width="{n}" height="{n}" alt="icon {n}">'
        f'<figcaption>{n}</figcaption></figure>' for n in (512, 256, 128, 64, 48, 32, 24, 22, 16))
    ba = (lo("b-16-before", 16, "#f7f8fa", "16 · before (plain R)") + lo("b-16", 16, "#f7f8fa", "16 · after (arrow foot)")
          + lo("b-22", 22, "#f7f8fa", "22 · hicolor (24 re-snapped)") + lo("b-24", 24, "#f7f8fa", "24 · arrowhead kept"))
    trays = "".join(lo(f"tray-{n}-{m}", n, bg, f"tray {n} · {m}") for n in (16, 24, 32)
                    for m, bg in (("dark", "#202020"), ("light", "#f3f3f3")))
    tray_native = "".join(
        f'<div class="taskbar" style="background:{bg};width:260px;justify-content:flex-end;padding-right:14px;gap:12px">'
        f'<img src="{_datauri(png / f"tray-{m}-16.png")}" width="16" height="16" alt="">'
        f'<span style="font:12px/1.25 Segoe UI,sans-serif;color:{fg};text-align:right">10:42 AM<br>12/3/2026</span></div>'
        for m, bg, fg in (("dark", "#202020", "#fff"), ("light", "#f3f3f3", "#1b1b1b")))
    files = [
        ("Google OAuth consent logo · 120×120", EXPORT / "google-oauth-120.png", 120, "design/logo/export/google-oauth-120.png"),
        ("GitHub social preview · 1280×640 (shown at 50%)", EXPORT / "social-1280x640.png", 640, "design/logo/export/social-1280x640.png"),
    ]
    tiles = "".join(
        f'<div class="tile"><b>{t}</b><img src="{_datauri(f)}" width="{w}" alt=""><code>{c} · {f.stat().st_size / 1024:.1f} KB</code></div>'
        for t, f, w, c in files)
    lock = "".join(
        f'<div class="tile" style="background:{bg}"><img src="data:image/svg+xml;base64,'
        + __import__("base64").b64encode((EXPORT / "svg" / f"lockup-{m}.svg").read_bytes()).decode()
        + f'" height="64" alt=""><code style="color:{fg};background:transparent;border-color:transparent">lockup-{m}.svg · Inter Display SemiBold, outlined</code></div>'
        for m, bg, fg in (("light", "#f7f8fa", INK_L), ("dark", "#15171c", INK_D)))
    where = """<ul class="intro">
<li><code>src-tauri/icons/</code>: icon.svg, 32x32.png, 128x128.png, 128x128@2x.png, icon.png (512), icon.ico (16/24/32 hand-tuned + 48/64/256, PNG frames)</li>
<li><code>src-tauri/icons/hicolor/</code>: 16–512 px apps/rustash.png (22 = 24 master re-snapped), scalable/apps/rustash.svg, symbolic/apps/rustash-symbolic.svg</li>
<li><code>src-tauri/icons/tray/</code>: tray.svg (mono, currentColor) + tray-light/dark-16/24/32.png</li>
<li><code>site/</code>: favicon.svg (icon-32 geometry, dark-scheme lifted stops), favicon.ico (16/32); header mark at 32 px</li>
<li><code>ui/</code>: sidebar brand mark = hand-tuned 32 px icon, inline</li>
<li><code>design/logo/export/</code>: all SVG masters, PNG rasters, icon.ico, favicon.ico, google-oauth-120.png, social-1280x640.png</li></ul>"""
    return f"""
<section class="concept exp" id="export">
  <header class="c-head"><h2><span class="letter" style="background:var(--accent);color:var(--on-accent)">B</span> Final export set — R-Forward
  <span class="badge chosen">✓ Athy's pick</span></h2>
  <p class="idea">Rasters below are the actual exported PNGs (rsvg-convert), embedded byte-for-byte.</p></header>
  <h3>App icon rasters <small>16/22/24/32 from hand-tuned masters · 48+ from the 1024 master</small></h3>
  <div class="panel ladder light" style="background:#f7f8fa">{ladder}</div>
  <h3>Small sizes — before / after <small>arrow hint restored at 16 as an open-corner foot on whole pixels</small></h3>
  <div class="loupes">{ba}</div>
  <h3>Tray — dedicated edge-to-edge glyphs <small>16 / 24 / 32, white on dark, ink on light, 8× loupe</small></h3>
  <div class="loupes">{trays}</div>
  <div class="row" style="margin-top:12px">{tray_native}</div>
  <h3>Lockup, OAuth logo, social preview</h3>
  <div class="expgrid">{lock}</div>
  <div class="expgrid" style="margin-top:14px">{tiles}</div>
  <h3>Where the files went</h3>
  {where}
</section>"""


def build_page():
    loupe_svgs = {}
    for key in CONCEPTS:
        for n in (16, 24):
            loupe_svgs[f"{key}-{n}"] = icon(key, n, n)
        loupe_svgs[f"{key}-t16-dark"] = glyph(key, 16, WHITE, 16)
        loupe_svgs[f"{key}-t16-light"] = glyph(key, 16, INK_L, 16)
    # before/after for the chosen concept's 16 px master
    q = uid("bb")
    loupe_svgs["b-16-before"] = svg(16, f'<defs>{grad(q + "-g")}</defs><rect x="1" y="1" width="14" height="14" rx="3" '
                                        f'fill="url(#{q}-g)"/>{b16_plain(WHITE, q)}', 16, 16)
    for n in (16, 24, 32):
        loupe_svgs[f"tray-{n}-dark"] = tray_svg(n, WHITE)
        loupe_svgs[f"tray-{n}-light"] = tray_svg(n, INK_L)
    loupe_svgs["b-22"] = b_icon22()

    picks = "".join(
        f'<label class="pickcard"><input type="radio" name="pick" value="{k}">{icon(k, 24, 24)}'
        f'<span><b>{k.upper()}</b> · {html.escape(c["name"])}</span></label>' for k, c in CONCEPTS.items())

    sw = []
    for name, hx, use in PALETTE:
        if "→" in hx:
            a, b = [s.strip() for s in hx.split("→")]
            fill = f"linear-gradient(135deg,{a},{b})"
        else:
            fill = hx
        sw.append(f'<div class="sw"><i style="background:{fill}"></i><div><b>{html.escape(name)}</b><br>'
                  f'<code>{hx}</code><br><span style="color:var(--text-3)">{html.escape(use)}</span></div></div>')
    sw.insert(0, f'<div class="sw"><i style="background:linear-gradient(135deg,{GRAD_START},{GRAD_END})"></i>'
                 f'<div><b>container gradient</b><br><code>135° {GRAD_START} → {GRAD_END}</code><br>'
                 f'<span style="color:var(--text-3)">app icon body</span></div></div>')

    rows = []
    for label, fg, bg, need, crit in CONTRAST_ROWS:
        r = contrast(fg, bg)
        ok = r >= need
        status = "info" if need == 0 else ("✔ pass" if ok else "✘ fail")
        cls = "" if need == 0 else ("pass" if ok else "fail")
        rows.append(f'<tr><td>{html.escape(label)}</td><td><span class="chip" style="background:{bg};color:{fg};border:1px solid var(--border)">Aa ■</span></td>'
                    f'<td><code>{fg}</code> on <code>{bg}</code></td><td><b>{r:.2f}:1</b></td><td>{crit}</td><td class="{cls}">{status}</td></tr>')

    notes = "".join(
        f'<div class="note"><h4>{k.upper()} · {html.escape(c["name"])}</h4><p><b>Distinct from.</b> {html.escape(c["distinct"])}</p>'
        f'<p><b>Risk.</b> {html.escape(c["risk"])}</p></div>' for k, c in CONCEPTS.items())

    wm_note = (f"Wordmark outlined from <code>{html.escape(WM.fullname)}</code> ({html.escape(WM.version)}, SIL OFL 1.1, "
               f"found locally), tracking {WM.tracking:+.3f} em, GPOS kerning applied. "
               + ("" if WM.display else "Inter <b>Display</b> is not installed here — final outlining with Inter Display SemiBold "
                                         "happens at export time; the text cut is the spec's sanctioned fallback."))

    page = f'''<!DOCTYPE html>
<html lang="en" data-theme="light">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Rustash — logo concepts</title>
<script>window.__errors=[];window.addEventListener('error',e=>{{window.__errors.push(String(e.message||e));document.documentElement.dataset.errors=window.__errors.length}});</script>
<style>{CSS}</style>
</head>
<body>
<div class="top"><div class="top-in">
  <h1>Rustash — logo concepts</h1>
  <div class="seg" role="group" aria-label="Theme">
    <button data-theme-btn="light">Light</button><button data-theme-btn="dark">Dark</button><button data-theme-btn="system">System</button>
  </div>
  <div class="picks" role="radiogroup" aria-label="Pick a concept">{picks}</div>
  <span class="echo" id="echo"></span>
  <button class="btn primary" id="copy" disabled>Copy choice</button>
</div></div>
<main>
<p class="intro"><b>Athy picked Concept B — R-Forward.</b> The final export set is shown first; the three original concepts follow for the record.
Three concepts from Nova's spec, built as SVG masters in <code>design/logo/concepts/</code>.
The full-colour icon owns its background, so it is identical on light and dark; only mono glyphs and the wordmark switch colour.
Pick one above — the choice is stored in this browser (<code>localStorage["rustash-logo-pick"]</code>); “Copy choice” puts
<code>rustash-logo: concept-x</code> on the clipboard to paste to Diana. The full export set is built for the winner only.</p>
{export_section(loupe_svgs)}
{"".join(section(k) for k in CONCEPTS)}
<footer>
  <div><h3>Palette</h3><div class="swatches">{"".join(sw)}</div></div>
  <div><h3>Contrast (WCAG 2, computed)</h3><table><thead><tr><th>Pair</th><th></th><th>Colours</th><th>Ratio</th><th>Criterion</th><th></th></tr></thead>
  <tbody>{"".join(rows)}</tbody></table></div>
  <div><h3>Distinct from</h3><div class="notes">{notes}</div></div>
  <div><h3>Build notes</h3><p class="intro">{wm_note} Lockup clear space: 0.5 H on all sides (not baked into the SVG viewBox).
  Small sizes are separate hand-tuned masters, never downscales. On HiDPI screens the “native” 16/24/32 icons are drawn at 2×; the loupes always show the true 1× raster.</p></div>
</footer>
</main>
<div class="toast" id="toast" role="status"></div>
<script>window.LOUPE_SVGS={json.dumps(loupe_svgs)};</script>
<script>{JS}</script>
</body>
</html>
'''
    (ROOT / "index.html").write_text(page)


# ================================================================ export (chosen concept)
REPO = ROOT.parent.parent
EXPORT = ROOT / "export"
CHOSEN = "b"
INTER_DIR = os.environ.get("RUSTASH_INTER_DIR", "")  # unzipped Inter-4.1 release (not vendored)


def b_icon22(p="i"):
    """22 px hicolor: the 24 master on a 22 canvas, glyph shifted (-1,-1) — whole pixels, no scaling."""
    body = (f'<defs>{grad(p + "-g")}</defs>'
            f'<rect x="1" y="1" width="20" height="20" rx="{round(22 * 0.19)}" fill="url(#{p}-g)"/>'
            f'<g transform="translate(-1 -1)">{b24(WHITE, p)}</g>')
    return svg(22, body, 22, 22, title="Rustash")


def tray_svg(n, color="currentColor", px=None):
    return svg(n, B_TRAY[n](color, "t"), px or n, px or n, title=f"Rustash tray {n}")


def oauth_svg():
    # container body fills to a 9 px margin at 120 px: 864 units -> 102 px.
    m = 9 * 864 / 102
    v0, vw = 80 - m, 864 + 2 * m
    inner = icon_inner(CHOSEN, 1024, "o")
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="{v0:.3f} {v0:.3f} {vw:.3f} {vw:.3f}" '
            f'width="120" height="120">{inner}</svg>')


def social_svg(tag_font):
    W, Hh, H = 1280, 640, 160
    lock = lockup(CHOSEN, H, INK_D)
    lw = float(lock.split('width="')[1].split('"')[0])
    text = "One-way mirror backups — local, iCloud, Google Drive, OneDrive."
    d, tw, xmin = tag_font.paths(text)
    k = 34 / tag_font.upm
    gap = 44
    block = H + gap + 34
    y0 = (Hh - block) / 2
    lx = (W - lw) / 2
    tx = (W - (tw - xmin) * k) / 2 - xmin * k
    base = y0 + H + gap + tag_font.cap * k
    inner = lock[lock.index(">") + 1: lock.rindex("</svg>")]
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {W} {Hh}" width="{W}" height="{Hh}">'
            f'<rect width="{W}" height="{Hh}" fill="#15171c"/>'
            f'<g transform="translate({lx:.2f} {y0:.2f})">{inner}</g>'
            f'<path transform="translate({tx:.2f} {base:.2f}) scale({k:.6f})" fill="#b4bac6" d="{d}"/></svg>')


def write_ico(pngs, out):
    """ICO with PNG-compressed frames, embedding the given rasters byte-for-byte
    (so the hand-tuned 16/24/32 are never resampled)."""
    import struct
    from PIL import Image
    blobs = [Path(p).read_bytes() for p in pngs]
    dims = [Image.open(p).size for p in pngs]
    head = struct.pack("<HHH", 0, 1, len(blobs))
    off = 6 + 16 * len(blobs)
    entries, data = b"", b""
    for (w, h), b in zip(dims, blobs):
        entries += struct.pack("<BBBBHHII", w % 256, h % 256, 0, 0, 1, 32, len(b), off + len(data))
        data += b
    Path(out).write_bytes(head + entries + data)


def raster(svg_path, out, size):
    import subprocess
    out.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["rsvg-convert", "-w", str(size), "-h", str(size), "-o", str(out), str(svg_path)], check=True)


def export():
    import shutil
    import subprocess
    k = CHOSEN
    sv = EXPORT / "svg"
    png = EXPORT / "png"
    for d in (sv, png):
        d.mkdir(parents=True, exist_ok=True)
    src = OUT / f"concept-{k}"
    for f in src.glob("*.svg"):
        if not f.name.startswith("tray-"):
            shutil.copy(f, sv / f.name)
    (sv / "icon-22.svg").write_text(pretty(b_icon22()))
    for n in (16, 24, 32):
        (sv / f"tray-{n}.svg").write_text(pretty(tray_svg(n)))
        (sv / f"tray-light-{n}.svg").write_text(pretty(tray_svg(n, INK_L)))
        (sv / f"tray-dark-{n}.svg").write_text(pretty(tray_svg(n, WHITE)))
    (sv / "tray.svg").write_text(pretty(tray_svg(32)))
    (sv / "oauth-120.svg").write_text(pretty(oauth_svg()))

    # app-icon rasters: small sizes from the hand-tuned masters, large from the 1024 master
    sizes = {16: "icon-16.svg", 22: "icon-22.svg", 24: "icon-24.svg", 32: "icon-32.svg"}
    for n in (48, 64, 128, 256, 512, 1024):
        sizes[n] = "icon-1024.svg"
    for n, f in sizes.items():
        raster(sv / f, png / f"icon-{n}.png", n)
    for n in (16, 24, 32):
        raster(sv / f"tray-light-{n}.svg", png / f"tray-light-{n}.png", n)
        raster(sv / f"tray-dark-{n}.svg", png / f"tray-dark-{n}.png", n)
    raster(sv / "oauth-120.svg", EXPORT / "google-oauth-120.png", 120)

    ico = EXPORT / "icon.ico"
    write_ico([png / f"icon-{n}.png" for n in (16, 24, 32, 48, 64, 256)], ico)
    fav_ico = EXPORT / "favicon.ico"
    write_ico([png / "icon-16.png", png / "icon-32.png"], fav_ico)

    # lockups + social preview (Inter Display wordmark, Inter Regular tagline)
    if INTER_DIR:
        reg = Wordmark(str(Path(INTER_DIR) / "extras" / "ttf" / "Inter-Regular.ttf"), tracking=0)
        (sv / "social-1280x640.svg").write_text(pretty(social_svg(reg)))
        subprocess.run(["rsvg-convert", "-o", str(EXPORT / "social-1280x640.png"), str(sv / "social-1280x640.svg")], check=True)

    # ---- app deliverables
    icons = REPO / "src-tauri" / "icons"
    shutil.copy(sv / "icon-1024.svg", icons / "icon.svg")
    shutil.copy(png / "icon-32.png", icons / "32x32.png")
    shutil.copy(png / "icon-128.png", icons / "128x128.png")
    shutil.copy(png / "icon-256.png", icons / "128x128@2x.png")
    shutil.copy(png / "icon-512.png", icons / "icon.png")
    shutil.copy(ico, icons / "icon.ico")
    hic = icons / "hicolor"
    for n in (16, 22, 24, 32, 48, 64, 128, 256, 512):
        d = hic / f"{n}x{n}" / "apps"
        d.mkdir(parents=True, exist_ok=True)
        shutil.copy(png / f"icon-{n}.png", d / "rustash.png")
    for sub, f, name in (("scalable", "icon-1024.svg", "rustash.svg"), ("symbolic", "symbolic-16.svg", "rustash-symbolic.svg")):
        d = hic / sub / "apps"
        d.mkdir(parents=True, exist_ok=True)
        shutil.copy(sv / f, d / name)
    tray = icons / "tray"
    tray.mkdir(exist_ok=True)
    shutil.copy(sv / "tray.svg", tray / "tray.svg")
    for n in (16, 24, 32):
        shutil.copy(png / f"tray-light-{n}.png", tray / f"tray-light-{n}.png")
        shutil.copy(png / f"tray-dark-{n}.png", tray / f"tray-dark-{n}.png")

    site = REPO / "site"
    shutil.copy(sv / "favicon.svg", site / "favicon.svg")
    shutil.copy(fav_ico, site / "favicon.ico")
    print("exported", EXPORT)


if __name__ == "__main__":
    import sys
    if INTER_DIR:
        FONT_CANDIDATES.insert(0, str(Path(INTER_DIR) / "extras" / "ttf" / "InterDisplay-SemiBold.ttf"))
    WM = Wordmark()
    write_masters()
    if "--export" in sys.argv:
        export()
    build_page()
    print("font:", WM.path, WM.fullname, WM.version, "tracking", WM.tracking)
    print("wrote", OUT, ROOT / "index.html")
