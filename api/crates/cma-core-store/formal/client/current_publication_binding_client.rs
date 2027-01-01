use cma_core_store::agent_log_reader_rules::{PublicationPosition, PublicationResultPosition};
use cma_core_store::current_publication_binding::current_publication_binding;
use vstd::prelude::*;

verus! {

fn older_head_is_allowed_only_with_full_witness_and_live_digest() {
    let receipt = PublicationPosition {
        agent: "agent", incarnation: "source", head_revision: 3, last_seq: 2, active_ordinal: 1,
    };
    let head = PublicationPosition {
        agent: "agent", incarnation: "source", head_revision: 5, last_seq: 2, active_ordinal: 1,
    };
    let valid = current_publication_binding(
        2, &receipt, &head, PublicationResultPosition { revision: Some(7), last_seq: Some(2) },
        ("agent", 7, 2), || -> (id: String) ensures id@ == "source"@ { "source".to_owned() },
        || -> (same: bool) ensures same { true },
        || -> (digest: Result<bool, u8>) ensures digest == Ok(true) { Ok(true) },
    );
    let historical = current_publication_binding(
        1, &receipt, &head, PublicationResultPosition { revision: Some(7), last_seq: Some(2) },
        ("agent", 7, 2), || -> (id: String) ensures id@ == "source"@ { "source".to_owned() },
        || -> (same: bool) ensures same { true },
        || -> (digest: Result<bool, u8>) ensures digest == Err(17) { Err(17) },
    );
    let digest_error = current_publication_binding(
        2, &receipt, &head, PublicationResultPosition { revision: Some(7), last_seq: Some(2) },
        ("agent", 7, 2), || -> (id: String) ensures id@ == "source"@ { "source".to_owned() },
        || -> (same: bool) ensures same { true },
        || -> (digest: Result<bool, u8>) ensures digest == Err(17) { Err(17) },
    );
    assert(valid == Ok(true) && historical == Ok(false) && digest_error == Err(17)); // checks current_publication_binding_rule with current_publication_binding_client::older_head_is_allowed_only_with_full_witness_and_live_digest in agent_log_strand_c::current_publication_binds_the_agent_and_source_position
}

}
