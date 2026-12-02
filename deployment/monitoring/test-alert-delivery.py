"""Send a synthetic alert to a local-only test receiver through Alertmanager."""
import http.server
import json
import pathlib
import socketserver
import subprocess
import tempfile
import threading
import time
import urllib.request


received = threading.Event()


class Receiver(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers.get('Content-Length', '0')))
        data = json.loads(body)
        if any(alert.get('labels', {}).get('alertname') == 'RustChatSyntheticTest' for alert in data.get('alerts', [])):
            received.set()
        self.send_response(200)
        self.end_headers()

    def log_message(self, *_args):
        pass


class Server(socketserver.TCPServer):
    allow_reuse_address = True


def main():
    # Docker Desktop reaches the host via host.docker.internal. The receiver
    # is short-lived, contains no secrets, and verifies a synthetic alert.
    with Server(('0.0.0.0', 0), Receiver) as receiver, tempfile.TemporaryDirectory() as temporary:
        threading.Thread(target=receiver.serve_forever, daemon=True).start()
        config = pathlib.Path(temporary) / 'alertmanager.yml'
        config.write_text(
            'route:\n  receiver: local\n  group_wait: 1s\n  group_interval: 1m\n  repeat_interval: 1h\n'
            'receivers:\n  - name: local\n    webhook_configs:\n'
            f"      - url: 'http://host.docker.internal:{receiver.server_address[1]}/'\n",
            encoding='utf-8',
        )
        container = subprocess.check_output([
            'docker', 'run', '-d', '--rm', '-p', '127.0.0.1::9093', '-v',
            f'{config}:/etc/alertmanager/alertmanager.yml:ro',
            'prom/alertmanager:v0.35.1', '--config.file=/etc/alertmanager/alertmanager.yml',
        ], text=True).strip()
        try:
            endpoint = subprocess.check_output(['docker', 'port', container, '9093/tcp'], text=True).strip().splitlines()[0]
            url = f'http://{endpoint}/api/v2/alerts'
            payload = json.dumps([{'labels': {'alertname': 'RustChatSyntheticTest'}}]).encode()
            for attempt in range(30):
                try:
                    request = urllib.request.Request(url, data=payload, headers={'Content-Type': 'application/json'})
                    with urllib.request.urlopen(request, timeout=2) as response:
                        assert response.status == 200
                    break
                except OSError:
                    if attempt == 29:
                        raise
                    time.sleep(1)
            if not received.wait(30):
                raise RuntimeError('Alertmanager did not deliver the synthetic alert')
            print('Synthetic alert delivered to local test receiver')
        finally:
            subprocess.run(['docker', 'stop', container], stdout=subprocess.DEVNULL, check=False)
            receiver.shutdown()


if __name__ == '__main__':
    main()
