"""Synthetic tests for the one-time preview fixture publication."""
import base64
import copy
import hashlib
import io
import struct
import tempfile
from pathlib import Path
import zlib
import zipfile
import unittest
from unittest.mock import patch

import publish


class FixtureBodyTests(unittest.TestCase):
    head = 'a' * 40
    url = 'https://github.com/risense-ai/respire/blob/' + 'b' * 40 + '/pr-17/' + head + '/'

    def setUp(self):
        self.fixture = {
            'state': 'open', 'draft': True, 'body': publish.FIXTURE_BODY,
            'head': {'repo': {'full_name': publish.REPO}, 'sha': self.head,
                     'ref': 'test/client2-preview-fixture'},
            'base': {'ref': 'main'}, 'labels': [{'name': 'ui-preview'}],
        }

    def test_replaces_only_the_exact_opt_in_body_then_reads_it_back(self):
        expected = publish.fixture_body(self.fixture, self.head, self.url)
        self.assertIsNotNone(expected)
        for name in ('en.png', 'zh.png', 'en.mp4', 'zh.mp4'):
            self.assertIn(self.url + name, expected)
        final = dict(self.fixture, body=expected)
        with patch.object(publish, 'api', side_effect=[self.fixture, {}, final]) as api:
            publish.publish_fixture_body(17, self.head, self.url)
        self.assertEqual(api.call_args_list[1].args, ('PATCH', 'pulls/17', {'body': expected}))
        self.assertEqual(api.call_args_list[-1].args, ('GET', 'pulls/17'))

    def test_never_mutates_an_ordinary_pr_or_a_changed_fixture(self):
        cases = [
            dict(self.fixture, body='Human text\n' + publish.FIXTURE_BODY),
            dict(self.fixture, body=None),
            dict(self.fixture, draft=False),
            dict(self.fixture, labels=[]),
        ]
        ordinary = copy.deepcopy(self.fixture)
        ordinary['head']['ref'] = 'feat/client2-settings'
        cases.append(ordinary)
        stale = copy.deepcopy(self.fixture)
        stale['head']['sha'] = 'c' * 40
        cases.append(stale)
        for case in cases:
            with patch.object(publish, 'api', return_value=case) as api:
                publish.publish_fixture_body(17, self.head, self.url)
            api.assert_called_once_with('GET', 'pulls/17')

    def test_does_not_claim_publication_without_matching_readback(self):
        with patch.object(publish, 'api', side_effect=[self.fixture, {}, self.fixture]):
            with self.assertRaisesRegex(ValueError, 'not verified'):
                publish.publish_fixture_body(17, self.head, self.url)


class WorkflowRunPublishTests(unittest.TestCase):
    head = 'a' * 40
    run_id = 123
    attempt = 2
    number = 17

    def setUp(self):
        self.run = {
            'id': self.run_id, 'run_attempt': self.attempt,
            'repository': {'full_name': publish.REPO},
            'event': 'pull_request', 'status': 'completed', 'conclusion': 'success',
            'path': '.github/workflows/ui-preview.yml',
            'head_repository': {'full_name': publish.REPO}, 'head_sha': self.head,
            'pull_requests': [{'number': self.number}],
        }
        self.pr = {
            'state': 'open', 'draft': False, 'body': 'Human-authored PR',
            'head': {'repo': {'full_name': publish.REPO}, 'sha': self.head,
                     'ref': 'feat/client2-settings'},
            'base': {'ref': 'main'}, 'labels': [],
        }

        def chunk(kind, data):
            return (struct.pack('>I', len(data)) + kind + data
                    + struct.pack('>I', zlib.crc32(kind + data)))

        png = (b'\x89PNG\r\n\x1a\n'
               + chunk(b'IHDR', struct.pack('>IIBBBBB', 1, 1, 8, 2, 0, 0, 0))
               + chunk(b'IDAT', zlib.compress(b'\x00\x00\x00\x00'))
               + chunk(b'IEND', b''))
        mp4 = struct.pack('>I4s4sI4s4s', 24, b'ftyp', b'isom', 0, b'isom', b'mp42')
        mp4 += struct.pack('>I4s', 8, b'mdat')
        self.media = {name: png if name.endswith('.png') else mp4 for name in publish.FILES}
        archive = io.BytesIO()
        with zipfile.ZipFile(archive, 'w', zipfile.ZIP_DEFLATED) as zipped:
            for name, data in self.media.items():
                zipped.writestr(name, data)
        self.raw = archive.getvalue()
        self.artifact = {
            'id': 456, 'name': f'ui-{self.run_id}-{self.attempt}-{self.number}-{self.head}',
            'expired': False, 'workflow_run': {'id': self.run_id},
            'size_in_bytes': len(self.raw),
            'digest': 'sha256:' + hashlib.sha256(self.raw).hexdigest(),
        }
        self.artifacts = [self.artifact]
        self.previous = 'b' * 40
        self.pr_reads = 0
        self.changed_head = False

    def api(self, method, path, payload=None, raw=False):
        if method == 'GET':
            if path == f'actions/runs/{self.run_id}':
                return self.run
            if path == f'actions/runs/{self.run_id}/artifacts?per_page=100&page=1':
                return {'artifacts': self.artifacts, 'total_count': len(self.artifacts)}
            if path == 'actions/artifacts/456/zip':
                self.assertTrue(raw)
                return self.raw
            if path == f'pulls/{self.number}':
                self.pr_reads += 1
                result = copy.deepcopy(self.pr)
                if self.changed_head and self.pr_reads > 1:
                    result['head']['sha'] = 'c' * 40
                return result
            if path == 'git/matching-refs/heads/ui-previews':
                return ([{'ref': 'refs/heads/ui-previews', 'object': {'sha': self.previous}}]
                        if self.previous else [])
            if path == 'git/commits/' + str(self.previous):
                return {'tree': {'sha': 'old-tree'}}
        if method == 'POST' and path in ('git/blobs', 'git/trees', 'git/commits'):
            return {'sha': {'git/blobs': 'blob', 'git/trees': 'tree',
                            'git/commits': 'd' * 40}[path]}
        if ((method == 'PATCH' and path == 'git/refs/heads/ui-previews')
                or (method == 'POST' and path in ('git/refs', 'check-runs'))):
            return {}
        self.fail(f'Unexpected API call: {method} {path}')

    def invoke(self, error=None, message=None, argv=(), github_output=None):
        env = {
            'GITHUB_REPOSITORY': publish.REPO,
            'SOURCE_RUN_ID': str(self.run_id), 'SOURCE_RUN_ATTEMPT': str(self.attempt),
        }
        if github_output is not None:
            env['GITHUB_OUTPUT'] = str(github_output)
        with patch.dict(publish.os.environ, env, clear=True), patch.object(
                publish, 'api', side_effect=self.api) as api, patch('builtins.print') as output:
            if error:
                with self.assertRaisesRegex(error, message or '.'):
                    publish.main(list(argv))
            else:
                publish.main(list(argv))
        return api.call_args_list, output

    def assert_no_writes(self, calls, reachable_only=False):
        for call in calls:
            method, path = call.args[:2]
            if reachable_only and path in ('git/blobs', 'git/trees', 'git/commits'):
                continue
            self.assertEqual(method, 'GET', call)

    def test_publishes_verified_media_and_check_for_existing_or_new_branch(self):
        for previous in ('b' * 40, None):
            with self.subTest(previous=previous):
                self.setUp()
                self.previous = previous
                calls, _ = self.invoke()
                writes = [call.args for call in calls if call.args[0] != 'GET']
                blobs = [args[2] for args in writes if args[1] == 'git/blobs']
                self.assertEqual([base64.b64decode(blob['content']) for blob in blobs],
                                 [data for _, data in sorted(self.media.items())])
                tree = next(args[2] for args in writes if args[1] == 'git/trees')
                self.assertEqual({item['path'] for item in tree['tree']},
                                 {f'pr-17/{self.head}/{name}' for name in publish.FILES})
                ref = next(args for args in writes if args[1].startswith('git/refs'))
                self.assertEqual(ref, (
                    ('PATCH', 'git/refs/heads/ui-previews', {'sha': 'd' * 40, 'force': False})
                    if previous else
                    ('POST', 'git/refs', {'ref': 'refs/heads/ui-previews', 'sha': 'd' * 40})))
                ref_index = next(i for i, call in enumerate(calls) if call.args == ref)
                self.assertEqual(calls[ref_index - 1].args, ('GET', 'pulls/17'))
                check = next(args[2] for args in writes if args[1] == 'check-runs')
                self.assertEqual(check['name'], 'Client2 preview')
                self.assertEqual(check['head_sha'], self.head)
                self.assertEqual(check['external_id'], '123/2/456')
                self.assertEqual(check['conclusion'], 'success')
                url = f'https://github.com/{publish.REPO}/blob/{"d" * 40}/pr-17/{self.head}/'
                for locale in ('en', 'zh'):
                    self.assertIn(f'[{locale} PNG]({url}{locale}.png?raw=true)',
                                  check['output']['summary'])
                    self.assertIn(f'[{locale} MP4]({url}{locale}.mp4)',
                                  check['output']['summary'])

    def test_check_reports_media_without_downloads_or_writes(self):
        for artifacts, expected in (([self.artifact], 'true'), ([], 'false'),
                                    ([{'name': 'preview-input-123-2'}], 'false')):
            with self.subTest(expected=expected), tempfile.TemporaryDirectory() as directory:
                self.artifacts = artifacts
                output_path = Path(directory) / 'output'
                output_path.write_text('existing=value\n', encoding='utf-8')
                calls, output = self.invoke(argv=['check'], github_output=output_path)
                self.assertEqual(output_path.read_text(encoding='utf-8'),
                                 f'existing=value\nhas_media={expected}\n')
                output.assert_called_once_with(f'has_media={expected}')
                self.assertEqual([call.args for call in calls], [
                    ('GET', 'actions/runs/123'),
                    ('GET', 'actions/runs/123/artifacts?per_page=100&page=1'),
                ])

    def test_check_without_output_file_uses_cli_arguments(self):
        env = {'GITHUB_REPOSITORY': publish.REPO,
               'SOURCE_RUN_ID': '123', 'SOURCE_RUN_ATTEMPT': '2'}
        with patch.dict(publish.os.environ, env, clear=True), patch.object(
                publish.sys, 'argv', ['publish.py', 'check']), patch.object(
                publish, 'api', side_effect=self.api) as api, patch('builtins.print') as output:
            publish.main()
        self.assertEqual(api.call_count, 2)
        self.assert_no_writes(api.call_args_list)
        output.assert_called_once_with('has_media=true')

    def test_check_rejects_fork_or_invalid_runs_before_listing_artifacts(self):
        for key, value in (
                ('head_repository', {'full_name': 'outsider/respire'}),
                ('path', '.github/workflows/e2e.yml'),
                ('conclusion', 'failure'), ('run_attempt', 1)):
            with self.subTest(field=key):
                self.setUp()
                self.run[key] = value
                calls, _ = self.invoke(ValueError, 'invalid source run', argv=['check'])
                self.assertEqual([call.args for call in calls], [('GET', 'actions/runs/123')])

    def test_rejects_bad_cli_arguments_before_api_calls(self):
        for args in (['publish'], ['check', 'extra'], ['']):
            with self.subTest(args=args), patch.dict(
                    publish.os.environ, {}, clear=True), patch.object(publish, 'api') as api:
                with self.assertRaises(ValueError):
                    publish.main(args)
                api.assert_not_called()

    def test_non_ui_runs_skip_without_writes(self):
        for artifacts in ([], [{'name': 'preview-input-123-2'}]):
            with self.subTest(artifacts=artifacts):
                self.artifacts = artifacts
                calls, output = self.invoke()
                self.assert_no_writes(calls)
                self.assertIn('skip', output.call_args.args[0].lower())

    def test_rejects_invalid_source_runs_without_writes(self):
        cases = {
            'id': 124, 'run_attempt': 1, 'repository': None,
            'event': 'workflow_dispatch', 'status': 'in_progress',
            'conclusion': 'failure', 'path': '.github/workflows/ci.yml',
            'head_repository': {'full_name': 'outsider/respire'}, 'head_sha': 'invalid',
        }
        for key, value in cases.items():
            with self.subTest(field=key):
                self.setUp()
                self.run[key] = value
                calls, _ = self.invoke(ValueError)
                self.assert_no_writes(calls)

    def test_rejects_missing_run_identity_without_writes(self):
        for key in ('id', 'run_attempt'):
            with self.subTest(field=key):
                self.setUp()
                del self.run[key]
                calls, _ = self.invoke(ValueError)
                self.assert_no_writes(calls)

    def test_rejects_fork_and_deleted_repository_prs_without_writes(self):
        for repo in ({'full_name': 'outsider/respire'}, None):
            with self.subTest(repo=repo):
                self.pr['head']['repo'] = repo
                calls, _ = self.invoke(ValueError, 'fork PR rejected')
                self.assert_no_writes(calls)
                self.assertFalse(publish.selected(self.pr, self.head))

    def test_rejects_stale_prs_without_writes(self):
        for section, key, value in (
                ('head', 'sha', 'c' * 40), ('base', 'ref', 'release'),
                (None, 'state', 'closed')):
            with self.subTest(field=key):
                self.setUp()
                (self.pr[section] if section else self.pr)[key] = value
                calls, _ = self.invoke(ValueError, 'stale preview')
                self.assert_no_writes(calls)

    def test_rejects_head_changes_before_updating_either_ref(self):
        for previous in ('b' * 40, None):
            with self.subTest(previous=previous):
                self.setUp()
                self.previous = previous
                self.changed_head = True
                calls, _ = self.invoke(ValueError, 'stale preview')
                self.assert_no_writes(calls, reachable_only=True)
                self.assertTrue(any(call.args[1] == 'git/commits' for call in calls))

    def test_rejects_invalid_artifacts_without_writes(self):
        cases = (
            ('name', f'ui-123-2-17-{"c" * 40}'),
            ('expired', True), ('workflow_run', {'id': 124}),
            ('size_in_bytes', publish.LIMIT + 1), ('digest', 'sha256:incorrect'),
        )
        for key, value in cases:
            with self.subTest(field=key):
                self.setUp()
                self.artifact[key] = value
                calls, _ = self.invoke(ValueError)
                self.assert_no_writes(calls)

    def test_rejects_ambiguous_and_cross_pr_artifacts_without_writes(self):
        self.artifacts.append(dict(self.artifact, id=457))
        calls, _ = self.invoke(ValueError, 'ambiguous preview artifacts')
        self.assert_no_writes(calls)
        self.setUp()
        self.run['pull_requests'] = [{'number': 18}]
        calls, _ = self.invoke(ValueError)
        self.assert_no_writes(calls)

    def test_empty_run_pr_list_uses_artifact_pr_binding(self):
        self.run['pull_requests'] = []
        calls, _ = self.invoke()
        self.assertTrue(any(call.args[:2] == ('POST', 'check-runs') for call in calls))

    def test_rejects_invalid_media_even_with_matching_digest(self):
        self.raw = b'not a zip file'
        self.artifact['digest'] = 'sha256:' + hashlib.sha256(self.raw).hexdigest()
        calls, _ = self.invoke(zipfile.BadZipFile)
        self.assert_no_writes(calls)

    def test_artifact_pagination_stops_at_total_count_or_short_page(self):
        for total in (100, 101, 500):
            with self.subTest(total=total):
                page = [{'name': 'unrelated'}] * 100
                responses = [{'artifacts': page, 'total_count': total}]
                if total > 100:
                    responses.append({'artifacts': [self.artifact], 'total_count': total})
                with patch.object(publish, 'api', side_effect=responses) as api:
                    result = publish.list_run_artifacts(self.run_id)
                self.assertEqual(len(result), 100 if total == 100 else 101)
                self.assertEqual(api.call_count, len(responses))
                self.assertEqual(api.call_args.args,
                                 ('GET', f'actions/runs/123/artifacts?per_page=100&page={len(responses)}'))

    def test_artifact_pagination_is_limited_to_ten_pages(self):
        page = {'artifacts': [{'name': 'unrelated'}] * 100, 'total_count': 1100}
        with patch.object(publish, 'api', return_value=page) as api:
            self.assertEqual(len(publish.list_run_artifacts(self.run_id)), 1000)
        self.assertEqual(api.call_count, 10)

    def test_rejects_invalid_environment_before_api_calls(self):
        for key, value in (
                ('GITHUB_REPOSITORY', 'outsider/respire'),
                ('SOURCE_RUN_ID', '0'), ('SOURCE_RUN_ID', '-1'),
                ('SOURCE_RUN_ID', 'abc'), ('SOURCE_RUN_ATTEMPT', '0'),
                ('SOURCE_RUN_ATTEMPT', '-1'), ('SOURCE_RUN_ATTEMPT', 'abc')):
            with self.subTest(key=key, value=value):
                env = {'GITHUB_REPOSITORY': publish.REPO,
                       'SOURCE_RUN_ID': '123', 'SOURCE_RUN_ATTEMPT': '2', key: value}
                with patch.dict(publish.os.environ, env, clear=True), patch.object(
                        publish, 'api') as api, self.assertRaises(ValueError):
                    publish.main([])
                api.assert_not_called()


if __name__ == '__main__':
    unittest.main()
