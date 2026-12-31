"""A stand-in for Google Translate, for the engine tests.

Usage: server.py <scenario> <folder>. Serves HTTPS on a free port and writes the
port number to <folder>/port.
"""
import http.server, os, socketserver, ssl, subprocess, sys, time

scenario, folder = sys.argv[1], sys.argv[2]

PAGE = """<!doctype html><title>Mock</title>
<textarea aria-label="Source text"></textarea>
<button aria-label="Translate by voice" disabled style="display:none">x</button>
<button id=mic aria-label="Translate by voice">mic</button>
<div role=region aria-labelledby=h><h2 id=h>Translation results</h2>
<div id=busy hidden>Translating...</div><div id=out></div></div>
<script>
const scenario = '%s', $ = q => document.querySelector(q), src = $('textarea');
const show = t => $('#out').innerHTML = `<span lang=bn>${t}</span>`;
const later = (ms, f) => setTimeout(f, ms);
let stopped = false;
// Asks the way Google's page does: a Request object with a form in it.
const ask = async (text, ms, answer) => {
  const body = 'f.req=' + encodeURIComponent(JSON.stringify([[JSON.stringify([text, 'en', 'bn'])]]));
  await fetch(new Request('/batchexecute?' + ms, { method: 'POST', body }));
  show(answer);
};
const off = () => mic.setAttribute('aria-label', 'Translate by voice');
mic.onclick = e => {
  if (!e.isTrusted || scenario == 'blocked') return;
  if (mic.ariaLabel.startsWith('Stop')) {
    off();
    stopped = true;
    // The last word arrives after stopping, its translation later still.
    if (scenario == 'speech') {
      later(300, () => src.value = 'good morning tea');
      later(1500, () => show('সকাল চা...'));
      later(1900, () => show('শুভ সকাল চা'));
    }
    return;
  }
  mic.setAttribute('aria-label', 'Stop translation by voice');
  if (scenario == 'silence') return;
  later(300, () => src.value = 'good');
  later(500, () => { src.value = 'good morning'; show('শুভ সকাল'); });
  // Recognition runs behind the voice; the page drops what comes too late.
  if (scenario == 'behind') later(1100, () => {
    if (!stopped) { src.value = 'good morning tea'; show('শুভ সকাল চা'); }
  });
  // The answer to the first half comes after the last word, the full one later.
  if (scenario == 'lateanswer') {
    later(700, () => ask('good morning', 500, 'শুভ সকাল (অর্ধেক)'));
    later(1000, () => src.value = 'good morning tea');
    later(1100, () => ask('good morning tea', 2300, 'শুভ সকাল চা'));
    return;
  }
  if (scenario == 'selfstop') later(1500, off);
};
</script>""" % scenario


class Handler(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        self.rfile.read(int(self.headers["Content-Length"]))
        time.sleep(int(self.path.split("?")[1]) / 1000)
        self.send_response(200)
        self.send_header("Content-Length", "0")
        self.end_headers()

    def do_GET(self):
        host = self.headers["Host"]
        if scenario == "consent" and "answered" not in (self.headers.get("Cookie") or ""):
            if host.startswith("translate."):
                self.send_response(302)
                self.send_header("Location", "https://consent.google.com/m")
                self.end_headers()
                return
            # Stands for the user answering the question after a while.
            body = """<h1>Before you continue</h1><script>setTimeout(() => {
                document.cookie = 'answered=1; domain=google.com; secure';
                location = 'https://translate.google.com/?hl=en' }, 1500)</script>"""
        else:
            body = PAGE
        data = body.encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *args):
        pass


cert, key = os.path.join(folder, "cert.pem"), os.path.join(folder, "key.pem")
subprocess.run(
    ["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2",
     "-subj", "/CN=mock", "-keyout", key, "-out", cert],
    check=True, stderr=subprocess.DEVNULL)


class Server(http.server.ThreadingHTTPServer):
    def server_bind(self):
        # Without the name lookup of HTTPServer, which takes long on a Mac.
        socketserver.TCPServer.server_bind(self)


server = Server(("127.0.0.1", 0), Handler)
tls = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
tls.load_cert_chain(cert, key)
server.socket = tls.wrap_socket(
    server.socket, server_side=True, do_handshake_on_connect=False)
with open(os.path.join(folder, "port.tmp"), "w") as f:
    f.write(str(server.server_address[1]))
os.rename(os.path.join(folder, "port.tmp"), os.path.join(folder, "port"))
server.serve_forever()
