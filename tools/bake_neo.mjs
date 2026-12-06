// Bake NEO (the New4 product's office cat) for the native office: every clip of tools/bake_neo.html in both facings, the
// studies for the likeness board, and the typist's petting arm (tools/bake_neo_arm.html, a copy of bake_kasim_arm.html so
// the two cats' bakes never touch each other). Raw frames go to target/neo-raw/; tools/neo_compose.py (run at the end)
// packs assets/neo/{neo_r,neo_l,pet_arm,pet_body,shadow}.png, atlas.json, sheet.png and likeness.png; then run
// tools/neo_eyes.py for assets/neo/eyes.json.
//   cd <dir with node_modules/puppeteer-core> && node ./tools/bake_neo.mjs [--no-compose] [--studies]
// --studies: only the likeness studies (fast look-dev loop). Headless only (ANGLE on EGL, falls back to SwiftShader).
import { createRequire } from 'module';
import { spawn, spawnSync } from 'child_process';
import fs from 'fs';
import path from 'path';
const require = createRequire(path.join(process.cwd(), 'x.js'));
const puppeteer = require('puppeteer-core');
const HOME = process.env.HOME, ROOT = path.join(HOME, 'Projects'), RAW = path.join(ROOT, 'n4-office/target/neo-raw');
const PORT = 8790 + Math.floor(Math.random() * 100);
const PPU = 2, SS = 3;                                  // atlas px per plate px, supersampling (the ray-march has no MSAA)
const RADIO_ANCHOR = [852, 646];                        // his foot point when he lies on the radio (objects.rs RADIO = 820,646,96,44)
const srv = spawn('python3', ['-m', 'http.server', String(PORT), '--bind', '127.0.0.1', '--directory', ROOT], { stdio: 'ignore' });
await new Promise((r) => setTimeout(r, 800));
fs.mkdirSync(RAW, { recursive: true });
const save = (name, url) => fs.writeFileSync(path.join(RAW, name + '.png'), Buffer.from(url.split(',')[1], 'base64'));
async function launch(args) {
  const b = await puppeteer.launch({ executablePath: '/usr/bin/google-chrome-stable', headless: 'new', args: ['--no-sandbox', ...args] });
  const p = await b.newPage();
  const ok = await p.evaluate(() => !!document.createElement('canvas').getContext('webgl2'));
  if (!ok) { await b.close(); return null; }
  return b;
}
let b;
try {
  b = (await launch(['--use-gl=angle', '--use-angle=gl-egl', '--ignore-gpu-blocklist'])) || (await launch(['--use-angle=swiftshader', '--enable-unsafe-swiftshader']));
  const p = await b.newPage();
  p.on('console', (m) => { const t = m.text(); if (!/404/.test(t)) console.log('page:', t.slice(0, 400)); });
  p.on('pageerror', (e) => console.log('pageerror:', e.message));
  await p.goto(`http://127.0.0.1:${PORT}/n4-office/tools/bake_neo.html`, { waitUntil: 'load' });
  await p.waitForFunction('window.ready === true', { timeout: 30000 });
  const clips = await p.evaluate(() => window.clipInfo());
  const meta = { ppu: PPU, ss: SS, radio_anchor: RADIO_ANCHOR, clips: {}, studies: {} };
  const ONLY = process.argv.includes('--studies');
  let n = 0; const t0 = Date.now();
  for (const [name, c] of Object.entries(clips)) {
    if (ONLY) break;
    meta.clips[name] = { ...c, frames: {} };
    for (const facing of c.only ? [c.only] : ['R', 'L']) {
      meta.clips[name].frames[facing] = [];
      for (let i = 0; i < c.n; i++) {
        const r = await p.evaluate((a) => window.frame(a.name, a.i, a.facing, a.px), { name, i, facing, px: PPU * SS });
        save(`${name}_${facing}_${i}`, r.png); meta.view = r.view; meta.clips[name].frames[facing].push(r.meta); n++;
      }
    }
  }
  console.log('cat:', n, 'frames in', ((Date.now() - t0) / 1000).toFixed(1), 's');
  // studies for the likeness board (free camera, big, daylight like the photos) and a portrait in the room's light
  meta.size = await p.evaluate(() => window.sizeInfo());
  // v6: the FACE studies for the likeness board - each one is the view of one of the owner's photos (free camera, big, daylight)
  // the studies, one per photo of Neo (free camera, big, daylight like the photos) + the portrait in the room's light
  const T_PLUME = [[28, -4], [40, -6], [52, -6], [64, -4], [78, 0], [96, 4], [120, 6]];   // up and back: from above it shows
  const studies = {
    stool: ['sit', { hy: 0.10, hp: 0.30, hr: -0.06, eye: [0.42, 0.42], pupil: 0.11, tail: T_PLUME, tb: [0, 2] }, [-66, -50, 132, 180], 5, { yaw: Math.PI / 2 - 0.25, pitch: 0.80, noclip: 1 }],   // 19 May 2025: on a stool, from above, tail up behind
    face: ['loaf', { hy: 0.10, hp: 0.12, hr: 0.30, eye: [0.48, 0.42], pupil: 0.12, collar: 1 }, [-30, 4, 60, 60], 12, { yaw: Math.PI / 2 - 0.05, pitch: 0.05, noclip: 1 }],                         // 12 Jun 2025: lying, the face close, head tilted
    q: ['stand', { hy: 0.55, hp: 0.02, eye: [0.45, 0.45], pupil: 0.10 }, [-70, -6, 148, 140], 5, { yaw: 0.55, pitch: 0.18, noclip: 1 }],                                                             // three-quarter, standing: plume up
    side: ['stand', { eye: [0.45, 0.45] }, [-80, -6, 168, 150], 4.5, { pitch: 0.16 }],                                                                                                          // the sprite view, daylight
    portrait: ['sit', {}, [-52, -6, 104, 118], 8, { night: 1 }],                 // as he is in the room
  };
  for (const [k, s] of Object.entries(studies)) { save('study_' + k, await p.evaluate((s) => window.study(...s), s)); meta.studies[k] = { view: s[2], px: s[3] }; }
  if (ONLY) { console.log('studies only ->', RAW); await b.close(); srv.kill(); process.exit(0); }
  // the man's petting arm, on the path Kasım's bake gave for the palm
  const hand = meta.clips.pet.frames.R.map((f) => [RADIO_ANCHOR[0] + f.hand[0], RADIO_ANCHOR[1] - f.hand[1], f.hand[2]]);
  await p.goto(`http://127.0.0.1:${PORT}/n4-office/tools/bake_neo_arm.html`, { waitUntil: 'load' });
  await p.waitForFunction('window.ready === true', { timeout: 30000 });
  const a = await p.evaluate((h) => window.bake(h), hand);
  for (const [id, url] of Object.entries(a.png)) save('arm_' + id, url);
  meta.arm = { ...a.meta, cells: Object.keys(a.png), hand };
  fs.writeFileSync(path.join(RAW, 'meta.json'), JSON.stringify(meta));
  console.log('arm:', Object.keys(a.png).length, 'cells ->', RAW);
} finally { if (b) await b.close(); srv.kill(); }
if (!process.argv.includes('--no-compose')) {
  const r = spawnSync('python3', [path.join(ROOT, 'n4-office/tools/neo_compose.py')], { stdio: 'inherit' });
  process.exit(r.status ?? 1);
}
