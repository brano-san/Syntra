from pathlib import Path
import tempfile, subprocess, json, os, queue, threading, base64, re, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import argparse
parser = argparse.ArgumentParser(description='Exercise the Codex App Server MCP transport on an isolated loopback page.')
for flag in ('codex', 'node', 'server', 'chromium', 'shots'):
    parser.add_argument('--' + flag, type=Path, required=True)
parser.add_argument('--print-config', action='store_true')
options = parser.parse_args()
codex, node, cli, chrome, shots = (path.resolve() for path in (options.codex, options.node, options.server, options.chromium, options.shots))
for path in (codex, node, cli, chrome):
    if not path.is_file():
        parser.error('Missing executable or CLI script: ' + path.name)

def config(args):
    return '[mcp_servers.syntra_playwright]\ncommand = ' + json.dumps(str(node), ensure_ascii=False) + '\nargs = ' + json.dumps(args, ensure_ascii=False) + '\nstartup_timeout_sec = 20\n'
common = [str(cli), '--isolated', '--headless', '--sandbox', '--executable-path', str(chrome)]
if options.print_config:
    print(config(common))
    raise SystemExit
shots.mkdir(parents=True, exist_ok=True)

class Fixture(BaseHTTPRequestHandler):

    def do_GET(self):
        self.send_response(200)
        self.send_header('Content-Type', 'text/html; charset=utf-8')
        self.end_headers()
        self.wfile.write(b'<!doctype html><meta charset="utf-8"><style>body{margin:5%;background:#19191b;color:#eee;font:18px system-ui}input,button{padding:10px;font:inherit;border-radius:6px;border:0}button{background:#ff935c}a{color:#71baff}</style><h1>Syntra browser check</h1><input aria-label="Message" id="msg"><button onclick="document.querySelector(\'output\').textContent=\'Received \'+document.getElementById(\'msg\').value">Apply</button> <output>Waiting</output><p><a href="#end">Details</a></p><div style="height:1400px"></div><h2 id="end">End of test</h2>')

    def log_message(self, *a):
        pass
server = ThreadingHTTPServer(('127.0.0.1', 0), Fixture)
threading.Thread(target=server.serve_forever, daemon=True).start()
url = 'http://127.0.0.1:' + str(server.server_port)
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp) / 'codex'
    home.mkdir()
    work = Path(tmp) / 'work'
    work.mkdir()
    args = common + ['--allowed-origins', url, '--viewport-size', '1000x520', '--output-dir', str(work)]
    (home / 'config.toml').write_text('[features]\nplugins=false\n' + config(args), encoding='utf8')
    env = {k: os.environ[k] for k in ('SystemRoot', 'PATH', 'PATHEXT', 'TEMP', 'TMP', 'LOCALAPPDATA', 'USERPROFILE', 'HOME', 'LANG', 'ProgramFiles', 'COMSPEC') if k in os.environ}
    env.update(CODEX_HOME=str(home), CODEX_DISABLE_UPDATE_CHECK='1')
    proc = subprocess.Popen([str(codex), 'app-server'], env=env, cwd=work, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    events = queue.Queue(maxsize=256)

    def drain():
        for line in proc.stdout:
            message = json.loads(line)
            if 'id' in message and 'method' not in message:
                events.put(message)
        events.put(None)
    threading.Thread(target=drain, daemon=True).start()
    i = 0

    def call(method, params, notify=False):
        global i
        i += 1
        proc.stdin.write(json.dumps(dict(method=method, params=params, **({} if notify else {'id': i}))).encode() + b'\n')
        proc.stdin.flush()
        if notify:
            return
        deadline = time.monotonic() + 40
        while True:
            msg = events.get(timeout=max(0, deadline - time.monotonic()))
            if msg is None:
                raise RuntimeError('Codex App Server stopped')
            if msg.get('id') == i:
                if 'error' in msg:
                    raise RuntimeError(method + ' failed')
                return msg['result']
    try:
        call('initialize', {'clientInfo': {'name': 'syntra', 'version': 'test'}, 'capabilities': {'experimentalApi': True}})
        call('initialized', {}, True)
        t = call('thread/start', dict(cwd=str(work), ephemeral=True, approvalPolicy='never', sandbox='read-only'))
        thread = t['thread']['id']
        status = call('mcpServerStatus/list', {'threadId': thread, 'detail': 'toolsAndAuthOnly', 'limit': 100})
        print('MCP registration', [(s['name'], len(s['tools'])) for s in status['data'] if s['name'] == 'syntra_playwright'], flush=True)

        def tool(name, **args):
            r = call('mcpServer/tool/call', dict(threadId=thread, server='syntra_playwright', tool=name, arguments=args))
            text = '\n'.join((c['text'] for c in r['content'] if c['type'] == 'text'))
            print(name, 'error', r.get('isError'), [c['type'] for c in r['content']], flush=True)
            if r.get('isError'):
                raise RuntimeError(name + ' failed')
            for c in r['content']:
                if c['type'] == 'image':
                    (shots / ('browser-page.png' if c['mimeType'] == 'image/png' else 'browser-page.jpg')).write_bytes(base64.b64decode(c['data']))
            return text
        tool('browser_navigate', url=url)
        snap = tool('browser_snapshot')
        assert 'Syntra browser check' in snap and 'Details' in snap

        def find(role):
            return re.search(role + r'.*?\[ref=([^\]]+)\]', snap)[1]

        tool('browser_type', target=find('textbox'), text='Syntra')
        tool('browser_click', target=find('button'))
        assert 'Received Syntra' in tool('browser_snapshot')
        tool('browser_take_screenshot', type='png')
        tool('browser_press_key', key='End')
        time.sleep(0.4)
        assert 'true' in tool('browser_evaluate', function='() => window.scrollY > 500')
        tool('browser_close')
        tool('browser_navigate', url=url)
        assert 'Waiting' in tool('browser_snapshot')
        tool('browser_close')
        print('page ok', flush=True)
    finally:
        proc.stdin.close()
        try:
            proc.wait(12)
        except subprocess.TimeoutExpired:
            proc.terminate()
            proc.wait()
        server.shutdown()
        server.server_close()
