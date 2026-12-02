"""Exercise the blackbox probe modules against a local synthetic endpoint."""
import http.server
import socketserver
import subprocess
import threading
import time
import urllib.parse
import urllib.request
from pathlib import Path


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(403 if self.path == '/denied' else 200)
        self.end_headers()

    def log_message(self, *_args):
        pass


def main():
    with socketserver.TCPServer(('0.0.0.0', 0), Handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        config = Path(__file__).resolve().parent / 'blackbox.yml'
        container = subprocess.check_output([
            'docker', 'run', '-d', '--rm', '-p', '127.0.0.1::9115', '-v',
            f'{config}:/config/blackbox.yml:ro', 'prom/blackbox-exporter:v0.29.1',
            '--config.file=/config/blackbox.yml',
        ], text=True).strip()
        try:
            address = subprocess.check_output(['docker', 'port', container, '9115/tcp'], text=True).strip().splitlines()[0]
            for module, path, expected in [('http_livekit', '/', 1), ('http_livekit', '/denied', 0), ('http_storage', '/denied', 1)]:
                target = f'http://host.docker.internal:{server.server_address[1]}{path}'
                url = f'http://{address}/probe?' + urllib.parse.urlencode({'module': module, 'target': target})
                for attempt in range(30):
                    try:
                        with urllib.request.urlopen(url, timeout=10) as response:
                            metrics = response.read().decode()
                        break
                    except OSError:
                        if attempt == 29:
                            raise
                        time.sleep(1)
                assert f'probe_success {expected}\n' in metrics, (module, path)
            print('LiveKit and storage probe behavior passed')
        finally:
            subprocess.run(['docker', 'stop', container], stdout=subprocess.DEVNULL, check=False)
            server.shutdown()


if __name__ == '__main__':
    main()
