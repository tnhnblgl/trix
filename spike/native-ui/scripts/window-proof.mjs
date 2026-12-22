// The old window on the shared client, driven through WebView2's debugging port.
// Scratch settings, scratch clips, scratch WebView2 profile. Cleans up after itself.
import { spawn, execFileSync } from 'node:child_process';
import net from 'node:net';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

const REL = path.join(import.meta.dirname, '../../../target/release');
const OUT = path.join(os.tmpdir(), 'trix-window-proof');
fs.mkdirSync(OUT, { recursive: true });
const PIPE = '\\\\.\\pipe\\trix-control';
const PORT = 9333;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const t0 = Date.now();
let failed = 0;
function check(name, ok, detail = '') {
  if (!ok) failed++;
  console.log(`${((Date.now() - t0) / 1000).toFixed(1).padStart(6)}s [${ok ? 'PASS' : 'FAIL'}] ${name}${detail && !ok ? ' -- ' + detail : ''}`);
}
const say = (text) => console.log(`${((Date.now() - t0) / 1000).toFixed(1).padStart(6)}s        ${text}`);

function running() {
  const out = execFileSync('tasklist', ['/fo', 'csv', '/nh'], { encoding: 'latin1' });
  return out.split('\n').map((l) => l.split('","')).filter((c) => /^"trix(-ui|-daemon)?\.exe$/.test(c[0] ?? ''))
    .map((c) => ({ name: c[0].slice(1), pid: Number(c[1]) }));
}
if (running().length) { console.log('Trix is running, not touching it:', running()); process.exit(2); }

const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'trix-client-proof-'));
const clips = path.join(dir, 'clips');
const moved = path.join(dir, 'moved');
fs.mkdirSync(path.join(dir, 'trix'), { recursive: true });
fs.mkdirSync(clips); fs.mkdirSync(moved);
fs.writeFileSync(path.join(dir, 'trix', 'config.toml'), `clip_dir = '${clips}'
clip_hotkey = "ctrl+alt+shift+f9"
screenshot_hotkey = "ctrl+alt+shift+f8"
clip_sound = false
screenshot_sound = false
discord_presence = false
check_for_updates = false
auto_arm = false
`);

// --- the page -------------------------------------------------------------
class Page {
  static async open() {
    const deadline = Date.now() + 30000;
    for (;;) {
      try {
        const list = await (await fetch(`http://127.0.0.1:${PORT}/json/list`)).json();
        const page = list.find((t) => t.type === 'page' && !t.url.startsWith('about:'));
        if (page) return await new Page().connect(page.webSocketDebuggerUrl);
      } catch { /* not up yet */ }
      if (Date.now() > deadline) throw new Error('the window never opened its debugging port');
      await sleep(50);
    }
  }
  connect(url) {
    this.waiting = new Map(); this.id = 0;
    this.ws = new WebSocket(url);
    this.ws.onmessage = (m) => {
      const msg = JSON.parse(m.data);
      if (msg.id && this.waiting.has(msg.id)) { this.waiting.get(msg.id)(msg); this.waiting.delete(msg.id); }
    };
    return new Promise((ok, no) => { this.ws.onopen = () => ok(this); this.ws.onerror = no; });
  }
  send(method, params = {}) {
    const id = ++this.id;
    this.ws.send(JSON.stringify({ id, method, params }));
    return new Promise((ok) => this.waiting.set(id, ok));
  }
  async eval(expression) {
    const r = await this.send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails).slice(0, 400));
    return r.result?.result?.value;
  }
  /** Waits until the expression is truthy in the page and returns it. */
  async until(expression, ms = 15000) {
    const deadline = Date.now() + ms;
    for (;;) {
      const v = await this.eval(expression).catch(() => undefined);
      if (v) return v;
      if (Date.now() > deadline) return undefined;
      await sleep(50);
    }
  }
  async shot(name) {
    const r = await this.send('Page.captureScreenshot', { format: 'png' });
    fs.writeFileSync(path.join(OUT, `window-${name}.png`), Buffer.from(r.result.data, 'base64'));
  }
}
const button = (text) => `[...document.querySelectorAll('button')].find((b) => b.textContent.trim().startsWith(${JSON.stringify(text)}))`;
const NOT_RUNNING = `document.body.innerText.includes("Trix isn't running")`;
/** The pictures in the page that really loaded, as their decoded addresses. */
const PICTURES = `[...document.querySelectorAll('main img')].filter((i) => i.complete && i.naturalWidth > 0).map((i) => decodeURIComponent(i.src))`;

// --- a client of my own, next to the window ---------------------------------
class Client {
  static async open() {
    const deadline = Date.now() + 15000;
    for (;;) {
      try { return await new Client().connect(); } catch (e) {
        if (Date.now() > deadline) throw e;
        await sleep(100);
      }
    }
  }
  connect() {
    this.waiting = new Map(); this.id = 0; let rest = '';
    this.socket = net.connect(PIPE);
    this.socket.on('data', (d) => {
      rest += d; const lines = rest.split('\n'); rest = lines.pop();
      for (const l of lines) { const m = JSON.parse(l); if (m.id && this.waiting.has(m.id)) { this.waiting.get(m.id)(m); this.waiting.delete(m.id); } }
    });
    return new Promise((ok, no) => {
      this.socket.once('connect', () => { this.socket.on('error', () => {}); ok(this); });
      this.socket.once('error', no);
    });
  }
  ask(cmd, args = {}) {
    const id = ++this.id;
    this.socket.write(JSON.stringify({ id, cmd, ...args }) + '\n');
    return Promise.race([new Promise((ok) => this.waiting.set(id, ok)), sleep(60000).then(() => { throw new Error(`no answer to ${cmd}`); })]);
  }
}

const env = {
  ...process.env, APPDATA: dir,
  WEBVIEW2_USER_DATA_FOLDER: path.join(dir, 'webview'),
  WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${PORT}`,
};
let ui, uiExit;
const heard = async (page) => await page.eval('window.__heard');
const names = (list) => list.map(([n, p]) => (n === 'trix-event' ? `event:${p.event}` : n === 'trix-update' ? `update:${p.state}` : n.replace('trix-', ''))).filter((n) => n !== 'event:stats');

try {
  // --- A. no recorder -------------------------------------------------------
  ui = spawn(path.join(REL, 'trix-ui.exe'), { env, stdio: 'ignore' });
  uiExit = new Promise((ok) => ui.on('exit', (code) => ok(code)));
  const page = await Page.open();
  check('without a recorder the window says so and offers to start it', await page.until(`${NOT_RUNNING} && !!${button('Start Trix')}`));
  await page.eval(`(() => {
    const I = window.__TAURI_INTERNALS__; window.__heard = [];
    return Promise.all(['trix-connected', 'trix-disconnected', 'trix-event', 'trix-update'].map((event) =>
      I.invoke('plugin:event|listen', { event, target: { kind: 'Any' }, handler: I.transformCallback((e) => window.__heard.push([event, e.payload])) })));
  })().then(() => true)`);
  await page.shot('a-not-running');

  // --- B. a recorder that goes away before it answers the first status -------
  let visits = 0;
  const fake = net.createServer((socket) => {
    socket.on('error', () => {});
    socket.once('data', () => { visits++; socket.destroy(); });
  });
  await new Promise((ok, no) => { fake.once('error', no); fake.listen(PIPE, ok); });
  while (visits < 3) await sleep(20);
  await new Promise((ok) => fake.close(ok));
  await page.until(`window.__heard.length >= ${visits}`, 3000);
  await sleep(300);
  const b = names(await heard(page));
  check(`a recorder that dies ${visits} times before answering is never announced as connected`,
    b.length === visits && b.every((n) => n === 'disconnected'), b.join(', '));
  check('and the window still offers to start it', await page.eval(`${NOT_RUNNING} && !!${button('Start Trix')}`));

  // --- C. the window starts the real one -------------------------------------
  await page.eval(`window.__heard.length = 0; ${button('Start Trix')}.click()`);
  const pressed = Date.now();
  check('Start Trix starts the recorder and the window connects by itself', await page.until(`!${NOT_RUNNING} && window.__heard.some(([n]) => n === 'trix-connected')`, 20000));
  say(`connected ${((Date.now() - pressed) / 1000).toFixed(1)} s after the press`);
  const status = (await heard(page)).find(([n]) => n === 'trix-connected')?.[1];
  check('it is told the status with the scratch clips folder', status?.clip_dir === clips, JSON.stringify(status));
  const me = await Client.open();

  // --- D. recording, seen by a window that did not ask for it -----------------
  const armed = await me.ask('arm');
  check('recording starts', armed.ok, armed.error);
  check('the window hears of it', await page.until(`window.__heard.some(([n, p]) => n === 'trix-event' && p.event === 'armed')`));
  const recordingSince = Date.now();

  const release = (version) => {
    const base = `https://github.com/tnhnblgl/trix/releases`;
    return { version, notes_url: `${base}/tag/v${version}`, zip_url: `${base}/download/v${version}/trix-v${version}-win-x64.zip`, sums_url: `${base}/download/v${version}/SHA256SUMS.txt`, size: 1 };
  };
  const install = (r) => page.eval(`window.__TAURI_INTERNALS__.invoke('update_install', { release: ${JSON.stringify(r)} }).then(() => 'installed', (e) => String(e))`);
  const updates = async () => (await heard(page)).filter(([n]) => n === 'trix-update').map(([, p]) => p);
  const refusedWhileRecording = await install(release('9.9.9'));
  check('an update is refused while recording', refusedWhileRecording === 'Stop recording before updating Trix.', refusedWhileRecording);
  let u = await updates();
  check('and reported once', u.length === 1 && u[0].state === 'failed' && u[0].message === refusedWhileRecording, JSON.stringify(u));
  const refusedOlder = await install(release('0.5.0'));
  check('an older version is refused', /0\.5\.0, which is not newer than the 1\.6\.1/.test(refusedOlder), refusedOlder);
  const foreign = { ...release('9.9.9'), zip_url: 'https://github.com/someone/else/releases/download/v9.9.9/trix-v9.9.9-win-x64.zip' };
  const refusedForeign = await install(foreign);
  check('files from somewhere else are refused', /not a file published on Trix's own releases page/.test(refusedForeign), refusedForeign);
  const badLink = await page.eval(`window.__TAURI_INTERNALS__.invoke('update_open_releases_page', { url: 'https://example.com/' }).then(() => 'opened', (e) => String(e))`);
  check('a link that is not ours is not opened', /nothing was opened/.test(badLink), badLink);
  u = await updates();
  check('three refusals, three reports', u.length === 3 && u.every((x) => x.state === 'failed'), JSON.stringify(u));

  // A clip needs a few seconds in the buffer.
  while (Date.now() - recordingSince < 4000) await sleep(50);
  const clip = await me.ask('clip');
  check('a clip is saved', clip.ok, clip.error);
  const first = await page.until(`${PICTURES}.find((s) => s.includes(${JSON.stringify(clips)}))`);
  check('it appears in the window with its picture', !!first);
  const shot = await me.ask('screenshot');
  check('a screenshot is saved', shot.ok, shot.error);
  await page.eval(`${button('Screenshots')}.click()`);
  check('it appears in Screenshots with its picture', await page.until(`${PICTURES}.find((s) => s.includes('Screenshots'))`));
  await page.shot('d-screenshots');
  await page.eval(`${button('Clips')}.click()`);
  await page.until(`${PICTURES}.length > 0`);
  await page.shot('d-clips');
  await page.eval('window.__heard.length = 0');
  await me.ask('disarm');
  await page.until(`window.__heard.some(([n, p]) => n === 'trix-event' && p.event === 'state_changed' && p.data.state !== 'ready')`, 5000);
  await sleep(200);

  // --- E. the recorder is gone, and comes back --------------------------------
  await page.eval('window.__heard.length = 0');
  const killedAt = Date.now();
  for (const p of running()) if (p.name === 'trix-daemon.exe') process.kill(p.pid);
  check('a recorder that is killed is missed at once', await page.until(NOT_RUNNING, 5000));
  say(`noticed after ${Date.now() - killedAt} ms`);
  await sleep(1500);
  const e = names(await heard(page));
  check('and reported exactly once', e.length === 1 && e[0] === 'disconnected', e.join(', '));
  await page.eval(`${button('Start Trix')}.click()`);
  check('started again, the window shows the clip and its picture again', await page.until(`!${NOT_RUNNING} && ${PICTURES}.find((s) => s.includes(${JSON.stringify(clips)}))`, 20000));

  // --- F. the clips folder moves under an open window ---------------------------
  // Same names: the sidecar carries the clip's id too, so a renamed copy is a broken clip.
  fs.cpSync(clips, moved, { recursive: true });
  const again = await Client.open();
  const set = await again.ask('config.set', { clip_dir: moved });
  check('the clips folder is changed from outside', set.ok, set.error);
  check('the open window shows the pictures of the new folder', await page.until(`${PICTURES}.find((s) => s.includes(${JSON.stringify(moved)}))`));
  await page.eval(`${button('Screenshots')}.click()`);
  check('and its screenshots', await page.until(`${PICTURES}.find((s) => s.includes(${JSON.stringify(path.join(moved, 'Screenshots'))}))`));
  await page.shot('f-moved');

  // --- G. Settings: version and a real check ------------------------------------
  await page.eval(`${button('Settings')}.click()`);
  check('Settings shows the version', await page.until(`document.querySelector('.ver')?.textContent === '1.6.1'`));
  await page.eval(`window.__heard.length = 0; ${button('Check now')}.click()`);
  const askedAt = Date.now();
  const answer = await page.until(`document.querySelector('.checked')?.textContent`, 30000);
  check('Check now gets an answer from GitHub', /^Trix (is up to date|\S+ is available)\.$/.test(answer ?? ''), answer);
  say(`Check now: ${answer} (${((Date.now() - askedAt) / 1000).toFixed(1)} s)`);
  const g = names(await heard(page));
  check('with its two reports', g.length === 2 && g[0] === 'update:checking' && ['update:up-to-date', 'update:available'].includes(g[1]), g.join(', '));

  // --- H. quitting ----------------------------------------------------------------
  await again.ask('shutdown');
  check('after Quit the window says the recorder is not running', await page.until(NOT_RUNNING));
  page.ws.close();
  execFileSync('taskkill', ['/pid', String(ui.pid)]); // a close request, not a kill
  const code = await Promise.race([uiExit, sleep(8000).then(() => 'still running')]);
  check('the window closes when asked', code === 0, String(code));
} catch (err) {
  check('the run itself', false, err.stack);
} finally {
  for (const p of running()) { try { process.kill(p.pid); } catch { /* gone */ } }
  await Promise.race([uiExit ?? sleep(0), sleep(5000)]);
  for (let i = 0; i < 40 && fs.existsSync(dir); i++) {
    try { fs.rmSync(dir, { recursive: true, force: true }); } catch { await sleep(250); }
  }
  check('nothing is left running or lying around', running().length === 0 && !fs.existsSync(dir) && !fs.existsSync(path.join(REL, '.trix-update')));
  console.log(failed ? `${failed} FAILED` : 'ALL PASSED');
  process.exit(failed ? 1 : 0);
}
