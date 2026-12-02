"""Exercise backup metric writers without creating or modifying a backup."""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile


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
        if powershell:
            subprocess.run([powershell, '-NoProfile', '-File', str(here / 'write-backup-metric.ps1'), '-Kind', 'full'], env=env, check=True)
            assert 'kind="full"' in (Path(directory) / 'rustchat_backup_full.prom').read_text()
    print('Backup metric writers passed' + (' (shell and PowerShell)' if powershell else ' (shell; PowerShell unavailable)'))


if __name__ == '__main__':
    main()
