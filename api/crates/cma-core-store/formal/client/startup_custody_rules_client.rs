use cma_core_store::operation_rules::startup_custody_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_hold_step<C, P, L>(facts: &HoldFacts<'_, C, P, L>, claim: &C, parents: &P, lease: &L) {
    let step = hold_step(facts);
    let ghost held = startup_is_held(facts);
    let ghost pinned = yes(facts.incumbent) && yes(facts.parents_pinned);
    let ghost answers = (step matches HoldStep::Held(stored) ==> held && facts.incumbent is None && facts.lease == Some(Some(stored)))
        && (step matches HoldStep::Renewed(new) ==> held && pinned && yes(facts.claim_pinned) && yes(facts.written) && facts.lease == Some(Some(new)))
        && (step is WriteLease ==> held && pinned && yes(facts.claim_pinned)) && (step is PinClaim ==> held && pinned);
    let seen = HoldFacts { fence: Some(true), claim: Some(Some(claim)), parents: Some(Some(parents)), receiver: Some(true),
        incumbent: Some(true), parents_pinned: Some(true), lease: Some(Some(lease)), claim_pinned: Some(true), written: Some(true) };
    let renewed = hold_step(&seen);
    let unpinned = hold_step(&HoldFacts { parents_pinned: None, ..seen });
    let fenced_out = hold_step(&HoldFacts { fence: Some(false), ..seen });
    let unserved = hold_step(&HoldFacts { receiver: Some(false), ..seen });
    let stale = hold_step(&HoldFacts { incumbent: Some(false), ..seen });
    assert(answers && renewed is Renewed && unpinned is PinParents && fenced_out is Refused && unserved is Refused && stale is Refused); // checks startup_hold_step_rule with startup_custody_rules_client::check_hold_step in startup_custody_rules::a_renewal_pins_its_parents_and_its_claim_before_it_writes
}

pub fn check_parents_found(sandbox: u8, workspace: u16, worktree: u32) {
    let all = parents_found(Some(sandbox), Some(workspace), Some(worktree));
    let missing = parents_found(Some(sandbox), None::<u16>, Some(worktree));
    assert(all == Some((sandbox, workspace, worktree)) && missing is None); // checks startup_parents_found_rule with startup_custody_rules_client::check_parents_found in startup_custody_rules::one_missing_parent_ends_the_startup
}

pub fn check_receiver_step<A>(served: &A, named: bool) {
    let unowned = receiver_step(None::<u8>, None::<&A>, named, None, None);
    let wrong = receiver_step(Some(7u8), Some(served), false, Some(true), Some(true));
    let fence = receiver_step(Some(7u8), Some(served), true, None, Some(true));
    let again = receiver_step(Some(7u8), Some(served), true, Some(true), None);
    let lost = receiver_step(Some(7u8), Some(served), true, Some(true), Some(false));
    let ghost asks = fence == ReceiverStep::FenceOwner(7u8, served) && again == ReceiverStep::<u8, A>::AskAgain(served);
    assert(asks && unowned == ReceiverStep::<u8, A>::Answer(named) && wrong == ReceiverStep::<u8, A>::Answer(false) && lost == ReceiverStep::<u8, A>::Answer(false)); // checks startup_receiver_step_rule with startup_custody_rules_client::check_receiver_step in startup_custody_rules::a_receiver_is_asked_again_after_its_owner_fence
}

pub fn check_startup_postimage(Ghost(row): Ghost<ShownStartup<u8, u16>>)
    requires row.agent == "a"@, row.status == "starting"@, row.owner == "o"@, row.sandbox == "s"@, row.workspace == "w"@, row.worktree == "t"@,
        row.lease == 9, row.receiver_epoch == 4, row.until_ms == 6,
{
    let terms = startup_postimage(WrittenStartup { agent: "a", owner: "o", sandbox: "s", workspace: "w", worktree: "t", lease: 9u8, receiver_epoch: 4u16 });
    assert(startup_is_shown(terms, row, 5) && !startup_is_shown(terms, row, 6) && !startup_is_shown(terms, ShownStartup { lease: 8, ..row }, 5) && !startup_is_shown(terms, ShownStartup { receiver_epoch: 5, ..row }, 5)); // checks startup_postimage_rule with startup_custody_rules_client::check_startup_postimage in startup_custody_rules::only_the_exact_written_row_shows_the_write
}

pub fn check_unknown_startup_step<V>(written: &V) {
    let seen = UnknownFacts { written: Some(written), shown: Some(true), owned: true, current: Some(true) };
    let accepted = unknown_startup_step(&seen);
    let unowned = unknown_startup_step(&UnknownFacts { owned: false, current: None, ..seen });
    let unread = unknown_startup_step(&UnknownFacts { shown: None, ..seen });
    let absent = unknown_startup_step(&UnknownFacts { shown: Some(false), ..seen });
    let unasked = unknown_startup_step(&UnknownFacts { current: None, ..seen });
    let ended = unknown_startup_step(&UnknownFacts { current: Some(false), ..seen });
    let empty = unknown_startup_step(&UnknownFacts { written: None::<&V>, ..seen });
    let ghost counts = accepted == UnknownStep::Accept(written) && unowned == UnknownStep::Accept(written) && unread == UnknownStep::ReadPostimage(written);
    assert(counts && absent is Unknown && unasked is AskReceiver && ended is Unknown && empty is Unknown); // checks startup_unknown_step_rule with startup_custody_rules_client::check_unknown_startup_step in startup_custody_rules::an_unanswered_commit_counts_only_when_it_is_shown
}

}
