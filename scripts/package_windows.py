"""Build inputs and portable packaging for TB Ji on Windows x64."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parent.parent
MANIFEST = ROOT / 'tb-ji-native/Cargo.toml'
SDK_NAME = 'ffmpeg-n8.1.3-1018-g945159fc5b-win64-lgpl-shared-8.1'
SDK_URL = f'https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-11-30-12-45/{SDK_NAME}.zip'
SDK_SHA256 = 'ee25bbe9f737686b2184ff119cada3f3db3371e73d9a5839c63feaee84537d4e'
DECODER_NAME = 'TB-Ji-Pet-Windows-x64-0.5.2.zip'
DECODER_URL = f'https://github.com/2006sila/tb-ji/releases/download/0.5.2/{DECODER_NAME}'
DECODER_SHA256 = '429d85ceb0f36dc19600431e06e5bf4bea67955e9d501d10cc3e13fdbfb4bd1c'
DLLS = ('avcodec-62.dll', 'avformat-62.dll', 'avutil-60.dll', 'swscale-9.dll')
LICENSE_PREFIXES = ('LICENSE', 'LICENCE', 'COPYING', 'NOTICE', 'COPYRIGHT')


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def checked_archive(path, expected):
    if digest(path) != expected:
        raise ValueError(f'SHA-256 mismatch: {path}')
    return zipfile.ZipFile(path)


def fetch(path, url, expected):
    if not path.exists():
        with tempfile.TemporaryDirectory(dir=path.parent) as directory:
            pending = Path(directory) / path.name
            with urllib.request.urlopen(url, timeout=120) as source, pending.open('wb') as output:
                shutil.copyfileobj(source, output)
            if digest(pending) != expected:
                raise ValueError(f'SHA-256 mismatch: {url}')
            pending.replace(path)
    return checked_archive(path, expected)


def prepare(directory):
    directory.mkdir(parents=True, exist_ok=True)
    sdk = directory / 'sdk'
    with fetch(directory / f'{SDK_NAME}.zip', SDK_URL, SDK_SHA256) as archive:
        prefix = f'{SDK_NAME}/'
        for member in archive.namelist():
            relative = member.removeprefix(prefix)
            if relative.startswith(('include/', 'lib/')) and not relative.endswith('/'):
                target = sdk / relative
                target.parent.mkdir(parents=True, exist_ok=True)
                with archive.open(member) as source, target.open('wb') as output:
                    shutil.copyfileobj(source, output)
    runtime = sdk / 'bin'
    runtime.mkdir(exist_ok=True)
    with fetch(directory / DECODER_NAME, DECODER_URL, DECODER_SHA256) as archive:
        for name in DLLS:
            (runtime / name).write_bytes(archive.read(name))
    return sdk.resolve()


def check_dependencies(directory):
    system32 = Path(os.environ['SystemRoot']) / 'System32'
    for name in ('TB-Ji-Pet.exe', *DLLS):
        output = subprocess.check_output(
            ['dumpbin.exe', '/nologo', '/dependents', str(directory / name)],
            text=True, errors='replace',
        )
        imports = set(re.findall(r'^\s+([\w.-]+\.dll)\s*$', output.lower(), re.MULTILINE))
        if name == 'TB-Ji-Pet.exe' and not set(DLLS).issubset(imports):
            raise ValueError(f'Unexpected EXE decoder imports: {sorted(imports)}')
        for imported in sorted(imports - set(DLLS)):
            if imported.startswith(('api-ms-win-', 'ext-ms-win-')):
                continue
            if imported.startswith(('vcruntime', 'msvcp', 'libgcc', 'libstdc++', 'libwinpthread')) or not (system32 / imported).is_file():
                raise ValueError(f'{name} requires a runtime DLL outside the portable package: {imported}')


def copy_rust_licenses(destination, decoder):
    metadata = json.loads(subprocess.check_output(
        ['cargo', 'metadata', '--locked', '--format-version', '1', '--manifest-path', str(MANIFEST)],
    ))
    baseline = set(decoder.namelist())
    for package in metadata['packages']:
        if package['source'] is None:
            continue
        folder = f"{package['name']}-{package['version']}"
        target = destination / folder
        target.mkdir()
        source = Path(package['manifest_path']).parent
        files = sorted(p for p in source.iterdir() if p.is_file() and p.name.upper().startswith(LICENSE_PREFIXES))
        if files:
            for path in files:
                shutil.copyfile(path, target / path.name)
            continue
        prefix = f'licenses/rust/{folder}/'
        inherited = sorted(name for name in baseline if name.startswith(prefix) and not name.endswith('/'))
        if not inherited:
            raise ValueError(f'No license files found for {folder}')
        for name in inherited:
            (target / Path(name).name).write_bytes(decoder.read(name))


def package(application, decoder_path, output):
    version = tomllib.loads(MANIFEST.read_text(encoding='utf-8'))['package']['version']
    output.mkdir(parents=True, exist_ok=True)
    destination = output / f'TB-Ji-Pet-Windows-x64-{version}.zip'
    with tempfile.TemporaryDirectory(dir=output) as directory, checked_archive(decoder_path, DECODER_SHA256) as decoder:
        temp = Path(directory)
        stage = temp / 'portable'
        stage.mkdir()
        for name in decoder.namelist():
            if name in DLLS or (name.startswith('ffmpeg/') and not name.endswith('/')):
                target = stage / name
                target.parent.mkdir(parents=True, exist_ok=True)
                with decoder.open(name) as source, target.open('wb') as stream:
                    shutil.copyfileobj(source, stream)
        shutil.copyfile(application, stage / 'TB-Ji-Pet.exe')
        shutil.copyfile(ROOT / 'LICENSE', stage / 'LICENSE')
        shutil.copyfile(ROOT / 'README.md', stage / '使用说明.md')
        shutil.copytree(ROOT / 'assets/motion', stage / 'assets/motion')
        licenses = stage / 'licenses/rust'
        licenses.mkdir(parents=True)
        copy_rust_licenses(licenses, decoder)
        check_dependencies(stage)
        files = sorted(p for p in stage.rglob('*') if p.is_file())
        (stage / 'SHA256SUMS.txt').write_text(
            ''.join(f'{digest(path)}  {path.relative_to(stage).as_posix()}\n' for path in files),
            encoding='utf-8', newline='\n',
        )
        pending = temp / destination.name
        with zipfile.ZipFile(pending, 'w', zipfile.ZIP_DEFLATED, compresslevel=5) as archive:
            for path in sorted((*files, stage / 'SHA256SUMS.txt')):
                info = zipfile.ZipInfo(path.relative_to(stage).as_posix(), (2020, 1, 1, 0, 0, 0))
                info.compress_type = zipfile.ZIP_DEFLATED
                with path.open('rb') as source, archive.open(info, 'w') as target:
                    shutil.copyfileobj(source, target)
        pending.replace(destination)
    print(f'{destination} SHA-256 {digest(destination)}')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest='command', required=True)
    prepare_parser = commands.add_parser('prepare')
    prepare_parser.add_argument('directory', type=Path)
    package_parser = commands.add_parser('package')
    package_parser.add_argument('application', type=Path)
    package_parser.add_argument('decoder_archive', type=Path)
    package_parser.add_argument('output', type=Path)
    args = parser.parse_args()
    if args.command == 'prepare':
        print(prepare(args.directory))
    else:
        package(args.application, args.decoder_archive, args.output)


if __name__ == '__main__':
    main()
