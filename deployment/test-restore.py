"""Rehearse the backup and restore scripts against a disposable Compose database and bucket.

Run from anywhere with Docker, the AWS CLI and a built server binary:

    cargo build -p rustchat-server        # in backend/
    python3 deployment/test-restore.py

It checks that each restore brings the data back, leaves every table owned by the
migration role and lets `migrate` run again, and that the full restore accepts an
empty bucket and refuses a used one. Everything it creates is removed afterwards.
The server container is a stand-in: only the scripts' stop and start matter here.
PowerShell scripts are skipped when neither pwsh nor powershell is installed.
"""
import os
from pathlib import Path
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parent.parent
PROJECT = 'rustchat-restore-test-' + secrets.token_hex(4)
GARAGE = PROJECT + '-garage'
BUCKET = 'rustchat-restore-test'
USER_ID = '01900000-0000-7000-8000-000000000001'


def free_port():
    with socket.socket() as probe:
        probe.bind(('127.0.0.1', 0))
        return probe.getsockname()[1]


def run(command, env, check=True, **options):
    result = subprocess.run([str(part) for part in command], cwd=ROOT, env=env, capture_output=True, text=True, check=False, **options)
    if check and result.returncode != 0:
        raise RuntimeError(f'{" ".join(str(part) for part in command[:6])} ... exited {result.returncode}\n{result.stdout[-2000:]}\n{result.stderr[-2000:]}')
    return result


def main():
    shell = shutil.which('sh')
    git_shell = Path(os.environ.get('ProgramFiles', 'C:/Program Files')) / 'Git/bin/sh.exe'
    if not shell and git_shell.exists():
        shell = str(git_shell)
    powershell = shutil.which('pwsh') or shutil.which('powershell')
    default_binary = ROOT / 'backend/target/debug' / ('rustchat-server.exe' if os.name == 'nt' else 'rustchat-server')
    server_binary = Path(os.environ.get('RUSTCHAT_SERVER_BIN') or default_binary)
    for name, found in [('a POSIX shell', shell), ('docker', shutil.which('docker')), ('the AWS CLI', shutil.which('aws')), (f'the server binary at {server_binary}', server_binary.is_file())]:
        if not found:
            raise RuntimeError(f'{name} is required')

    # Settings come from the generated env file only, never from the caller's shell.
    base_env = {key: value for key, value in os.environ.items() if not key.startswith(('RUSTCHAT_', 'POSTGRES_', 'APP_DB_', 'MIGRATOR_DB_', 'AWS_', 'PG')) and key != 'DATABASE_URL'}

    with tempfile.TemporaryDirectory() as temporary:
        work = Path(temporary)
        database_port, s3_port = free_port(), free_port()
        migrator_password = secrets.token_hex(16)
        access_key, secret_key = 'GK' + secrets.token_hex(12), secrets.token_hex(32)
        endpoint = f'http://127.0.0.1:{s3_port}'
        env_file = work / 'test.env'
        env_file.write_text('\n'.join([
            f'POSTGRES_PASSWORD={secrets.token_hex(16)}', f'APP_DB_PASSWORD={secrets.token_hex(16)}',
            f'MIGRATOR_DB_PASSWORD={migrator_password}', 'RUSTCHAT_DOMAIN=localhost',
            f'RUSTCHAT_S3_ENDPOINT={endpoint}', 'RUSTCHAT_S3_REGION=garage', f'RUSTCHAT_S3_BUCKET={BUCKET}',
            f'RUSTCHAT_S3_ACCESS_KEY_ID={access_key}', f'RUSTCHAT_S3_SECRET_ACCESS_KEY={secret_key}', '',
        ]), encoding='ascii')
        override = work / 'override.yml'
        override.write_text(
            'services:\n'
            f'  db:\n    ports: ["127.0.0.1:{database_port}:5432"]\n'
            '  server:\n    image: postgres:18\n    entrypoint: ["sleep"]\n    command: ["infinity"]\n    healthcheck:\n      disable: true\n',
            encoding='ascii')
        (work / 'garage.toml').write_text(
            'metadata_dir = "/tmp/meta"\ndata_dir = "/tmp/data"\nreplication_factor = 1\nrpc_bind_addr = "[::]:3901"\n'
            f'rpc_secret = "{secrets.token_hex(32)}"\n[s3_api]\ns3_region = "garage"\napi_bind_addr = "[::]:3900"\n',
            encoding='ascii')

        env = dict(base_env, RUSTCHAT_ENV_FILE=env_file.as_posix(), RUSTCHAT_PROJECT=PROJECT, RUSTCHAT_MONITOR_TEXTFILE_DIR=(work / 'metrics').as_posix())
        aws_env = dict(base_env, AWS_ACCESS_KEY_ID=access_key, AWS_SECRET_ACCESS_KEY=secret_key, AWS_DEFAULT_REGION='garage')
        compose = ['docker', 'compose', '--project-name', PROJECT, '--env-file', env_file, '-f', ROOT / 'deployment/compose.yml', '-f', override]

        def sql(statement):
            return run(compose + ['exec', '-T', 'db', 'psql', '-U', 'rustchat', '-d', 'rustchat', '-v', 'ON_ERROR_STOP=1', '-Atc', statement], env).stdout.strip()

        def garage(*arguments):
            return run(['docker', 'exec', GARAGE, '/garage', *arguments], env)

        def aws(*arguments, check=True):
            return run(['aws', *arguments, '--endpoint-url', endpoint], aws_env, check=check)

        def migrate():
            database = f'postgres://rustchat_migrator:{migrator_password}@127.0.0.1:{database_port}/rustchat'
            run([server_binary, 'migrate'], dict(base_env, DATABASE_URL=database))

        def add_marker():
            sql(f"INSERT INTO users(id,username,password_hash,created_at) VALUES('{USER_ID}','restoremarker','not-a-hash',now()) ON CONFLICT DO NOTHING")

        def check_restored(label):
            assert sql(f"SELECT count(*) FROM users WHERE id='{USER_ID}'") == '1', f'{label}: data was not restored'
            owners = sql("SELECT string_agg(DISTINCT tableowner, ',') FROM pg_tables WHERE schemaname='public'")
            assert owners == 'rustchat_migrator', f'{label}: tables are owned by {owners}'
            assert sql("SELECT has_table_privilege('rustchat_app','users','SELECT,INSERT,UPDATE,DELETE')") == 't', f'{label}: the application role lost access'
            migrate()
            print(f'{label}: data, ownership and migration passed')

        def script(name, *arguments, check=True):
            return run([powershell, '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', ROOT / 'deployment' / name, *arguments], env, check=check)

        try:
            run(['docker', 'run', '-d', '--name', GARAGE, '-p', f'127.0.0.1:{s3_port}:3900', '-v', f'{work / "garage.toml"}:/etc/garage.toml:ro', 'dxflrs/garage:v2.5.0'], env)
            for _ in range(30):
                if run(['docker', 'exec', GARAGE, '/garage', 'status'], env, check=False).returncode == 0:
                    break
                time.sleep(1)
            node = garage('node', 'id', '-q').stdout.strip().split('@')[0]
            garage('layout', 'assign', '-z', 'test', '-c', '1G', node)
            garage('layout', 'apply', '--version', '1')
            garage('key', 'import', '--yes', '-n', 'restore-test', access_key, secret_key)
            garage('bucket', 'create', BUCKET)
            garage('bucket', 'allow', '--read', '--write', '--owner', BUCKET, '--key', 'restore-test')

            run(compose + ['up', '-d', '--wait', '--no-build', 'db'], env)
            run(compose + ['up', '-d', '--no-build', 'server'], env)
            migrate()
            add_marker()

            run([shell, 'deployment/backup.sh', (work / 'dumps').as_posix()], env)
            dump = next((work / 'dumps').glob('*.dump'))
            sql(f"DELETE FROM users WHERE id='{USER_ID}'")
            run([shell, 'deployment/restore.sh', dump.as_posix()], env)
            check_restored('restore.sh')

            if not powershell:
                print('PowerShell is not installed: restore.ps1 and restore-full.ps1 were NOT tested')
                return
            common = ['-EnvFile', env_file, '-ProjectName', PROJECT]
            sql(f"DELETE FROM users WHERE id='{USER_ID}'")
            script('restore.ps1', '-BackupFile', dump, *common)
            check_restored('restore.ps1')

            payload = work / 'object.txt'
            payload.write_text('restore me\n', encoding='ascii')
            aws('s3', 'cp', str(payload), f's3://{BUCKET}/attachments/example')
            # One bucket setting present and one absent: a backup must handle both.
            cors = work / 'cors.json'
            cors.write_text('{"CORSRules":[{"AllowedOrigins":["https://localhost"],"AllowedMethods":["GET"]}]}', encoding='ascii')
            aws('s3api', 'put-bucket-cors', '--bucket', BUCKET, '--cors-configuration', f'file://{cors}')
            script('backup-full.ps1', '-OutputDirectory', work / 'snapshots', *common)
            snapshot = next((work / 'snapshots').iterdir())
            aws('s3', 'rm', f's3://{BUCKET}', '--recursive')
            aws('s3api', 'delete-bucket-cors', '--bucket', BUCKET)
            sql(f"DELETE FROM users WHERE id='{USER_ID}'")
            script('restore-full.ps1', '-SnapshotDirectory', snapshot, *common)
            check_restored('restore-full.ps1')
            aws('s3', 'cp', f's3://{BUCKET}/attachments/example', str(work / 'restored.txt'))
            assert (work / 'restored.txt').read_bytes() == payload.read_bytes(), 'restore-full.ps1: the object differs'
            assert 'https://localhost' in aws('s3api', 'get-bucket-cors', '--bucket', BUCKET).stdout, 'restore-full.ps1: CORS was not restored'

            sql(f"DELETE FROM users WHERE id='{USER_ID}'")
            refused = script('restore-full.ps1', '-SnapshotDirectory', snapshot, *common, check=False)
            assert refused.returncode != 0 and 'empty target bucket' in refused.stderr + refused.stdout, 'restore-full.ps1: a used bucket was not refused'
            assert sql(f"SELECT count(*) FROM users WHERE id='{USER_ID}'") == '0', 'restore-full.ps1: a refused restore changed the database'
            print('restore-full.ps1: refused a bucket that already holds objects')
        finally:
            run(['docker', 'rm', '-f', GARAGE], env, check=False)
            run(compose + ['down', '-v', '--remove-orphans'], env, check=False)
    print('Backup and restore rehearsal passed')


if __name__ == '__main__':
    sys.exit(main())
