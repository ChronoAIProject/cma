use cma_sandbox_domain::binding::validation::{lifecycle_allowed, Lifecycle, State, Work};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_binding_id_shape(value: &str, minimum: usize) {
    let accepted = cma_sandbox_domain::binding::validation::valid_id(value, minimum);
    let ghost bytes = value.spec_bytes();
    let ghost valid = minimum <= bytes.len() <= 128
        && forall |i: int| 0 <= i < bytes.len() ==> {
            let byte = #[trigger] bytes[i];
            48 <= byte <= 57 || 65 <= byte <= 90 || 97 <= byte <= 122 || byte == 45 || byte == 95
        };
    assert(accepted == valid); // checks binding_id_shape with binding_cases::check_binding_id_shape in binding_documents::binding_document_checks_retained_lifecycle
}

pub fn check_binding_digest_shape(value: &str) {
    let accepted = cma_sandbox_domain::binding::validation::valid_sha256(value);
    let ghost bytes = value.spec_bytes();
    let ghost valid = bytes.len() == 64 && forall |i: int| 0 <= i < bytes.len()
        ==> 48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102;
    assert(accepted == valid); // checks binding_digest_shape with binding_cases::check_binding_digest_shape in binding_documents::binding_document_checks_retained_lifecycle
}

pub fn check_provider_binding_identity(
    identity: cma_sandbox_domain::binding::validation::ProviderBindingIdentity,
)
    requires identity.owner@ != identity.profile_owner@,
{
    let allowed = cma_sandbox_domain::binding::validation::provider_binding_identity_allowed(identity);
    assert(!allowed); // checks provider_binding_identity_rule with binding_cases::check_provider_binding_identity in binding_documents::binding_document_checks_retained_lifecycle
}

pub fn check_conversation_identity(
    identity: cma_sandbox_domain::binding::validation::ConversationIdentity,
)
    requires identity.generation == 0,
{
    let allowed = cma_sandbox_domain::binding::validation::conversation_identity_allowed(identity);
    assert(!allowed); // checks conversation_identity_rule with binding_cases::check_conversation_identity in binding_documents::binding_conversation_document_preserves_exact_partition_identity
}

pub fn check_binding_lifecycle(
    generation: u64, revision: u64, level: u8, previous: Option<u64>,
    borrowed: Option<(&str, &str)>, state: State, work: Work, environment: bool,
    times: Option<(u64, u64)>,
) {
    let ghost ordered = match times { Some((start, end)) => start <= end, None => false };
    let ghost valid_history = match previous { Some(old) => old < generation, None => true };
    let ghost ownership = match borrowed {
        None => true,
        Some((agent, tree)) => agent@.len() > 0 && tree@.len() > 0 && level == 1
            && previous.is_none() && (state is Ready || state is Retired)
            && (work is Idle || work is RetireCurrentConversations),
    };
    let ghost active = match state {
        State::Ready => work is Idle && previous.is_none(),
        State::Provisioning => environment && !(work is Idle),
        _ => true,
    };
    let accepted = lifecycle_allowed(Lifecycle {
        generation, revision, level, previous, borrowed_agent: borrowed,
        state, work, has_environment: environment, timestamps: times,
    });
    let ghost expected = ordered && valid_history && ownership && active
        && generation != 0 && revision != 0 && 1 <= level <= 2;
    assert(accepted == expected); // checks binding_lifecycle_rule with binding_cases::check_binding_lifecycle in binding_documents::binding_document_checks_retained_lifecycle
}

}
