use cma_conversation_service::agent_command_service::event_context_rules::{
    event_context_binding, event_context_legacy_release, event_context_payload, RetainedEventContext,
};
use vstd::prelude::*;

verus! {
    pub fn only_the_current_binding_reads(binding: &str) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let current = event_context_binding(binding, Some(binding));
        let other = event_context_binding("a", Some("b"));
        let missing = event_context_binding(binding, None);
        assert(current && !other && !missing); // checks event_context_binding_rule with event_context_client::only_the_current_binding_reads in command_service_rules::only_the_current_binding_reads
    }

    pub fn a_payload_belongs_to_one_event(event: &str, payload: u64) {
        proof { reveal_strlit("a"); reveal_strlit("b"); assert("a"@[0] != "b"@[0]); }
        let exact = event_context_payload(event, Some(event), Some(payload));
        let other = event_context_payload("a", Some("b"), Some(payload));
        let missing_key = event_context_payload(event, None, Some(payload));
        let missing_payload = event_context_payload::<u64>(event, Some(event), None);
        assert(exact == RetainedEventContext::Found(payload) && other is WrongEventKey && missing_key is WrongEventKey && missing_payload is MissingPayload); // checks event_context_payload_rule with event_context_client::a_payload_belongs_to_one_event in command_service_rules::a_payload_belongs_to_one_event
    }

    pub fn a_final_refusal_wins(record: u64) {
        let allowed = event_context_legacy_release::<u64, u32>(Ok(Some(record)), Ok(()));
        let failed_read = event_context_legacy_release::<u64, u32>(Err(7), Ok(()));
        let failed_fence = event_context_legacy_release::<u64, u32>(Err(7), Err(9));
        let withheld = event_context_legacy_release::<u64, u32>(Ok(Some(record)), Err(9));
        assert(allowed == Ok::<Option<u64>, u32>(Some(record)) && failed_read == Err::<Option<u64>, u32>(7) && failed_fence == Err::<Option<u64>, u32>(9) && withheld == Err::<Option<u64>, u32>(9)); // checks event_context_legacy_release_rule with event_context_client::a_final_refusal_wins in command_service_rules::a_final_refusal_wins
    }
}
