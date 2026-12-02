"""Exercise backup metric writers without creating or modifying a backup."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time


def main():
    here = Path(__file__).resolve().parent
    shell = shutil.which('sh')
    git_shell = Path(os.environ.get('ProgramFiles', 'C:/Program Files')) / 'Git/bin/sh.exe'
    if not shell and git_shell.exists():
        shell = str(git_shell)
    powershell = shutil.which('pwsh') or shutil.which('powershell')
    if not shell:
        raise RuntimeError('A POSIX shell is required')
    with tempfile.TemporaryDirectory() as directory:
        env = os.environ.copy()
        env['RUSTCHAT_MONITOR_TEXTFILE_DIR'] = directory
        subprocess.run([shell, str(here / 'write-backup-metric.sh'), 'database'], env=env, check=True)
        assert 'kind="database"' in (Path(directory) / 'rustchat_backup_database.prom').read_text()
        invalid = subprocess.run([shell, str(here / 'write-backup-metric.sh'), 'invalid'], env=env, check=False)
        assert invalid.returncode != 0
        subprocess.run([shell, str(here / 'write-verification-metric.sh'), 'success'], env=env, check=True)
        verified = (Path(directory) / 'rustchat_backup_verified.prom').read_text()
        assert 'rustchat_backup_verification_last_success_timestamp_seconds' in verified
        subprocess.run([shell, str(here / 'write-verification-metric.sh'), 'failure'], env=env, check=True)
        assert (Path(directory) / 'rustchat_backup_verified.prom').read_text() == verified
        assert 'rustchat_backup_verification_last_attempt_success 0' in (Path(directory) / 'rustchat_backup_verification.prom').read_text()
        failed_verification = subprocess.run([shell, str(here.parent / 'verify-backup-monitored.sh'), str(Path(directory) / 'missing.dump')], env=env, capture_output=True, text=True, check=False)
        assert failed_verification.returncode == 2
        assert 'rustchat_backup_verification_last_attempt_success 0' in (Path(directory) / 'rustchat_backup_verification.prom').read_text()
        status = subprocess.run([sys.executable, str(here.parent / 'backup-status.py'), '--directory', directory], env=env, capture_output=True, text=True, check=False)
        assert status.returncode == 1 and 'failed or unknown' in status.stdout
        subprocess.run([shell, str(here / 'write-verification-metric.sh'), 'success'], env=env, check=True)
        status = subprocess.run([sys.executable, str(here.parent / 'backup-status.py'), '--directory', directory], env=env, capture_output=True, text=True, check=False)
        assert status.returncode == 0, status.stdout
        missing_full = subprocess.run([sys.executable, str(here.parent / 'backup-status.py'), '--directory', directory, '--require-full'], env=env, capture_output=True, text=True, check=False)
        assert missing_full.returncode == 1 and 'Full snapshot: unknown or missing' in missing_full.stdout
        (Path(directory) / 'rustchat_backup_database.prom').write_text(f'rustchat_backup_last_success_timestamp_seconds{{kind="database"}} {int(time.time()) - 27 * 3600}\n')
        stale = subprocess.run([sys.executable, str(here.parent / 'backup-status.py'), '--directory', directory], env=env, capture_output=True, text=True, check=False)
        assert stale.returncode == 1 and 'Database backup: stale' in stale.stdout
        if powershell:
            subprocess.run([powershell, '-NoProfile', '-File', str(here / 'write-backup-metric.ps1'), '-Kind', 'full'], env=env, check=True)
            assert 'kind="full"' in (Path(directory) / 'rustchat_backup_full.prom').read_text()
    print('Backup metric writers passed' + (' (shell and PowerShell)' if powershell else ' (shell; PowerShell unavailable)'))


if __name__ == '__main__':
    main()
