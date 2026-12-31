use cma_core_store::agent_log_segments::evidence::key::{agrees, project, KeySource, KeyValue};
use vstd::prelude::*;

verus! {
    fn evidence_writer_keeps_the_original_kind_and_key() {
        let approval = project(KeySource::Approval("a:β"));
        let operation = project(KeySource::<&str>::Operation(12));
        assert(approval.0@ == "approval"@ && (approval.1 matches KeyValue::Text(key) && key@ == "a:β"@) && operation.0@ == "operation"@ && operation.1 == KeyValue::Sequence(12)); // checks writer_evidence_key_projection_rule with evidence_writer_keeps_the_original_kind_and_key in writer_evidence_key::evidence_writer_keeps_the_original_kind_and_key
    }

    fn evidence_reader_requires_both_exact_strings() {
        let exact = agrees(("operation", "12"), ("operation", "12"));
        let alias = agrees(("operation", "012"), ("operation", "12"));
        let foreign = agrees(("queued", "12"), ("operation", "12"));
        assert(exact && !alias && !foreign); // checks writer_evidence_key_match_rule with evidence_reader_requires_both_exact_strings in writer_evidence_key::evidence_reader_requires_both_exact_strings
    }
}
