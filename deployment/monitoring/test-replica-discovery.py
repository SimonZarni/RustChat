"""Verify Docker DNS discovery returns two independently scraped replicas."""
import json
import subprocess
import tempfile
import time
import urllib.request
import uuid
from pathlib import Path


def docker(*args):
    return subprocess.check_output(['docker', *args], text=True).strip()


def main():
    network = 'rustchat-monitor-test-' + uuid.uuid4().hex[:10]
    containers = []
    with tempfile.TemporaryDirectory() as temporary:
        config = Path(temporary) / 'prometheus.yml'
        config.write_text('global:\n  scrape_interval: 1s\nscrape_configs:\n  - job_name: rustchat\n    dns_sd_configs:\n      - names: [server]\n        type: A\n        port: 8080\n        refresh_interval: 1s\n', encoding='utf-8')
        docker('network', 'create', network)
        try:
            for _ in range(2):
                containers.append(docker('run', '-d', '--rm', '--network', network, '--network-alias', 'server', 'prom/node-exporter:v1.13.1', '--web.listen-address=:8080', '--collector.disable-defaults'))
            containers.append(docker('run', '-d', '--rm', '--network', network, '-p', '127.0.0.1::9090', '-v', f'{config}:/etc/prometheus/prometheus.yml:ro', 'prom/prometheus:v3.13.3', '--config.file=/etc/prometheus/prometheus.yml'))
            address = docker('port', containers[-1], '9090/tcp').splitlines()[0]
            for _ in range(45):
                try:
                    with urllib.request.urlopen(f'http://{address}/api/v1/targets', timeout=2) as response:
                        targets = json.load(response)['data']['activeTargets']
                    healthy = {target['labels']['instance'] for target in targets if target['health'] == 'up'}
                    if len(healthy) == 2:
                        print('Two Docker DNS replicas discovered and scraped independently')
                        return
                except (OSError, KeyError):
                    pass
                time.sleep(1)
            raise RuntimeError('Expected two healthy independently scraped targets')
        finally:
            for container in containers:
                subprocess.run(['docker', 'stop', container], stdout=subprocess.DEVNULL, check=False)
            subprocess.run(['docker', 'network', 'rm', network], stdout=subprocess.DEVNULL, check=False)


if __name__ == '__main__':
    main()
