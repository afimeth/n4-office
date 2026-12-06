#!/usr/bin/env python3
"""Neo's copy of tools/kasim_eyes.py: find Neo's open eyes in every atlas frame (pale yellow-green iris + dark pupil near
the head mark) and write assets/neo/eyes.json: {clip: {facing: [[ [x,y,r], ... ] per frame]}} in plate px relative to the anchor
(same space as marks). Closed eyes (sleep, blink, pet) give []. Used by kasim.rs for the night eye-shine."""
import json, colorsys, sys
from PIL import Image
from collections import deque
import os
A = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), 'assets', 'neo') + '/'
a = json.load(open(A + 'atlas.json')); ppu = a['ppu']
ims = {k: Image.open(A + v).convert('RGBA') for k, v in a['files'].items()}

def iris(p):
    r, g, b, al = p
    if al < 200: return False
    h, s, v = colorsys.rgb_to_hsv(r / 255, g / 255, b / 255); h *= 360
    return 45 <= h <= 115 and 0.14 <= s <= 0.6 and 0.16 <= v <= 0.8 and g >= r * 0.92

def eyes(f, im):
    cr = im.crop((f['x'], f['y'], f['x'] + f['w'], f['y'] + f['h'])); W, H = cr.size; px = cr.load()
    m = f['marks']; hx, hy = m['head']; bx, by = m['brow']; nx, ny = m['nose']
    cx, cy = (hx - f['ox']) * ppu, (hy - f['oy']) * ppu
    rad = 34 * ppu / 2 * 2  # search radius around the head centre, atlas px
    seen = set(); blobs = []
    for y in range(max(0, int(cy - rad)), min(H, int(cy + rad))):
        for x in range(max(0, int(cx - rad)), min(W, int(cx + rad))):
            if (x, y) in seen or not iris(px[x, y]): continue
            q = deque([(x, y)]); seen.add((x, y)); pts = []
            while q:
                u, w = q.popleft(); pts.append((u, w))
                for du, dw in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                    U, Wv = u + du, w + dw
                    if 0 <= U < W and 0 <= Wv < H and (U, Wv) not in seen and iris(px[U, Wv]): seen.add((U, Wv)); q.append((U, Wv))
            if len(pts) >= 6: blobs.append(pts)
    out = []
    for pts in blobs:
        xs = [p[0] for p in pts]; ys = [p[1] for p in pts]
        w, h = max(xs) - min(xs) + 1, max(ys) - min(ys) + 1
        if w > 22 or h > 16 or w < 3: continue          # not an eye (fur patch / collar)
        # a real open eye has a dark pupil with iris on both sides of it (closed lids / shaded fur do not)
        ps = set(pts); pupil = 0
        for y in range(min(ys), max(ys) + 1):
            for x in range(min(xs), max(xs) + 1):
                r, g, b, al = px[x, y]
                if al > 200 and max(r, g, b) < 40 and any((x - d, y) in ps for d in range(1, 5)) and any((x + d, y) in ps for d in range(1, 5)): pupil += 1
        if pupil < 2: continue
        ex, ey = (min(xs) + max(xs)) / 2, (min(ys) + max(ys)) / 2
        # must lie between brow and nose height-ish (plate px), i.e. on the face
        pyy = ey / ppu + f['oy']
        if not (min(by, ny) - 9 <= pyy <= max(by, ny) + 4): continue
        out.append([round(ex / ppu + f['ox'], 2), round(pyy, 2), round(max(w, h) / ppu / 2, 2), len(pts)])
    out.sort(key=lambda e: -e[3]); out = out[:2]
    return sorted(out)  # [x, y, r, pixels]; pixels drop out after smoothing

from collections import Counter
def smooth(frames, E):
    """steady eye count through a clip: a frame that lost the far eye (or a lone frame that lost both) borrows it from
    the nearest frame that has it, moved with the head mark, so the night shine never flickers between frames"""
    n = len(E); cnt = Counter(len(e) for e in E if e)
    if not cnt: return E
    opened = sum(cnt.values())
    maj = 2 if cnt.get(2, 0) >= 0.4 * opened else 1
    # one-eye clips: keep only the near (bigger) eye where a far one was caught now and then
    E = [sorted(sorted(e, key=lambda k: -k[3])[:maj]) for e in E]
    out = [list(e) for e in E]
    for i in range(n):
        e = E[i]
        lone0 = not e and n > 2 and E[(i - 1) % n] and E[(i + 1) % n]
        if not (lone0 or 0 < len(e) < maj): continue
        js = sorted((j for j in range(n) if len(E[j]) == maj), key=lambda j: min(abs(j - i), n - abs(j - i)))
        if not js: continue
        j = js[0]; hi = frames[i]['marks']['head']; hj = frames[j]['marks']['head']; d = (hi[0] - hj[0], hi[1] - hj[1])
        moved = [[round(x + d[0], 2), round(y + d[1], 2), r, n_] for x, y, r, n_ in E[j]]
        if e:  # keep what was found, add the missing one(s) from the neighbour
            keep = list(e)
            for m in moved:
                if all(abs(m[0] - k[0]) > 3 for k in keep): keep.append(m)
            out[i] = sorted(keep)[:maj]
        else: out[i] = moved
    return out

res = {}; stats = {}
for clip, c in a['clips'].items():
    res[clip] = {}
    for fc, frames in c['frames'].items():
        res[clip][fc] = [[e[:3] for e in fr] for fr in smooth(frames, [eyes(f, ims[fc]) for f in frames])]
        stats[clip + '/' + fc] = ''.join(str(len(e)) for e in res[clip][fc])
json.dump({'note': __doc__, 'eyes': res}, open(A + 'eyes.json', 'w'))
for k, v in stats.items(): print(f'{k:18} {v}')
