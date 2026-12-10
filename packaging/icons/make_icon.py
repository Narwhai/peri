"""Render Peri's icon: a raw (uncut) peridot stone shaped like a play triangle, and a pebble as the dot.

Usage: python3 make_icon.py OUT.png [--bg dark|light|none] [--size N]
  --bg     the rounded-square background: dark (charcoal), light (white), or none (default)
  --size   output size in pixels (default 1024)

Needs numpy, scipy and Pillow. Each stone is a height field: the lower envelope of tilted fracture
planes over a domed body, with a noise-warped, lumpy outline. It is lit from the top left (diffuse,
a Fresnel sky reflection, specular broken up by surface texture, occlusion in creases), so the
shading comes from the shape. Fixed seeds: every run writes the same image.
"""
import math
import sys

import numpy as np
from PIL import Image
from scipy import ndimage

SS = 2  # supersampling


def smooth_noise(shape, scale, rng, octaves=3):
    h, w = shape
    out = np.zeros(shape)
    amp, tot = 1.0, 0.0
    for o in range(octaves):
        s = max(2, int(scale / 2 ** o))
        g = rng.standard_normal((h // s + 3, w // s + 3))
        z = ndimage.zoom(g, s, order=3)[:h, :w]
        out += amp * z
        tot += amp
        amp *= 0.5
    return out / tot


def rounded_triangle_sdf(X, Y, pts, radius):
    """Signed distance (negative inside) to a convex polygon shrunk by radius, minus radius."""
    d = np.full(X.shape, -1e9)
    n = len(pts)
    area = sum(pts[i - 1][0] * pts[i][1] - pts[i][0] * pts[i - 1][1] for i in range(n))
    sgn = 1 if area > 0 else -1
    # polygon sdf (exact for convex)
    inside_d = np.full(X.shape, -1e9)
    for i in range(n):
        ax, ay = pts[i - 1]
        bx, by = pts[i]
        ex, ey = bx - ax, by - ay
        L = math.hypot(ex, ey)
        nx, ny = sgn * ey / L, -sgn * ex / L  # outward normal
        inside_d = np.maximum(inside_d, (X - ax) * nx + (Y - ay) * ny)
    # exact outside distance via segments
    seg = np.full(X.shape, 1e9)
    for i in range(n):
        ax, ay = pts[i - 1]
        bx, by = pts[i]
        ex, ey = bx - ax, by - ay
        t = np.clip(((X - ax) * ex + (Y - ay) * ey) / (ex * ex + ey * ey), 0, 1)
        seg = np.minimum(seg, np.hypot(X - ax - t * ex, Y - ay - t * ey))
    sd = np.where(inside_d > 0, seg, inside_d)
    return sd - radius


def stone_height(X, Y, sdf, size, rng, n_planes, jitter, top):
    """Height field: the lower envelope of tilted planes over a dome, softened."""
    inside = -sdf
    dome = np.clip(inside / size, 0, None)
    dome_h = size * (1 - np.exp(-2.6 * dome))  # rises steeply at the edge, flattens on top
    H = dome_h.copy()
    # planes tangent to the dome at random interior points, tilted at random
    ys, xs = np.nonzero(dome > 0.08)
    gy, gx = np.gradient(dome_h)
    planes = []
    idx = rng.choice(len(xs), size=n_planes * 6, replace=False)
    chosen = []
    min_d = math.sqrt(len(xs)) * 0.9 / math.sqrt(n_planes)
    for k in idx:
        p = (xs[k], ys[k])
        if all(math.hypot(p[0] - q[0], p[1] - q[1]) > min_d for q in chosen):
            chosen.append(p)
        if len(chosen) == n_planes:
            break
    env = np.full(X.shape, np.inf)
    for (px, py) in chosen:
        a = gx[py, px] + rng.normal(0, jitter)
        b = gy[py, px] + rng.normal(0, jitter)
        c = dome_h[py, px] + rng.uniform(0, 0.05) * size
        P = c + a * (X - px) + b * (Y - py)
        # soft minimum so ridges are slightly worn, not knife edges
        env = -np.logaddexp(-env / 1.5, -P / 1.5) * 1.5 if np.isfinite(env).any() else P
    env = np.minimum(env, size * top)
    # the planes approximate the dome from above (a polyhedron); a steep wall closes it at the outline
    H = np.minimum(env, 0.85 * np.clip(inside, 0, None))
    return H


def shade(H, mask, size, rng, light=(-0.6, -0.68, 0.42)):
    gy, gx = np.gradient(H)
    N = np.dstack([-gx, -gy, np.ones_like(H)])
    N /= np.linalg.norm(N, axis=2, keepdims=True)
    L = np.array(light)
    L = L / np.linalg.norm(L)
    V = np.array([0, 0, 1.0])
    ndl = np.clip((N * L).sum(2), 0, 1)
    Hh = (L + V) / np.linalg.norm(L + V)
    ndh = np.clip((N * Hh).sum(2), 0, 1)
    ndv = np.clip(N[..., 2], 0, 1)
    fres = 0.04 + 0.96 * (1 - ndv) ** 5

    # body colour: peridot transmits yellow-green; thicker = deeper, light passing through glows
    thick = np.clip(H / size, 0, 1)
    deep = np.array([0.20, 0.32, 0.02])
    mid = np.array([0.50, 0.68, 0.06])
    bright = np.array([0.80, 0.92, 0.30])
    # internal glow away from the light (light enters top-left, exits bottom-right)
    h, w = H.shape
    yy, xx = np.mgrid[0:h, 0:w]
    m = mask > 0.5
    cx, cy = xx[m].mean(), yy[m].mean()
    r = math.sqrt(m.sum() / math.pi)
    gl = np.exp(-(((xx - cx - 0.25 * r) ** 2 + (yy - cy - 0.2 * r) ** 2) / (0.75 * r) ** 2))
    t = np.clip(0.35 + 0.55 * ndl - 0.25 * thick + 0.35 * gl, 0, 1)[..., None]
    body = np.where(t < 0.5, deep + (mid - deep) * (t / 0.5), mid + (bright - mid) * ((t - 0.5) / 0.5))
    # cloudy inclusions, faint
    cloud = smooth_noise(H.shape, 40 * SS, rng, 3)
    body *= (1 + 0.06 * cloud[..., None])

    # environment reflection: soft bright sky above, dark below, seen through the normal
    refl_z = N[..., 1] * -1  # facing up
    env = np.clip(0.5 + 0.8 * refl_z, 0, 1)[..., None] * np.array([0.95, 1.0, 0.85])
    # highlights broken up by the surface's fine texture, so no facet turns into a flat white mirror
    tex = 0.65 + 0.35 * np.clip(smooth_noise(H.shape, 14 * SS, rng, 2) * 1.5 + 0.5, 0, 1)
    spec = ((ndh ** 70) * 0.75 * tex + (ndh ** 18) * 0.10)[..., None]
    col = body * (0.30 + 0.80 * ndl[..., None]) + fres[..., None] * env * 0.55 + spec * np.array([1.0, 1.0, 0.92])
    # ambient occlusion in creases
    curv = ndimage.laplace(ndimage.gaussian_filter(H, 1.5 * SS))
    interior = ndimage.binary_erosion(m, iterations=int(4 * SS))
    curv = np.where(interior, curv, 0)
    ao = np.clip(1 - 0.9 * np.clip(curv, 0, None) / (np.percentile(np.abs(curv[interior]), 99) + 1e-6), 0.6, 1)
    col *= ao[..., None]
    # soft shoulder instead of clipping to white
    col = 1 - np.exp(-col * 1.35)
    col = col / (1 - math.exp(-1.35))
    return np.clip(col, 0, 1)


BACKGROUNDS = {
    # name: (top colour, bottom colour, shadow strength)
    "dark": ((0x22, 0x22, 0x24), (0x0c, 0x0c, 0x0d), 0.50),
    "light": ((0xff, 0xff, 0xff), (0xec, 0xec, 0xea), 0.22),
}


def place_dot(sd_tri_plain, X, Y, cy, r, gap, y_off):
    """Slide the dot in from the right, below the tip, until it is `gap` from the play stone."""
    y = cy + y_off
    ang = np.linspace(0, 2 * np.pi, 90, endpoint=False)
    S = X.shape[0]
    for x in np.arange(S - r - 2, S / 2, -1.0):
        px = np.clip((x + (r + gap) * np.cos(ang)).astype(int), 0, S - 1)
        py = np.clip((y + (r + gap) * np.sin(ang)).astype(int), 0, S - 1)
        if (sd_tri_plain[py, px] <= 0).any():
            return x + 1, y
    return S / 2, y


def render(size_px, bg):
    S = 1024 * SS
    rng = np.random.default_rng(7)
    Y, X = np.mgrid[0:S, 0:S].astype(float)
    # domain warp so straight edges and ridges bend
    wx = smooth_noise((S, S), 140 * SS, rng, 3) * 7 * SS
    wy = smooth_noise((S, S), 140 * SS, rng, 3) * 7 * SS
    Xw, Yw = X + wx, Y + wy

    k = SS
    h = 520 * k
    w = h * math.sqrt(3) / 2
    r = 82 * k
    gap = 32 * k
    corner = 60 * k
    cy = S / 2
    # the play stone's bounding box is centred, a little left, so the dot by its tip balances it
    gx = S / 2 - 14 * k - w / 6
    x0 = gx - w / 3
    tri = [(x0, cy - h / 2), (x0 + w, cy), (x0, cy + h / 2)]
    g = (gx, cy)
    inr = h / (2 * math.sqrt(3))
    inner = [(g[0] + (p[0] - g[0]) * (inr - corner) / inr, g[1] + (p[1] - g[1]) * (inr - corner) / inr) for p in tri]
    lump = smooth_noise((S, S), 110 * SS, rng, 2) * 6 * SS
    # the play stone's outline is mirror-symmetric about its centre line, so the lower side runs at
    # the same angle as the top: its warp and lumps are made symmetric (smoothly, no seam); the
    # facets inside stay irregular
    def sym(f, odd=False):
        m = f[::-1]  # rows mirrored about the canvas centre, which is cy
        return (f - m) / 2 if odd else (f + m) / 2
    sd_tri = rounded_triangle_sdf(X + sym(wx), Y + sym(wy, odd=True), inner, corner) + sym(lump)

    dc = place_dot(sd_tri, X, Y, cy, r, gap, y_off=0.22 * h)
    sd_dot = np.hypot(Xw - dc[0], Yw - dc[1]) - r + smooth_noise((S, S), 70 * SS, rng, 2) * 6 * SS

    stones = []
    for sd, size, n, jit, top, seed in ((sd_tri, 70 * k, 20, 0.13, 1.3, 3), (sd_dot, 36 * k, 14, 0.24, 1.0, 21)):
        srng = np.random.default_rng(seed)
        mask = np.clip(0.5 - sd / (1.2 * SS), 0, 1)
        H = stone_height(X, Y, sd, size, srng, n, jit, top)
        # fine conchoidal ripples on the faces
        H = H + smooth_noise((S, S), 60 * SS, srng, 2) * 0.35 * SS
        H = ndimage.gaussian_filter(H, 0.8 * SS)
        stones.append((shade(H, mask, size, srng), mask))

    alpha = np.maximum(stones[0][1], stones[1][1])
    canvas = np.zeros((S, S, 3))
    canvas_a = np.zeros((S, S))
    if bg in BACKGROUNDS:
        top_c, bot_c, shadow = BACKGROUNDS[bg]
        rr = 200 * SS
        x1, y1, x2, y2 = 64 * SS, 64 * SS, 960 * SS, 960 * SS
        qx = np.clip(X, x1 + rr, x2 - rr)
        qy = np.clip(Y, y1 + rr, y2 - rr)
        canvas_a = np.clip(rr - np.hypot(X - qx, Y - qy) + 0.5, 0, 1)
        t = ((Y - y1) / (y2 - y1))[..., None]
        canvas = np.array(top_c) / 255 + (np.array(bot_c) - np.array(top_c)) / 255 * t
    else:
        shadow = 0.40
    # a soft drop shadow under the stones
    sh = ndimage.gaussian_filter(np.roll(alpha, 12 * SS, axis=0), 16 * SS) * shadow
    canvas = canvas * (1 - sh[..., None])
    canvas_a = canvas_a + sh * (1 - canvas_a)
    # each stone over the canvas, straight (not premultiplied) colour, so edges get no dark fringe
    for col, mask in stones:
        a = mask[..., None]
        canvas = canvas * (1 - a) + col * a
        canvas_a = mask + canvas_a * (1 - mask)
    rgba = np.dstack([canvas, canvas_a])
    img = Image.fromarray((np.clip(rgba, 0, 1) * 255 + 0.5).astype(np.uint8), "RGBA")
    return img.resize((size_px, size_px), Image.LANCZOS)


if __name__ == "__main__":
    out = sys.argv[1]
    bg = sys.argv[sys.argv.index("--bg") + 1] if "--bg" in sys.argv else "none"
    size = int(sys.argv[sys.argv.index("--size") + 1]) if "--size" in sys.argv else 1024
    render(size, bg).save(out)
