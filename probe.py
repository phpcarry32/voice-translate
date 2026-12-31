import os,subprocess,json,time,tempfile,threading,http.server,sys
import AppKit, Quartz
EXE="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
PAGE=b"""<!doctype html><button id=b style='width:200px;height:100px'>x</button><script>
window.log=[];b.onclick=e=>log.push('click '+e.isTrusted);let n=0;(function f(){n++;window.frames_=n;requestAnimationFrame(f)})()</script>"""
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(s): s.send_response(200);s.send_header('content-type','text/html');s.send_header('content-length',str(len(PAGE)));s.end_headers();s.wfile.write(PAGE)
    def log_message(*a):pass
class S(http.server.ThreadingHTTPServer):
    def server_bind(s): import socketserver; socketserver.TCPServer.server_bind(s); s.server_name='x'; s.server_port=s.server_address[1]
srv=S(('127.0.0.1',0),H);threading.Thread(target=srv.serve_forever,daemon=True).start()
url=f"http://127.0.0.1:{srv.server_address[1]}/"
def front():
    AppKit.NSRunLoop.currentRunLoop().runUntilDate_(AppKit.NSDate.dateWithTimeIntervalSinceNow_(0.05))
    a=AppKit.NSWorkspace.sharedWorkspace().frontmostApplication(); return a and (a.processIdentifier(),str(a.localizedName()))
def wins(pid): return [(w['kCGWindowLayer'],dict(w['kCGWindowBounds'])) for w in Quartz.CGWindowListCopyWindowInfo(1,0) if w['kCGWindowOwnerPID']==pid]
subprocess.run(['open','-a','TextEdit','/etc/hosts']);time.sleep(4)
def run(name,variant,extra=[],viaurl=False):
    r1,w1=os.pipe();r2,w2=os.pipe()
    def pre(): os.dup2(r1,13);os.dup2(w2,14);os.dup2(13,3);os.dup2(14,4)
    prof=tempfile.mkdtemp()
    p=subprocess.Popen([EXE,'--remote-debugging-pipe','--user-data-dir='+prof,'--no-first-run','--no-default-browser-check','--window-size=900,700','--window-position=-20000,0','--disable-backgrounding-occluded-windows','--disable-renderer-backgrounding','--disable-background-timer-throttling',*extra]+([] if '--no-startup-window' in extra else ['--app=about:blank']),preexec_fn=pre,close_fds=False,stderr=subprocess.DEVNULL,stdout=subprocess.DEVNULL)
    os.close(r1);os.close(w2);buf=b'';n=[0];evs=[]
    os.set_blocking(r2,False)
    def call(m,sid=None,**k):
        nonlocal buf
        n[0]+=1;d=dict(id=n[0],method=m,params=k)
        if sid:d['sessionId']=sid
        os.write(w1,json.dumps(d).encode()+b'\0');end=time.time()+12
        while time.time()<end:
            while b'\0' in buf:
                m1,buf=buf.split(b'\0',1);j=json.loads(m1)
                if j.get('id')==n[0]: return j.get('result',j)
            try: buf+=os.read(r2,65536)
            except BlockingIOError: time.sleep(.01)
        return 'TIMEOUT'
    out=[]
    t0=time.time();fr=[]
    if '--no-startup-window' in extra:
        call('Browser.getVersion'); t=call('Target.createTarget',url=url,background=True,newWindow=False)
        out.append(('create',t))
    for _ in range(25): fr.append(front()[1]);time.sleep(.1)
    out.append(('front during start',sorted(set(fr)),'windows',wins(p.pid)))
    ts=[t for t in call('Target.getTargets')['targetInfos'] if t['type']=='page']
    if not ts: print(name,out,'NO PAGE');p.kill();return
    sid=call('Target.attachToTarget',targetId=ts[0]['targetId'],flatten=True)['sessionId']
    app=AppKit.NSRunningApplication.runningApplicationWithProcessIdentifier_(p.pid)
    ev=lambda e:(lambda r:r if isinstance(r,str) else r.get('result',{}).get('value',r))(call('Runtime.evaluate',sid,expression=e,returnByValue=True))
    call('Page.navigate',sid,url=url);time.sleep(1)
    variant(app,call,sid,ts[0]['targetId']);time.sleep(1.2)
    f=ev('frames_');time.sleep(.5);f2=ev('frames_')
    for ty in('mousePressed','mouseReleased'): c=call('Input.dispatchMouseEvent',sid,type=ty,x=50,y=50,button='left',clickCount=1)
    time.sleep(.3)
    print('==',name);print('  ',out);print('   front',front(),'hidden',app.isHidden(),'vis',ev('document.visibilityState'),'focus',ev('document.hasFocus()'),'frames',f,f2,'log',ev('log'),'click',c,'windows',wins(p.pid),flush=True)
    p.kill();p.wait()
def te():
    for a in AppKit.NSWorkspace.sharedWorkspace().runningApplications():
        if a.bundleIdentifier()=='com.apple.TextEdit': a.activateWithOptions_(2)
def nothing(a,c,s,t): pass
def hide(a,c,s,t): a.hide()
def hidefocus(a,c,s,t): c('Emulation.setFocusEmulationEnabled',s,enabled=True);a.hide()
def off(a,c,s,t):
    w=c('Browser.getWindowForTarget',targetId=t);print('  before',w);print('  set',c('Browser.setWindowBounds',windowId=w['windowId'],bounds=dict(left=-20000,top=0)));te();print('  after',c('Browser.getWindowForTarget',targetId=t))
def offfocus(a,c,s,t): c('Emulation.setFocusEmulationEnabled',s,enabled=True);off(a,c,s,t)
def life(a,c,s,t): hidefocus(a,c,s,t);print('  life',c('Page.setWebLifecycleState',s,state='active'))
def tiny(a,c,s,t):
    w=c('Browser.getWindowForTarget',targetId=t);c('Browser.setWindowBounds',windowId=w['windowId'],bounds=dict(left=5000,top=5000,width=300,height=300));te()
V=dict(plain=(nothing,[]),hide=(hide,[]),hidefocus=(hidefocus,[]),off=(off,[]),offfocus=(offfocus,[]),nostart=(nothing,['--no-startup-window']),nostarthide=(hide,['--no-startup-window']),occl=(hidefocus,['--disable-features=CalculateNativeWinOcclusion,MacWebContentsOcclusion']),offoccl=(off,['--disable-features=MacWebContentsOcclusion']),tiny=(tiny,[]))
for k,(v,e) in V.items():
    try: run(k,v,e)
    except Exception as x: print(k,'EXC',repr(x),flush=True)
