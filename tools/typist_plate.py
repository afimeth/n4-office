#!/usr/bin/env python3
"""Typist bake, step 1: take the painted man out of the plate and keep him as a cut-out.
   python3 tools/typist_plate.py            (from the crate root; reads n4-termwall/plate.jpg like bake.py)
Writes assets/plate-native.png (same bake as tools/bake.py, man painted out BEFORE the grain so the grain stays the
original seed-7 texture everywhere), assets/typist/man.png (RGBA cut-out of the painted man, plate coords at MAN_BOX,
edge colours pulled from his inside so he can stand on any background) and assets/typist/mullion.png (the window
mullion in front of him, redrawn over the moved man). The original plate-native is kept as plate-native.v1-preTypist.png."""
import os, sys, json, numpy as np
from PIL import Image, ImageDraw, ImageFilter
from scipy import ndimage as ndi
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = sys.argv[1] if len(sys.argv) > 1 else os.path.expanduser('~/Projects/n4-termwall/plate.jpg')
A = os.path.join(ROOT, 'assets'); T = os.path.join(A, 'typist'); os.makedirs(T, exist_ok=True)
W, H = 1920, 1080
MAN_BOX = (938, 553, 1064, 798)              # x0 y0 x1 y1 (exclusive) around the painted man + notepad
SCREEN_X = 997                               # left edge of the dark wall screen (painted)
TOP = 686                                    # counter top edge row
MULL = (929, 941)                            # mullion columns [x0, x1)

def prebake(src):
    """tools/bake.py up to (not including) the grain, verbatim"""
    plate = Image.open(src).convert('RGB').resize((W, H))
    p = plate.copy()
    p.paste(plate.crop((826, 596, 910, 636)).resize((88, 56), Image.BICUBIC), (824, 634))
    p.paste(plate.crop((1836, 470, 1876, 692)).resize((112, 222), Image.BICUBIC), (1726, 470))
    d = ImageDraw.Draw(p, 'RGBA')
    d.rectangle((1722, 680, 1877, 691), fill=(27, 29, 26, 255)); d.rectangle((1722, 680, 1877, 681), fill=(255, 250, 220, 26))
    d.rounded_rectangle((1727, 471, 1872, 686), 4, fill=(20, 21, 19, 255)); d.rectangle((1727, 473, 1728, 684), fill=(255, 250, 220, 31))
    d.rectangle((1734, 478, 1865, 683), fill=(6, 8, 7, 255))
    return np.asarray(p).astype(np.float32) / 255

def grain(a):
    rng = np.random.default_rng(7); n = np.tile(rng.random((256, 256), dtype=np.float32), (H // 256 + 1, W // 256 + 1))[:H, :W, None]
    ov = np.where(a < .5, 2 * a * n, 1 - 2 * (1 - a) * (1 - n)); return a * (1 - .035) + ov * .035

def clean(a):
    """the room behind him, rebuilt from what is around him (separable fits + borrowed brush texture)"""
    x0, y0, x1, y1 = MAN_BOX
    b = a.copy()
    rows = slice(545, 553)
    # wall + screen above the counter: column profile from the rows over his head, row profile from beside him
    Ax = a[rows, :, :].mean(0)                                   # (W,3)
    Bw = a[:, 920:928].mean(1); Bs = a[:, 1066:1076].mean(1)     # left of the mullion (wall), right of him (screen)
    Bw0 = a[rows, 920:928].mean((0, 1)); Bs0 = a[rows, 1066:1076].mean((0, 1))
    for y in range(y0, TOP):
        for x in range(x0, x1):
            if x < SCREEN_X: b[y, x] = Ax[x] + (Bw[y] - Bw0)
            else: b[y, x] = Ax[x] + (Bs[y] - Bs0)
    # counter top + front: per row, linear between left (beyond the mullion) and right (past the notepad) + texture
    L = a[:, 921:928].mean(1); R = a[:, 1066:1074].mean(1)
    don = a[:, 1066:1066 + (x1 - x0)]                            # donor strip of the same counter, right of him
    dl = don[:, :4].mean(1, keepdims=True); dr = don[:, -4:].mean(1, keepdims=True)
    k = np.linspace(0, 1, x1 - x0)[None, :, None]
    resid = don - (dl * (1 - k) + dr * k)
    resid = ndi.gaussian_filter(resid, (0.6, 0.6, 0))           # brush texture only, not the grain
    for y in range(TOP - 1, y1):
        kk = np.linspace(0, 1, x1 - x0)[:, None]
        b[y, x0:x1] = L[y] * (1 - kk) + R[y] * kk + resid[y] * 0.9
    return b.clip(0, 1)

def main():
    pre = prebake(SRC)
    orig = (grain(pre).clip(0, 1) * 255).astype(np.uint8)
    cur = os.path.join(A, 'plate-native.png'); bak = os.path.join(A, 'plate-native.v1-preTypist.png')
    if not os.path.exists(bak): Image.open(cur).save(bak)
    bg = clean(pre)
    x0, y0, x1, y1 = MAN_BOX
    # the man: where the original differs from the rebuilt room (inside the box), cleaned up
    # region-wise: over the cream wall he is anything clearly darker/browner; over the dark screen the coat is bluer and
    # lighter than the green-black glass; over the counter the coat is dark and not orange
    P = ndi.median_filter(pre[y0:y1, x0:x1], size=(3, 3, 1)); B = bg[y0:y1, x0:x1]
    yy, xx = np.mgrid[y0:y1, x0:x1]
    dist = np.abs(P - B).sum(2)
    lum = P.mean(2); rb = P[..., 0] - P[..., 2]; bgd = P[..., 2] - P[..., 1]
    wall = (yy < TOP) & (xx < SCREEN_X); scr = (yy < TOP) & (xx >= SCREEN_X); ctr = yy >= TOP
    m = (wall & (dist > 0.30)) | (scr & ((dist > 0.085) | (bgd > 0.012) | ((rb > 0.1) & (P[..., 0] > 0.2)))) | (ctr & (rb < 0.09) & (lum < 0.24))
    m &= ~((yy < 566) & (xx >= 994) & (xx <= 999) & (rb < 0.1))
    m = ndi.binary_closing(m, iterations=2); m = ndi.binary_fill_holes(m); m = ndi.binary_opening(m, iterations=1)
    lab, n = ndi.label(m); sizes = ndi.sum(m, lab, range(1, n + 1)); m = lab == (1 + int(np.argmax(sizes)))
    # the notepad on the counter is not him
    note = np.zeros_like(m); note[TOP - 2 - y0:695 - y0, 1043 - x0:] = True
    m &= ~(note & ~ndi.binary_erosion(m, iterations=3))
    # soft edge: 1 px feather of a slightly smoothed silhouette
    soft = ndi.gaussian_filter(m.astype(np.float32), 0.7)
    alpha = np.clip((soft - 0.25) / 0.5, 0, 1)
    # where the man was, the room; a 2 px blend at the box border so no seam
    full = pre.copy()
    wbox = np.zeros((H, W), np.float32); wbox[y0:y1, x0:x1] = 1
    wbox = ndi.gaussian_filter(wbox, 1.0) * (ndi.binary_dilation(wbox > 0, iterations=3))
    wbox[y0:y1, x0:x1] = np.maximum(wbox[y0:y1, x0:x1], ndi.binary_dilation(m, iterations=4).astype(np.float32))
    wbox[:, MULL[0]:MULL[1]] = 0                                 # the mullion is untouched
    full = pre * (1 - wbox[..., None]) + bg * wbox[..., None]
    out = (grain(full).clip(0, 1) * 255).astype(np.uint8)
    Image.fromarray(out).save(cur, optimize=True)
    # his left side was cut straight by the mullion: rebuild it as the mirror of his right contour (around his head's
    # centre line), filled with coat columns reflected from just inside; trim the painted hand at his right hip
    # (the typing arm replaces it)
    PAD = 20
    h, w = m.shape
    mm = np.zeros((h, w + PAD), bool); mm[:, PAD:] = m
    rgb = np.zeros((h, w + PAD, 3), np.float32); rgb[:, PAD:] = orig[y0:y1, x0:x1]
    C = 988 - x0 + PAD
    xr_all = np.array([np.where(mm[i])[0].max() if mm[i].any() else -1 for i in range(h)], np.float32)
    for yy_ in range(h):                                         # trim the painted hand at his right hip
        y_abs = y0 + yy_
        if 662 <= y_abs <= 694:
            cut = 1041 - x0 + PAD + int(round(2 * np.sin((y_abs - 662) / 32 * np.pi)))
            mm[yy_, cut:] = False; xr_all[yy_] = min(xr_all[yy_], cut - 1)
    xr_s = ndi.median_filter(xr_all, size=9)
    P0 = orig[y0:y1, x0:x1].astype(np.float32) / 255
    coat = (P0.mean(2) < 0.22) & (np.abs(P0[..., 0] - P0[..., 2]) < 0.06)
    seam = {}                                                    # row -> (xl, xc) of the rebuilt left side
    for yy_ in range(h):
        y_abs = y0 + yy_
        if y_abs < 606 or xr_s[yy_] < 0: continue
        xl = int(round(2 * C - xr_s[yy_]))
        xl = max(xl, C - 62)
        # first solid coat column right of the mullion (padded coords)
        xc = None
        for x in range(MULL[1] - x0 + 2, w - 4):
            if coat[yy_, x:x + 3].all(): xc = x + PAD; break
        if xc is None or xl >= xc: continue
        seam[yy_] = (xl, xc)
        for x in range(xl, xc):
            mm[yy_, x] = True
            rgb[yy_, x] = rgb[yy_, min(xc + (xc - x) + 1, w + PAD - 1)]
    # v2 (2026-12-01): the mirrored strip read flat and kept a 1-px brown/light seam where the mullion's antialiased
    # edge met the coat. Rebuild the whole strip (through 4 px past the seam) as: the row's coat colour x the right
    # half's low-frequency shading mirrored about his centre line (folds, the contour turning away) + fine brush
    # texture translated (not mirrored) from 40 px further right, cross-faded into the original over 5 px.
    if seam:
        cm = mm & ~np.isnan(rgb[..., 0])
        lum = rgb.mean(2)
        g = lambda a, s: ndi.gaussian_filter(a, s)
        wsum = g(cm.astype(np.float32), 2.5); G = g(lum * cm, 2.5) / np.maximum(wsum, 1e-3)
        low = np.stack([g(rgb[..., k] * cm, 1.6) / np.maximum(g(cm.astype(np.float32), 1.6), 1e-3) for k in range(3)], -1)
        tex = rgb - low                                          # brush texture only
        src = rgb.copy()
        for yy_, (xl, xc) in seam.items():
            mid = [x for x in range(C - 12, C + 28) if cm[yy_, x]]
            if len(mid) < 6: continue
            col = np.median(src[yy_, mid], 0); base = np.median(lum[yy_, mid])
            for x in range(xl, min(xc + 9, w + PAD)):
                xm = min(2 * C - x, w + PAD - 1)
                ratio = np.clip(G[yy_, xm] / max(base, 1e-3), 0.55, 1.35) if cm[yy_, xm] else 1.0
                ratio *= 0.8 + 0.2 * min(1.0, (x - xl) / 9)      # the outer contour turns away from the light
                xt = min(x + 40, w + PAD - 1)
                new = col * ratio + tex[yy_, xt] * 0.9
                k = 1.0 if x <= xc + 3 else max(0.0, 1 - (x - xc - 3) / 5)
                rgb[yy_, x] = new * k + src[yy_, x] * (1 - k)
    m = ndi.binary_opening(ndi.binary_closing(mm, iterations=1), iterations=1)
    soft = ndi.gaussian_filter(m.astype(np.float32), 0.7); alpha = np.clip((soft - 0.25) / 0.5, 0, 1)
    solid = ndi.binary_erosion(m, iterations=2)
    _, (iy, ix) = ndi.distance_transform_edt(~solid, return_indices=True)
    edge = ~solid
    rgb[edge] = rgb[iy[edge], ix[edge]]
    man = np.dstack([rgb, alpha * 255]).astype(np.uint8)
    Image.fromarray(man, 'RGBA').save(os.path.join(T, 'man.png'), optimize=True)
    # mullion strip (plate coords MULL x 553..798) with a 1 px soft edge each side
    mu = orig[y0:y1, MULL[0] - 1:MULL[1] + 1].astype(np.uint8)
    al = np.full(mu.shape[:2], 255, np.uint8); al[:, 0] = 110; al[:, -1] = 110
    Image.fromarray(np.dstack([mu, al]), 'RGBA').save(os.path.join(T, 'mullion.png'), optimize=True)
    meta = {"man_origin": [x0 - PAD, y0], "man_box": MAN_BOX, "mullion": [MULL[0] - 1, y0, MULL[1] + 1, y1], "head_top": 558}
    json.dump(meta, open(os.path.join(T, 'plate.json'), 'w'), indent=1)
    print('plate patched; man', man.shape, 'mask px', int(m.sum()))

main()
