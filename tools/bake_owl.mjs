// Bake the mail owl + its envelope (tools/bake_owl.html) into assets/owl/{owl,envelope}.png + atlas.json.
//   cd ~/Projects/n4-termwall/browser (has node_modules/puppeteer-core) && node ~/Projects/n4-office/tools/bake_owl.mjs [sheet=1]
// Serves ~/Projects on a private loopback port, renders headless; sheet=1 writes a labelled preview to target/owl-raw.
import { createRequire } from 'module';
import { spawn } from 'child_process';
import fs from 'fs';
import path from 'path';
const require = createRequire(path.join(process.cwd(), 'x.js'));
const puppeteer = require('puppeteer-core');
const HOME = process.env.HOME, ROOT = path.join(HOME, 'Projects'), OUT = path.join(ROOT, 'n4-office/target/owl-raw');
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
  await p.goto(`http://127.0.0.1:${PORT}/n4-office/tools/bake_owl.html?${Q}`, { waitUntil: 'load' });
  await p.waitForFunction('window.ready === true', { timeout: 20000 });
  const r = await p.evaluate(() => window.bake());
  const dst = Q.includes('sheet') ? OUT : path.join(ROOT, 'n4-office/assets/owl');
  fs.mkdirSync(dst, { recursive: true });
  for (const [id, url] of Object.entries(r.png)) fs.writeFileSync(path.join(dst, id + '.png'), Buffer.from(url.split(',')[1], 'base64'));
  if (!Q.includes('sheet')) fs.writeFileSync(path.join(dst, 'atlas.json'), JSON.stringify(r.meta, null, 1));
  console.log('baked', Object.keys(r.png).join(','), '->', dst);
} finally { if (b) await b.close(); srv.kill(); }
