use cma_sandbox_ops::sandbox::reconciliation_checkpoint::*;
use cma_sandbox_domain::placement::{ScopedCursor, WorkScope};
use vstd::prelude::*;

verus! {
pub fn check_reconciliation_checkpoint_read_rule() {
    let future = read_checkpoint(11, 10, StoredPosition::Null);
    assert(future == CheckpointRead::Conflict); // checks reconciliation_checkpoint_read_rule with reconciliation_checkpoint_client::check_reconciliation_checkpoint_read_rule in reconciliation_loss::startup_checkpoint_restarts_an_old_placement_and_rejects_future_positions
    let old = read_checkpoint(9, 10, StoredPosition::Invalid);
    assert(old == CheckpointRead::Beginning);
    let current = read_checkpoint(10, 10, StoredPosition::Null);
    assert(current == CheckpointRead::Complete);
    proof { reveal_strlit(""); }
    let invalid = read_checkpoint(10, 10, StoredPosition::Text(""));
    assert(invalid == CheckpointRead::Corrupt);
    proof { reveal_strlit("retained"); }
    let resume = read_checkpoint(10, 10, StoredPosition::Text("retained"));
    assert(match resume {
        CheckpointRead::After(cursor) => cursor@ == "retained"@,
        _ => false,
    });
}

pub fn check_reconciliation_checkpoint_advance_rule(
    scope: &WorkScope<'_>, first: &[u8], next: &[u8],
)
    requires first@.len() > 0,
        next@.len() > 0,
        cma_types::content_digest::order::lex_less(first@, next@),
{
    let revision = scope.placement_revision;
    let current = ScopedCursor { placement_revision: revision, after: first };
    let duplicate = ScopedCursor { placement_revision: revision, after: first };
    let equal = advance_checkpoint(scope, Some(current), Some(duplicate));
    assert(!equal); // checks reconciliation_checkpoint_advance_rule with reconciliation_checkpoint_client::check_reconciliation_checkpoint_advance_rule in reconciliation_loss::startup_checkpoint_requires_a_strictly_later_current_cursor
    let prior = ScopedCursor { placement_revision: revision, after: first };
    let successor = ScopedCursor { placement_revision: revision, after: next };
    let forward = advance_checkpoint(scope, Some(prior), Some(successor));
    assert(forward);
}

pub fn check_reconciliation_checkpoint_written_rule() {
    let duplicate = checkpoint_written(2);
    assert(!duplicate); // checks reconciliation_checkpoint_written_rule with reconciliation_checkpoint_client::check_reconciliation_checkpoint_written_rule in reconciliation_loss::startup_checkpoint_requires_a_strictly_later_current_cursor
    let exact = checkpoint_written(1);
    assert(exact);
    let missing = checkpoint_written(0);
    assert(!missing);
}

pub fn check_reconciliation_scope_rule(expected: &WorkScope<'_>, observed: &WorkScope<'_>)
    requires expected.member_instance_id@ == observed.member_instance_id@,
        expected.protocol == observed.protocol,
        expected.placement_revision == observed.placement_revision,
        expected.buckets@.len() == observed.buckets@.len(),
        expected.buckets@ != observed.buckets@,
{
    let changed_assignment = same_scope(expected, observed);
    assert(!changed_assignment); // checks reconciliation_scope_rule with reconciliation_checkpoint_client::check_reconciliation_scope_rule in reconciliation_loss::startup_scope_requires_the_same_ordered_assignment
    let unchanged = same_scope(expected, expected);
    assert(unchanged);
}
}
