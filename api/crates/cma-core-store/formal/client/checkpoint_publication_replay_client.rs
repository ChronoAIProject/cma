use cma_core_store::checkpoint_publication_replay::{
    checkpoint_replay_action, CheckpointReplay, CheckpointReplayAction,
};
use cma_core_store::checkpoint_publication_replay::{
    checkpoint_replay_action_rule,
    checkpoint_replay_answers,
};
use cma_core_store::checkpoint_publication_replay::checkpoint_read_answers_once;
use vstd::prelude::*;

verus! {

proof fn disclose_prefix_read<T, R: FnOnce() -> T>(read: R, answer: T)
    requires
        read.requires(()),
        read.ensures((), answer),
        forall |other: T| #[trigger] read.ensures((), other) ==> other == answer,
    ensures checkpoint_read_answers_once(read),
{
    assert forall |first: T, second: T|
        #[trigger] read.ensures((), first) && #[trigger] read.ensures((), second)
        implies first == second by {}
}


pub fn check_checkpoint_replay_action() {
    let equal = |actual: &u64, expected: &u64| -> (same: bool) ensures same == (*actual == *expected)
        { *actual == *expected };
    let prefix = || -> (out: Result<bool, u64>) ensures out == Ok(true) { Ok(true) };
    proof {
        assert(equal.ensures((&41u64, &41u64), true));
        disclose_prefix_read(prefix, Ok::<bool, u64>(true));
    }
    let capacity = checkpoint_replay_action(
        Some(&41), &41, CheckpointReplay::Capacity { publication_checked: false }, equal, prefix,
    );
    let equal = |actual: &u64, expected: &u64| -> (same: bool) ensures same == (*actual == *expected)
        { *actual == *expected };
    let no_read = || -> (out: Result<bool, u64>) requires false { Err(17) };
    proof {
        assert(equal.ensures((&41u64, &43u64), false));
    }
    let foreign = checkpoint_replay_action(
        Some(&41), &43, CheckpointReplay::Capacity { publication_checked: true }, equal, no_read,
    );
    let equal = |actual: &u64, expected: &u64| -> (same: bool) ensures same == (*actual == *expected)
        { *actual == *expected };
    let prefix = || -> (out: Result<bool, u64>) ensures out == Err(23u64) { Err(23) };
    proof {
        assert(equal.ensures((&41u64, &41u64), true));
        disclose_prefix_read(prefix, Err::<bool, u64>(23));
    }
    let error = checkpoint_replay_action(
        Some(&41), &41, CheckpointReplay::Capacity { publication_checked: true }, equal, prefix,
    );
    let equal = |actual: &u64, expected: &u64| -> (same: bool) ensures same == (*actual == *expected)
        { *actual == *expected };
    let no_read = || -> (out: Result<bool, u64>) requires false { Err(17) };
    proof {
        assert(equal.ensures((&41u64, &41u64), true));
    }
    let publication = checkpoint_replay_action(Some(&41), &41, CheckpointReplay::Publication, equal, no_read);
    assert(capacity == Ok(CheckpointReplayAction::ReadReceipt)); // checks checkpoint_replay_action_rule with checkpoint_publication_replay_client::check_checkpoint_replay_action in checkpoint_publication_replay::capacity_reads_its_receipt_only_after_qualified_prefix
    assert(foreign == Ok(CheckpointReplayAction::Refuse));
    assert(error == Err(23u64));
    assert(publication == Ok(CheckpointReplayAction::ReadReceipt));
}


/// The reached observations determine a single result.
proof fn checkpoint_replay_has_one_answer<'a, C, E, Equal: FnOnce(&'a C, &'a C) -> bool, Prefix: FnOnce() -> Result<bool, E>>(
    actual: Option<&'a C>, expected: &'a C, phase: CheckpointReplay, compare: Equal, prefix: Prefix,
    one: Result<CheckpointReplayAction, E>, other: Result<CheckpointReplayAction, E>,
)
    requires
        checkpoint_replay_answers(actual, expected, phase, compare, prefix),
        checkpoint_replay_action_rule(actual, expected, phase, compare, prefix, one),
        checkpoint_replay_action_rule(actual, expected, phase, compare, prefix, other),
    ensures one == other,
{
}

proof fn checkpoint_replay_refuses_ambiguous_comparison<'a, C, E, Q: FnOnce(&'a C, &'a C) -> bool, R: FnOnce() -> Result<bool, E>>(
    saved: &'a C, expected: &'a C, phase: CheckpointReplay, compare: Q, prefix: R,
)
    requires
        compare.ensures((saved, expected), true),
        compare.ensures((saved, expected), false),
    ensures !checkpoint_replay_answers(Some(saved), expected, phase, compare, prefix),
{
}
}
