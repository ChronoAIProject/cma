use cma_sandbox_domain::agent_access_tool_records::proposal::*;
use cma_sandbox_domain::agent_access_tool_records::AgentAccessProposal;
use cma_sandbox_domain::binding::validation::binding_digest_shape;
use cma_sandbox_domain::original_open_receipt::matching::*;
use cma_sandbox_domain::provenance_records::*;
use cma_sandbox_domain::task_experience::selection::listed_once_rule;
use cma_sandbox_domain::workspace_prepare_observations::samples::*;
use cma_types::resource_access::has_non_whitespace;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_proposal_key(plain: &str, long: &str)
    requires
        plain.spec_bytes() == seq![107u8, 45, 49], long.spec_bytes().len() == 129,
{
    let valid = proposal_key_valid(plain);
    let oversized = proposal_key_valid(long);
    let ghost exact = valid && !oversized;
    assert(exact); // checks proposal_key_rule with admission_records_client::check_proposal_key in admission_records::a_proposal_has_a_plain_key_and_reason
}

pub fn check_retry_identifier(plain: &str, upper: &str)
    requires
        plain.spec_bytes() == seq![97u8, 97, 114, 95] + Seq::new(64, |i: int| 48u8),
        upper.spec_bytes() == seq![97u8, 97, 114, 95] + Seq::new(64, |i: int| 65u8),
{
    let valid = retry_identifier_valid(plain);
    let refused = retry_identifier_valid(upper);
    proof { assert(upper.spec_bytes()[67] == 65); }
    let ghost exact = valid && !refused;
    assert(exact); // checks retry_identifier_rule with admission_records_client::check_retry_identifier in admission_records::a_retry_names_an_earlier_request
}

pub fn check_proposal_reason(plain: &str, long: &str)
    requires
        plain@ == seq!['a', '\n'], !('a').is_whitespace(), vstd::utf8::encode_utf8(plain@).len() == 2,
        has_non_whitespace(long@), vstd::utf8::encode_utf8(long@).len() == 2049,
{
    proof { assert(!plain@[0].is_whitespace()); }
    let valid = proposal_reason_valid(plain);
    let oversized = proposal_reason_valid(long);
    let ghost exact = valid && !oversized;
    assert(exact); // checks proposal_reason_rule with admission_records_client::check_proposal_reason in admission_records::a_proposal_has_a_plain_key_and_reason
}

pub open spec fn plain_proposal(proposal: AgentAccessProposal) -> bool {
    &&& cma_sandbox_domain::access_service_selection_valid(proposal.services@)
    &&& proposal_key_rule(proposal.request_key@, true)
    &&& proposal_reason_rule(proposal.reason@, true)
    &&& proposal.retry_of is None
}

pub fn check_access_proposal(proposal: &AgentAccessProposal, twice: &AgentAccessProposal)
    requires
        plain_proposal(*proposal), listed_once_rule(proposal.services@, true),
        plain_proposal(*twice), listed_once_rule(twice.services@, false),
{
    let valid = access_proposal_valid(proposal);
    let repeated = access_proposal_valid(twice);
    let ghost exact = valid && !repeated;
    assert(exact); // checks access_proposal_rule with admission_records_client::check_access_proposal in admission_records::a_proposal_names_each_service_once
}

pub fn check_creation_category(trigger: &AgentCreationOrigin, bridge: &AgentCreationOrigin)
    requires trigger is Trigger, bridge is ChannelBridge,
{
    let manual = AgentCreationOrigin::Manual.category();
    let triggered = trigger.category();
    let bridged = bridge.category();
    let unknown = AgentCreationOrigin::LegacyUnknown.category();
    let ghost exact = manual is Manual && triggered is Trigger && bridged is ChannelBridge && unknown is LegacyUnknown;
    assert(exact); // checks creation_category_rule with admission_records_client::check_creation_category in admission_records::every_creation_origin_has_its_category
}

pub fn check_prepare_sample(operation: &str, request: &str, other: &str)
    requires other@ != operation@,
{
    let kept = KeptSamples { operation_id: operation, request_sha256: request, has_terminal: false };
    let closed = KeptSamples { operation_id: operation, request_sha256: request, has_terminal: true };
    let first = sample_use(None, operation, request, false);
    let both = sample_use(None, operation, request, true);
    let terminal = sample_use(Some(kept), operation, request, true);
    let foreign = sample_use(Some(kept), other, request, true);
    let again = sample_use(Some(closed), operation, request, true);
    let later = sample_use(Some(kept), operation, request, false);
    let ghost exact = first == SampleUse::First { terminal: false } && both == SampleUse::First { terminal: true }
        && terminal is Terminal && foreign is Drop && again is Drop && later is Drop;
    assert(exact); // checks prepare_sample_rule with admission_records_client::check_prepare_sample in admission_records::the_first_and_one_terminal_sample_are_kept
}

pub fn check_startup_receipt() {
    let same = startup_receipt_admitted(4, 4, 1);
    let earlier = startup_receipt_admitted(3, 4, 1);
    let unknown = startup_receipt_admitted(4, 4, 0);
    let ghost exact = same && !earlier && !unknown;
    assert(exact); // checks startup_receipt_rule with admission_records_client::check_startup_receipt in admission_records::a_startup_gives_a_receipt_for_its_own_conversation
}

pub fn check_plain_open_operation(own: &str, other: &str, agent: &str)
    requires
        own.spec_bytes() == "agent:".spec_bytes() + agent.spec_bytes() + ":open:v1".spec_bytes(),
        other.spec_bytes() == own.spec_bytes().push(49),
{
    let named = is_plain_open_operation(own, agent);
    let longer = is_plain_open_operation(other, agent);
    proof { assert(other.spec_bytes().len() != own.spec_bytes().len()); }
    let ghost exact = named && !longer;
    assert(exact); // checks plain_open_operation_rule with admission_records_client::check_plain_open_operation in admission_records::a_receipt_without_a_startup_is_named_after_its_agent
}

pub fn check_open_receipt(digest: &str, key: &str, other: &str, operation: &str, conversation: &str, agent: &str)
    requires
        binding_digest_shape(digest, true), key@ != other@,
        has_non_whitespace(operation@), has_non_whitespace(conversation@),
{
    let startup = StartupFacts { operation_id: operation, originating_fence: 4, conversation_id: conversation, derived_key: key };
    let receipt = ReceiptFacts { operation_id: key, request_sha256: digest, completed_at: Some(1), startup: Some(startup) };
    let foreign = ReceiptFacts { operation_id: other, request_sha256: digest, completed_at: Some(1), startup: Some(startup) };
    let undated = ReceiptFacts { operation_id: key, request_sha256: digest, completed_at: None, startup: Some(startup) };
    let own = open_receipt_matches(receipt, agent, conversation);
    let wrong = open_receipt_matches(foreign, agent, conversation);
    let unread = open_receipt_matches(undated, agent, conversation);
    let ghost exact = own && !wrong && !unread;
    assert(exact); // checks open_receipt_rule with admission_records_client::check_open_receipt in admission_records::a_startup_gives_a_receipt_for_its_own_conversation
}

} // verus!
