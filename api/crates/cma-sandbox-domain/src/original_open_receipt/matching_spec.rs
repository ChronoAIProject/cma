use crate::binding::validation::binding_digest_shape;
use cma_types::resource_access::has_non_whitespace;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn startup_receipt_rule(
    authority_fence: u64, originating_fence: u64, runtime_generation: u64, admitted: bool,
) -> bool {
    admitted == (originating_fence <= authority_fence && 0 < runtime_generation)
}

pub open spec fn plain_open_operation_rule(operation_id: &str, agent_id: &str, own: bool) -> bool {
    own == (operation_id.spec_bytes() == "agent:".spec_bytes() + agent_id.spec_bytes() + ":open:v1".spec_bytes())
}

pub open spec fn open_receipt_rule(receipt: ReceiptFacts<'_>, agent_id: &str, conversation_id: &str, matched: bool) -> bool {
    let own = match receipt.startup {
        Some(startup) => 0 < startup.originating_fence
            && has_non_whitespace(startup.operation_id@)
            && has_non_whitespace(startup.conversation_id@)
            && startup.conversation_id@ == conversation_id@
            && startup.derived_key@ == receipt.operation_id@,
        None => plain_open_operation_rule(receipt.operation_id, agent_id, true),
    };
    matched == (binding_digest_shape(receipt.request_sha256, true) && receipt.completed_at is Some && own)
}

} // verus!
