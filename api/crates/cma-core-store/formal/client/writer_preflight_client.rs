use cma_core_store::agent_log_segments::writer_plan::preflight::{
    preflight, PreflightRefusal, PublicationBinding,
};
use vstd::prelude::*;

verus! {
    fn custody_precedes_key_and_binary_envelope() {
        proof {
            reveal_strlit("agent-a");
            reveal_strlit("agent-b");
            reveal_strlit("inc-a");
            reveal_strlit("inc-b");
        }
        let head = PublicationBinding { agent: "agent-a", incarnation: "inc-a", last_seq: 14 };
        let foreign = PublicationBinding { agent: "agent-b", ..head };
        let displaced = PublicationBinding { incarnation: "inc-b", ..head };
        let stale = PublicationBinding { last_seq: 13, ..head };
        let wrong_agent = preflight(head, foreign, 0, false, 31, 2);
        let wrong_incarnation = preflight(head, displaced, 512, true, 64, 2);
        let wrong_sequence = preflight(head, stale, 512, true, 64, 2);
        let exact = preflight(head, head, 512, true, 64, 2);
        let empty = preflight(head, head, 0, true, 64, 2);
        let long = preflight(head, head, 513, true, 64, 2);
        let wrong_type = preflight(head, head, 512, false, 64, 2);
        let wrong_bytes = preflight(head, head, 512, true, 63, 2);
        let overflow = preflight(head, head, 512, true, 0, i64::MAX);
        assert((wrong_agent matches Err(PreflightRefusal::SequenceConflict)) && (wrong_incarnation matches Err(PreflightRefusal::SequenceConflict)) && (wrong_sequence matches Err(PreflightRefusal::SequenceConflict)) && (exact is Ok) && (empty matches Err(PreflightRefusal::Corrupt)) && (long matches Err(PreflightRefusal::Corrupt)) && (wrong_type matches Err(PreflightRefusal::Corrupt)) && (wrong_bytes matches Err(PreflightRefusal::Corrupt)) && (overflow matches Err(PreflightRefusal::Corrupt))); // checks writer_preflight_rule with custody_precedes_key_and_binary_envelope in writer_preflight::custody_precedes_key_and_binary_envelope
    }
}
