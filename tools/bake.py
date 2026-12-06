#!/usr/bin/env python3
"""Bake the static layers of the New4 office painting (same geometry as n4-termwall/office.html).
plate-native.png: plate + painted-out CRT/door + X display body + grain   (1920x1080, opaque)
glow.png:         screen/X glows, glass reflection, pane bezels          (1920x1080, RGBA, plate coords)
vignette.png:     screen-space vignette                                   (1920x1080, RGBA)"""
import sys, numpy as np
from PIL import Image, ImageDraw
SRC = sys.argv[1]; OUT = sys.argv[2]
W, H = 1920, 1080
plate = Image.open(SRC).convert('RGB').resize((W, H))
p = plate.copy()
p.paste(plate.crop((826, 596, 910, 636)).resize((88, 56), Image.BICUBIC), (824, 634))      # CRT painted out
p.paste(plate.crop((1836, 470, 1876, 692)).resize((112, 222), Image.BICUBIC), (1726, 470))  # door painted out
d = ImageDraw.Draw(p, 'RGBA')
d.rectangle((1722, 680, 1877, 691), fill=(27, 29, 26, 255)); d.rectangle((1722, 680, 1877, 681), fill=(255, 250, 220, 26))
d.rounded_rectangle((1727, 471, 1872, 686), 4, fill=(20, 21, 19, 255)); d.rectangle((1727, 473, 1728, 684), fill=(255, 250, 220, 31))
d.rectangle((1734, 478, 1865, 683), fill=(6, 8, 7, 255))
a = np.asarray(p).astype(np.float32) / 255
rng = np.random.default_rng(7); n = np.tile(rng.random((256, 256), dtype=np.float32), (H // 256 + 1, W // 256 + 1))[:H, :W, None]
ov = np.where(a < .5, 2 * a * n, 1 - 2 * (1 - a) * (1 - n)); a = a * (1 - .035) + ov * .035                # 'overlay' grain at 3.5 %
Image.fromarray((a.clip(0, 1) * 255).astype(np.uint8)).save(f'{OUT}/plate-native.png', optimize=True)

yy, xx = np.mgrid[0:H, 0:W].astype(np.float32)
rgba = np.zeros((H, W, 4), np.float32)
def over(col, alpha):                      # source-over onto rgba (premultiplied internally)
    global rgba
    al = alpha[..., None]; c = np.array(col, np.float32)[None, None, :] / 255
    rgba[..., :3] = c * al + rgba[..., :3] * (1 - al); rgba[..., 3:] = al + rgba[..., 3:] * (1 - al)
def radial(cx, cy, r0, r1, col, a0):
    dist = np.hypot(xx - cx, yy - cy); k = np.clip((dist - r0) / (r1 - r0), 0, 1); over(col, (1 - k) * a0)
radial(1364, 591, 60, 460, (150, 210, 160), .06)
radial(1800, 581, 20, 190, (170, 200, 230), .07)
GL = (637, 447, 1243, 358)
def quad(pts, col, al):
    m = Image.new('L', (W, H), 0); ImageDraw.Draw(m).polygon(pts, fill=255); over(col, np.asarray(m, np.float32) / 255 * al)
quad([(1230, GL[1]), (1400, GL[1]), (1200, GL[1] + GL[3]), (1030, GL[1] + GL[3])], (175, 200, 190), .05)
quad([(1440, GL[1]), (1480, GL[1]), (1280, GL[1] + GL[3]), (1240, GL[1] + GL[3])], (175, 200, 190), .025)
PW = (592 - 20) / 3
for i in (1, 2):                                         # bezels between the three wall panes
    bx = 1068 + i * (PW + 10) - 10
    m = np.zeros((H, W), np.float32); m[495:688, int(bx):int(bx + 10)] = 1; over((27, 32, 28), m)
    m = np.zeros((H, W), np.float32); m[497:686, int(bx + 2):int(bx + 3)] = .12; over((210, 210, 170), m)
out = rgba.copy(); nz = out[..., 3:] > 0; out[..., :3] = np.where(nz, out[..., :3], 0)
Image.fromarray((out.clip(0, 1) * 255).astype(np.uint8), 'RGBA').save(f'{OUT}/glow.png', optimize=True)
dist = np.hypot(xx - W * .58, yy - H * .6); r0, r1 = H * .3, max(W, H) * .82
k = np.clip((dist - r0) / (r1 - r0), 0, 1); v = np.zeros((H, W, 4), np.uint8); v[..., 3] = (k * .42 * 255).astype(np.uint8)
Image.fromarray(v, 'RGBA').save(f'{OUT}/vignette.png', optimize=True)
print('baked')
