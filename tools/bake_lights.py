#!/usr/bin/env python3
"""Bake the office lighting layers (2026-12-01, "lights"): cheap overlays the app stacks at runtime, no shaders.
   python3 tools/bake_lights.py [--preview DIR]          (from anywhere; reads assets/, writes assets/lights/)

dark.png   1920x1080 RGBA, plate coords. The ceiling lights OFF: drawn source-over right after the plate, so
           result = plate * (1 - a) + C * a, i.e. the room multiplied down to a night level with a blue-green floor.
           The app draws it at opacity 0 (on), HALF (half) or 1 (off). The banker's lamp pool, the X display and the
           window spill are holes / gradients in a; exterior (fascia, upper floors, street) is a = 0.
warm.png   cropped RGBA (origin in lights.json): the lamp's warm pool, source-over after dark.png; opacity per mode
           times a very small flicker.
tglow.png  256x128 RGBA: one soft screen-glow blob; the app stretches one per wall pane over the counter under it,
           opacity from the mode and the pane's real activity.
lights.json levels, colours, warm origin, the lamp bulb, so the app tints the man's sprites and the dwarfs with
           exactly the same numbers (typist.rs / dwarfs.rs sample dark.png / warm.png on the CPU once)."""
import os, sys, json, numpy as np
from PIL import Image
from scipy import ndimage as ndi
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
A = os.path.join(ROOT, 'assets'); OUT = os.path.join(A, 'lights'); os.makedirs(OUT, exist_ok=True)
W, H = 1920, 1080
yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)

# ---- geometry (plate px; probed from plate-native.png) ----
GLASS = (632, 446, 1881, 801)            # x0 y0 x1 y1 of what is seen through the shop window
MULLIONS = [(929, 941), (1703, 1717)]
TUBES_Y = (446, 472)                     # the white strip lights under the ceiling
COUNTER_TOP = 686
LAMP = json.load(open(os.path.join(A, 'typist', 'atlas.json')))['lamp']
BX, BY = LAMP['bulb']                    # the bulb under the green shade
XR = (1734, 478, 132, 206)               # the portrait X display (always lit)
C = (12, 18, 22)                         # night floor colour of the dark room
AMB = 0.80                               # off: the room keeps 20 % of its light
HALF = 0.55                              # half = dark.png at this opacity
WARM = (255, 186, 104)

def smooth_box(x0, y0, x1, y1, f):
    """1 inside the box, soft edge f px"""
    kx = np.clip((xx - x0) / f + 0.5, 0, 1) * np.clip((x1 - xx) / f + 0.5, 0, 1)
    ky = np.clip((yy - y0) / f + 0.5, 0, 1) * np.clip((y1 - yy) / f + 0.5, 0, 1)
    return kx * ky

def lamp_light():
    """0..1: how much of the banker's lamp reaches each pixel. A shaded bulb: strong on the counter top under it,
    weaker down the counter front, a little on the wall / screen margin below the shade line, nothing above it."""
    dx = (xx - BX); dy = (yy - BY)
    top = np.exp(-((dx / 105) ** 2 + ((yy - (COUNTER_TOP + 2)) / 9) ** 2))            # the pool on the counter top
    # the counter's front faces the street, away from a lamp standing on its top: only a little bounce reaches it
    front = np.exp(-((dx / 110) ** 2)) * np.exp(-np.clip(yy - (COUNTER_TOP + 6), 0, None) / 30) * (yy > COUNTER_TOP + 3)
    below = np.clip((yy - (BY - 4)) / 10, 0, 1)                                         # the shade cuts it off above
    wall = np.exp(-((dx / 70) ** 2 + (dy / 34) ** 2)) * below
    near = np.exp(-((dx / 26) ** 2 + (dy / 18) ** 2)) * below                           # right under the shade
    L = np.maximum.reduce([top * 1.0, front * 0.22, wall * 0.55, near * 0.9])
    return np.clip(L, 0, 1)

def build():
    # the window frame's lit edges belong to the room light too: the box reaches 4 px into the frame, and the
    # mullions go dark with the room (they only shone from the inside)
    inside = smooth_box(GLASS[0] - 4, GLASS[1] - 4, GLASS[2] + 4, GLASS[3] + 3, 3.0)
    a = AMB * inside
    tubes = smooth_box(GLASS[0], TUBES_Y[0], GLASS[2], TUBES_Y[1], 4.0)
    a = np.maximum(a, 0.88 * tubes * inside)                      # the tubes go grey, not just dim
    L = lamp_light()
    xd = smooth_box(XR[0] - 20, XR[1] - 10, XR[0] + XR[2] + 14, XR[1] + XR[3] + 22, 40.)  # the X display's own light
    a = a * (1 - 0.92 * L) * (1 - 0.16 * xd)
    # outside: the sill panel and the pavement lose the window's spill (gentle; the street lamps stay)
    sill = smooth_box(GLASS[0], GLASS[3], GLASS[2], 866, 4.) * 0.22
    walk = smooth_box(GLASS[0] - 60, 866, GLASS[2] + 40, 950, 40.) * 0.30 * np.clip(1 - (yy - 866) / 140, 0, 1)
    a = np.maximum(a, np.maximum(sill, walk))
    dark = np.zeros((H, W, 4), np.float32); dark[..., :3] = np.array(C, np.float32) / 255; dark[..., 3] = a
    # warm pool: tight around the lamp
    w = 0.34 * L * inside
    return dark, w, L

def save_rgba(arr, path):
    Image.fromarray((np.clip(arr, 0, 1) * 255 + 0.5).astype(np.uint8), 'RGBA').save(path, optimize=True)

def main():
    dark, w, L = build()
    save_rgba(dark, os.path.join(OUT, 'dark.png'))
    ys, xs = np.nonzero(w > 1 / 255)
    x0, y0, x1, y1 = xs.min() - 2, ys.min() - 2, xs.max() + 3, ys.max() + 3
    wa = np.zeros((y1 - y0, x1 - x0, 4), np.float32); wa[..., :3] = np.array(WARM, np.float32) / 255; wa[..., 3] = w[y0:y1, x0:x1]
    save_rgba(wa, os.path.join(OUT, 'warm.png'))
    # terminal glow blob: soft half-ellipse, brightest on its top centre line (the counter top under a pane)
    gy, gx = np.mgrid[0:128, 0:256].astype(np.float32)
    u = (gx - 127.5) / 128; v = (gy - 20) / 108
    g = np.exp(-(u / 0.62) ** 2) * np.where(v < 0, np.exp(-(v / 0.12) ** 2), 0.55 * np.exp(-(v / 0.05) ** 2) + 0.45 * np.exp(-(v / 0.28) ** 2))   # the counter top line, then a shorter haze down the front
    tg = np.zeros((128, 256, 4), np.float32); tg[..., :3] = np.array((128, 232, 178), np.float32) / 255; tg[..., 3] = 0.55 * g
    save_rgba(tg, os.path.join(OUT, 'tglow.png'))
    meta = {"amb": AMB, "half": HALF, "floor": C, "warm": WARM, "warm_origin": [int(x0), int(y0)], "warm_size": [int(x1 - x0), int(y1 - y0)],
            "bulb": [BX, BY], "glass": GLASS, "counter_top": COUNTER_TOP}
    json.dump(meta, open(os.path.join(OUT, 'lights.json'), 'w'), indent=1)
    print('lights baked; warm box', (int(x0), int(y0), int(x1), int(y1)))
    if len(sys.argv) > 2 and sys.argv[1] == '--preview':
        d = sys.argv[2]; os.makedirs(d, exist_ok=True)
        P = np.asarray(Image.open(os.path.join(A, 'plate-native.png')).convert('RGB')).astype(np.float32) / 255
        for name, op, wop in (('on', 0., 0.35), ('half', HALF, 0.7), ('off', 1., 1.)):
            al = dark[..., 3:] * op
            R = P * (1 - al) + dark[..., :3] * al
            ww = (w * wop)[..., None]
            R = R * (1 - ww) + np.array(WARM, np.float32) / 255 * ww
            Image.fromarray((R * 255).astype(np.uint8)).crop((598, 300, 1888, 1026)).save(os.path.join(d, f'pv-{name}.png'))

main()
