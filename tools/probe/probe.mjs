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
    const shot = async n => { const r = await S('Page.captureScreenshot',{format:'jpeg',quality:35}); if (r) console.log(`IMG ${name}-${n} ${r.data}`); };
    for (let i = 0; i < 40; i++) { if (await ev(`!!document.querySelector('textarea')`)) break; await sleep(500); }
    await sleep(1500);
    await fn({ ev, S, send, shot, events });
  } catch (e) { log('FAILED', String(e.stack)); }
  await send('Browser.close').catch(() => { }); await sleep(1500); p.kill();
}
const VIS = `const vis=e=>{const r=e.getBoundingClientRect();return r.width>0&&r.height>0&&getComputedStyle(e).visibility!=='hidden'};`;
const SNAP = `(()=>{${VIS} return {url:location.href,vis:document.visibilityState,focus:document.hasFocus(),
 src:[...document.querySelectorAll('textarea')].filter(vis).map(t=>[t.getAttribute('aria-label'),t.value]),
 langs:[...document.querySelectorAll('[lang]')].filter(e=>vis(e)&&e.lang&&e.innerText.trim()&&e!==document.documentElement).slice(0,8).map(e=>[e.tagName,e.lang,e.className,e.getAttribute('role'),e.innerText.slice(0,120)]),
 voice:[...document.querySelectorAll('button')].filter(b=>/voice/i.test(b.getAttribute('aria-label')||'')).map(b=>[b.getAttribute('aria-label'),vis(b),b.disabled,b.getAttribute('aria-pressed')]),
 busy:[...document.querySelectorAll('[role=progressbar]')].filter(vis).map(e=>e.getAttribute('aria-label')),
 live:[...document.querySelectorAll('[aria-live],[role=alert],[role=status],[role=alertdialog]')].filter(vis).map(e=>e.innerText.trim()).filter(Boolean).slice(0,6)}})()`;
const POINT = `(()=>{${VIS} const b=[...document.querySelectorAll('button')].find(b=>vis(b)&&!b.disabled&&/^(translate|stop translation) by voice$/i.test(b.getAttribute('aria-label')||''));if(!b)return null;const r=b.getBoundingClientRect();return {x:r.x+r.width/2,y:r.y+r.height/2,label:b.getAttribute('aria-label'),dis:b.disabled}})()`;
const RESULT = `(()=>{const h=document.querySelector('[role=region][aria-label*=ranslation]')||[...document.querySelectorAll('h2,h3')].find(h=>/translation result/i.test(h.textContent));const c=h&&(h.getAttribute('role')=='region'?h:h.parentElement);return c?c.outerHTML.replace(/<svg.*?<\\/svg>/gs,'').replace(/ (js\\w+|data-[\\w-]+)="[^"]*"/g,'').slice(0,5000):[...document.querySelectorAll('h1,h2,h3,[role=region]')].map(h=>h.outerHTML.slice(0,200)).join('\\n')})()`;
const click = async ({ ev, S }) => { const pt = await ev(POINT); log('mic button', pt); if (!pt) return false; for (const type of ['mousePressed', 'mouseReleased']) await S('Input.dispatchMouseEvent', { type, x: pt.x, y: pt.y, button: 'left', clickCount: 1 }); return true; };
const translate = wav => async c => {
  log(await c.ev(SNAP));
  if (!await click(c)) return;
  await sleep(1500); log(await c.ev(SNAP)); await c.shot('listening');
  if (wav) play(`wav/${wav}.wav`);
  let last = ''; for (let i = 0; i < 28; i++) { await sleep(400); const s = await c.ev(SNAP); const j = JSON.stringify(s); if (j !== last) log(s); last = j; }
  await c.shot('spoken'); await click(c); await sleep(2500); log('final', await c.ev(SNAP)); log('result html', await c.ev(RESULT)); await c.shot('final');
};
const name = w => w ?? 'none';
const direct = lang => async c => {
  await c.ev(`(()=>{const r=window.__r=new webkitSpeechRecognition();r.lang='${lang}';r.continuous=true;r.interimResults=true;for(const e of ['start','audiostart','soundstart','speechstart','speechend','soundend','audioend','nomatch','end'])r['on'+e]=()=>console.log(e);r.onerror=e=>console.log('error',e.error,e.message);r.onresult=e=>console.log('result',[...e.results].map(x=>x[0].transcript).join('|'));r.start()})()`);
  await sleep(1500); play(`wav/en.wav`); await sleep(12000);
};
const url = (sl, tl) => `https://translate.google.com/?hl=en&sl=${sl}&tl=${tl}&op=translate`;
const off = ['--window-position=-20000,0', '--disable-backgrounding-occluded-windows', '--disable-renderer-backgrounding', '--disable-background-timer-throttling'];
await session('en-bn', url('en', 'bn'), [], translate('en'));
await session('bn-en', url('bn', 'en'), off, translate('bn'));
process.exit(0);
