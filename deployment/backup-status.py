"""Show backup and scratch-restore verification freshness from local markers."""
import argparse
import os
from pathlib import Path
import re
import time


def metric(path, name):
    try:
        text = path.read_text(encoding='utf-8')
    except (OSError, UnicodeError):
        return None
    match = re.search(r'^' + re.escape(name) + r'(?:\{[^\n]*\})?[ \t]+([0-9]+)[ \t]*$', text, re.MULTILINE)
    return int(match.group(1)) if match else None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--directory', default=os.environ.get('RUSTCHAT_MONITOR_TEXTFILE_DIR', 'deployment/monitoring/textfile'))
    parser.add_argument('--backup-max-hours', type=int, default=26)
    parser.add_argument('--verification-max-hours', type=int, default=168)
    parser.add_argument('--require-full', action='store_true')
    args = parser.parse_args()
    if args.backup_max_hours <= 0 or args.verification_max_hours <= 0:
        parser.error('freshness limits must be positive')
    root = Path(args.directory)
    now = time.time()
    healthy = True

    def freshness(label, filename, name, hours):
        nonlocal healthy
        value = metric(root / filename, name)
        if value is None or value > now + 300:
            healthy = False
            print(f'{label}: unknown or missing')
        elif now - value > hours * 3600:
            healthy = False
            print(f'{label}: stale (older than {hours} hours)')
        else:
            print(f'{label}: recorded within {hours} hours')

    freshness('Database backup', 'rustchat_backup_database.prom', 'rustchat_backup_last_success_timestamp_seconds', args.backup_max_hours)
    if args.require_full:
        freshness('Full snapshot', 'rustchat_backup_full.prom', 'rustchat_backup_last_success_timestamp_seconds', args.backup_max_hours)
    freshness('Scratch restore verification', 'rustchat_backup_verified.prom', 'rustchat_backup_verification_last_success_timestamp_seconds', args.verification_max_hours)
    result = metric(root / 'rustchat_backup_verification.prom', 'rustchat_backup_verification_last_attempt_success')
    if result != 1:
        healthy = False
        print('Latest verification attempt: failed or unknown')
    else:
        print('Latest verification attempt: passed')
    print('Markers record script results; verify restores on the intended host and protect backup copies.')
    return 0 if healthy else 1


if __name__ == '__main__':
    raise SystemExit(main())
