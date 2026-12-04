"""Check that every DAG test entrypoint collects each regression exactly once."""

from pathlib import Path
import unittest


class DiscoveryTests(unittest.TestCase):
    def test_discovery_includes_all_suites_without_duplicate_cases(self):
        suite = unittest.TestLoader().discover(str(Path(__file__).parent), pattern="*cmaeg_dag*.py")

        def cases(suite):
            for item in suite:
                if isinstance(item, unittest.TestSuite):
                    yield from cases(item)
                else:
                    yield item.id()

        ids = list(cases(suite))
        self.assertEqual(len(ids), len(set(ids)))
        modules = {name.split(".")[0] for name in ids}
        expected = {p.stem for p in Path(__file__).parent.glob("test*cmaeg_dag*.py")}
        expected.update(("check_cmaeg_dag_tests", "check_cmaeg_dag_edge_tests"))
        self.assertTrue(expected <= modules, expected - modules)
