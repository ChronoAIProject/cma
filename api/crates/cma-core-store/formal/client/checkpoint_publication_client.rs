use cma_core_store::checkpoint_publication::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn check_checkpoint_schema() {
    let known = checkpoint_schema_known(1);
    let older = checkpoint_schema_known(0);
    let newer = checkpoint_schema_known(2);
    assert(known && !older && !newer); // checks checkpoint_schema_rule with check_checkpoint_schema in checkpoint_publication::only_the_known_schema_is_read
}

fn check_checkpoint_publication_confirmed() {
    let both = checkpoint_publication_confirmed(true, Some(true));
    let sandbox = checkpoint_publication_confirmed(false, Some(true));
    let checkpoint = checkpoint_publication_confirmed(true, Some(false));
    let missing = checkpoint_publication_confirmed(true, None);
    assert(both && !sandbox && !checkpoint && !missing); // checks checkpoint_publication_confirmed_rule with check_checkpoint_publication_confirmed in checkpoint_publication::only_both_own_rows_confirm_a_publication
}

type End = CheckpointAttemptEnd<u8, u16, u32, u64, i8>;
type Next = CheckpointAttemptNext<u8, u16, u32, u64, i8>;

fn check_checkpoint_attempt_next(members: u8, refusal: u16, error: u32, at: u64, written: i8) {
    let admit = checkpoint_attempt_next(End::NeedMembers(members));
    let refused = checkpoint_attempt_next(End::Refused(refusal));
    assert(admit == Next::Admit(members) && refused == Next::Refused(refusal));
    let again = checkpoint_attempt_next(End::Driver { transient: true, error });
    let broken = checkpoint_attempt_next(End::Driver { transient: false, error });
    assert(again == Next::Again(error) && broken == Next::Unpublished(error));
    let committed = checkpoint_attempt_next(End::Sent { outcome: CommitResolution::Committed, at: None, written });
    let retry = checkpoint_attempt_next(End::Sent { outcome: CommitResolution::Retry(error), at: Some(at), written });
    let failed = checkpoint_attempt_next(End::Sent { outcome: CommitResolution::Failed(error), at: Some(at), written });
    assert(committed == Next::Published(written) && retry == Next::Again(error) && failed == Next::Unavailable(error));
    let lost = checkpoint_attempt_next(End::Sent { outcome: CommitResolution::Unknown(error), at: None, written });
    assert(lost == Next::Unreadable(error));
    let unknown = checkpoint_attempt_next(End::Sent { outcome: CommitResolution::Unknown(error), at: Some(at), written });
    assert(unknown == Next::Read { error, at, written }); // checks checkpoint_attempt_next_rule with check_checkpoint_attempt_next in checkpoint_publication::only_an_attempt_without_a_write_starts_again
}

fn check_checkpoint_refusal_compared() {
    let repeated = checkpoint_refusal_compared(true, false, false);
    let exported = checkpoint_refusal_compared(false, true, true);
    let other = checkpoint_refusal_compared(false, false, true);
    assert(repeated && exported && !other);
    let waiting = checkpoint_refusal_compared(false, true, false);
    assert(!waiting); // checks checkpoint_refusal_compared_rule with check_checkpoint_refusal_compared in checkpoint_publication::only_an_explained_refusal_is_compared
}

fn check_checkpoint_refusal_answer() {
    let stored = checkpoint_refusal_answer(1u8, Ok(true));
    assert(stored is Ok);
    let missing = checkpoint_refusal_answer(1u8, Ok(false));
    let unreadable = checkpoint_refusal_answer(1u8, Err(2));
    assert(missing == Err::<(), u8>(1) && unreadable == Err::<(), u8>(2)); // checks checkpoint_refusal_answer_rule with check_checkpoint_refusal_answer in checkpoint_publication::only_an_explained_refusal_is_compared
}

fn check_checkpoint_archive_evicted(held: &str, other: &str)
    requires
        other@ != held@,
{
    let gone = checkpoint_archive_evicted(held, Some(other), None);
    let newest = checkpoint_archive_evicted(held, Some(held), Some(other));
    assert(gone && !newest);
    let older = checkpoint_archive_evicted(held, Some(other), Some(held));
    assert(!older); // checks checkpoint_archive_evicted_rule with check_checkpoint_archive_evicted in checkpoint_publication::retention_selects_only_an_evicted_unshared_archive
}

fn check_checkpoint_archives_evicted(first: &str, second: &str, third: &str)
    requires
        first@ != second@, second@ != third@, first@ != third@,
{
    let moved = checkpoint_archives_evicted(Some(first), Some(second), Some(third), Some(second));
    let kept = checkpoint_archives_evicted(Some(first), Some(second), Some(third), Some(first));
    let alone = checkpoint_archives_evicted(Some(first), Some(second), Some(third), None);
    let absent = checkpoint_archives_evicted(None, None, Some(third), None);
    assert(moved@ =~= seq![HeldArchive::Previous] && kept@ =~= seq![HeldArchive::Latest]);
    assert(alone@ =~= seq![HeldArchive::Previous, HeldArchive::Latest] && absent@.len() == 0); // checks checkpoint_archives_evicted_rule with check_checkpoint_archives_evicted in checkpoint_publication::each_archive_of_the_history_is_compared
}

}
