// Exploratory probe: does Google Translate's voice input work in a normal,
// separately profiled Chrome driven over --remote-debugging-pipe?
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
const out = process.argv[2] ?? 'probe-out';
fs.mkdirSync(out, { recursive: true });
const chrome = ['C:/Program Files/Google/Chrome/Application/chrome.exe', 'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe'].find(fs.existsSync);
const log = (...a) => { const s = `[${(performance.now() / 1000).toFixed(1)}] ` + a.map(x => typeof x === 'string' ? x : JSON.stringify(x)).join(' '); console.log(s); fs.appendFileSync(path.join(out, 'log.txt'), s + '\n'); };
const sleep = ms => new Promise(r => setTimeout(r, ms));
const play = wav => { log('play', wav); return spawn('powershell', ['-NoProfile', '-Command', `(New-Object Media.SoundPlayer '${path.resolve(wav)}').PlaySync()`], { stdio: 'inherit' }); };

async function session(name, url, extra, fn) {
  log('=====', name, url, extra);
  const prof = fs.mkdtempSync(path.join(process.env.RUNNER_TEMP ?? '.', 'prof-'));
  const p = spawn(chrome, ['--remote-debugging-pipe', `--user-data-dir=${prof}`, '--no-first-run', '--no-default-browser-check', '--lang=en-US', '--window-size=900,700', ...extra, `--app=${url}`], { stdio: ['ignore', 'ignore', 'ignore', 'pipe', 'pipe'] });
  let id = 0, buf = ''; const wait = new Map(); const events = [];
  p.stdio[4].setEncoding('utf8');
  p.stdio[4].on('data', d => { buf += d; let i; while ((i = buf.indexOf('\0')) >= 0) { const m = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1); if (m.id) { wait.get(m.id)?.(m); wait.delete(m.id); } else { events.push(m); if (m.method === 'Runtime.consoleAPICalled') log('console', m.params.args.map(a => a.value ?? a.description)); } } });
  const send = (method, params = {}, sessionId) => new Promise(r => { const i = ++id; wait.set(i, m => { if (m.error) log('cdp error', method, m.error); r(m.result); }); p.stdio[3].write(JSON.stringify({ id: i, method, params, sessionId }) + '\0'); });
  try {
    log('version', (await send('Browser.getVersion')).product);
    log('grant', await send('Browser.grantPermissions', { origin: 'https://translate.google.com', permissions: ['audioCapture'] }));
    let t; for (let i = 0; i < 40 && !t; i++) { t = (await send('Target.getTargets')).targetInfos.find(x => x.type === 'page'); if (!t) await sleep(250); }
    const { sessionId } = await send('Target.attachToTarget', { targetId: t.targetId, flatten: true });
    const S = (m, a) => send(m, a, sessionId);
    await S('Runtime.enable'); await S('Page.enable');
    const ev = async e => { const r = await S('Runtime.evaluate', { expression: e, returnByValue: true, awaitPromise: true, userGesture: true }); if (r?.exceptionDetails) log('js error', r.exceptionDetails.exception?.description); return r?.result?.value; };
    const shot = async n => { const r = await S('Page.captureScreenshot'); if (r) fs.writeFileSync(path.join(out, `${name}-${n}.png`), Buffer.from(r.data, 'base64')); };
    for (let i = 0; i < 40; i++) { if (await ev(`!!document.querySelector('textarea')`)) break; await sleep(500); }
    await sleep(1500);
    await fn({ ev, S, send, shot, events });
  } catch (e) { log('FAILED', String(e.stack)); }
  await send('Browser.close').catch(() => { }); await sleep(1500); p.kill();
}
const SNAP = `({url:location.href,title:document.title,vis:document.visibilityState,focus:document.hasFocus(),
 src:[...document.querySelectorAll('textarea')].map(t=>[t.getAttribute('aria-label'),t.value]),
 langs:[...document.querySelectorAll('main [lang],c-wiz [lang]')].slice(0,12).map(e=>[e.tagName,e.lang,e.className,e.innerText.slice(0,120)]),
 voice:[...document.querySelectorAll('button')].map(b=>b.getAttribute('aria-label')).filter(l=>/voice|speak|mic|listen/i.test(l||'')),
 live:[...document.querySelectorAll('[aria-live],[role=alert],[role=status]')].map(e=>e.innerText.trim()).filter(Boolean).slice(0,6)})`;
const POINT = `(()=>{const b=[...document.querySelectorAll('button')].find(b=>/^(translate|stop translation) by voice$/i.test(b.getAttribute('aria-label')||''));if(!b)return null;const r=b.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2,dis:b.disabled}})()`;
const click = async ({ ev, S }) => { const pt = await ev(POINT); log('mic button', pt); if (!pt) return false; for (const type of ['mousePressed', 'mouseReleased']) await S('Input.dispatchMouseEvent', { type, x: pt.x, y: pt.y, button: 'left', clickCount: 1 }); return true; };
const translate = wav => async c => {
  await c.shot('loaded'); log(await c.ev(SNAP));
  fs.writeFileSync(path.join(out, `page-${wav}.html`), await c.ev('document.documentElement.outerHTML') ?? '');
  log('labels', await c.ev(`[...document.querySelectorAll('[aria-label]')].map(e=>e.tagName+(e.getAttribute('role')?'/'+e.getAttribute('role'):'')+': '+e.getAttribute('aria-label')).slice(0,80)`));
  if (!await click(c)) return;
  await sleep(1500); log(await c.ev(SNAP)); await c.shot('listening');
  if (wav) play(`wav/${wav}.wav`);
  let last = ''; for (let i = 0; i < 40; i++) { await sleep(400); const s = await c.ev(SNAP); const j = JSON.stringify(s); if (j !== last) log(s); last = j; }
  await c.shot('spoken'); await click(c); await sleep(2500); log('final', await c.ev(SNAP)); await c.shot('final');
  fs.writeFileSync(path.join(out, `after-${name(wav)}.html`), await c.ev('document.documentElement.outerHTML') ?? '');
};
const name = w => w ?? 'none';
const direct = lang => async c => {
  await c.ev(`(()=>{const r=window.__r=new webkitSpeechRecognition();r.lang='${lang}';r.continuous=true;r.interimResults=true;for(const e of ['start','audiostart','soundstart','speechstart','speechend','soundend','audioend','nomatch','end'])r['on'+e]=()=>console.log(e);r.onerror=e=>console.log('error',e.error,e.message);r.onresult=e=>console.log('result',[...e.results].map(x=>x[0].transcript).join('|'));r.start()})()`);
  await sleep(1500); play(`wav/en.wav`); await sleep(12000);
};
const url = (sl, tl) => `https://translate.google.com/?hl=en&sl=${sl}&tl=${tl}&op=translate`;
const off = ['--window-position=-20000,0', '--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding', '--disable-background-timer-throttling'];
await session('direct', url('en', 'bn'), [], direct('en-US'));
await session('en-bn', url('en', 'bn'), [], translate('en'));
await session('bn-en', url('bn', 'en'), off, translate('bn'));
await session('fake-en-bn', url('en', 'bn'), ['--use-fake-device-for-media-stream', `--use-file-for-fake-audio-capture=${path.resolve('wav/en.wav')}`], translate(null));
process.exit(0);
