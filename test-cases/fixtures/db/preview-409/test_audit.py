"""Run with py -3 -I -B test-cases/fixtures/db/preview-409/test_audit.py -v."""

import base64
import gzip
import io
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch
from urllib.parse import quote
import zipfile
import zlib

sys.path.insert(0, str(Path(__file__).resolve().parent))
import audit


MARKERS = ['tail-\u96ea🌬-409', 'title-e\u0301-409']
CLEAN = 'opaque-409'


def dump(value):
    field = json.dumps({'nested': value}).replace('\\', '\\\\')
    return f'COPY public.synthetic (payload) FROM stdin;\n{field}\n\\.\n'.encode()


def request(value, encoding='gzip'):
    raw = json.dumps({'items': [{'blob': {'extra': value}}]}).encode()
    compress = {'gzip': lambda data: gzip.compress(data, mtime=0), 'deflate': zlib.compress}
    return json.dumps({
        'method': 'POST', 'path': '/v2/push/batch', 'encoding': encoding,
        'body_base64': base64.b64encode(compress[encoding](raw)).decode(),
    }).encode()


def fixture(sink, value):
    if sink == 'http':
        return 'requests.jsonl', request(value)
    if sink == 'logs':
        return 'errors.log', ('x' * 65535 + value).encode()
    if sink == 'telemetry':
        return 'events.jsonl', json.dumps({'error': json.dumps({value: 1})}).encode()
    if sink == 'backups':
        return 'snapshot.sql.gz', gzip.compress(dump(value), mtime=0)
    if sink == 'history':
        return 'history.sql', f"INSERT INTO history VALUES ('\\x{value.encode().hex()}');".encode()
    return 'rows.sql', dump(value)


class Controls(unittest.TestCase):
    def setUp(self):
        audit.TARGET.mkdir(parents=True, exist_ok=True)
        temp = tempfile.TemporaryDirectory(dir=audit.TARGET)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / 'markers.json').write_bytes(json.dumps(MARKERS).encode())
        for sink in audit.SINKS:
            (self.root / sink).mkdir()
            self.stage(sink, CLEAN)

    def stage(self, sink, value):
        name, data = fixture(sink, value)
        (self.root / sink / name).write_bytes(data)

    def check(self, expected):
        report, code = audit.audit(self.root)
        self.assertEqual(code, expected, report)
        self.assertEqual(report['decision'], 'HOLD')
        for marker in [*MARKERS, CLEAN]:
            self.assertNotIn(marker, json.dumps(report, ensure_ascii=False))
        return report['sinks']

    def test_each_sink_clean_then_exposed_in_isolation(self):
        clean = self.check(0)
        for sink in audit.SINKS:
            with self.subTest(sink=sink):
                self.assertEqual(clean[sink]['coverage'], 'SCANNED')
                self.assertEqual(clean[sink]['records'], 1)
                self.assertEqual(clean[sink]['marker_indexes'], [])
                self.stage(sink, 'x' * 501 + ''.join(MARKERS))
                exposed = self.check(1)
                self.assertEqual(exposed[sink]['marker_indexes'], [0, 1])
                self.assertEqual(exposed[sink]['coverage'], 'SCANNED')
                self.assertEqual([key for key in exposed if exposed[key] != clean[key]], [sink])
                self.stage(sink, CLEAN)

    def test_archives_scan_later_member(self):
        for suffix in ['zip', 'tar.gz']:
            buffer = io.BytesIO()
            members = {'first.sql': dump(CLEAN), 'nested/second.sql': dump(MARKERS[1])}
            if suffix == 'zip':
                with zipfile.ZipFile(buffer, 'w', zipfile.ZIP_DEFLATED) as archive:
                    for name, data in members.items():
                        archive.writestr(name, data)
            else:
                with tarfile.open(fileobj=buffer, mode='w:gz') as archive:
                    for name, data in members.items():
                        info = tarfile.TarInfo(name)
                        info.size = len(data)
                        archive.addfile(info, io.BytesIO(data))
            path = self.root / 'backups' / ('copy.' + suffix)
            path.write_bytes(buffer.getvalue())
            result = self.check(1)['backups']
            self.assertEqual(result['records'], 3)
            self.assertEqual(result['marker_indexes'], [1])
            path.unlink()

    def test_decoded_query_and_deflated_body(self):
        event = {'path': '/push?q=' + quote(MARKERS[1]), 'method': 'POST', 'body': {'id': 1}}
        path = self.root / 'http' / 'retry.jsonl'
        path.write_bytes(json.dumps(event).encode() + b'\n' + request(MARKERS[0], 'deflate'))
        self.assertEqual(self.check(1)['http']['marker_indexes'], [0, 1])

    def test_missing_empty_and_denied(self):
        with patch.object(Path, 'iterdir', side_effect=PermissionError):
            self.assertTrue(all(s['coverage'] == 'UNTESTED' for s in self.check(2).values()))
        path = self.root / 'history' / 'history.sql'
        path.unlink()
        self.assertEqual(self.check(2)['history']['coverage'], 'UNTESTED')
        path.parent.rmdir()
        self.assertEqual(self.check(2)['history']['coverage'], 'UNTESTED')
        self.stage('logs', MARKERS[0])
        self.assertEqual(self.check(1)['history']['coverage'], 'UNTESTED')

    def test_invalid_evidence_alongside_valid_files(self):
        for sink, name, data in [
            ('http', 'bad.jsonl', b'{"path":"/push","method":"POST","body_base64":"!"}'),
            ('telemetry', 'bad.json', b'{"x":1,"x":2}'),
            ('rows', 'partial.sql', b'COPY t (a) FROM stdin;\nrow'),
            ('history', 'no-data.sql', b'-- empty'),
            ('logs', 'invalid.log', b'\xff'),
            ('backups', 'bad.sql.gz', gzip.compress(dump(CLEAN))[:-2]),
            ('backups', 'custom.dump', b'PGDMP'),
            ('backups', 'empty.zip', b''),
        ]:
            path = self.root / sink / name
            path.write_bytes(data)
            self.assertEqual(self.check(2)[sink]['coverage'], 'UNTESTED')
            path.unlink()

    def test_invalid_utf8_preserves_hits_and_holds(self):
        path = self.root / 'logs' / 'mixed.log'
        path.write_bytes(b'\xff' + MARKERS[0].encode())
        result = self.check(1)['logs']
        self.assertEqual(result['marker_indexes'], [0])
        self.assertEqual(result['coverage'], 'UNTESTED')

    def test_invalid_manifest(self):
        for data in [b'[]', b'["a","a"]', b'[null]', b'\xff']:
            (self.root / 'markers.json').write_bytes(data)
            self.assertTrue(all(s['coverage'] == 'UNTESTED' for s in self.check(2).values()))


if __name__ == '__main__':
    unittest.main()
