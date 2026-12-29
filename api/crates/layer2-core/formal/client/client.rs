use layer2_core::sandbox::binding::{lifecycle_allowed, Lifecycle, State, Work};
use vstd::prelude::*;

verus! {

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
    assert(accepted == expected); // checks binding_lifecycle_rule with check_binding_lifecycle in binding_documents::binding_document_checks_retained_lifecycle
}

}
