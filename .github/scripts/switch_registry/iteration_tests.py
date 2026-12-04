"""Check that implicit iteration needs a proven switch key source."""

from .legacy_scope_tests import CONSUMER, INCOMPLETE, callback_fixture


def check_loop_key_source(case):
    selector = "api/crates/demo/src/selector.rs"
    source = """\
pub struct Selector { emitted: bool }
pub fn make() -> impl Iterator<Item = String> { Selector { emitted: false } }
impl Iterator for Selector {
    type Item = String;
    fn next(&mut self) -> Option<String> {
        if self.emitted { return None; }
        self.emitted = true;
        Some(["CMA_TEST_", "ENABLED"].concat())
    }
}
"""
    case.write(selector, source)
    base = (case.root / case.entrypoint).read_text()
    case.write(case.entrypoint, base + "\nmod selector;\n")
    consumer = """\
pub fn server(mut lookup: impl FnMut(&str) -> Option<String>) -> bool {
    let mut selected_result = false;
    for selected in [["CMA_TEST_", "ENABLED"].concat()] {
        selected_result |= lookup(&selected).as_deref() == Some("true");
    }
    lookup("CMA_TEST_ENABLED").is_some() || relay::receives(&mut lookup) || selected_result
}
"""
    callback_fixture(case, case.entrypoint, consumer=consumer)
    case.write(
        CONSUMER,
        consumer.replace(
            '[["CMA_TEST_", "ENABLED"].concat()]', "super::selector::make()"
        ),
    )
    changed = source.replace('"CMA_TEST_", "ENABLED"', '"CMA_REVIEW_", "CAPTURE"')
    for variant, producer in (("original", source), ("changed next", changed)):
        with case.subTest(variant=variant):
            case.write(selector, producer)
            case.gate(1, INCOMPLETE + ": unproven iteration in switch key source")
