#!/usr/bin/env python3
"""Neo bake, step 2 (after tools/bake_neo.mjs wrote target/neo-raw/):
   python3 tools/neo_compose.py      (then python3 tools/neo_eyes.py for eyes.json)
Neo = the office cat of the New4 product (Kasım stays the owner's own). Same rig, poses, clips, anchors and atlas schema as
Kasım's (tools/kasim_compose.py, which this is a copy of), so the native code loads either cat with one loader.
Builds assets/neo/:
  neo_r.png neo_l.png      every frame of every clip, tight-cropped and shelf-packed (facing right / facing left; ppu 2)
  shadow.png               a soft contact shadow to put under his anchor
  pet_arm.png              the typist's left arm reaching to the radio and stroking him (+ his right arm resting)
  pet_body.png             the painted man warped: head turned down-left to the cat, left shoulder working (same cells as typist/body.png)
  atlas.json               frame rects, anchor offsets, root motion, marks, fps, the radio/pet layout
  sheet.png                contact sheet;  likeness.png  the two photos of Neo beside the model at their angles + sprite heads
and target/neo-raw/preview_night.png: frames on dark crops of the plate (counter, pavement) - is he readable at night?
Reads (never writes) assets/typist/{man.png,plate.json,atlas.json,...} and assets/plate-native.png."""
import os, json, math, sys
import numpy as np
from PIL import Image, ImageDraw, ImageFont
from scipy import ndimage as ndi

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
RAW = os.path.join(ROOT, 'target', 'neo-raw'); OUT = os.path.join(ROOT, 'assets', 'neo'); TYP = os.path.join(ROOT, 'assets', 'typist')
os.makedirs(OUT, exist_ok=True)
M = json.load(open(os.path.join(RAW, 'meta.json')))
PPU, SS = M['ppu'], M['ss']; VX, VY, VW, VH = M['view']          # the cat cell in screen units around the anchor (y up)
PAD = 2
UP = os.path.expanduser('~/.claude/uploads/57245ac4-9b94-4e03-9467-3d6af23eee58')     # the owner's two photos of Neo

def font(sz, w='500'):
    try: return ImageFont.truetype(os.path.join(ROOT, 'assets', 'fonts', f'Oswald-{w}.ttf'), sz)
    except Exception: return ImageFont.load_default()

def down(path, ss=SS):
    """raw frame -> RGBA float (premultiplied box filter by ss)"""
    a = np.asarray(Image.open(path).convert('RGBA')).astype(np.float32) / 255
    a[..., :3] *= a[..., 3:4]
    h, w = a.shape[0] // ss * ss, a.shape[1] // ss * ss
    a = a[:h, :w].reshape(h // ss, ss, w // ss, ss, 4).mean((1, 3))
    al = a[..., 3:4]; a[..., :3] = np.where(al > 1e-4, a[..., :3] / np.maximum(al, 1e-4), 0)
    return (a.clip(0, 1) * 255 + 0.5).astype(np.uint8)

def bbox(a, thr=3):
    ys, xs = np.where(a[..., 3] > thr)
    if len(xs) == 0: return (0, 0, 1, 1)
    return (int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1)

def padded(a, pad=PAD):
    out = np.zeros((a.shape[0] + 2 * pad, a.shape[1] + 2 * pad, 4), np.uint8); out[pad:-pad, pad:-pad] = a; return out

class Shelf:
    def __init__(self, width): self.W = width; self.x = 0; self.y = 0; self.h = 0; self.items = []
    def add(self, a):
        h, w = a.shape[:2]
        if self.x + w > self.W: self.y += self.h; self.x = 0; self.h = 0
        pos = (self.x, self.y); self.items.append((pos, a)); self.x += w; self.h = max(self.h, h); return pos
    def image(self):
        im = np.zeros((self.y + self.h, self.W, 4), np.uint8)
        for (x, y), a in self.items: im[y:y + a.shape[0], x:x + a.shape[1]] = a
        return Image.fromarray(im, 'RGBA')

# ------------------------------------------------------------------ the cat
frames = {}                                             # (clip, facing, i) -> full cell RGBA (ppu px)
for name, c in M['clips'].items():
    for facing, fl in c['frames'].items():
        for i in range(len(fl)): frames[(name, facing, i)] = down(os.path.join(RAW, f'{name}_{facing}_{i}.png'))
CW, CH = VW * PPU, VH * PPU
AXc, AYc = -VX * PPU, (VY + VH) * PPU                   # the anchor inside the cell, cell px
plate = lambda m: [round(m[0], 2), round(-m[1], 2)]     # screen (x, up) -> plate offset (x, down)

NOTES = {
  'stand': 'hub pose: breathing, tail tip swaying', 'walk': 'unhurried lateral walk; move the anchor stride/n px per frame in the facing direction',
  'trot': 'diagonal trot, short bursts; anchor moves stride/n px per frame', 'sit_down': 'stand -> sit (play backwards to get up)',
  'sit': 'sitting tall and round, tail swishing along the floor, ear flick on frame 7', 'sit_blink': 'slow blink; starts and ends on sit frame 0',
  'loaf_down': 'sit -> loaf (backwards: loaf -> sit)', 'loaf': 'loaf, breathing, eyes half closed', 'curl_down': 'loaf -> curled asleep (backwards to wake)',
  'sleep': 'curled, head down, breathing', 'stretch': 'stand -> front-paw bow stretch (10 Apr 2023 photo) -> stand',
  'jump_up': 'stand -> jump onto something `height` px higher -> stand; add root to the anchor per frame (scale root y for other heights)',
  'jump_down': 'stand -> jump down `height` px -> stand; add root per frame', 'hop_up': 'small hop up (the radio from the counter); add root per frame',
  'hop_down': 'small hop down; add root per frame', 'type': 'sitting at the typewriter, patting the keys with alternating front paws; marks.key = where a paw lands, down = [left, right] paw on a key',
  'sprawl_down': 'stand -> flat sprawl with the tail hanging (backwards to get up)', 'sprawl': 'lying across the keys (1 Sep 2024 photo): long and low, hind leg kicked out, tail hanging below the anchor plane',
  'boop': 'head-boop: leans in and rubs his forehead up along something; marks.brow = the contact point',
  'turn': 'stand facing right -> stand facing left through the viewer (backwards: left -> right); frames live in the R atlas',
  'radio_settle': 'stand (facing right) -> lying on the radio, tail dropping over the left edge (backwards to get up)',
  'radio_lie': 'on the radio: a big loaf on a small radio - paws tucked, the rump and some belly over the left edge, tail hanging and swaying, sleepy eyes', 'pet_in': 'radio_lie -> pet (he turns his face to the room and lifts his crown to the hand)',
  'pet': 'being petted: he puts his head down on his paws, face turned to the room (1 Sep 2024, the second photo), the crown pushed up into the palm; the hand goes level from the crown down the nape to the shoulders and back; eyes shut, ears giving way, the back melting under the palm, tail curling; frame i pairs with pet arm cell pet<i>',
  'pet_out': 'pet -> radio_lie',
  'leap_out': 'the crossing, leaving: from a trot he collects (0), winds up (1), pushes off the hind legs (2), leaves the toes (3) and flies stretched out, forelegs reaching, hind legs trailing (4..9; the top of the arc is frame 7). '
              'Add root per frame (plate px, y down, signed for the facing); frames 0..2 are on the support plane, 3..9 airborne, and the LAST FRAME IS STILL IN THE AIR (root y -40): he is meant to be past the screen edge by then - '
              'hide him after it, do not land him. span = [x0, x1] of the sprite per frame relative to the start anchor.',
  'leap_in': 'the crossing, arriving: he comes in already falling, where leap_out left him (0..4 airborne, root y -44 .. -4, forelegs reaching down, hind legs folding, tail going up), front paws touch (5), '
             'the hind paws land close behind them, back arched (6), he settles low (7), comes up with two short steps (8, 9) and stands (10 = the stand pose, root y 0). Start it with the anchor on the support plane '
             'line, off the edge he comes from; add root per frame; after it he is on his feet at start + root[10]: go on into trot or stand. Planted paws do not slide.',
  'look_side': 'sitting, he turns his head to the edge the other office is behind and looks at it: ears pricked forward, eyes wide, tail tip ticking. Comes out of sit frame 0 and goes back into it (like sit_blink); '
               'frames 3..6 are the look itself (hold or ping-pong them for a longer think). Use facing R to look at the right edge, L for the left.',
}
pages = {'R': Shelf(2048), 'L': Shelf(2048)}
clips = {}
order = sorted(frames, key=lambda k: -(bbox(frames[k])[3] - bbox(frames[k])[1]))        # tall first: tighter shelves
rects = {}
for k in order:
    a = frames[k]; x0, y0, x1, y1 = bbox(a)
    sp = padded(a[y0:y1, x0:x1]); pos = pages[k[1]].add(sp)
    rects[k] = dict(x=pos[0], y=pos[1], w=sp.shape[1], h=sp.shape[0], ox=round((x0 - PAD - AXc) / PPU, 2), oy=round((y0 - PAD - AYc) / PPU, 2))
for name, c in M['clips'].items():
    e = dict(n=c['n'], fps=c['fps'], loop=c['loop'], facings=list(c['frames']), note=NOTES.get(name, ''))
    if c['stride']: e['stride'] = c['stride']
    if c['height']: e['height'] = c['height']
    e['frames'] = {}
    for facing, fl in c['frames'].items():
        d = 1 if facing == 'R' else -1; out = []
        for i, fm in enumerate(fl):
            r = dict(rects[(name, facing, i)])
            if fm['root'][0] or fm['root'][1]: r['root'] = [round(d * fm['root'][0], 2), round(-fm['root'][1], 2)]
            r['marks'] = {k: plate(v) for k, v in fm['marks'].items()}
            if 'key' in fm: r['marks']['key'] = plate(fm['key'])
            if 'down' in fm: r['down'] = fm['down']
            out.append(r)
        e['frames'][facing] = out
        if name in ('leap_out', 'leap_in'):             # where the sprite is, per frame, relative to the anchor the clip started at (plate px)
            e.setdefault('span', {})[facing] = [[round(q.get('root', [0, 0])[0] + q['ox'], 1), round(q.get('root', [0, 0])[0] + q['ox'] + q['w'] / PPU, 1)] for q in out]
            e.setdefault('airborne', [int(bool(q.get('root', [0, 0])[1])) for q in out])
    clips[name] = e
for f, pg in pages.items(): pg.image().save(os.path.join(OUT, f'neo_{f.lower()}.png'), optimize=True)
def vs(im):                                             # mean HSV value / saturation over the opaque pixels
    a = np.asarray(im).astype(np.float32) / 255; rgb = a[a[..., 3] > 0.5][:, :3]; mx = rgb.max(1); mn = rgb.min(1)
    return round(float(mx.mean()), 3), round(float(((mx - mn) / np.maximum(mx, 1e-6)).mean()), 3)
LIGHT = vs(pages['R'].image())

# his size from the standing frame (plate px)
st = frames[('stand', 'R', 0)]; sx0, sy0, sx1, sy1 = bbox(st)
mk = M['clips']['stand']['frames']['R'][0]['marks']
SZ = M['size']                                          # bake_neo.html sizeInfo(), plate px
size = dict(nose_to_rump=SZ['nose_to_rump'], back_height=SZ['back_height'], back_line=SZ['back_line'], ears_height=SZ['ears_height'], head_top=SZ['head_top'], head_width=SZ['head_width'],
            body_depth=SZ['body_depth'], body_width=SZ['body_width'], belly_clearance=SZ['belly_clearance'],
            tail_up_height=round((AYc - sy0) / PPU, 1), stand_box=[round((sx1 - sx0) / PPU, 1), round((sy1 - sy0) / PPU, 1)], tail_len=SZ['tail_len'], px_per_cm=2.1,
            hip_height=SZ['hip'], hock_height=SZ['hock'], shoulder_height=SZ['shoulder'], belly_clearance_ratio=round(SZ['belly_clearance'] / SZ['back_height'], 3),
            v5=dict(head_top=94.0, ears_height=106.4, head_width=31.1, note='the face round changed only the head: crown +1.2 px, ear tips -1.5 px'),
            v4=dict(nose_to_rump=103.9, back_height=64.9, head_top=88.5, ears_height=100.9, belly_clearance=15.4, belly_clearance_ratio=0.237, hock_height=15.9, stand_box=[118.5, 113.5]),
            v3=dict(nose_to_rump=87.1, back_height=51.5, head_top=65.9, ears_height=76, head_width=22.3, body_depth=32.4, stand_box=[96.5, 94.5]),
            note=f'plate px, standing. Neo: a medium-large black longhair, {SZ["nose_to_rump"]:.0f} px nose to rump, {SZ["back_height"]:.0f} px at the back; '
                 'the bones are Kasım\'s (same skeleton and poses), the barrel and belly trimmed (not his chubby barrel), the head smaller (HS 1.14 vs 1.21), and the long fur stands up to ~3-5 px '
                 'past the body (ruff, britches, cheeks), the plume tail is ~1.5x as thick. v5 / v4 / v3 here are Kasım\'s history (the rig they share). Draw sprites 1:1 in plate px (w/ppu, h/ppu).')

# contact shadow
sw, sh = 118 * PPU, 15 * PPU
yy, xx = np.mgrid[0:sh, 0:sw].astype(np.float32)
d = np.hypot((xx - sw / 2 + 0.5) / (sw / 2), (yy - sh / 2 + 0.5) / (sh / 2))
al = np.clip(1 - d, 0, 1) ** 1.6 * 0.42
shd = np.zeros((sh, sw, 4), np.uint8); shd[..., 0] = 24; shd[..., 1] = 20; shd[..., 2] = 16; shd[..., 3] = (al * 255).astype(np.uint8)
Image.fromarray(shd, 'RGBA').save(os.path.join(OUT, 'shadow.png'), optimize=True)

# ------------------------------------------------------------------ the man's petting arm
A = M['arm']; arm_sh = Shelf(1024); arm = {}
for nm in A['cells']:
    a = np.asarray(Image.open(os.path.join(RAW, f'arm_{nm}.png')).convert('RGBA'))
    reg = A['reg_behind'] if nm in ('rest_r', 'wd0', 'wd1') else A['reg_front']
    x0, y0, x1, y1 = bbox(a, 0); sp = padded(a[y0:y1, x0:x1]); pos = arm_sh.add(sp)
    arm[nm] = dict(x=pos[0], y=pos[1], w=sp.shape[1], h=sp.shape[0], px=round(reg[0] + (x0 - PAD) / A['ppu'], 2), py=round(reg[1] + (y0 - PAD) / A['ppu'], 2),
                   layer='behind' if nm in ('rest_r', 'wd0', 'wd1') else 'front')
arm_sh.image().save(os.path.join(OUT, 'pet_arm.png'), optimize=True)

# ------------------------------------------------------------------ the man's body while he pets (tools/typist_compose.py warp, same cells)
pm = json.load(open(os.path.join(TYP, 'plate.json'))); ta = json.load(open(os.path.join(TYP, 'atlas.json')))
DX = ta['dx']; man = np.asarray(Image.open(os.path.join(TYP, 'man.png'))).astype(np.float32) / 255
MOX, MOY = pm['man_origin']; H, W = man.shape[:2]; PADT = 4; NECK = (988, 600)
# his painted head looks a little to his right, at the machine (the cheek and ear show on that side). For the cat on his
# left the head is mirrored about its own axis above the collar, then tilted and dropped: he turns and looks down at him.
HEAD_X = 988.5
_py = (np.arange(H) + MOY)[:, None]
_warm = np.clip(((man[..., 0] - man[..., 2]) * 255 + 3) / 6, 0, 1)             # 0 = coat (blue-black) .. 1 = hair and skin
_hw = np.interp(_py, [588, 600], [23, 15])                                      # the head's half width, narrowing to the neck: keeps the
_win = np.clip((_hw - np.abs(np.arange(W)[None, :] + MOX - HEAD_X)) / 2, 0, 1)      # coat's wall-coloured outline fringe out of the mask
_mh = (_warm * _win * np.clip((606 - _py) / 4, 0, 1) * (man[..., 3] > 0))[..., None]   # the head and neck, nothing of the coat
_mx = np.clip(np.round(2 * (HEAD_X - MOX) - np.arange(W)).astype(int), 0, W - 1)
_pre = man.copy(); _pre[..., :3] *= _pre[..., 3:4]
_coat = np.array([33, 39, 44, 255], np.float32) / 255 * man[..., 3:4]           # the collar goes on behind the neck
def _straight(p):
    o = p.copy(); o[..., :3] = np.where(p[..., 3:4] > 1e-4, p[..., :3] / np.maximum(p[..., 3:4], 1e-4), 0); return o
_top = 594 + 0.7 * np.maximum(np.abs(np.arange(W)[None, :] + MOX - HEAD_X) - 7, 0)      # the collar's top edge behind the neck, falling away to the sides
BODY = _straight(_pre * (1 - _mh) + _coat * _mh * np.clip((_py - _top) / 3, 0, 1)[..., None])    # the coat alone
HEAD_N = _straight(_pre * _mh); HEAD_F = _straight((_pre * _mh)[:, _mx])                           # his head as painted / mirrored
def over(a, b):                                         # straight-alpha uint8: a over b
    a = a.astype(np.float32) / 255; b = b.astype(np.float32) / 255; aa = a[..., 3:4]; ab = b[..., 3:4] * (1 - aa); al = aa + ab
    c = np.where(al > 1e-4, (a[..., :3] * aa + b[..., :3] * ab) / np.maximum(al, 1e-4), 0)
    return (np.concatenate([c, al], -1).clip(0, 1) * 255 + 0.5).astype(np.uint8)
def turned(head, b=0., th=0., hx=0., hy=0., sl=0., lx=0.):
    """the coat with the breathing / shoulder warp, and over it the head as one rigid piece turned about the neck (the
       typist's own warp bends everything above the collar line, which smears the collar at these angles)"""
    return over(warp(b=b, th=th, hx=hx, hy=hy, man=head, rigid=True), warp(b=b, sl=sl, lx=lx, man=BODY))
def warp(b=0., th=0., hx=0., hy=0., sl=0., sr=0., lx=0., man=man, rigid=False):
    yy, xx = np.mgrid[0:H + PADT, 0:W].astype(np.float32)
    py = yy - PADT + MOY; px = xx + MOX
    dx = np.zeros_like(px); dy = np.zeros_like(py)
    up = np.clip((700 - py) / (700 - 558), 0, 1); dy -= b * up
    wh = np.ones_like(px) if rigid else np.clip((606 - py) / 10, 0, 1)
    t = math.radians(th); c, s = math.cos(t), math.sin(t)
    rx, ry = px - NECK[0], py - NECK[1]
    dx += wh * ((rx * c - ry * s - rx) + hx); dy += wh * ((rx * s + ry * c - ry) + hy)
    gr = np.exp(-(((px - 1012) / 18) ** 2 + ((py - 618) / 16) ** 2)) * (1 - wh)
    gl = np.exp(-(((px - 958) / 18) ** 2 + ((py - 618) / 16) ** 2)) * (1 - wh)
    dy += gr * sr + gl * sl; dx += gl * lx
    sx = xx - dx; sy = yy - PADT - dy
    pre = man.copy(); pre[..., :3] *= pre[..., 3:4]
    out = np.stack([ndi.map_coordinates(pre[..., k], [sy, sx], order=1, mode='constant', cval=0) for k in range(4)], -1)
    a = out[..., 3:4]; out[..., :3] = np.where(a > 1e-4, out[..., :3] / np.maximum(a, 1e-4), 0)
    return (out.clip(0, 1) * 255).astype(np.uint8)
LOOK = dict(th=-11.0, hx=-4.0, hy=2.6)                  # head turned down to his left, to the cat
body = {}
body['turn0'] = turned(HEAD_N, b=0.4, th=-4.0, hx=-1.6, hy=0.6, sl=-0.3, lx=-0.3)                # still the painted head, starting to swing
body['turn1'] = turned(HEAD_F, b=0.4, th=LOOK['th'] * 0.6, hx=LOOK['hx'] * 0.7, hy=LOOK['hy'] * 0.6, sl=-0.6, lx=-0.6)
hand = A['hand']; hx0 = max(h[0] for h in hand); hx1 = min(h[0] for h in hand)
for i, h in enumerate(hand):
    s = (hx0 - h[0]) / max(hx0 - hx1, 1)                # 0 = hand on the head .. 1 = far along the back
    body[f'pet{i}'] = turned(HEAD_F, b=0.45 + 0.25 * math.sin(2 * math.pi * i / len(hand)), th=LOOK['th'] - 2.5 * s, hx=LOOK['hx'] - 1.2 * s, hy=LOOK['hy'] + 0.6 * s,
                             sl=-1.6 + 1.6 * s, lx=-1.0 - 2.2 * s)
names = list(body); bh, bw = body[names[0]].shape[:2]; cols = 7; rows = (len(names) + cols - 1) // cols
bat = np.zeros((rows * bh, cols * bw, 4), np.uint8); bpos = {}
for i, n in enumerate(names):
    r, c = divmod(i, cols); bat[r * bh:(r + 1) * bh, c * bw:(c + 1) * bw] = body[n]; bpos[n] = [c * bw, r * bh]
Image.fromarray(bat, 'RGBA').save(os.path.join(OUT, 'pet_body.png'), optimize=True)

# ------------------------------------------------------------------ atlas.json
CH1 = ('Neo v1, 3 Dec 2026 - the owner: "kasımdan farklı olarak bir de Neo\'yu yapalım ... Neo\'yu new4 producttaki office kedisi olarak kullanacağım, kasım bana özel olacak". '
       'Neo is the New4 product\'s office cat; Kasım stays the owner\'s own. SAME RIG as Kasım v6 (tools/bake_kasim.html): skeleton, poses, every clip name / frame count / fps / facing, root motion, strides, '
       'jump heights, anchors (radio 852,646; shoulder 921,622; suggest.*), the marks head / headTop / nose / brow / tailTip / key and the type clip\'s paw down flags - the native code reads him with Kasım\'s loader. '
       'LOOK (two photos of the real Neo, 19 May 2025 and 12 Jun 2025): solid black semi-longhair - near-black albedo with a rusty-brown undercoat in streaks, lit by a cool blue-grey sheen and a cold rim so he reads in the '
       'night room (never flat black); long fur as noise-displaced SDF (chest ruff, neck mane, cheek fluff, britches, toe tufts, belly fringe); a thick bushy plume tail carried up; pale yellow-green eyes with big '
       'pupils under low lids slanting down to the nose (the judging look); black nose leather; long white whiskers + brow whiskers; tufted ears with dark skin and grey furnishings; a thin dark collar with a small red bell. '
       'Less chubby than Kasım (belly / barrel trimmed, smaller head); frames are a little bigger where the fur and the plume reach.')
RA = M['radio_anchor']
rl = clips['radio_lie']['frames']['R'][0]
TYPE_X = 1105; tk = clips['type']['frames']['L'][0]['marks']['key']
lo, li = clips['leap_out'], clips['leap_in']
def _cross():
    oR, iR, oL, iL = lo['span']['R'], li['span']['R'], lo['span']['L'], li['span']['L']
    out_root = lo['frames']['R'][-1]['root']; in_root0 = li['frames']['R'][0]['root']; in_end = li['frames']['R'][-1]['root']; touch = li['frames']['R'][5]['root']
    W = 1920
    return {
      'note': 'One cat across two screens. Desk: msi-dondi is the LEFT screen, monster the RIGHT one. msi -> monster: on msi he trots right and plays leap_out facing R over the right edge; when its last frame has played he is gone from msi and only then '
              'monster shows him: leap_in facing R from its left edge. monster -> msi is the mirror: leap_out facing L over monster\'s left edge, leap_in facing L from msi\'s right edge. Never draw him on both: the side that has him hands him over '
              'after leap_out ends (plus a beat for the gap between the screens, 0.15-0.3 s feels right), the other side draws nothing until then. look_side (facing the edge he will leave by) is a good tell a few seconds before he goes.',
      'fps': lo['fps'], 'support_y': 'the anchor stays on the support plane line (counter top 686) for both clips; root y carries the arc',
      'leap_out': {'frames': lo['n'], 'takeoff_frame': 3, 'top_frame': 7, 'root_end': out_root, 'arc_top': -min(q.get('root', [0, 0])[1] for q in lo['frames']['R']),
                   'span_last_R': oR[-1], 'span_last_L': oL[-1],
                   'note': f'root_end = anchor offset on the last frame (facing R; x is negated for L): {out_root[0]:.0f} px along, {-out_root[1]:.0f} px up, just past the top of the arc. He is completely past an edge at x = E when '
                           f'start_x + span_last[0] >= E (R) or start_x + span_last[1] <= E (L). For the right screen edge of a {W} px plate: start facing R at x >= {math.ceil(W - oR[-1][0])}; '
                           f'for the left edge (x = 0) facing L: start at x <= {math.floor(-oL[-1][1])}. Starting further from the edge is fine if you stop drawing him when he is past it - or let the trot carry him to the start x first.'},
      'leap_in': {'frames': li['n'], 'touch_frame': 5, 'stand_frame': 10, 'root_start': in_root0, 'root_touch': touch, 'root_end': in_end, 'span_first_R': iR[0], 'span_first_L': iL[0],
                  'note': f'he enters {-in_root0[1]:.0f} px up and falling, front paws touch {touch[0]:.0f} px in, he stands {in_end[0]:.0f} px in (facing R; negate x for L). To have frame 0 fully off an edge at x = E: '
                          f'facing R start_x <= E - {iR[0][1]:.0f} (left screen edge: x <= {math.floor(-iR[0][1])}, he then stands at x = {math.floor(-iR[0][1]) + in_end[0]:.0f}); '
                          f'facing L start_x >= E + {-iL[0][0]:.0f} (right edge of a {W} px plate: x >= {math.ceil(W - iL[0][0])}, he stands at x = {math.ceil(W - iL[0][0]) + li["frames"]["L"][-1]["root"][0]:.0f}). '
                          'The support plane where he lands is yours to choose (counter 686, floor 798, the pavement outside): the clip only needs a level line.'},
      'total': {'flight_px': round(out_root[0] - lo['frames']['R'][3]['root'][0] + touch[0], 1), 'arc_top_px': -min(q.get('root', [0, 0])[1] for q in lo['frames']['R']),
                'note': 'the two clips are one bound cut at the top: leap_out ends 40 px up just past the top (52), leap_in starts 44 px up and falling; the part between is the gap between the two screens'},
      'msi_exit_R': {'start': [math.ceil(W - oR[-1][0]), 686], 'facing': 'R'}, 'msi_arrive_L': {'start': [math.ceil(W - iL[0][0]), 686], 'facing': 'L'},
      'z': 'in the air he is in front of the counter things and behind the mullion; while airborne skip the shadow (root y != 0), as for the hops',
    }
CROSS = _cross()
atlas = {
  'name': 'Neo', 'version': 1,
  'changes': {'1': CH1}, 'ppu': PPU, 'files': {'R': 'neo_r.png', 'L': 'neo_l.png'}, 'camera_pitch': 0.16,
  'frame': 'x,y,w,h = rect in the facing\'s atlas file (atlas px, 2 px transparent margin included). ox,oy = plate-px offset of the rect\'s top-left '
           'from the anchor: draw at (ax + ox, ay + oy), size (w/ppu, h/ppu). The anchor is his foot point on the support plane (counter top, radio top, '
           'floor). root = extra anchor offset for that frame, plate px, y down, already signed for the facing (jumps/hops). marks = plate-px offsets '
           'from the anchor: head (centre), headTop, nose, brow, tailTip (+ key for type). Facing L frames are rendered, not mirrored: his markings '
           'are rendered so the light (key above, the cool sheen and the window rim on his black fur) stays where the room\'s light is.',
  'size': size,
  'light': {
    'baked': 'the room at night with the ceiling lights ON: key from the strips above, dim green-grey wall bounce, brown counter bounce, a little cold street '
             'fill; same level as the typist and dwarf sprites, not daylight. Likeness studies (likeness.png) are the same model in daylight. He is black: what shows him is a cool blue-grey sheen on the lit fur and a cold rim from the window behind, baked in.',
    'mean_v': LIGHT[0], 'mean_s': LIGHT[1],
    'runtime': 'dim him with the room like the other sprites inside it: lights.rs dark_at(anchor) * level as a floor-coloured silhouette over the frame '
               '(dwarfs.rs) or Lights::tint on the frame at his plate position (typist.rs tw cells); near the banker\'s lamp warm_at() gives the pool.',
  },
  'clips': clips,
  'shadow': {'file': 'shadow.png', 'ppu': PPU, 'w': sw / PPU, 'h': sh / PPU, 'note': 'centre it on the anchor (ax - w/2, ay - h/2 + 1); ~0.8 wide when sitting, skip it while he is in the air'},
  'radio': {
    'anchor': RA, 'radio_rect': [820, 646, 96, 44],
    'note': 'radio clips are baked facing right only (head toward the man). A big cat on a small radio: with the anchor here his rump and some belly overhang the radio\'s left edge '
            '(820) by ~12 px, the tail hangs down past it (below the anchor plane, in front of nothing: draw him after the radio) and his nose stays left of the man\'s coat (x < 900 lying; ~905 while he stands up there). '
            'Route: walk left along the counter behind the man -> hop_up (L) onto the radio -> turn backwards (L -> R) -> radio_settle -> radio_lie.',
    'extent': [rl['ox'], rl['oy'], rl['w'] / PPU, rl['h'] / PPU],
  },
  'pet': {
    'look': 'the arm is a painted overcoat sleeve (three coat tones from typist/man.png, folds at the elbow, cuff + shirt sliver) that goes forward and '
            'left from his shoulder, low and nearly level on the plate, the elbow just under the shoulder line; the hand is 1.3x his typing hands; '
            'the body cells carry the head mirrored and tilted down-left to the cat (turn1, pet<i>).',
    'note': 'The man pets him on the radio. Cat: pet_in (3) -> pet (12, loop, 8 fps) -> pet_out (3). Man, same 8 fps: arm wd0, wd1 (left hand leaves '
            'the keys) -> rest_r + reach0..3 -> rest_r + pet<i> in step with the cat\'s pet frame i -> reach3..0 -> wd1, wd0 -> his normal idle arm cell. '
            'Body: typist idle -> turn0, turn1 -> pet<i> -> turn1, turn0. Arm cells carry absolute plate positions (px, py) and assume radio.anchor.',
    'order': ['lamp / typewriter (typist)', 'arm cells with layer=behind (where the typist\'s own arm cell goes)', 'radio (objects.rs)', 'the cat', 'man body (pet_body cell)',
              'arm cells with layer=front', 'mullion'],
    'fps': 8,
    'arm': {'file': 'pet_arm.png', 'ppu': A['ppu'], 'shoulder': A['shoulder'], 'cells': arm},
    'body': {'file': 'pet_body.png', 'ppu': 1, 'cell': [bw, bh], 'origin': [MOX + DX, MOY - PADT], 'cells': bpos, 'note': 'same cell size and origin as typist/body.png'},
    'hand_path': [[round(h[0], 1), round(h[1], 1), int(h[2])] for h in hand],
  },
  'suggest': {
    'note': 'placements tried in the bake previews (sheet.png, bottom); plate px, not binding',
    'counter_y': 686, 'floor_y': 798, 'walk_x': [935, 1860],
    'type': {'facing': 'L', 'anchor': [TYPE_X + 20, 686], 'native_x': TYPE_X, 'key_at': [round(TYPE_X + tk[0], 1), round(686 + tk[1], 1)],
             'note': f'kasim.rs sits him at anchor.x - 20, and that is where he must be: x = {TYPE_X} (native_x), facing L, in front of the lamp, right of the machine; marks.key '
                     '(the paw contact) is then on the machine\'s right end (key_at), the same spot as v3. If the - 20 is ever dropped from the code, use native_x.'},
    'sprawl_on_keys': {'facing': 'L', 'anchor': [1064, 675], 'note': 'on the machine: draw after the typewriter and the arm cell, before the man\'s body (v3: 1052; he is longer, 12 px right keeps his face out from behind the man)'},
    'boop_lamp': {'facing': 'R', 'anchor': [1050, 686], 'note': 'brow reaches the lamp stem (1106, ~668); the live code boops the man\'s right arm from x 1068 facing L - still right, the boop leans less so the brow lands where v3\'s did'},
    'radio': {'facing': 'R', 'anchor': RA},
    'cross': CROSS,
    'z': 'on the counter he is behind the man (draw before the typist body, after the wall panes / typewriter as fits); the mullion goes over everything',
  },
  'tag': 'he wears a thin dark collar with a small red bell; the name label "Neo" is drawn by the native code on hover (marks.headTop is a good place)',
}
json.dump(atlas, open(os.path.join(OUT, 'atlas.json'), 'w'), ensure_ascii=False, indent=1)

# ------------------------------------------------------------------ previews: the scene mock (plate + existing typist sprites), 2 px per plate px
def cell_of(im, sec, name):
    cw, ch = sec['cell']; x, y = sec['cells'][name]; return im.crop((x, y, x + cw, y + ch)), sec['origin'], sec['ppu']
class Scene:
    """the counter area at 2x; put(sprite RGBA at ppu p, plate x, y)"""
    def __init__(self, box):
        self.box = box; x0, y0, x1, y1 = box
        pl = Image.open(os.path.join(ROOT, 'assets', 'plate-native.png')).convert('RGBA').crop(box)
        self.im = pl.resize(((x1 - x0) * 2, (y1 - y0) * 2), Image.LANCZOS)
        self.tw = Image.open(os.path.join(TYP, 'tw.png')); self.bd = Image.open(os.path.join(TYP, 'body.png')); self.mu = Image.open(os.path.join(TYP, 'mullion.png'))
    def put(self, im, px, py, ppu=2):
        if isinstance(im, np.ndarray): im = Image.fromarray(im, 'RGBA')
        if ppu != 2: im = im.resize((int(im.width * 2 / ppu), int(im.height * 2 / ppu)), Image.LANCZOS if ppu > 2 else Image.BICUBIC)
        lay = Image.new('RGBA', self.im.size, (0, 0, 0, 0)); lay.paste(im, (int(round((px - self.box[0]) * 2)), int(round((py - self.box[1]) * 2)))); self.im.alpha_composite(lay)     # clips at the edges
    def typ(self, name): c, o, p = cell_of(self.tw, ta['tw'], name); self.put(c, o[0], o[1], p)
    def machine(self):
        for n in ('lamp', 'base0', 'paper0', 'carriage'): self.typ(n)
    def radio(self):                                     # stand-in for the runtime radio (objects.rs colours)
        b = self.box; x0, y0 = (820 - b[0]) * 2, (646 - b[1]) * 2; w, h = 96 * 2, 44 * 2
        r = Image.new('RGBA', (w, h), (0, 0, 0, 0)); d = ImageDraw.Draw(r)
        g = np.linspace(0, 1, h)[:, None]; col = (np.array([107, 69, 40]) * (1 - g) + np.array([62, 38, 20]) * g).astype(np.uint8)
        body = np.concatenate([np.repeat(col[:, None, :], w, 1), np.full((h, w, 1), 255, np.uint8)], -1)
        m = Image.new('L', (w, h), 0); ImageDraw.Draw(m).rounded_rectangle((0, 0, w - 1, h + 24), 26, fill=255)
        r.paste(Image.fromarray(body, 'RGBA'), (0, 0), m)
        d.rounded_rectangle((14, 18, 14 + 72, h - 12), 8, fill=(201, 184, 142, 255))
        for k in range(1, 6): d.line((14 + k * 12, 20, 14 + k * 12, h - 14), fill=(120, 96, 66, 255), width=2)
        d.rounded_rectangle((94, 18, w - 12, 54), 5, fill=(29, 20, 12, 255)); d.rounded_rectangle((96, 20, w - 14, 52), 4, fill=(226, 160, 82, 255))
        for kx in (108, w - 26): d.ellipse((kx - 8, h - 26, kx + 8, h - 10), fill=(42, 26, 14, 255))
        self.im.alpha_composite(r, (x0, y0))
    def body(self, name='idle0', src=None, sec=None):
        if src is None: c, o, p = cell_of(self.bd, ta['body'], name)
        else: c, o, p = cell_of(src, sec, name)
        self.put(c, o[0], o[1], p)
    def mullion(self): self.put(self.mu, ta['mullion']['origin'][0], ta['mullion']['origin'][1], 1)
    def cat(self, name, facing, i, ax, ay, shadow=True):
        r = clips[name]['frames'][facing][i]; rt = r.get('root', [0, 0])
        if shadow and not rt[1] and name not in ('jump_up', 'jump_down', 'hop_up', 'hop_down'): self.put(shd, ax + rt[0] - sw / PPU / 2, ay - sh / PPU / 2 + 1)
        a = frames[(name, facing, i)]; x0, y0, x1, y1 = bbox(a)
        self.put(a[y0:y1, x0:x1], ax + rt[0] + r['ox'] + PAD / PPU, ay + rt[1] + r['oy'] + PAD / PPU)
    def armc(self, nm):
        a = np.asarray(Image.open(os.path.join(RAW, f'arm_{nm}.png')).convert('RGBA'))
        reg = A['reg_behind'] if arm[nm]['layer'] == 'behind' else A['reg_front']; self.put(a, reg[0], reg[1], A['ppu'])
pbody = Image.open(os.path.join(OUT, 'pet_body.png')); psec = atlas['pet']['body']

def pet_scene(i, phase='pet'):
    s = Scene((770, 540, 1060, 720)); s.typ('lamp'); s.typ('base0'); s.typ('paper0'); s.typ('carriage'); s.armc('rest_r'); s.radio()
    if phase == 'pet': s.cat('pet', 'R', i, RA[0], RA[1], False); s.body(f'pet{i}', pbody, psec); s.armc(f'pet{i}')
    else: s.cat('pet_in', 'R', min(i, 2), RA[0], RA[1], False); s.body(f'turn{min(i, 1)}', pbody, psec); s.armc(f'reach{i}')
    s.mullion(); return s.im

def label(d, xy, text, sz=22, fill=(240, 232, 205), w='500'): d.text(xy, text, font=font(sz, w), fill=fill)

# ------------------------------------------------------------------ sheet.png
def clip_strip(name, facing, bg, per_row=12):
    """one clip's frames on a common box, on bg; returns an RGBA image"""
    fl = [frames[(name, facing, i)] for i in range(clips[name]['n'])]
    bb = [bbox(a) for a in fl]; x0 = min(b[0] for b in bb); y0 = min(b[1] for b in bb); x1 = max(b[2] for b in bb); y1 = max(b[3] for b in bb)
    x0 = max(0, x0 - 6); y0 = max(0, y0 - 6); x1 = min(CW, x1 + 6); y1 = min(CH, y1 + 6)
    w, h = x1 - x0, y1 - y0; n = len(fl); rows = (n + per_row - 1) // per_row; cols = min(n, per_row)
    im = Image.new('RGBA', (cols * w, rows * h), bg); d = ImageDraw.Draw(im)
    gy = AYc - y0
    for i, a in enumerate(fl):
        r, c = divmod(i, per_row)
        if gy < h: d.line((c * w, r * h + gy, c * w + w, r * h + gy), fill=tuple(int(v * 0.86) for v in bg[:3]) + (255,), width=1)
        im.alpha_composite(Image.fromarray(a[y0:y1, x0:x1], 'RGBA'), (c * w, r * h))
    return im
WALL, NIGHT, INK = (207, 205, 152, 255), (22, 34, 44, 255), (30, 27, 24, 255)
blocks = []
SHEET_ORDER = ['stand', 'walk', 'trot', 'turn', 'sit_down', 'sit', 'sit_blink', 'loaf_down', 'loaf', 'curl_down', 'sleep', 'stretch', 'boop', 'type', 'sprawl_down', 'sprawl',
               'jump_up', 'jump_down', 'hop_up', 'hop_down', 'radio_settle', 'radio_lie', 'pet_in', 'pet', 'pet_out', 'leap_out', 'leap_in', 'look_side']
for k, name in enumerate(SHEET_ORDER):
    c = clips[name]; bg = WALL if k % 2 == 0 else NIGHT
    st_ = clip_strip(name, 'R', bg)
    if 'L' in c['facings']:                              # Neo's sheet shows both facings: R | L
        sl = clip_strip(name, 'L', bg); both = Image.new('RGBA', (st_.width + 24 + sl.width, max(st_.height, sl.height)), INK)
        both.alpha_composite(st_, (0, 0)); both.alpha_composite(sl, (st_.width + 24, 0)); st_ = both
    blocks.append((f"{name}   ·   {c['n']} frames @ {c['fps']} fps{'  loop' if c['loop'] else ''}{'   ·   R | L' if len(c['facings']) > 1 else '   ·   R only'}"
                   + (f"   ·   stride {c['stride']} px" if c.get('stride') else '') + (f"   ·   height {c['height']} px" if c.get('height') else ''), st_))
# the crossing: both clips on one counter line, root motion applied; frames spread out (GAPX extra px per frame) so they do not cover each other
def leap_strip(facing='R', GAPX=96):
    nO, nI = lo['n'], li['n']; span = lambda cl, i: cl['frames'][facing][i].get('root', [0, 0])
    Wp = GAPX * (nO + nI) + 260 + 200 + 170 + 120; Hp = 240
    im = Image.new('RGBA', (Wp * 2, Hp * 2), NIGHT); d = ImageDraw.Draw(im); gy = 200
    d.rectangle((0, gy * 2, im.width, im.height), fill=(92, 52, 30, 255)); d.line((0, gy * 2, im.width, gy * 2), fill=(150, 96, 60, 255), width=2)
    def put(cl, name, i, ax):
        r = cl['frames'][facing][i]; rt = r.get('root', [0, 0]); a = frames[(name, facing, i)]; x0, y0, x1, y1 = bbox(a)
        if not rt[1]: sh_ = Image.fromarray(shd, 'RGBA'); lay = Image.new('RGBA', im.size, (0, 0, 0, 0)); lay.paste(sh_, (int((ax + rt[0] - sw / PPU / 2) * 2), int((gy - sh / PPU / 2 + 1) * 2))); im.alpha_composite(lay)
        lay = Image.new('RGBA', im.size, (0, 0, 0, 0)); lay.paste(Image.fromarray(a[y0:y1, x0:x1], 'RGBA'), (int(round((ax + rt[0] + r['ox']) * 2)) + PAD, int(round((gy + rt[1] + r['oy']) * 2)) + PAD)); im.alpha_composite(lay)
        label(d, (int((ax + rt[0]) * 2) - 30, gy * 2 + 14), f"{i}   root {rt[0]:.0f}, {rt[1]:.0f}", 17, (236, 222, 190))
    for i in range(nO): put(lo, 'leap_out', i, 110 + i * GAPX)
    ex = 110 + nO * GAPX + 215; d.rectangle((ex * 2 - 6, 0, ex * 2 + 6, im.height), fill=(8, 8, 8, 255)); label(d, (ex * 2 + 16, 14), 'the edge  ·  the other screen', 22, (236, 222, 190))
    label(d, (20, 14), 'leap_out  ·  frames spread 96 px apart for the sheet; the heights and the root numbers are the real ones', 22, (236, 222, 190))
    for i in range(nI): put(li, 'leap_in', i, ex + 110 + i * GAPX)
    return im
blocks.insert(0, (f"THE CROSSING  ·  leap_out ({lo['n']} @ {lo['fps']} fps) then, on the other screen, leap_in ({li['n']} @ {li['fps']} fps)  ·  one bound cut at the top: {CROSS['total']['flight_px']:.0f} px of flight, {CROSS['total']['arc_top_px']:.0f} px high  ·  planted paws do not slide", leap_strip()))
# facing left samples
ls = [('walk', 0), ('walk', 6), ('trot', 3), ('sit', 0), ('loaf', 0), ('sleep', 0), ('stretch', 4), ('type', 2), ('sprawl', 0), ('boop', 4), ('jump_up', 4), ('leap_out', 5), ('leap_in', 5), ('look_side', 4)]
tiles = []
for nm, i in ls:
    a = frames[(nm, 'L', i)]; x0, y0, x1, y1 = bbox(a); tiles.append(Image.fromarray(a[max(0, y0 - 6):y1 + 6, max(0, x0 - 6):x1 + 6], 'RGBA'))
lw = sum(t.width for t in tiles); lh = max(t.height for t in tiles); Ls = Image.new('RGBA', (lw, lh), WALL); x = 0
for t in tiles: Ls.alpha_composite(t, (x, lh - t.height)); x += t.width
blocks.append(('facing left samples (rendered, not mirrored: the key light, the sheen and the window rim stay where the room\'s light is)', Ls))
# the petting scene: reach + 12 pet frames in the room
pt = [pet_scene(i, 'reach') for i in range(4)] + [pet_scene(i) for i in range(12)]
pw, ph_ = pt[0].size; Ps = Image.new('RGBA', (8 * pw, 2 * ph_), INK)
for i, t in enumerate(pt): Ps.alpha_composite(t, ((i % 8) * pw, (i // 8) * ph_))
blocks.append(('on the radio, the man pets him: reach0..3 then pet0..11 (cat pet + pet_body + pet_arm over the plate; the radio is a stand-in for the runtime one)', Ps))
# him in the room, a few places
SG = atlas['suggest']
def room(*cats):
    sc = Scene((780, 510, 1345, 720)); sc.machine(); sc.typ('idle'); sc.radio()
    for c in cats: sc.cat(*c)
    sc.body(); sc.mullion(); return sc.im
rooms = [room(('walk', 'L', 3, 1280, 686), ('sit', 'R', 0, 1168, 686), ('radio_lie', 'R', 0, RA[0], RA[1], False)),
         room(('type', 'L', 2, TYPE_X, 686), ('loaf', 'L', 0, 1262, 686)),
         room(('sprawl', 'L', 0, SG['sprawl_on_keys']['anchor'][0], SG['sprawl_on_keys']['anchor'][1], False), ('stand', 'R', 0, 1235, 686)),
         room(('boop', 'L', 4, 1068, 686), ('sleep', 'R', 0, 1250, 686))]
Rm = Image.new('RGBA', (rooms[0].width * 4, rooms[0].height), INK)
for i, r in enumerate(rooms): Rm.alpha_composite(r, (i * r.width, 0))
def edge_scene(name, facing, i, ax):
    sc = Scene((1560, 530, 1920, 720)); sc.cat(name, facing, i, ax, 686); sc.mullion()
    d_ = ImageDraw.Draw(sc.im); label(d_, (10, 8), f'{name} {facing} {i}', 20, (30, 27, 24)); return sc.im
ex_x = CROSS['msi_exit_R']['start'][0]; in_x = CROSS['msi_arrive_L']['start'][0]
es = [edge_scene('leap_out', 'R', i, ex_x) for i in (0, 2, 3, 5, 7, 9)] + [edge_scene('leap_in', 'L', i, in_x) for i in (1, 3, 5, 6, 8, 10)]
Es = Image.new('RGBA', (es[0].width * 6, es[0].height * 2), INK)
for i, e_ in enumerate(es): Es.alpha_composite(e_, ((i % 6) * e_.width, (i // 6) * e_.height))
blocks.append((f'msi, the right end of the counter, true positions (2 px per plate px; the screen edge is the right edge of each tile)  ·  top: leaving for monster, leap_out R from x {ex_x}  ·  bottom: coming back, leap_in L from x {in_x}', Es))
Es.convert('RGB').save(os.path.join(RAW, 'preview_cross.png'))
blocks.append((f'in the room (plate + typist sprites + a stand-in radio, 2 px per plate px): walking, sitting, on the radio  |  patting the keys from x {TYPE_X}, loafing  |  across the machine, standing  |  boop at the man\'s arm (x 1068), asleep', Rm))
Ps.convert('RGB').save(os.path.join(RAW, 'preview_pet.png')); Rm.convert('RGB').save(os.path.join(RAW, 'preview_room.png'))    # loose copies for a close look
port = Image.fromarray(down(os.path.join(RAW, 'study_portrait.png'), 2), 'RGBA')
Wd = max(b[1].width for b in blocks) + 40; Ht = 150 + sum(b[1].height + 46 for b in blocks) + 20
sheet = Image.new('RGBA', (Wd, Ht), INK); d = ImageDraw.Draw(sheet)
label(d, (20, 14), 'NEO', 64, (196, 214, 120), '600')
label(d, (230, 26), f"n4-office cat  ·  {sum(c['n'] * len(c['facings']) for c in clips.values())} frames  ·  ppu {PPU}  ·  "
      f"{size['nose_to_rump']:.0f} px nose to rump, {size['ears_height']:.0f} px tall with ears (plate px)  ·  tools/bake_neo.mjs", 24)
label(d, (230, 62), f"v{atlas['version']}  ·  the New4 office cat (Kasım's rig, his own look)  ·  solid black semi-longhair: rusty undercoat, cool blue-grey sheen + window rim so he reads at night  ·  chest ruff, cheek fluff, britches, toe tufts  ·  bushy plume tail carried up  ·  pale yellow-green eyes under low judging lids, black nose, long white whiskers  ·  tufted ears  ·  thin dark collar + small red bell   ·   lit for the room at night (mean V {LIGHT[0]:.2f})", 20, (190, 182, 160))
y = 110
for title, im in blocks:
    label(d, (20, y), title, 22); y += 34; sheet.alpha_composite(im, (20, y)); y += im.height + 12
sheet.convert('RGB').save(os.path.join(OUT, 'sheet.png'), optimize=True)

# ------------------------------------------------------------------ likeness.png: the two photos of Neo beside the model
from PIL import ImageOps
def fit(im, w, h, bg, bottom=False):
    k = min(w / im.width, h / im.height); im = im.resize((max(1, int(im.width * k)), max(1, int(im.height * k))), Image.LANCZOS)
    out = Image.new('RGBA', (w, h), bg); out.alpha_composite(im.convert('RGBA'), ((w - im.width) // 2, h - im.height if bottom else (h - im.height) // 2)); return out
def photo(fn, box):
    try: return ImageOps.exif_transpose(Image.open(os.path.join(UP, fn))).convert('RGBA').crop(box)
    except Exception as e: print('likeness: photo missing', fn, e); return Image.new('RGBA', (400, 400), (60, 60, 60, 255))
def study(key, bg): return Image.fromarray(down(os.path.join(RAW, f'study_{key}.png'), 2), 'RGBA')
PAIRS = [
  ('stool', photo('a95d0720-image.jpg', (150, 640, 1179, 2230)), '19 May 2025: on the stool, from above', (206, 204, 198, 255),
   'solid black semi-longhair, a soft ragged outline; the big plume tail up behind him; the judging half-lidded pale yellow-green eyes; a thin dark collar with a small red bell under the ruff; brown in the fur where the light hits'),
  ('face', photo('356509e6-image.jpg', (180, 430, 1179, 1430)), '12 Jun 2025: lying, the face close', (176, 170, 160, 255),
   'tufted ears with dark skin and grey furnishings, cheek fluff, a short black face, black nose leather, long white whiskers, pale chartreuse eyes with big pupils under low lids, the head tipped'),
]
TW = 640; G = 16; LH = 19
def wraptext(t, n=72):
    out, line = [], ''
    for wd in t.split(' '):
        if len(line) + len(wd) + 1 > n: out.append(line); line = wd
        else: line = (line + ' ' + wd).strip()
    return out + [line]
def head_tile(name, facing, i, R=34):
    a = down(os.path.join(RAW, f'{name}_{facing}_{i}.png')); hm = M['clips'][name]['frames'][facing][i]['marks']['head']
    cx = (hm[0] - VX) * PPU; cy = (VY + VH - hm[1]) * PPU - 6
    im = Image.fromarray(a, 'RGBA').crop((int(cx - R * PPU), int(cy - R * PPU), int(cx + R * PPU), int(cy + R * PPU)))
    bg = Image.new('RGBA', im.size, (38, 44, 42, 255)); bg.alpha_composite(im); return bg.resize((im.width * 3, im.height * 3), Image.LANCZOS)
STRIP = [('sit', 'R', 0), ('sit', 'L', 0), ('stand', 'R', 0), ('walk', 'L', 3), ('loaf', 'L', 0), ('look_side', 'R', 4), ('type', 'L', 2), ('sleep', 'R', 0)]
heads = [head_tile(*s) for s in STRIP]; SW = heads[0].width; SGp = 10
extra = [('q', 'three-quarter, standing, daylight', (190, 190, 186, 255)), ('side', 'the sprite view, daylight', (190, 190, 186, 255)), ('portrait', 'the sprite view, the room at night', (36, 42, 46, 255))]
BW = max(4 * (TW + G) - G, len(STRIP) * (SW + SGp) - SGp) + 48
Y0 = 76; Y1 = Y0 + TW + 8; Y2 = Y1 + 5 * LH + 14; Y3 = Y2 + TW + 30; BH = Y3 + 34 + SW + 40
board = Image.new('RGBA', (BW, BH), INK); d = ImageDraw.Draw(board)
label(d, (24, 12), 'NEO  ·  the New4 office cat', 44, (196, 214, 120), '600')
label(d, (720, 26), "top: the owner's two photos of Neo, each beside the baked model at about the same angle, in daylight  ·  bottom: more model views and his head in the sprite frames (night light)", 22)
for k, (key, ph, date, bgc, cap) in enumerate(PAIRS):
    x = 24 + k * 2 * (TW + G)
    board.alpha_composite(fit(ph, TW, TW, (12, 12, 12, 255)), (x, Y0)); board.alpha_composite(fit(study(key, bgc), TW, TW, bgc), (x + TW + G, Y0))
    d.rectangle((x, Y0, x + 470, Y0 + 28), fill=(12, 12, 12)); label(d, (x + 8, Y0 + 3), f'photo  ·  {date}', 18, (255, 255, 255))
    d.rectangle((x + TW + G, Y0, x + TW + G + 160, Y0 + 28), fill=INK[:3]); label(d, (x + TW + G + 8, Y0 + 3), 'model', 18, (196, 214, 120))
    for j, ln in enumerate(wraptext(cap, 150)): label(d, (x, Y1 + j * LH), ln, 15, (200, 192, 170))
for k, (key, cap, bgc) in enumerate(extra):
    x = 24 + k * (TW + G); board.alpha_composite(fit(study(key, bgc), TW, TW, bgc, True), (x, Y2))
    d.rectangle((x, Y2, x + 380, Y2 + 28), fill=INK[:3]); label(d, (x + 8, Y2 + 3), f'model  ·  {cap}', 18, (196, 214, 120))
label(d, (24, Y3), 'in the room: his head in the sprite frames, night light, 6 screen px per plate px  ·  ' + '   '.join(f'{n} {f}{i}' for n, f, i in STRIP), 18, (200, 192, 170))
for k, t in enumerate(heads): board.alpha_composite(t, (24 + k * (SW + SGp), Y3 + 30))
board.convert('RGB').save(os.path.join(OUT, 'likeness.png'), optimize=True)

# ------------------------------------------------------------------ night readability: on dark crops of the plate
def night_scene():
    tiles = []
    # the counter (top y 686): right end, away from the lamp, and in front of the man
    sc = Scene((1180, 560, 1560, 720)); sc.cat('stand', 'R', 0, 1250, 686); sc.cat('sit', 'L', 0, 1360, 686); sc.cat('walk', 'L', 3, 1480, 686); sc.mullion(); tiles.append(sc.im)
    sc = Scene((1560, 560, 1920, 720)); sc.cat('loaf', 'R', 0, 1640, 686); sc.cat('trot', 'R', 3, 1790, 686); tiles.append(sc.im)
    # the shop floor and the pavement: he is drawn 1.45x out there (street.rs K)
    def street(box, items):
        sc = Scene(box)
        for nm, fc, i, ax, ay, k in items:
            r = clips[nm]['frames'][fc][i]; a = frames[(nm, fc, i)]; x0, y0, x1, y1 = bbox(a)
            im = Image.fromarray(a[y0:y1, x0:x1], 'RGBA'); im = im.resize((int(im.width * k), int(im.height * k)), Image.LANCZOS)
            s_ = Image.fromarray(shd, 'RGBA').resize((int(sw * k), int(sh * k))); sc.put(s_, ax - sw / PPU / 2 * k, ay - sh / PPU / 2 * k + 1)
            sc.put(im, ax + (r['ox'] + PAD / PPU) * k, ay + (r['oy'] + PAD / PPU) * k)
        return sc.im
    tiles.append(street((640, 760, 1020, 960), [('sit', 'R', 0, 760, 798, 1.0), ('stand', 'L', 0, 900, 936, 1.45)]))
    tiles.append(street((1100, 800, 1560, 1000), [('walk', 'R', 2, 1220, 936, 1.45), ('loaf', 'L', 0, 1420, 936, 1.45)]))
    W_ = max(t.width for t in tiles); H_ = sum(t.height for t in tiles) + 8 * len(tiles)
    im = Image.new('RGBA', (W_, H_), INK); y_ = 0
    for t in tiles: im.alpha_composite(t, (0, y_)); y_ += t.height + 8
    return im
night_scene().convert('RGB').save(os.path.join(RAW, 'preview_night.png'))

nfr = sum(c['n'] * len(c['facings']) for c in clips.values())
print(f"neo: {nfr} frames, atlases {pages['R'].image().size} {pages['L'].image().size}, arm cells {len(arm)}, body cells {len(body)}, size {size}")
