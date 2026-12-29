from pathlib import Path
import unittest

from policy import AM, EG, SHARED, Workspace, select
from rust import command, packages


def metadata(root):
    names = AM | EG | SHARED
    packages = []
    edges = {'cma': [('cma-service-auth', None), ('layer3-adapter', None), ('cmaeg', 'dev')],
             'cmaeg': [('cma-service-auth', None), ('cmaeg-core', None), ('cma-allocator-qualification', None)],
             'layer3-adapter': [('layer2-core', 'build')], 'layer2-core': [('layer1-public', None)]}
    for name in sorted(names):
        dependencies = [{'name': target, 'path': str(root / 'api/crates' / target), 'kind': kind}
                        for target, kind in edges.get(name, [])]
        packages.append({'id': name, 'name': name, 'manifest_path': str(root / 'api/crates' / name / 'Cargo.toml'), 'dependencies': dependencies})
    return {'workspace_root': str(root / 'api'), 'workspace_members': sorted(names), 'packages': packages}


def eg_crate_metadata(root, name):
    data = metadata(root)
    for package, dependencies in ((name, ('cma-service-auth', 'cma-service-migrations')),
                                  ('cma-service-migrations', ())):
        data['packages'].append({
            'id': package, 'name': package,
            'manifest_path': str(root / 'api/crates' / package / 'Cargo.toml'),
            'dependencies': [
                {'name': target, 'path': str(root / 'api/crates' / target), 'kind': None}
                for target in dependencies
            ],
        })
        data['workspace_members'].append(package)
    return data


class PolicyTests(unittest.TestCase):
    def setUp(self):
        self.root = Path('/synthetic')
        self.graph = Workspace(metadata(self.root), self.root)

    def test_runtime_package_rename_preserves_historical_ownership(self):
        historical = metadata(self.root)
        runtime = next(row for row in historical["packages"] if row["name"] == "cma-runtime")
        runtime["name"] = "layer4-runtime"
        runtime["manifest_path"] = runtime["manifest_path"].replace("/cma-runtime/", "/layer4-runtime/")
        old_graph = Workspace(historical, self.root)

        before = select(["api/crates/layer4-runtime/src/main.rs"], old_graph)
        after = select(["api/crates/cma-runtime/src/main.rs"], self.graph)
        for key in ("am", "eg", "web"):
            self.assertEqual(before[key], after[key])
        for track in ("am", "eg"):
            self.assertIn("layer4-runtime", before[f"{track}_packages"])
            self.assertIn("cma-runtime", after[f"{track}_packages"])
            self.assertNotIn("layer4-runtime", after[f"{track}_packages"])
        self.assertEqual(
            self.graph.package_for_path("api/crates/layer4-runtime/image/install-os.sh"),
            "cma-runtime",
        )

    def test_web_and_workspace_configuration(self):
        result = select(['web/src/main.tsx'], self.graph)
        self.assertTrue(result['web'])
        self.assertFalse(result['am'] or result['eg'])
        self.assertEqual(result['am_packages'], [])
        result = select(['api/Cargo.lock'], self.graph)
        self.assertTrue(result['am'] and result['eg'])

    def test_dev_and_build_dependencies_select_tests(self):
        self.assertIn('cma', self.graph.affected('api/crates/cmaeg/src/lib.rs'))
        self.assertIn('cma', self.graph.affected('api/crates/layer2-core/src/lib.rs'))
        self.assertNotIn('cmaeg', self.graph.production['cma'])
        result = select(['api/crates/cmaeg/src/lib.rs'], self.graph)
        self.assertTrue(result['am'] and result['eg'])

    def test_eg_subcrates_do_not_leak_into_am_ownership(self):
        data = metadata(self.root)
        for name in ('cmaeg-subcrate', 'cmaeg-test-helper', 'cma-shared-util'):
            directory = self.root / 'api/crates' / name
            data['packages'].append({
                'id': name, 'name': name,
                'manifest_path': str(directory / 'Cargo.toml'), 'dependencies': [],
            })
            data['workspace_members'].append(name)
        edges = {
            'cma': [('cma-shared-util', None)],
            'cmaeg': [('cmaeg-subcrate', None), ('cmaeg-test-helper', 'dev'),
                      ('cma-shared-util', None)],
            'cmaeg-subcrate': [('cmaeg-core', None)],
        }
        for package in data['packages']:
            package['dependencies'].extend(
                {'name': target, 'path': str(self.root / 'api/crates' / target), 'kind': kind}
                for target, kind in edges.get(package['name'], [])
            )
        ws = Workspace(data, self.root)

        for name in ('cmaeg-subcrate', 'cmaeg-test-helper'):
            with self.subTest(package=name):
                self.assertNotIn(name, ws.owned['am'])
                self.assertIn(name, ws.owned['eg'])
        self.assertIn('cma-shared-util', ws.owned['am'])
        self.assertIn('cma-shared-util', ws.owned['eg'])
        self.assertEqual(ws.owned['am'] | ws.owned['eg'], ws.names)

        result = select(['api/crates/cma/src/lib.rs'], ws)
        self.assertIs(result['am'], True)
        self.assertIs(result['eg'], False)
        self.assertNotIn('cmaeg-subcrate', result['am_packages'])
        self.assertNotIn('cmaeg-test-helper', result['am_packages'])

        result = select(['api/crates/cmaeg-subcrate/src/lib.rs'], ws)
        self.assertIs(result['eg'], True)
        self.assertIn('cmaeg-subcrate', result['eg_packages'])
        self.assertIs(result['am'], True)
        self.assertNotIn('cmaeg-subcrate', result['am_packages'])

    def test_eg_extraction_crates_are_owned_without_binary_dependency(self):
        for name in ('cmaeg-storage', 'cmaeg-discord'):
            with self.subTest(package=name):
                ws = Workspace(eg_crate_metadata(self.root, name), self.root)
                self.assertEqual(ws.owned['am'], self.graph.owned['am'])
                self.assertEqual(ws.owned['eg'], self.graph.owned['eg'] |
                                 {name, 'cma-service-migrations'})
                result = select([f'api/crates/{name}/src/lib.rs'], ws)
                self.assertTrue(result['eg'])
                self.assertFalse(result['am'] or result['web'])
                self.assertEqual(result['affected'], [name])
                self.assertEqual(result['am_packages'], [])
                self.assertEqual(result['eg_packages'], sorted(ws.owned['eg']))

    def test_eg_extraction_crates_block_am_dependency_traversal(self):
        for name in ('cmaeg-storage', 'cmaeg-discord'):
            for owner in ('cma', 'layer3-adapter'):
                for kind in (None, 'dev', 'build'):
                    with self.subTest(package=name, owner=owner, kind=kind):
                        data = eg_crate_metadata(self.root, name)
                        next(p for p in data['packages'] if p['name'] == owner)['dependencies'].append({
                            'name': name, 'path': str(self.root / 'api/crates' / name),
                            'kind': kind, 'rename': 'gateway_component',
                            'target': 'cfg(unix)', 'optional': True,
                        })
                        ws = Workspace(data, self.root)
                        self.assertEqual(ws.owned['am'], self.graph.owned['am'])
                        self.assertEqual(ws.owned['eg'], self.graph.owned['eg'] |
                                         {name, 'cma-service-migrations'})
                        self.assertIn(name, ws.dependencies[owner])
                        self.assertIn(owner, ws.reverse[name])
                        result = select([f'api/crates/{name}/src/lib.rs'], ws)
                        self.assertTrue(result['am'] and result['eg'])
                        self.assertFalse(result['web'])
                        self.assertIn('cma', result['affected'])
                        self.assertEqual(result['am_packages'], sorted(ws.owned['am']))
                        self.assertEqual(result['eg_packages'], sorted(ws.owned['eg'] |
                                         (set(result['affected']) & SHARED)))

    def test_eg_extraction_packages_preserve_binary_reverse_dependencies(self):
        for name in ('cmaeg-storage', 'cmaeg-discord'):
            with self.subTest(package=name):
                data = eg_crate_metadata(self.root, name)
                next(p for p in data['packages'] if p['name'] == 'cmaeg')['dependencies'].append({
                    'name': name, 'path': str(self.root / 'api/crates' / name), 'kind': None,
                })
                ws = Workspace(data, self.root)
                for changed in (name, 'cma-service-auth', 'cma-service-migrations'):
                    with self.subTest(changed=changed):
                        result = select([f'api/crates/{changed}/src/lib.rs'], ws)
                        self.assertTrue(result['am'] and result['eg'])
                        self.assertFalse(result['web'])
                        self.assertIn('cma', result['affected'])
                        self.assertIn('cmaeg', result['affected'])
                        self.assertEqual(result['am_packages'], sorted(self.graph.owned['am']))
                        self.assertEqual(result['eg_packages'], sorted(self.graph.owned['eg'] |
                                         {name, 'cma-service-migrations'}))
                result = select(['api/crates/cma/src/lib.rs'], ws)
                self.assertTrue(result['am'])
                self.assertFalse(result['eg'] or result['web'])
                self.assertEqual(result['am_packages'], sorted(self.graph.owned['am']))
                self.assertEqual(result['eg_packages'], [])
                result = select([], ws, force_all=True)
                self.assertTrue(result['am'] and result['eg'] and result['web'])
                self.assertEqual(result['am_packages'], sorted(self.graph.owned['am']))
                self.assertEqual(result['eg_packages'], sorted(ws.owned['eg'] | SHARED))

    def test_eg_extraction_dependencies_remain_shared_when_am_uses_them(self):
        for name in ('cmaeg-storage', 'cmaeg-discord'):
            with self.subTest(package=name):
                data = eg_crate_metadata(self.root, name)
                next(p for p in data['packages'] if p['name'] == 'cma')['dependencies'].append({
                    'name': 'cma-service-migrations',
                    'path': str(self.root / 'api/crates/cma-service-migrations'), 'kind': None,
                })
                ws = Workspace(data, self.root)
                self.assertEqual(ws.owned['am'], self.graph.owned['am'] | {'cma-service-migrations'})
                self.assertEqual(ws.owned['eg'], self.graph.owned['eg'] | {name, 'cma-service-migrations'})
                result = select(['api/crates/cma-service-migrations/src/lib.rs'], ws)
                self.assertTrue(result['am'] and result['eg'])
                self.assertFalse(result['web'])
                self.assertEqual(result['am_packages'], sorted(ws.owned['am']))
                self.assertEqual(result['eg_packages'], sorted(ws.owned['eg']))

    def test_web_sdk_changes_run_the_am_mongo_contract(self):
        for path in ('web/src/api-client/responses-v2/recovery.ts',
                     'web/src/api-client/responses-v2.ts', 'web/src/api-client/streaming.ts',
                     'web/src/api-client/http.ts', 'web/src/api-client/http-problem.ts',
                     'web/scripts/responses-mongo-replay.mjs'):
            with self.subTest(path=path):
                result = select([path], self.graph)
                self.assertTrue(result['am'] and result['web'])
                self.assertIn('cma', result['am_packages'])
                self.assertFalse(result['eg'])

    def test_conversation_store_modules_select_agent_manager(self):
        for path in ('api/crates/cma/src/store/agent_conversation_store.rs',
                     'api/crates/cma/src/store/agent_conversation_store/reconciliation.rs'):
            with self.subTest(path=path):
                result = select([path], self.graph)
                self.assertTrue(result['am'])
                self.assertIn('cma', result['am_packages'])
                self.assertFalse(result['eg'] or result['web'])

    def test_shared_roots_and_full_suite(self):
        for name in SHARED:
            result = select([f'api/crates/{name}/src/lib.rs'], self.graph)
            self.assertTrue(result['am'] and result['eg'], name)
        result = select(['api/crates/cmaeg/Dockerfile'], self.graph)
        self.assertFalse(result['am'])
        self.assertEqual(set(result['eg_packages']), {'cmaeg', 'cmaeg-core', 'cma-service-auth', 'cma-allocator-qualification'})
        self.assertEqual(self.graph.owned['am'] | self.graph.owned['eg'], self.graph.names)

    def test_docs_assets_select_web_and_gateway(self):
        result = select(['api/crates/cmaeg/assets/docs/public/guide.md'], self.graph)
        self.assertTrue(result['web'] and result['eg'])

    def test_screenshot_workflows_select_web_without_rust_tracks(self):
        for path in ('.github/workflows/ci-web.yml', '.github/workflows/ci-web-screenshots.yml'):
            with self.subTest(path=path):
                result = select([path], self.graph)
                self.assertTrue(result['web'] and result['repo'])
                self.assertFalse(result['am'] or result['eg'])

    def test_required_web_workflow_selects_web_without_rust_tracks(self):
        result = select(['.github/workflows/ci-web-required.yml'], self.graph)
        self.assertTrue(result['web'] and result['repo'])
        self.assertFalse(result['am'] or result['eg'])

    def test_shared_screenshot_fixture_keeps_rust_coverage(self):
        result = select(['api/crates/layer1-public/tests/fixtures/public-contract/agents.json'], self.graph)
        self.assertTrue(result['web'] and result['am'] and result['eg'])

    def test_unknown_and_ci_paths_broaden_tests(self):
        for path in ['new-file', 'api/unknown/config', 'api/crates/new/src/lib.rs']:
            result = select([path], self.graph)
            self.assertTrue(all(result[key] for key in ('repo', 'am', 'eg', 'web')))

    def test_reject_invalid_metadata_and_paths(self):
        for key in ['packages', 'workspace_members']:
            bad = metadata(self.root)
            bad[key].pop()
            with self.assertRaises(ValueError):
                Workspace(bad, self.root)
        with self.assertRaises(ValueError):
            select(['../escape'], self.graph)

    def test_key_provider_contract_paths_select_am(self):
        for path in ['.github/scripts/work-recovery/provider-protocol.mjs',
                     '.github/scripts/work-recovery/fixtures/mint-expiry.json',
                     '.github/scripts/key-provider-contracts.py',
                     '.github/scripts/key-provider-contracts.test.mjs',
                     '.github/scripts/mongo-contract-exceptions.json']:
            with self.subTest(path=path):
                self.assertTrue(select([path], self.graph)['am'])

    def test_new_dependency_inherits_owner(self):
        data = metadata(self.root)
        data['packages'].append({'id': 'new', 'name': 'new', 'manifest_path': '/synthetic/api/crates/new/Cargo.toml', 'dependencies': []})
        data['workspace_members'].append('new')
        next(p for p in data['packages'] if p['name'] == 'cma')['dependencies'].append({'path': '/synthetic/api/crates/new', 'kind': None})
        result = select(['api/crates/new/src/lib.rs'], Workspace(data, self.root))
        self.assertTrue(result['am'])
        self.assertFalse(result['eg'])
        self.assertIn('new', result['am_packages'])

    def test_journey_probe_is_owned_only_where_present(self):
        name = 'cma-journey-probe'
        self.assertNotIn(name, self.graph.owned['am'])

        data = metadata(self.root)
        directory = self.root / 'api/crates' / name
        data['packages'].append({'id': name, 'name': name, 'manifest_path': str(directory / 'Cargo.toml'),
                                 'dependencies': []})
        data['workspace_members'].append(name)
        head = Workspace(data, self.root)
        result = select([f'api/crates/{name}/src/main.rs'], head)
        self.assertTrue(result['am'])
        self.assertFalse(result['eg'])
        self.assertIn(name, result['am_packages'])
        self.assertNotIn(name, head.production['cma'])

    def test_rust_commands_preserve_lock_and_partition(self):
        for action in ['lint', 'build', 'doc']:
            argv = command(action, ['cma', 'cma-service-auth'])
            self.assertIn('--locked', argv)
            self.assertNotIn('--workspace', argv)
        argv = command('lint', ['cma'])
        self.assertIn('--all-targets', argv)
        self.assertIn('--all-features', argv)
        for shard in (1, 2, 3):
            argv = command('tests', ['cmaeg'], shard)
            self.assertIn(f'count:{shard}/3', argv)
            self.assertIn('package(=cmaeg)', argv[argv.index('-E') + 1])
        allocator = "package(=cma) and binary(=allocator_cli) and test(=actual_api_allocator_completes_without_configuration)"
        for names in (["cma"], ["*"]):
            for shard in (1, 2, 3):
                argv = command('tests', names, shard)
                selection = argv[argv.index('-E') + 1]
                self.assertEqual(selection.count(allocator), 1)
                self.assertIn("and not (binary(=media_image_peak) or binary(=turn_metrics) or (" + allocator + "))", selection)
                self.assertNotIn("not binary(=allocator_cli)", selection)
        for invalid in ['[]', 'null', '["--workspace"]', '[1]']:
            with self.assertRaises(ValueError):
                packages(invalid)
        with self.assertRaises(ValueError):
            command('tests', ['cmaeg'], 4)


if __name__ == '__main__':
    unittest.main()
