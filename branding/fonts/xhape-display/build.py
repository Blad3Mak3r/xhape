#!/usr/bin/env python3
"""Xhape Display 3.0 — parametric skeleton build.

Every glyph is described once as a set of centre-line skeletons (rounded
polylines) and is then *stroked* for each weight with a real stem thickness.
Nothing is derived by inflating/deflating a finished outline, so every weight
has consistent terminals, radii, counters and spacing.

Install: python3 -m pip install fonttools shapely
Run:     python3 branding/fonts/xhape-display/build.py branding/fonts/xhape-display

Coordinate system for glyph definitions: 1000-unit em, y grows DOWNWARDS,
cap height / ascender top at y=0, baseline at y=700, x-height at y=190,
descender at y=890. Values are written for the Regular stroke (stem 88) and
mapped per weight: CT/CB/XT/DB are *centre lines* of top/bottom strokes and
always land half a stroke inside their edge, whatever the weight.
"""
from pathlib import Path
import math, sys, unicodedata as ud
from shapely.geometry import LineString, Polygon, box, Point
from shapely.geometry.polygon import orient
from shapely.ops import unary_union
from shapely.affinity import scale as sc, translate as tr
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTFont
from fontTools.agl import UV2AGL
from fontTools.feaLib.builder import addOpenTypeFeaturesFromString

VERSION = '3.000'
# ---------------------------------------------------------------- vertical zones
CT, CB, CM = 44, 656, 350          # cap top / baseline / middle stroke centres
XE, XT = 190, 234                  # x-height edge / x-height stroke centre
DE, DB = 890, 846                  # descender edge / descender stroke centre
REG = 88                           # Regular stem; skeletons are drawn for it
R = 60                             # default centre-line corner radius

# weight -> (style, vertical stem T)
WEIGHTS = {100: ('Thin', 22), 200: ('ExtraLight', 38), 300: ('Light', 60),
           400: ('Regular', 88), 500: ('Medium', 106), 600: ('SemiBold', 124),
           700: ('Bold', 142), 800: ('ExtraBold', 160), 900: ('Black', 178)}

def contrast(T):
    """Horizontal/vertical ratio: monoline when thin, optical contrast when heavy."""
    t = min(max((T - 22) / (178 - 22), 0), 1)
    return 1 - 0.22 * t

# ---------------------------------------------------------------- skeleton parts
class P:   # open or closed rounded polyline
    def __init__(s, pts, r=R, closed=False, k=1.0, join='mitre'):
        s.pts, s.r, s.closed, s.k, s.join = list(pts), r, closed, k, join
class F:   # filled rounded polygon
    def __init__(s, pts, r=0):
        s.pts, s.r = list(pts), r
class Dot: # square dot; mode: 'c' centre y, 'base' sits on baseline, 'top' top edge at y,
           # 'idot' i/j dot above the x-height
    def __init__(s, x, y=None, mode='c', k=1.0):
        s.x, s.y, s.mode, s.k = x, y, mode, k

def rrect(x0, y0, x1, y1, r=R, k=1.0):
    return P([(x0, y0), (x1, y0), (x1, y1), (x0, y1)], r, True, k)
def L(*pts, r=R, k=1.0, join='mitre'):
    return P(pts, r, False, k, join)

def xform(parts, sx=1, sy=1, dx=0, dy=0, ox=0, oy=0, k=None):
    """Transform skeleton parts (used for composites, superiors, ®, ™ ...)."""
    out = []
    f = lambda p: (ox + (p[0] - ox) * sx + dx, oy + (p[1] - oy) * sy + dy)
    for p in parts:
        if isinstance(p, P):
            q = P([f(a) for a in p.pts], p.r if not isinstance(p.r, (int, float)) else p.r * min(abs(sx), abs(sy)),
                  p.closed, p.k if k is None else p.k * k, p.join)
            if isinstance(q.r, list): q.r = [v * min(abs(sx), abs(sy)) for v in q.r]
            out.append(q)
        elif isinstance(p, F): out.append(F([f(a) for a in p.pts], p.r * min(abs(sx), abs(sy))))
        else:
            x, y = f((p.x, p.y if p.y is not None else 0))
            out.append(Dot(x, y if p.y is not None else None, p.mode, p.k if k is None else p.k * k))
    return out

# ---------------------------------------------------------------- geometry helpers
def fillet(pts, r, closed):
    n = len(pts)
    rs = r if isinstance(r, (list, tuple)) else [r] * n
    out = []
    for i, p in enumerate(pts):
        if not closed and i in (0, n - 1):
            out.append(p); continue
        a, b = pts[i - 1], pts[(i + 1) % n]
        ri = rs[i]
        v1 = (a[0] - p[0], a[1] - p[1]); v2 = (b[0] - p[0], b[1] - p[1])
        l1, l2 = math.hypot(*v1), math.hypot(*v2)
        if ri <= 0 or l1 < 1e-6 or l2 < 1e-6:
            out.append(p); continue
        v1 = (v1[0] / l1, v1[1] / l1); v2 = (v2[0] / l2, v2[1] / l2)
        cosang = max(-1, min(1, v1[0] * v2[0] + v1[1] * v2[1]))
        th = math.acos(cosang)
        if th > math.pi - 1e-3 or th < 1e-3:
            out.append(p); continue
        t = ri / math.tan(th / 2)
        # neighbours that are rounded too may only use half of a shared segment
        lim1 = l1 * (0.5 if (closed or i - 1 > 0) and rs[i - 1] > 0 else 0.98)
        lim2 = l2 * (0.5 if (closed or i + 1 < n - 1) and rs[(i + 1) % n] > 0 else 0.98)
        t = min(t, lim1, lim2); ri = t * math.tan(th / 2)
        p1 = (p[0] + v1[0] * t, p[1] + v1[1] * t); p2 = (p[0] + v2[0] * t, p[1] + v2[1] * t)
        bis = (v1[0] + v2[0], v1[1] + v2[1]); bl = math.hypot(*bis)
        d = ri / math.sin(th / 2)
        c = (p[0] + bis[0] / bl * d, p[1] + bis[1] / bl * d)
        a1 = math.atan2(p1[1] - c[1], p1[0] - c[0]); a2 = math.atan2(p2[1] - c[1], p2[0] - c[0])
        da = (a2 - a1 + math.pi) % (2 * math.pi) - math.pi
        steps = max(4, int(abs(da) / (math.pi / 2) * 14))
        out += [(c[0] + ri * math.cos(a1 + da * j / steps), c[1] + ri * math.sin(a1 + da * j / steps))
                for j in range(steps + 1)]
    return out

def ymap_factory(mode, H):
    if mode == 'none':
        return lambda y: y
    if mode == 'cap':
        anchors = [(0, 0), (CT, H / 2), (CB, 700 - H / 2), (700, 700)]
    else:  # lowercase zones
        anchors = [(0, 0), (CT, H / 2), (XE, XE), (XT, XE + H / 2), (CB, 700 - H / 2),
                   (700, 700), (DB, DE - H / 2), (DE, DE)]
    def f(y):
        if y <= anchors[0][0]: return y
        if y >= anchors[-1][0]: return y
        for (a, A), (b, B) in zip(anchors, anchors[1:]):
            if a <= y <= b:
                return A + (y - a) * (B - A) / (b - a)
    return f

def stroke_geom(pts, closed, w, h, join):
    """Stroke a centre line with vertical-stroke width w and horizontal-stroke height h."""
    st = w / h
    js = {'mitre': 2, 'round': 1, 'bevel': 3}[join]
    if closed:
        poly = Polygon([(x, y * st) for x, y in pts])
        if not poly.is_valid: poly = poly.buffer(0)
        g = poly.buffer(w / 2, join_style=js, mitre_limit=3).difference(
            poly.buffer(-w / 2, join_style=js, mitre_limit=3))
    else:
        g = LineString([(x, y * st) for x, y in pts]).buffer(
            w / 2, cap_style=2, join_style=js, mitre_limit=2.2, quad_segs=10)
    return sc(g, 1, 1 / st, origin=(0, 0))

# ---------------------------------------------------------------- glyph spec
class Glyph:
    def __init__(s, parts, mode='cap', sides=(58, 58), clip=None, beta=0.8, tab=False, cx=None, hk=1.0):
        s.parts, s.mode, s.sides, s.clip, s.beta, s.tab, s.cx, s.hk = parts, mode, sides, clip, beta, tab, cx, hk

G = {}
def g(ch, *parts, **kw):
    G[ch] = Glyph(list(parts), **kw)
    return G[ch]

def render_parts(spec, T):
    """Return shapely geometry (top-down coords, unplaced) for a glyph at stem T."""
    # heavier weights thin the horizontals of multi-storey glyphs a little more
    H = T * contrast(T) * (1 - (1 - spec.hk) * min(max((T - REG) / 90, 0), 1))
    my = ymap_factory(spec.mode, H)
    xs = [x for p in spec.parts if not isinstance(p, Dot) for x, _ in p.pts] + \
         [p.x for p in spec.parts if isinstance(p, Dot)]
    if not xs: return Polygon()
    x0, x1 = min(xs), max(xs); span = x1 - x0
    sx = 1 + spec.beta * (T - REG) / span if span > 60 else 1
    mx = lambda x: x0 + (x - x0) * sx
    out = []
    for p in spec.parts:
        if isinstance(p, P):
            pts = [(mx(x), my(y)) for x, y in p.pts]
            pts = fillet(pts, p.r, p.closed)
            out.append(stroke_geom(pts, p.closed, T * p.k, H * p.k, p.join))
        elif isinstance(p, F):
            pts = fillet([(mx(x), my(y)) for x, y in p.pts], p.r, True)
            out.append(Polygon(pts).buffer(0))
        else:
            w, h = T * 1.04 * p.k, H * 1.08 * p.k
            if p.mode == 'base': cy = 700 - h / 2
            elif p.mode == 'top': cy = my(p.y) + h / 2
            elif p.mode == 'idot':
                gap = max(0.5 * H + 18, 40)
                top = max(4, XE - gap - h); cy = top + h / 2
            else: cy = my(p.y)
            cx = mx(p.x); rr = min(w, h) * 0.2
            out.append(box(cx - w / 2 + rr, cy - h / 2 + rr, cx + w / 2 - rr, cy + h / 2 - rr)
                       .buffer(rr, quad_segs=6))
    geom = unary_union(out)
    if spec.clip:
        geom = geom.intersection(box(-500, spec.clip[0], 2000, spec.clip[1]))
    return geom

def sb(v, T):
    return v * (1 - 0.20 * (T - REG) / REG)

# ================================================================== GLYPHS
l = 104                    # left stem centre (ink starts at 60 in Regular)
CLIPC = (0, 700)           # cap zone
CLIPX = (XE, 700)          # x-height zone
S, O, D, B = 58, 46, 12, 34   # side bearings: straight, round, diagonal, open bar

# ---------- Uppercase
g('A', L((84, 780), (238, CT), (322, CT), (476, 780)), L((150, 480), (410, 480), r=0), clip=CLIPC, sides=(D, D))
g('B', L((l, 0), (l, 700)), L((l, CT), (420, CT), (420, CM), (l, CM), r=[0, R, 48, 0]),
  L((l, CM), (450, CM), (450, CB), (l, CB), r=[0, 52, R, 0]), sides=(S, O), hk=0.86)
g('C', L((446, 196), (446, CT), (l, CT), (l, CB), (446, CB), (446, 504)), sides=(O, B))
g('D', L((l, 0), (l, 700)), L((l, CT), (456, CT), (456, CB), (l, CB), r=[0, 96, 96, 0]), sides=(S, O))
g('E', L((436, CT), (l, CT), (l, CB), (436, CB), r=0), L((l, CM), (400, CM), r=0), sides=(S, B), hk=0.88)
g('F', L((432, CT), (l, CT), (l, 700), r=0), L((l, CM), (396, CM), r=0), sides=(S, B))
g('G', L((456, 196), (456, CT), (l, CT), (l, CB), (456, CB), (456, 380), (290, 380), r=[0, R, R, R, R, 0, 0]), sides=(O, S))
g('H', L((l, 0), (l, 700)), L((456, 0), (456, 700)), L((l, CM), (456, CM)), sides=(S, S))
g('I', L((150, 0), (150, 700)), L((60, CT), (240, CT), r=0), L((60, CB), (240, CB), r=0), sides=(26, 26))
g('J', L((70, 470), (70, CB), (396, CB), (396, 0)), L((210, CT), (440, CT), r=0), sides=(B, S))
g('K', L((l, 0), (l, 700)), L((l, 430), (480, -40)), L((250, 290), (482, 740)), clip=CLIPC, sides=(S, D))
g('L', L((l, 0), (l, CB), (430, CB), r=0), sides=(S, 18))
g('M', L((l, 700), (l, CT), (340, 440), (576, CT), (576, 700), r=0), clip=CLIPC, sides=(S, S))
g('N', L((l, 700), (l, CT), (456, CB), (456, 0), r=0), clip=CLIPC, sides=(S, S))
g('O', rrect(l, CT, 456, CB), sides=(O, O))
g('P', L((l, 0), (l, 700)), L((l, CT), (440, CT), (440, 390), (l, 390), r=[0, R, R, 0]), sides=(S, O))
g('Q', rrect(l, CT, 456, CB), L((320, 520), (440, 810)), clip=(0, 800), sides=(O, O))
g('R', L((l, 0), (l, 700)), L((l, CT), (440, CT), (440, 380), (l, 380), r=[0, R, R, 0]),
  L((300, 380), (470, 760)), clip=CLIPC, sides=(S, D + 6))
g('S', L((446, 176), (446, CT), (l, CT), (l, CM), (446, CM), (446, CB), (l, CB), (l, 524),
         r=[0, R, R, 56, 56, R, R, 0]), sides=(O + 4, O + 4), hk=0.86)
g('T', L((40, CT), (480, CT), r=0), L((260, CT), (260, 700)), sides=(14, 14))
g('U', L((l, 0), (l, CB), (456, CB), (456, 0)), sides=(S, S))
g('V', L((62, -60), (236, CB), (324, CB), (498, -60)), clip=CLIPC, sides=(D, D))
g('W', L((52, -60), (168, CB), (236, CB), (330, 250), (424, CB), (492, CB), (608, -60)), clip=CLIPC, sides=(D, D), beta=1.0)
g('X', L((66, -40), (474, 740)), L((474, -40), (66, 740)), clip=CLIPC, sides=(D + 4, D + 4))
g('Y', L((56, -50), (270, 360), (484, -50), r=0), L((270, 340), (270, 700)), clip=CLIPC, sides=(D, D))
g('Z', L((66, CT), (468, CT), (100, CB), (480, CB), r=0), sides=(26, 26))

# ---------- Lowercase (x-height 190, stem centre 104, bowl right 406)
lr = 406
g('a', rrect(l, XT, lr, CB), L((lr, XE), (lr, 700)), mode='lc', sides=(O, S), hk=0.9)
g('b', L((l, 0), (l, 700)), L((l, XT), (lr, XT), (lr, CB), (l, CB), r=[0, R, R, 0]), mode='lc', sides=(S, O))
g('c', L((400, 330), (400, XT), (l, XT), (l, CB), (400, CB), (400, 566), r=[0, 56, 56, 56, 56, 0]), mode='lc', sides=(O, B))
g('d', L((lr, 0), (lr, 700)), L((lr, XT), (l, XT), (l, CB), (lr, CB), r=[0, R, R, 0]), mode='lc', sides=(O, S))
g('e', L((lr, 450), (lr, XT), (l, XT), (l, CB), (396, CB), r=[0, 56, 56, 56, 0]), L((l, 450), (lr, 450), r=0, k=0.9),
  mode='lc', sides=(O, O), hk=0.8)
g('f', L((160, 700), (160, CT), (346, CT), r=[0, 70, 0]), L((50, XT), (330, XT), r=0), mode='lc', sides=(20, 10))
g('g', rrect(l, XT, lr, CB), L((lr, XE), (lr, DB), (80, DB), r=[0, R, 0]), mode='lc', sides=(O, S))
g('h', L((l, 0), (l, 700)), L((l, XT), (lr, XT), (lr, 700), r=[0, R, 0]), mode='lc', sides=(S, S))
g('i', L((110, XE), (110, 700)), Dot(110, mode='idot'), mode='lc', sides=(S, S))
g('j', L((150, XE), (150, DB), (30, DB), r=[0, 54, 0]), Dot(150, mode='idot'), mode='lc', sides=(4, S))
g('k', L((l, 0), (l, 700)), L((l, 520), (432, 130)), L((230, 410), (430, 740)), clip=(0, 700), mode='lc', sides=(S, D))
g('l', L((108, 0), (108, CB), (200, CB), r=[0, 46, 0]), mode='lc', sides=(S, 18))
g('m', L((l, XE), (l, 700)), L((l, XT), (300, XT), (300, 700), r=[0, 52, 0]),
  L((300, XT), (496, XT), (496, 700), r=[0, 52, 0]), mode='lc', sides=(S, S), beta=1.25)
g('n', L((l, XE), (l, 700)), L((l, XT), (lr, XT), (lr, 700), r=[0, R, 0]), mode='lc', sides=(S, S))
g('o', rrect(l, XT, lr, CB), mode='lc', sides=(O, O))
g('p', L((l, XE), (l, DE)), L((l, XT), (lr, XT), (lr, CB), (l, CB), r=[0, R, R, 0]), mode='lc', sides=(S, O))
g('q', L((lr, XE), (lr, DE)), L((lr, XT), (l, XT), (l, CB), (lr, CB), r=[0, R, R, 0]), mode='lc', sides=(O, S))
g('r', L((l, XE), (l, 700)), L((l, XT), (316, XT), (316, 330), r=[0, 56, 0]), mode='lc', sides=(S, 16))
g('s', L((396, 318), (396, XT), (l, XT), (l, 445), (396, 445), (396, CB), (l, CB), (l, 572),
         r=[0, 50, 50, 44, 44, 50, 50, 0]), mode='lc', sides=(O, O), hk=0.78)
g('t', L((156, 40), (156, CB), (330, CB), r=[0, 60, 0]), L((50, XT), (330, XT), r=0), mode='lc', sides=(20, 14))
g('u', L((l, XE), (l, CB), (lr, CB), r=[0, R, 0]), L((lr, XE), (lr, 700)), mode='lc', sides=(S, S))
g('v', L((56, 120), (212, CB), (282, CB), (438, 120)), clip=CLIPX, mode='lc', sides=(D, D))
g('w', L((46, 120), (152, CB), (212, CB), (300, 340), (388, CB), (448, CB), (554, 120)), clip=CLIPX, mode='lc', sides=(D, D), beta=1.0)
g('x', L((60, 150), (436, 740)), L((436, 150), (60, 740)), clip=CLIPX, mode='lc', sides=(D + 2, D + 2))
g('y', L((56, 120), (262, 640)), L((440, 120), (176, 940)), clip=(XE, DE), mode='lc', sides=(D, D))
g('z', L((64, XT), (402, XT), (92, CB), (424, CB), r=0), mode='lc', sides=(26, 26))
g('ı', L((110, XE), (110, 700)), mode='lc', sides=(S, S))
g('ȷ', L((150, XE), (150, DB), (30, DB), r=[0, 54, 0]), mode='lc', sides=(4, S))

# ---------- Figures (tabular; ink 60..480 in Regular, centred in a shared advance)
dl, dr = 104, 436
def fig(ch, *parts, beta=0.6, hk=1.0):
    g(ch, *parts, tab=True, sides=(60, 60), beta=beta, clip=CLIPC, hk=hk)
fig('0', rrect(dl, CT, dr, CB, 58))
fig('1', L((278, 0), (278, CB)), L((150, 190), (272, 20), r=0), L((140, CB), (420, CB), r=0), beta=0.0)
fig('2', L((dl, 176), (dl, CT), (dr, CT), (dr, 286), (dl, 600), (dl, CB), (480, CB), r=[0, 58, 58, 30, 30, 0, 0]))
fig('3', L((60, CT), (dr, CT), (dr, CB), (60, CB), r=[0, 58, 58, 0]), L((190, CM), (dr, CM), r=0), hk=0.84)
fig('4', L((dl, 0), (dl, 470), (480, 470), r=[0, 0, 0]), L((364, 230), (364, 700)))
fig('5', L((480, CT), (dl, CT), (dl, 320), (dr, 320), (dr, CB), (60, CB), r=[0, 0, 0, 58, 58, 0]), hk=0.88)
fig('6', L((480, CT), (dl, CT), (dl, CB), (dr, CB), (dr, 320), (dl, 320), r=[0, 58, 58, 58, 58, 0]), hk=0.88)
fig('7', L((60, CT), (dr, CT), (dr, 150), (232, 760), r=[0, 30, 0, 0]))
fig('8', rrect(dl + 14, CT, dr - 14, CM, 52), rrect(dl, CM, dr, CB, 58), hk=0.84)
fig('9', L((60, CB), (dr, CB), (dr, CT), (dl, CT), (dl, 380), (dr, 380), r=[0, 58, 58, 58, 58, 0]), hk=0.88)

# ---------- Punctuation
g('.', Dot(124, mode='base'), sides=(48, 48))
g(',', Dot(124, mode='base'), L((150, 690), (104, 800), k=0.8), sides=(48, 48))
g(':', Dot(124, 212), Dot(124, 488), sides=(48, 48))
g(';', Dot(124, 212), Dot(124, mode='base'), L((150, 690), (104, 800), k=0.8), sides=(48, 48))
g('!', L((124, 0), (124, 480)), Dot(124, mode='base'), sides=(52, 52))
g('?', L((86, 170), (86, CT), (404, CT), (404, 300), (250, 300), (250, 480), r=[0, 58, 58, 40, 40, 0]),
  Dot(250, mode='base'), sides=(40, 40))
g('¡', Dot(124, XE, mode='top'), L((124, 410), (124, DE)), mode='none', sides=(52, 52))
g('¿', *xform(G['?'].parts[:1], sx=-1, sy=-1, ox=245, oy=445), Dot(240, XE, mode='top'), mode='none', sides=(40, 40))
g('-', L((60, CM), (312, CM), r=0), sides=(50, 50))
g('­', *G['-'].parts, sides=(50, 50))
g('–', L((40, CM), (500, CM), r=0), sides=(30, 30))
g('—', L((40, CM), (810, CM), r=0), sides=(30, 30))
g('+', L((30, CM), (342, CM), r=0), L((186, 192), (186, 508)), sides=(26, 26), beta=0.3)
g('"', L((96, 0), (96, 200)), L((248, 0), (248, 200)), sides=(52, 52))
g("'", L((96, 0), (96, 200)), sides=(52, 52))
g('`', L((80, 20), (200, 120), k=0.72), mode='none', sides=(40, 40))
g('^', L((70, 270), (240, 50), (410, 270), k=0.85), mode='none', sides=(30, 30))
g('~', L((60, 440), (60, 330), (420, 400), (420, 290), r=[0, 40, 40, 0], k=0.85), mode='none', sides=(36, 36))
g('_', L((30, 758), (450, 758), r=0), mode='none', sides=(10, 10))
g('=', L((60, 260), (420, 260), r=0), L((60, 440), (420, 440), r=0), mode='none', sides=(40, 40))
g('/', L((50, 780), (390, -80), k=0.9), clip=(-40, 740), sides=(D, D))
g('\\', L((50, -80), (390, 780), k=0.9), clip=(-40, 740), sides=(D, D))
g('|', L((110, -40), (110, 760)), mode='none', sides=(60, 60))
g('¦', L((110, -40), (110, 290)), L((110, 430), (110, 760)), mode='none', sides=(60, 60))
g('(', L((236, -40), (114, -40), (114, 740), (236, 740), r=96, k=0.88), mode='none', sides=(56, 10))
g(')', *xform(G['('].parts, sx=-1, ox=175), mode='none', sides=(10, 56))
g('[', L((236, -40), (110, -40), (110, 740), (236, 740), r=0, k=0.88), mode='none', sides=(60, 12))
g(']', *xform(G['['].parts, sx=-1, ox=173), mode='none', sides=(12, 60))
g('{', L((270, -40), (180, -40), (180, 350), (80, 350), r=[0, 46, 30, 0], k=0.85),
  L((80, 350), (180, 350), (180, 740), (270, 740), r=[0, 30, 46, 0], k=0.85), mode='none', sides=(30, 12))
g('}', *xform(G['{'].parts, sx=-1, ox=175), mode='none', sides=(12, 30))
g('<', L((410, 130), (90, 350), (410, 570), k=0.88), mode='none', sides=(40, 40))
g('>', *xform(G['<'].parts, sx=-1, ox=250), mode='none', sides=(40, 40))
g('*', *[L((225, 200), (225 + dx, 200 + dy), k=0.8, r=0) for dx, dy in
         [(0, -170), (162, -53), (100, 138), (-100, 138), (-162, -53)]], mode='none', sides=(30, 30))
g('#', L((220, 20), (150, 680), k=0.8), L((440, 20), (370, 680), k=0.8),
  L((60, 245), (520, 245), r=0, k=0.8), L((40, 455), (500, 455), r=0, k=0.8), mode='none', sides=(24, 24))
g('$', *G['S'].parts, L((275, -90), (275, 20)), L((275, 680), (275, 790)), sides=(O + 4, O + 4))
g('%', rrect(80, 40, 300, 280, 50, k=0.75), rrect(420, 420, 640, 660, 50, k=0.75),
  L((150, 740), (570, -40), k=0.8), clip=(-10, 710), mode='none', sides=(20, 20))
g('‰', *G['%'].parts, rrect(700, 420, 920, 660, 50, k=0.75), clip=(-10, 710), mode='none', sides=(20, 20))
g('&', rrect(150, CT, 380, 320, 52), L((440, 460), (440, CB), (l, CB), (l, 420), (230, 320), r=[0, R, R, 30, 0]),
  L((280, 300), (520, 760)), clip=CLIPC, sides=(O, D), hk=0.88)
g('@', L((500, 200), (500, 540), (680, 540), (680, 30), (70, 30), (70, 670), (600, 670),
         r=[0, 0, 60, 120, 120, 120, 0], k=0.74),
  rrect(240, 200, 500, 540, 64, k=0.74), mode='none', sides=(36, 36), beta=1.1)
g('·', Dot(124, CM), sides=(48, 48))
g('•', Dot(150, CM, k=1.9), sides=(46, 46))
g('…', Dot(110, mode='base'), Dot(290, mode='base'), Dot(470, mode='base'), sides=(48, 48))
g('’', L((156, 0), (106, 190), k=0.9), clip=(0, 300), mode='none', sides=(50, 50))
g('‘', *xform(G['’'].parts, sx=-1, sy=-1, ox=131, oy=95), clip=(0, 300), mode='none', sides=(50, 50))
g('“', *G['‘'].parts, *xform(G['‘'].parts, dx=140), clip=(0, 300), mode='none', sides=(50, 50))
g('”', *G['’'].parts, *xform(G['’'].parts, dx=140), clip=(0, 300), mode='none', sides=(50, 50))
g('‚', *xform(G['’'].parts, dy=610), clip=(610, 900), mode='none', sides=(50, 50))
g('„', *xform(G['”'].parts, dy=610), clip=(610, 900), mode='none', sides=(50, 50))
chev = lambda x: L((x + 150, 210), (x, 350), (x + 150, 490), k=0.85)
g('‹', chev(80), mode='none', sides=(36, 36))
g('›', *xform([chev(80)], sx=-1, ox=155), mode='none', sides=(36, 36))
g('«', chev(80), chev(280), mode='none', sides=(36, 36))
g('»', *xform([chev(80), chev(280)], sx=-1, ox=255), mode='none', sides=(36, 36))
g('†', L((240, 0), (240, 700)), L((60, 210), (420, 210), r=0), mode='none', sides=(40, 40))
g('‡', *G['†'].parts, L((60, 490), (420, 490), r=0), mode='none', sides=(40, 40))
g('′', L((150, 0), (110, 210), k=0.9), clip=(0, 300), mode='none', sides=(50, 50))
g('″', *G['′'].parts, *xform(G['′'].parts, dx=130), clip=(0, 300), mode='none', sides=(50, 50))

# ---------- Maths, currency and signs
g('±', L((240, 110), (240, 470)), L((60, 290), (420, 290), r=0), L((60, 620), (420, 620), r=0), mode='none', sides=(40, 40))
g('×', L((100, 200), (380, 500), k=0.88), L((380, 200), (100, 500), k=0.88), mode='none', sides=(40, 40))
g('÷', L((60, CM), (420, CM), r=0), Dot(240, 180, k=0.9), Dot(240, 520, k=0.9), mode='none', sides=(40, 40))
g('−', L((60, CM), (420, CM), r=0), mode='none', sides=(40, 40))
g('¬', L((60, 300), (420, 300), (420, 520), r=0), mode='none', sides=(40, 40))
g('°', rrect(80, 30, 270, 220, 52, k=0.7), mode='none', sides=(40, 40))
g('€', L((520, 196), (520, CT), (180, CT), (180, CB), (520, CB), (520, 504)),
  L((50, 280), (400, 280), r=0, k=0.82), L((50, 430), (370, 430), r=0, k=0.82), sides=(20, B))
g('£', L((450, 176), (450, CT), (190, CT), (190, CB), r=[0, R, R, 0]), L((70, CB), (480, CB), r=0),
  L((70, 370), (380, 370), r=0, k=0.86), sides=(30, 26))
g('¥', *G['Y'].parts, L((100, 420), (440, 420), r=0, k=0.8), L((100, 560), (440, 560), r=0, k=0.8),
  clip=CLIPC, sides=(D, D))
g('¢', *G['c'].parts, L((240, 100), (240, 790), k=0.7), mode='lc', sides=(O, B))
g('¤', rrect(140, 200, 400, 460, 70, k=0.75), *[L(a, b, k=0.7) for a, b in
   [((160, 220), (70, 130)), ((380, 220), (470, 130)), ((160, 440), (70, 530)), ((380, 440), (470, 530))]],
  mode='none', sides=(30, 30))
g('§', L((420, 110), (420, 30), (110, 30), (110, 240), r=[0, 54, 54, 0], k=0.85),
  rrect(110, 240, 420, 460, 54, k=0.85),
  L((420, 460), (420, 670), (110, 670), (110, 590), r=[0, 54, 54, 0], k=0.85), mode='none', sides=(46, 46))
g('¶', L((330, 0), (330, 700)), L((470, 0), (470, 700)), L((330, CT), (470, CT), r=0),
  F([(60, 0), (330, 0), (330, 400), (60, 400)], 120), sides=(40, S))
g('µ', L((l, XE), (l, DE)), *G['u'].parts[1:], L((l, XE), (l, CB), (lr, CB), r=[0, R, 0]), mode='lc', sides=(S, S))
g('←', L((80, CM), (600, CM), r=0), L((250, 150), (80, CM), (250, 550), k=0.88), mode='none', sides=(40, 40))
g('→', *xform(G['←'].parts, sx=-1, ox=340), mode='none', sides=(40, 40))
g('↑', L((330, 70), (330, 660)), L((140, 250), (330, 70), (520, 250), k=0.88), mode='none', sides=(40, 40))
g('↓', *xform(G['↑'].parts, sy=-1, oy=365), mode='none', sides=(40, 40))
g('✓', L((70, 380), (230, 570), (530, 120)), mode='none', sides=(36, 36))
g('ƒ', L((40, DB), (170, DB), (170, CT), (330, CT), r=[0, 54, 54, 0]), L((60, XT), (330, XT), r=0),
  mode='lc', sides=(10, 10))
g('ª', *xform(G['a'].parts, sx=.58, sy=.58, ox=l, oy=XE, dy=-190, k=0.78),
  L((70, 520), (330, 520), r=0, k=0.7), mode='none', sides=(40, 40))
g('º', *xform(G['o'].parts, sx=.58, sy=.58, ox=l, oy=XE, dy=-190, k=0.78),
  L((70, 520), (330, 520), r=0, k=0.7), mode='none', sides=(40, 40))
encl = rrect(70, 10, 750, 690, 240, k=0.6)
def small(ch, s=.58):
    sp = G[ch]
    pts = [p for q in sp.parts if isinstance(q, P) for p in q.pts]
    cx = (min(x for x, _ in pts) + max(x for x, _ in pts)) / 2
    return xform(sp.parts, sx=s, sy=s, ox=cx, oy=350, dx=410 - cx, k=0.72)
g('©', encl, *small('C'), mode='none', sides=(30, 30))
g('®', encl, *small('R'), clip=(-50, 750), mode='none', sides=(30, 30))
g('™', *xform(G['T'].parts, sx=.46, sy=.46, ox=0, oy=0, k=0.6),
  *xform(G['M'].parts, sx=.42, sy=.46, ox=0, oy=0, dx=250, k=0.6), clip=(0, 330), mode='none', sides=(24, 24))

# ---------- Additional Latin letters
g('Æ', L((40, 780), (330, CT), (680, CT), r=0), L((340, CT), (340, CB), (680, CB), r=0),
  L((340, CM), (640, CM), r=0), L((140, 480), (340, 480), r=0), clip=CLIPC, sides=(D, B))
g('Œ', L((430, CT), (l, CT), (l, CB), (430, CB), r=[0, R, R, 0]), L((430, 0), (430, 700)),
  L((430, CT), (760, CT), r=0), L((430, CB), (760, CB), r=0), L((430, CM), (720, CM), r=0), sides=(O, B))
g('æ', rrect(l, XT, 380, CB), L((380, XE), (380, 700)),
  *xform(G['e'].parts, dx=276), mode='lc', sides=(O, O))
g('œ', rrect(l, XT, 380, CB), *xform(G['e'].parts, dx=276), mode='lc', sides=(O, O))
g('Ø', *G['O'].parts, L((60, 760), (500, -60), k=0.82), clip=(-30, 730), sides=(O, O))
g('ø', *G['o'].parts, L((50, 750), (460, 150), k=0.82), clip=(150, 740), mode='lc', sides=(O, O))
g('Ð', *G['D'].parts, L((20, CM), (270, CM), r=0, k=0.86), sides=(16, O))
g('Đ', *G['Ð'].parts, sides=(16, O))
g('ð', rrect(l, XT, lr, CB), L((lr, 500), (lr, CT), (190, CT), r=[0, R, 0]),
  L((210, 120), (480, 120), r=0, k=0.72), mode='lc', sides=(O, O))
g('đ', *G['d'].parts, L((240, 110), (500, 110), r=0, k=0.8), mode='lc', sides=(O, 14))
g('Þ', L((l, 0), (l, 700)), L((l, 160), (440, 160), (440, 520), (l, 520), r=[0, R, R, 0]), sides=(S, O))
g('þ', L((l, 0), (l, DE)), L((l, XT), (lr, XT), (lr, CB), (l, CB), r=[0, R, R, 0]), mode='lc', sides=(S, O))
g('ß', L((l, 700), (l, CT), (390, CT), (390, 300), (240, 300), r=[0, R, R, 36, 0]),
  L((240, 300), (430, 300), (430, CB), (220, CB), r=[0, 54, R, 0]), sides=(S, O))
g('ẞ', L((l, 700), (l, CT), (460, CT), (280, 330), r=[0, R, 0, 0]),
  L((280, 330), (466, 330), (466, CB), (250, CB), r=[0, R, R, 0]), sides=(S, O))
g('Ł', *G['L'].parts, L((20, 440), (250, 270), k=0.8), sides=(16, 18))
g('ł', *G['l'].parts, L((20, 430), (210, 280), k=0.8), mode='lc', sides=(16, 18))
g('Ħ', *G['H'].parts, L((20, 160), (540, 160), r=0, k=0.8), sides=(16, 16))
g('ħ', *G['h'].parts, L((20, 110), (290, 110), r=0, k=0.8), mode='lc', sides=(16, S))
g('ĸ', L((l, XE), (l, 700)), L((l, 540), (430, 140)), L((220, 440), (430, 740)), clip=CLIPX, mode='lc', sides=(S, D))
g('Ŋ', *G['N'].parts, L((456, 600), (456, DB), (300, DB), r=[0, 54, 0]), clip=(0, DE), sides=(S, S))
g('ŋ', *G['n'].parts, L((lr, 600), (lr, DB), (250, DB), r=[0, 54, 0]), mode='lc', sides=(S, S))
g('Ŧ', *G['T'].parts, L((120, 340), (400, 340), r=0, k=0.8), sides=(14, 14))
g('ŧ', *G['t'].parts, L((60, 420), (300, 420), r=0, k=0.8), mode='lc', sides=(20, 14))
g('ſ', L((160, 700), (160, CT), (346, CT), r=[0, 70, 0]), mode='lc', sides=(20, 10))
g('Ĳ', *G['I'].parts, *xform(G['J'].parts, dx=270), sides=(26, S))
g('ĳ', *G['i'].parts, *xform(G['j'].parts, dx=160), mode='lc', sides=(S, S))
g('ŉ', *G['’'].parts, *xform(G['n'].parts, dx=200), mode='lc', sides=(30, S))
g('Ŀ', *G['L'].parts, Dot(320, CM), sides=(S, 18))
g('ŀ', *G['l'].parts, Dot(290, CM), mode='lc', sides=(S, 18))

# ---------- Spacing glyphs
SPACES = {' ': 0.5, ' ': 0.5, ' ': 'en', ' ': 'em', ' ': 0.3, ' ': 0.3, ' ': 'fig'}

# ================================================================== MARKS
def mark_parts(m):
    k = 0.72
    if m == '̀': return [L((-70, -100), (40, -10), k=k)]
    if m == '́': return [L((-40, -10), (70, -100), k=k)]
    if m == '̂': return [L((-96, -10), (0, -96), (96, -10), k=k)]
    if m == '̌': return [L((-96, -96), (0, -10), (96, -96), k=k)]
    if m == '̃': return [L((-108, -14), (-108, -64), (108, -40), (108, -90), r=[0, 18, 18, 0], k=0.62)]
    if m == '̄': return [L((-110, -40), (110, -40), r=0, k=0.7)]
    if m == '̆': return [L((-90, -100), (-90, -30), (90, -30), (90, -100), r=40, k=0.66)]
    if m == '̇': return [Dot(0, -50, k=0.86)]
    if m == '̈': return [Dot(-70, -50, k=0.86), Dot(70, -50, k=0.86)]
    if m == '̊': return [rrect(-62, -130, 62, -10, 36, k=0.6)]
    if m == '̋': return [L((-100, -10), (-20, -100), k=0.66), L((30, -10), (110, -100), k=0.66)]
    if m == '̧': return [L((10, -10), (10, 80), (-70, 80), r=[0, 26, 0], k=0.66)]
    if m == '̨': return [L((0, -10), (-60, 60), (-60, 130), (40, 130), r=[0, 30, 30, 0], k=0.7)]
    return None
BELOW = ('̧', '̨')

# ================================================================== RENDER
def round_shape(geom):
    return geom.simplify(0.35, preserve_topology=True)

def to_ttglyph(shape):
    pen = TTGlyphPen(None)
    if shape.is_empty: return pen.glyph()
    polys = [shape] if shape.geom_type == 'Polygon' else [p for p in getattr(shape, 'geoms', []) if p.geom_type == 'Polygon']
    for p in polys:
        if p.area < 12: continue
        p = orient(p, sign=1)
        for ring in [p.exterior, *p.interiors]:
            pts = []
            for x, y in list(ring.coords)[:-1]:
                pt = (round(x), round(700 - y))
                if not pts or pt != pts[-1]: pts.append(pt)
            if len(pts) > 2 and pts[0] == pts[-1]: pts.pop()
            if len(set(pts)) > 2:
                pen.moveTo(pts[0]); [pen.lineTo(q) for q in pts[1:]]; pen.closePath()
    return pen.glyph()

def place(geom, lsb):
    x0 = geom.bounds[0]
    return tr(geom, xoff=lsb - x0)

def build_weight(T):
    """Return {char: (geometry, advance)} for stem T."""
    out = {}
    # figures share one advance
    fig_ink = render_parts(G['0'], T).bounds
    fig_adv = round((fig_ink[2] - fig_ink[0]) + 2 * sb(60, T))
    for ch, spec in G.items():
        geo = render_parts(spec, T)
        if geo.is_empty:
            out[ch] = (geo, 300); continue
        x0, _, x1, _ = geo.bounds
        if spec.tab:
            adv = fig_adv
            geo = tr(geo, xoff=(adv - (x1 - x0)) / 2 - x0)
        else:
            lsb, rsb = sb(spec.sides[0], T), sb(spec.sides[1], T)
            geo = place(geo, lsb); adv = round(lsb + (x1 - x0) + rsb)
        out[ch] = (geo, adv)
    # colon / semicolon / period share a width for timecode
    pw = max(out[c][1] for c in ':;.')
    for c in ':;.':
        geo, adv = out[c]; out[c] = (tr(geo, xoff=(pw - adv) / 2), pw)
    # composed accented letters (Latin-1 + Latin Extended-A)
    for cp in range(0xC0, 0x180):
        c = chr(cp)
        if c in out: continue
        n = ud.normalize('NFD', c)
        if len(n) != 2 or n[1] not in '̧̨̀́̂̃̄̆̇̈̊̋̌':
            continue
        base, m = n
        bkey = {'i': 'ı', 'j': 'ȷ'}.get(base, base) if m not in BELOW else base
        if bkey not in out: continue
        bgeo, adv = out[bkey]
        bx0, by0, bx1, by1 = bgeo.bounds
        Hh = T * contrast(T)
        if m == '̌' and base in 'dltL':
            # vertical caron on ascenders: compact apostrophe placed after the stem
            a = render_parts(Glyph([L((0, 0), (-30, 170), k=0.82)], mode='none', clip=(0, 400)), T)
            ax = bx1 + sb(26, T) - a.bounds[0] if base != 'L' else (bx0 + bx1) / 2 + 40 - a.bounds[0]
            if base == 't': ax = bx1 - 20 - a.bounds[0]
            a = tr(a, xoff=ax, yoff=(0 if base in 'dlL' else 40) - a.bounds[1])
            adv = max(adv, round(a.bounds[2] + sb(30, T)))
            out[c] = (unary_union([bgeo, a]), adv); continue
        a = render_parts(Glyph(mark_parts(m), mode='none'), T)
        ax0, ay0, ax1, ay1 = a.bounds
        cx = (bx0 + bx1) / 2
        if bkey in ('a', 'd', 'g', 'q'): cx = bx0 + (bx1 - bx0 - T * 0.5) / 2
        if bkey in ('b', 'h', 'p', 'n', 'r', 'k', 'u') and bkey != 'u': cx = bx0 + (bx1 - bx0) / 2 + (T * 0.15 if bkey in 'bhp' else 0)
        if m in BELOW:
            if m == '̨':
                xpos = bx1 - T * 0.5 if base not in 'eE' else bx1 - T * 1.3
                a = tr(a, xoff=xpos - (ax0 + ax1) / 2, yoff=700 - Hh * 0.3 - ay0)
            else:
                a = tr(a, xoff=cx - (ax0 + ax1) / 2, yoff=704 - ay0)
        else:
            gap = 34 + 0.12 * T if base.isupper() else 46 + 0.15 * T
            a = tr(a, xoff=cx - (ax0 + ax1) / 2, yoff=(by0 - gap) - ay1)
            if a.bounds[1] < -232:   # keep tall marks (ring) inside the shared ascent
                a = tr(a, yoff=-232 - a.bounds[1])
        geo = unary_union([bgeo, a])
        if geo.bounds[0] < 0:  # e.g. wide marks over narrow bases
            d = -geo.bounds[0] + 10; geo = tr(geo, xoff=d); adv += round(2 * d)
            geo = tr(geo, xoff=0)
        adv = max(adv, round(geo.bounds[2] + 10))
        out[c] = (geo, adv)
    # spacing accents
    for c, m in [('¨', '̈'), ('¯', '̄'), ('´', '́'), ('¸', '̧'), ('˘', '̆'),
                 ('˙', '̇'), ('˚', '̊'), ('˛', '̨'), ('˜', '̃'), ('˝', '̋'), ('ˇ', '̌')]:
        a = render_parts(Glyph(mark_parts(m), mode='none'), T)
        ax0, ay0, ax1, ay1 = a.bounds
        y = (704 - ay0) if m in BELOW else (XE - 50 - ay1)
        lsb = sb(40, T)
        out[c] = (tr(a, xoff=lsb - ax0, yoff=y), round(ax1 - ax0 + 2 * lsb))
    # superiors, inferiors and vulgar fractions, drawn with a heavier stroke than plain scaling
    Ts = min(T * 1.22, 200)
    figs = {d: render_parts(G[d], Ts) for d in '0123456789'}
    fx0 = figs['0'].bounds[0]; fw = figs['0'].bounds[2] - fx0
    def sfig(d, s, x, y):
        geo = figs[d]; gx0, _, gx1, _ = geo.bounds
        geo = tr(geo, xoff=(fw - (gx1 - gx0)) / 2 - gx0)   # centre in tabular cell
        return tr(sc(geo, s, s, origin=(0, 0)), xoff=x, yoff=y)
    s = 0.56; cell = fw * s
    sup_adv = round(cell + 2 * sb(34, T))
    for c, d in [('¹', '1'), ('²', '2'), ('³', '3'), ('⁰', '0'), ('⁴', '4'), ('⁵', '5'), ('⁶', '6'), ('⁷', '7'), ('⁸', '8'), ('⁹', '9')]:
        out[c] = (sfig(d, s, sb(34, T), 0), sup_adv)
    for i in range(10):
        out[chr(0x2080 + i)] = (sfig(str(i), s, sb(34, T), 700 - 700 * s + 150), sup_adv)
    for c, nu, de in [('¼', '1', '4'), ('½', '1', '2'), ('¾', '3', '4'), ('⅓', '1', '3'), ('⅔', '2', '3'),
                      ('⅛', '1', '8'), ('⅜', '3', '8'), ('⅝', '5', '8'), ('⅞', '7', '8')]:
        x0 = sb(30, T); gapx = 0.24 * cell + 30
        num = sfig(nu, s, x0, 0); den = sfig(de, s, x0 + cell + gapx, 700 - 700 * s)
        slash = render_parts(Glyph([L((0, 760), (230, -60), k=0.62)], mode='none', clip=(-10, 710)), T)
        sx0, _, sx1, _ = slash.bounds
        slash = tr(slash, xoff=x0 + cell + gapx / 2 - (sx0 + sx1) / 2)
        out[c] = (unary_union([num, den, slash]), round(x0 * 2 + 2 * cell + gapx))
    # spaces
    for c, v in SPACES.items():
        w = {'en': 500, 'em': 1000, 'fig': fig_adv}.get(v) if isinstance(v, str) else round(fig_adv * v)
        out[c] = (Polygon(), w)
    return out

# ================================================================== KERNING
KERN = """
@ROUND_L = [O Q C G D U];
@DIAG = [V W Y];
@lc_round = [a c d e g o q s];
@lc_any = [a c d e g m n o p q r s u v w x y z];
@punct = [comma period quotesinglbase quotedblbase ellipsis];
"""
PAIRS = [('A', 'V', -60), ('A', 'W', -42), ('A', 'Y', -60), ('A', 'T', -50), ('A', '@ROUND_L', -16),
         ('V', 'A', -60), ('W', 'A', -42), ('Y', 'A', -60), ('T', 'A', -50), ('@ROUND_L', 'A', -16),
         ('L', 'T', -70), ('L', 'V', -60), ('L', 'W', -46), ('L', 'Y', -70), ('L', 'quoteright', -80),
         ('T', '@lc_any', -64), ('V', '@lc_round', -46), ('W', '@lc_round', -34), ('Y', '@lc_round', -60),
         ('F', 'A', -36), ('P', 'A', -40), ('F', '@punct', -80), ('P', '@punct', -90), ('T', '@punct', -70),
         ('@DIAG', '@punct', -70), ('r', '@punct', -50), ('v', '@punct', -40), ('w', '@punct', -30),
         ('y', '@punct', -44), ('T', 'colon', -30), ('L', 'O', -20), ('K', 'O', -24), ('X', 'O', -18),
         ('f', 'f', -14), ('r', 'a', -12), ('quoteleft', 'A', -50), ('quotedblleft', 'A', -50),
         ('A', 'quoteright', -50), ('A', 'quotedblright', -50), ('one', 'one', 0)]
def kern_fea(scale):
    rules = [f'  pos {a} {b} {round(v * scale)};' for a, b, v in PAIRS if v]
    return KERN + 'feature kern {\n' + '\n'.join(rules) + '\n} kern;\n'

# ================================================================== FONT BUILD
def gname(c):
    return UV2AGL.get(ord(c), f'uni{ord(c):04X}') if ord(c) != 0x237 else 'dotlessj'

def build_font(weight, style, T, dest):
    data = build_weight(T)
    order = ['.notdef']; cmap = {}; glyphs = {}; adv = {}
    notdef = Polygon([(60, 0), (480, 0), (480, 700), (60, 700)]).difference(
        Polygon([(60 + T * .6, T * .55), (480 - T * .6, T * .55), (480 - T * .6, 700 - T * .55), (60 + T * .6, 700 - T * .55)]))
    glyphs['.notdef'] = to_ttglyph(notdef); adv['.notdef'] = 540
    for c, (geo, a) in data.items():
        n = gname(c)
        if n in glyphs: n = f'uni{ord(c):04X}'
        order.append(n); glyphs[n] = to_ttglyph(round_shape(geo) if not geo.is_empty else geo); adv[n] = a
        if c not in ('ȷ',): cmap[ord(c)] = n
    fb = FontBuilder(1000, isTTF=True)
    fb.setupGlyphOrder(order); fb.setupCharacterMap(cmap); fb.setupGlyf(glyphs)
    for gl in glyphs.values(): gl.recalcBounds(fb.font['glyf'])
    fb.setupHorizontalMetrics({n: (adv[n], getattr(glyphs[n], 'xMin', 0)) for n in order})
    asc, desc = 940, -250
    fb.setupHorizontalHeader(ascent=asc, descent=desc, lineGap=0)
    legacy_family = 'Xhape Display' if weight in (400, 700) else f'Xhape Display {style}'
    fb.setupNameTable({'familyName': legacy_family, 'styleName': 'Bold' if weight == 700 else 'Regular',
                       'typographicFamily': 'Xhape Display', 'typographicSubfamily': style,
                       'uniqueFontIdentifier': f'XhapeDisplay-{style}-{VERSION}',
                       'fullName': f'Xhape Display {style}', 'psName': f'XhapeDisplay-{style}',
                       'version': f'Version {VERSION}'})
    fb.setupOS2(version=4, sTypoAscender=asc, sTypoDescender=desc, sTypoLineGap=0,
                usWinAscent=asc, usWinDescent=-desc, sCapHeight=700, sxHeight=510,
                usWeightClass=weight, fsSelection=0x80 | (0x20 if weight == 700 else 0x40), fsType=0,
                achVendID='XHPE')
    fb.font['head'].macStyle = 1 if weight == 700 else 0
    fb.setupPost(keepGlyphNames=True); fb.setupMaxp()
    addOpenTypeFeaturesFromString(fb.font, kern_fea(1 - 0.15 * (T - REG) / REG))
    fb.save(str(dest))
    # ---- checks
    with TTFont(dest) as f:
        cm = f.getBestCmap()
        assert all(cp in cm for cp in range(32, 127)), 'ASCII incomplete'
        assert all(cp in cm for cp in range(160, 384)), 'Latin-1 / Ext-A incomplete'
        hm = f['hmtx']
        assert len({hm[cm[ord(c)]][0] for c in '0123456789'}) == 1, 'figures must be tabular'
        assert hm[cm[ord(':')]][0] == hm[cm[ord(';')]][0]
        for n in f.getGlyphOrder():
            gl = f['glyf'][n]
            if gl.numberOfContours:
                assert 0 <= gl.xMin and gl.xMax <= hm[n][0], (style, n, gl.xMin, gl.xMax, hm[n][0])
                assert desc <= gl.yMin and gl.yMax <= asc, (style, n, gl.yMin, gl.yMax)
        for c in '0123456789HOxo':
            gl = f['glyf'][cm[ord(c)]]
            top = 700 if c in '0123456789HO' else 700
            assert gl.yMin == 0 and gl.yMax == (700 if c in '0123456789HO' else 510), (style, c, gl.yMin, gl.yMax)
    return len(cmap)

def build_family(output_dir):
    output_dir = Path(output_dir); output_dir.mkdir(parents=True, exist_ok=True)
    for weight, (style, T) in WEIGHTS.items():
        n = build_font(weight, style, T, output_dir / f'XhapeDisplay-{style}.ttf')
        print(f'{weight} {style:<10} stem {T:>3}: {n} characters')

if __name__ == '__main__':
    build_family(sys.argv[1] if len(sys.argv) > 1 else Path(__file__).parent)
