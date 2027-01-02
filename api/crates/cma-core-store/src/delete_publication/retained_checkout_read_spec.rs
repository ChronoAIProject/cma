use crate::agent_log_segments::writer_commit::rules::publication_exact_value_rule;
use crate::rules::empty_effect_journal_evidence;
use cma_sandbox_domain::agent_transition::agent_runtime_effects_rule;

verus! {

pub open spec fn removed_checkout_no_open_result(
    lifecycle: bool, runtime: AgentRuntimeEffects, journal: Option<(&[bool], &[Option<usize>])>,
    action: RemovedCheckoutNoOpen,
) -> bool {
    let no_runtime = exists |quiet: bool| #[trigger] agent_runtime_effects_rule(lifecycle, runtime, quiet) && quiet;
    let empty_journal = journal matches Some((markers, arrays)) && (exists |empty: bool|
        #[trigger] empty_effect_journal_evidence(markers@, arrays@, empty) && empty);
    &&& (action is ReadJournal <==> no_runtime && journal is None)
    &&& (action is Accept <==> no_runtime && empty_journal)
    &&& (action is Refuse <==> !no_runtime || (journal is Some && !empty_journal))
}

#[verifier::prophetic]
pub open spec fn removed_checkout_kept_open_result<'a, T, F: Fn(&'a T, &'a T) -> bool>(
    stored: Option<&'a T>, expected: &'a T, equal: F, same: Option<bool>,
) -> bool {
    &&& (same is None <==> stored is None)
    &&& (same matches Some(observed) ==> publication_exact_value_rule(stored, expected, equal, observed))
}

pub open spec fn removed_checkout_pending_digest_result<E>(
    expected: &str, observed: Result<&str, E>, accepted: bool,
) -> bool {
    accepted <==> (observed matches Ok(digest) && digest@ == expected@)
}

}
