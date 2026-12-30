"""Check the MIR graph evidence required for a drop-free caller."""

from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

from inventory_decisions import mir_evidence


MIR = """// MIR for `read` after StateTransform

fn read(_1: &Value) -> u32 {
    let mut _0: u32;

    bb0: {
        _0 = Value::get(copy _1) -> [return: bb1, unwind continue];
    }

    bb1: {
        return;
    }
}
"""
EDGE = '    bb0__0_7 -> bb1__0_7 [label="return"];\n'


def block(number, terminator):
    return (f'    bb{number}__0_7 [shape="none", label=<<table border="0" cellborder="1" cellspacing="0">'
            f'<tr><td bgcolor="gray" align="center" colspan="1">{number}</td></tr>'
            f'<tr><td align="left">{terminator}</td></tr></table>>];\n')


DOT = (
    'digraph Mir_0_7 {\n'
    '    graph [fontname="Courier, monospace"];\n'
    '    node [fontname="Courier, monospace"];\n'
    '    edge [fontname="Courier, monospace"];\n'
    '    label=<fn read(_1: &amp;Value) -&gt; u32<br align="left"/>>;\n'
    + block(0, "_0 = Value::get(copy _1)") + block(1, "return") + EDGE + "}\n"
)


class InventoryGraphTests(unittest.TestCase):
    def drop_free(self, dot, mir=MIR):
        with TemporaryDirectory() as folder:
            root = Path(folder)
            graph = root / "example.read.2-2-010.StateTransform.after.dot"
            graph.write_text(dot, encoding="utf-8")
            if mir is not None:
                graph.with_suffix(".mir").write_text(mir, encoding="utf-8")
            drop_free, _ = mir_evidence(root)
            return drop_free

    def test_complete_borrowed_graph(self):
        self.assertEqual(self.drop_free(DOT), {7})

    def test_successor_edges_must_match_emitted_blocks(self):
        cases = {
            "missing successor block": DOT.replace(block(1, "return"), ""),
            "missing successor block and edge": DOT.replace(block(1, "return") + EDGE, ""),
            "missing edge": DOT.replace(EDGE, ""),
            "duplicate edge": DOT.replace(EDGE, EDGE * 2),
            "different existing target": DOT.replace("-> bb1__0_7", "-> bb0__0_7"),
            "different existing source": DOT.replace("bb0__0_7 ->", "bb1__0_7 ->"),
            "missing source block": DOT.replace("bb0__0_7 ->", "bb2__0_7 ->"),
            "wrong source graph": DOT.replace("bb0__0_7 ->", "bb0__0_8 ->"),
            "wrong target graph": DOT.replace("-> bb1__0_7", "-> bb1__0_8"),
            "wrong edge label": DOT.replace('[label="return"]', '[label="unwind"]'),
            "incomplete edge": DOT.replace('[label="return"];', '[label="return"'),
            "wrong block label": DOT.replace(">1</td>", ">2</td>"),
        }
        for case, dot in cases.items():
            with self.subTest(case=case):
                self.assertEqual(self.drop_free(dot), set())

    def test_graph_requires_its_own_blocks_and_an_exact_end(self):
        cases = {
            "wrong graph identity": DOT.replace("digraph Mir_0_7", "digraph Mir_0_8"),
            "duplicate block": DOT.replace(block(1, "return"), block(1, "return") * 2),
            "no closing brace": DOT[:-2],
            "trailing statement": DOT + EDGE,
        }
        for case, dot in cases.items():
            with self.subTest(case=case):
                self.assertEqual(self.drop_free(dot), set())

    def test_graph_requires_the_paired_mir_and_refuses_drops(self):
        self.assertEqual(self.drop_free(DOT, mir=None), set())
        self.assertEqual(self.drop_free(DOT, MIR.replace("return;", "drop(_1);")), set())
        self.assertEqual(self.drop_free(DOT.replace(block(1, "return"), block(1, "drop(_1)"))), set())
