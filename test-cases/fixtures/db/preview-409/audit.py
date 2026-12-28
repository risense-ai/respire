"""Offline marker scan of staged synthetic PostgreSQL and relay evidence."""

import base64
import gzip
import hashlib
import io
import json
from pathlib import Path
import re
import stat
import tarfile
from urllib.parse import unquote
import zipfile
import zlib


TARGET = Path(__file__).resolve().parents[4] / 'target' / 'p409'
SINKS = ('http', 'rows', 'history', 'logs', 'telemetry', 'backups')
ESCAPE = re.compile(r'\\u[dD][89aAbB][0-9a-fA-F]{2}\\u[dD][c-fC-F][0-9a-fA-F]{2}'
                    r'|\\u[0-9a-fA-F]{4}|\\["\\/bfnrt]')


def require(condition):
    if not condition:
        raise ValueError('Incomplete synthetic evidence')


def regular(path, directory=False):
    info = path.lstat()
    require(not getattr(info, 'st_file_attributes', 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT)
    if directory:
        require(stat.S_ISDIR(info.st_mode))
    else:
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1)


def unique_object(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs))
    return result


def parse(text):
    return json.loads(text, object_pairs_hook=unique_object, parse_constant=lambda _: require(False))


class Scan:
    def __init__(self, markers):
        self.markers = markers
        self.hits = set()
        self.records = 0

    def decode(self, data):
        # Retain positive evidence even when a different byte is malformed.
        text = data.decode('utf-8', errors='surrogateescape')
        self.inspect(text)
        require(not re.search(r'[\udc80-\udcff]', text))
        return text.removeprefix('\ufeff')

    def inspect(self, text):
        # Check each layer before unescaping. COPY doubles JSON backslashes.
        while True:
            for index, marker in enumerate(self.markers):
                if marker in text:
                    self.hits.add(index)
            decoded = ESCAPE.sub(lambda match: json.loads('"' + match[0] + '"'), text)
            if decoded == text:
                return
            text = decoded

    def request(self, record):
        require(isinstance(record.get('path'), str) and record['path'].startswith('/'))
        require(isinstance(record.get('method'), str) and record['method'])
        self.inspect(unquote(record['path'], errors='strict'))
        if 'body_base64' in record:
            require('body' not in record)
            data = base64.b64decode(record['body_base64'], validate=True)
            encoding = record.get('encoding', 'identity')
            if encoding == 'gzip':
                data = gzip.decompress(data)
            elif encoding == 'deflate':
                decoder = zlib.decompressobj()
                data = decoder.decompress(data)
                require(decoder.eof and not decoder.unused_data)
            else:
                require(encoding == 'identity')
            body = self.decode(data)
        else:
            require('body' in record and 'encoding' not in record)
            body = record['body']
        if isinstance(body, str) and body:
            body = parse(body)
        require(body is None or isinstance(body, (dict, list)) or body == '')
        if body:
            self.records += 1

    def sql(self, text):
        # Plain pg_dump with COPY or INSERT. Never execute the dump.
        self.inspect(text.replace("''", "'"))
        lower = text.lower()
        for index, marker in enumerate(self.markers):
            if marker.encode().hex() in lower:
                self.hits.add(index)
        copying = False
        count = 0
        for line in text.split('\n'):
            line = line.removesuffix('\r')
            if copying:
                if line == r'\.':
                    copying = False
                elif line:
                    count += 1
            elif re.match(r'^COPY .+ FROM stdin;$', line, re.I):
                copying = True
            elif re.match(r'^INSERT INTO .+ VALUES\s*\(', line, re.I):
                count += 1
        require(count and not copying)
        self.records += count

    def file(self, sink, name, data):
        self.inspect(name)
        name = name.lower()
        if name.endswith('.gz'):
            data = gzip.decompress(data)
            name = name[:-3]
        if sink == 'backups' and name.endswith('.zip'):
            with zipfile.ZipFile(io.BytesIO(data)) as archive:
                members = [item for item in archive.infolist() if not item.is_dir()]
                require(members)
                for item in members:
                    self.file(sink, item.filename, archive.read(item))
            return
        if sink == 'backups' and name.endswith('.tar'):
            with tarfile.open(fileobj=io.BytesIO(data), mode='r:') as archive:
                before = self.records
                for item in archive:
                    if item.isdir():
                        continue
                    require(item.isfile())
                    self.file(sink, item.name, archive.extractfile(item).read())
                require(self.records > before)
            return
        text = self.decode(data)
        require(text.strip() and '\x00' not in text)
        if sink in ('rows', 'history', 'backups'):
            require(name.endswith('.sql'))
            self.sql(text)
        elif sink == 'logs' and name.endswith(('.log', '.txt')):
            self.records += len(text.splitlines())
        else:
            require(name.endswith(('.jsonl', '.json')))
            if name.endswith('.jsonl'):
                entries = (parse(line) for line in text.split('\n') if line.strip())
            else:
                value = parse(text)
                entries = value if isinstance(value, list) else [value]
                require(entries)
            for entry in entries:
                require(isinstance(entry, dict) and entry)
                if sink == 'http':
                    self.request(entry)
                else:
                    self.records += 1


def audit(root):
    report = {'decision': 'HOLD', 'sinks': {sink: {'coverage': 'UNTESTED'} for sink in SINKS}}
    try:
        for directory in (root.parent.parent, root.parent, root):
            regular(directory, directory=True)
        manifest = root / 'markers.json'
        regular(manifest)
        raw = manifest.read_bytes()
        markers = parse(raw.decode('utf-8-sig'))
        require(isinstance(markers, list) and markers)
        require(all(isinstance(item, str) and item.strip() and item.encode() for item in markers))
        require(len(set(markers)) == len(markers))
        report.update(markers=len(markers), manifest_sha256=hashlib.sha256(raw).hexdigest())
    except (OSError, ValueError, RecursionError):
        report['manifest'] = 'UNTESTED'
        return report, 2

    incomplete = False
    leaked = False
    for sink in SINKS:
        scan = Scan(markers)
        hashes = []
        errors = 0
        try:
            folder = root / sink
            regular(folder, directory=True)
            files = sorted(folder.iterdir())
            require(files)
        except (OSError, ValueError):
            files = []
            errors += 1
        for path in files:
            try:
                regular(path)
                data = path.read_bytes()
                hashes.append(hashlib.sha256(data).hexdigest())
                scan.file(sink, path.name, data)
            except (OSError, ValueError, EOFError, TypeError, RecursionError, RuntimeError,
                    zipfile.BadZipFile, tarfile.TarError, zlib.error):
                errors += 1
        missing = bool(errors or not scan.records)
        incomplete |= missing
        leaked |= bool(scan.hits)
        report['sinks'][sink] = {
            'coverage': 'UNTESTED' if missing else 'SCANNED',
            'records': scan.records, 'errors': errors, 'sha256': hashes,
            'marker_indexes': sorted(scan.hits),
        }
    return report, 1 if leaked else 2 if incomplete else 0


if __name__ == '__main__':
    result, code = audit(TARGET / 'replay')
    print(json.dumps(result, indent=2))
    raise SystemExit(code)
