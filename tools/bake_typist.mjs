// Bake the typist's typewriter + arms (tools/bake_typist.html) into raw cells for tools/typist_compose.py.
//   cd <dir with node_modules/puppeteer-core> && node ./tools/bake_typist.mjs [query]
// Serves ~/Projects on a private loopback port, renders headless, writes target/typist-raw/<cell>.png + meta.json.
import { createRequire } from 'module';
import { spawn } from 'child_process';
import fs from 'fs';
import path from 'path';
const require = createRequire(path.join(process.cwd(), 'x.js'));
const puppeteer = require('puppeteer-core');
const HOME = process.env.HOME, ROOT = path.join(HOME, 'Projects'), OUT = path.join(ROOT, 'n4-office/target/typist-raw');
const PORT = 8790 + Math.floor(Math.random() * 100);
const Q = process.argv[2] || '';
const srv = spawn('python3', ['-m', 'http.server', String(PORT), '--bind', '127.0.0.1', '--directory', ROOT], { stdio: 'ignore' });
await new Promise((r) => setTimeout(r, 800));
let b;
try {
  b = await puppeteer.launch({ executablePath: '/usr/bin/google-chrome-stable', headless: 'new',
    args: ['--no-sandbox', '--use-angle=swiftshader', '--enable-unsafe-swiftshader'] });
  const p = await b.newPage();
  p.on('console', (m) => console.log('page:', m.text())); p.on('pageerror', (e) => console.log('pageerror:', e.message));
  await p.goto(`http://127.0.0.1:${PORT}/n4-office/tools/bake_typist.html?${Q}`, { waitUntil: 'load' });
  await p.waitForFunction('window.ready === true', { timeout: 20000 });
  const r = await p.evaluate(() => window.bake());
  fs.mkdirSync(OUT, { recursive: true });
  for (const [id, url] of Object.entries(r.png)) fs.writeFileSync(path.join(OUT, id + '.png'), Buffer.from(url.split(',')[1], 'base64'));
  fs.writeFileSync(path.join(OUT, 'meta.json'), JSON.stringify(r.meta, null, 1));
  console.log('baked', Object.keys(r.png).length, 'cells ->', OUT, JSON.stringify(r.meta.travel));
} finally { if (b) await b.close(); srv.kill(); }
