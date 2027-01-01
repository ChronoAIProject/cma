use cma_sandbox_domain::agent_operation::intent_text::{
    valid_operation_directory, valid_operation_guidance, valid_operation_guidance_history,
};
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_operation_guidance(text: &str)
    requires text.spec_bytes().len() == 0,
{
    let empty = valid_operation_guidance(text);
    assert(!empty); // checks operation_guidance_rule with agent_operation_intent_text_client::check_operation_guidance in agent_operation_service_origin::refresh_context_preserves_guidance_and_directory_limits
}

pub fn check_guidance_history(history: &[String])
    requires history@.len() == 9,
{
    let oversized = valid_operation_guidance_history(history);
    assert(!oversized); // checks operation_guidance_history_rule with agent_operation_intent_text_client::check_guidance_history in agent_operation_service_origin::refresh_context_preserves_guidance_and_directory_limits
}

pub fn check_operation_directory() {
    let relative = valid_operation_directory(Some("x"));
    proof {
        reveal_strlit("x");
        is_ascii_spec_bytes("x");
        assert("x".spec_bytes() =~= seq![120u8]);
    }
    assert(!relative); // checks operation_directory_rule with agent_operation_intent_text_client::check_operation_directory in agent_operation_service_origin::refresh_context_preserves_guidance_and_directory_limits
}

}
