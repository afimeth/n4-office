#!/usr/bin/env python3
"""Typist bake, step 3 (after tools/typist_plate.py and tools/bake_typist.mjs):
   python3 tools/typist_compose.py
Builds the runtime assets in assets/typist/:
  body.png   the painted man's body, warped pose by pose (breathing, head turned down to the paper, shoulder dips,
             the left shoulder reaching for the return lever); plate pixels, ppu 1
  tw.png     the three.js cells (typewriter base / carriage / paper, arm poses); ppu from the bake
  atlas.json cell rectangles, where each cell sits on the plate, the carriage travel, the frame tables
Nothing is drawn at runtime that is not in these files (plus mullion.png)."""
import os, json, math, numpy as np
from PIL import Image
from scipy import ndimage as ndi
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
T = os.path.join(ROOT, 'assets', 'typist'); RAW = os.path.join(ROOT, 'target', 'typist-raw')
pm = json.load(open(os.path.join(T, 'plate.json'))); tm = json.load(open(os.path.join(RAW, 'meta.json')))
DX = tm['dx']
man = np.asarray(Image.open(os.path.join(T, 'man.png'))).astype(np.float32) / 255
MOX, MOY = pm['man_origin']                     # plate position of man.png's top-left (where he was painted)
H, W = man.shape[:2]
PADT = 4                                        # room above his head for the breathing / head moves
NECK = (988, 600)                               # head pivot, plate coords (painted position)

def warp(b=0., th=0., hx=0., hy=0., sl=0., sr=0., lx=0.):
    """b: chest/head rise px, th: head tilt deg (clockwise = toward the typewriter), hx/hy: head shift px,
       sl/sr: left/right shoulder dip px (+ = down), lx: left shoulder shift right px. Backward map, premultiplied."""
    yy, xx = np.mgrid[0:H + PADT, 0:W].astype(np.float32)
    py = yy - PADT + MOY; px = xx + MOX                           # plate coords of each output pixel
    dx = np.zeros_like(px); dy = np.zeros_like(py)
    up = np.clip((700 - py) / (700 - 558), 0, 1); dy -= b * up       # breathing: everything above the waist rises
    wh = np.clip((606 - py) / 10, 0, 1)                             # head weight: 1 above the collar, 0 below 606
    t = math.radians(th); c, s = math.cos(t), math.sin(t)
    rx, ry = px - NECK[0], py - NECK[1]
    dx += wh * ((rx * c - ry * s - rx) + hx); dy += wh * ((rx * s + ry * c - ry) + hy)
    gr = np.exp(-(((px - 1012) / 18) ** 2 + ((py - 618) / 16) ** 2)) * (1 - wh)
    gl = np.exp(-(((px - 958) / 18) ** 2 + ((py - 618) / 16) ** 2)) * (1 - wh)
    dy += gr * sr + gl * sl; dx += gl * lx
    sx = xx - dx; sy = yy - PADT - dy                               # source pixel (in man.png)
    pre = man.copy(); pre[..., :3] *= pre[..., 3:4]
    out = np.stack([ndi.map_coordinates(pre[..., k], [sy, sx], order=1, mode='constant', cval=0) for k in range(4)], -1)
    a = out[..., 3:4]; out[..., :3] = np.where(a > 1e-4, out[..., :3] / np.maximum(a, 1e-4), 0)
    return (out.clip(0, 1) * 255).astype(np.uint8)

body = {}
for i in range(12):                                             # idle: one slow breath, the head sways a little
    ph = 2 * math.pi * i / 12
    body[f'idle{i}'] = warp(b=0.9 * (0.5 - 0.5 * math.cos(ph)), th=1.1 * math.sin(ph + 1.0))
TYPE_HEAD = dict(th=4.0, hx=1.2, hy=2.2)                        # looking down at the paper on his right
for k, f in enumerate([1 / 3, 2 / 3]):
    body[f'lean{k}'] = warp(b=0.4, th=TYPE_HEAD['th'] * f, hx=TYPE_HEAD['hx'] * f, hy=TYPE_HEAD['hy'] * f)
R_DOWN = [1, 0, 0, 1, 0, 1, 0, 0]; L_DOWN = [0, 1, 1, 0, 0, 0, 1, 0]   # which hand strikes in type0..7 (bake_typist.html)
for f in range(8):
    bob = 0.45 * (R_DOWN[f] + L_DOWN[f])
    body[f'type{f}'] = warp(b=0.35, th=TYPE_HEAD['th'] + 0.6 * (R_DOWN[f] - L_DOWN[f]), hx=TYPE_HEAD['hx'], hy=TYPE_HEAD['hy'] + bob,
                            sr=0.7 * R_DOWN[f], sl=0.7 * L_DOWN[f])
CR_K = [0, 0.6, 1, 1, 1, 1, 1, 0.4]                             # the left hand on the lever (bake_typist.html plan)
for f in range(8):
    k = CR_K[f]; push = [0, 0, 0, .3, .6, .85, 1, .5][f]
    body[f'cr{f}'] = warp(b=0.5, th=2.0 - 1.5 * k, hx=0.8 + 0.8 * push, hy=1.4 - 0.6 * k, sl=-1.4 * k, lx=1.4 * push)

def pack(cells, cols):
    """cells: name -> RGBA uint8 array (all the same size) -> atlas image + name -> [x, y]"""
    names = list(cells); h, w = cells[names[0]].shape[:2]; rows = (len(names) + cols - 1) // cols
    at = np.zeros((rows * h, cols * w, 4), np.uint8); pos = {}
    for i, n in enumerate(names):
        r, c = divmod(i, cols); at[r * h:(r + 1) * h, c * w:(c + 1) * w] = cells[n]; pos[n] = [c * w, r * h]
    return at, pos, [w, h]

bat, bpos, bcell = pack(body, 8)
Image.fromarray(bat, 'RGBA').save(os.path.join(T, 'body.png'), optimize=True)
tw = {n: np.asarray(Image.open(os.path.join(RAW, n + '.png')).convert('RGBA')) for n in tm['cells']}
tat, tpos, tcell = pack(tw, 8)
Image.fromarray(tat, 'RGBA').save(os.path.join(T, 'tw.png'), optimize=True)
meta = {
    'body': {'file': 'body.png', 'ppu': 1, 'cell': bcell, 'origin': [MOX + DX, MOY - PADT], 'cells': bpos},
    'tw': {'file': 'tw.png', 'ppu': tm['ppu'], 'cell': tcell, 'origin': tm['reg'][:2], 'cells': tpos},
    'mullion': {'file': 'mullion.png', 'origin': pm['mullion'][:2]},
    'travel': tm['travel'], 'cr_carriage': {k: v for k, v in tm['cr_carriage'].items() if k.startswith('cr')},
    'dx': DX, 'shoulder_r': tm['shoulder_r'], 'head': [NECK[0] + DX, 572],
    'r_down': R_DOWN, 'l_down': L_DOWN,
    'lamp': tm.get('lamp'),                     # v2: the banker's lamp cell ('lamp' in tw) + its bulb in plate coords
}
json.dump(meta, open(os.path.join(T, 'atlas.json'), 'w'), indent=1)
print('typist atlases:', 'body', bat.shape, 'tw', tat.shape)
