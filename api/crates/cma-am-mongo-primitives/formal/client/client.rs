use vstd::prelude::*;
use cma_am_mongo_primitives::standalone_diagnostic;

use cma_am_mongo_primitives::guarded::{
    FenceCheck, PreemptionOutcome, RuntimeGenerationField, TransitionOutcome,
};
use cma_am_mongo_primitives::{
    guarded_additional_predicate, guarded_error_view, guarded_fence_read, guarded_generation_path,
    guarded_lease_filter, guarded_lifecycle_read, GuardedErrorPayload,
    guarded_next_fence, guarded_path_contains, guarded_path_overlap, guarded_preemption_miss,
    guarded_side_write_outcome, guarded_terminal, guarded_terminal_statuses, guarded_transition_miss,
    guarded_update_operator, guarded_write_matched, record_version, GuardedLeaseFilter,
    GuardedUpdateOperator, StoredRecordVersion, ObservedLease,
    guarded_lease_integer, guarded_lease_record, guarded_preemption_read, guarded_preemption_write,
    guarded_update_touches,
};

verus! {

pub fn check_standalone_diagnostic() {
    let refusal = standalone_diagnostic();
    assert(refusal == "sandbox-model transactions require a replica set or mongos"); // checks standalone_diagnostic_rule as guarded-topology-diagnostic with check_standalone_diagnostic in topology_reexport_preserves_original_path_and_types
}

pub fn check_guarded_error_view<I, M: Copy>(message: I, driver: M) {
    let invalid = guarded_error_view::<I, M>(GuardedErrorPayload::Invalid(message));
    let mongo = guarded_error_view::<I, M>(GuardedErrorPayload::Mongo(driver));
    assert(invalid.displayed == GuardedErrorPayload::Invalid(message) && invalid.source is None && mongo.displayed == GuardedErrorPayload::Mongo(driver) && mongo.source == Some(driver)); // checks guarded_error_view_rule as guarded-error with check_guarded_error_view in guarded_boundary::guarded_errors_keep_the_display_and_original_source
}

pub fn check_guarded_lifecycle_read(id: &str) {
    let read = guarded_lifecycle_read(id);
    let ghost fields: Seq<(&str, i32)> = seq![("_id", 0), ("op_lease", 1), ("status", 1)];
    assert(read.id == id && read.projection@ =~= fields && read.comment == "lifecycle.read_fence"); // checks guarded_lifecycle_read_rule as guarded-lifecycle-read with check_guarded_lifecycle_read in guarded_boundary::guarded_refusals_precede_mongo_access
}

pub fn check_guarded_path_contains() {
    let base: &[u8] = &[b'a'];
    let dotted: &[u8] = &[b'a', b'.', b'b'];
    let undotted: &[u8] = &[b'a', b'b'];
    assert(base@ =~= seq![b'a']);
    assert(dotted@ =~= seq![b'a', b'.', b'b']);
    assert(undotted@ =~= seq![b'a', b'b']);
    let child = guarded_path_contains(base, dotted);
    let sibling = guarded_path_contains(base, undotted);
    assert(child && !sibling); // checks guarded_path_contains_rule as guarded-path-contains with check_guarded_path_contains in guarded_boundary::guarded_refusals_preserve_error_order
}

pub fn check_guarded_path_overlap() {
    let parent: &[u8] = &[b'a'];
    let protected: &[u8] = &[b'a', b'.', b'b'];
    let child: &[u8] = &[b'a', b'.', b'b', b'.', b'c'];
    let sibling: &[u8] = &[b'a', b'.', b'b', b'c'];
    assert(parent@ =~= seq![b'a']);
    assert(protected@ =~= seq![b'a', b'.', b'b']);
    assert(child@ =~= seq![b'a', b'.', b'b', b'.', b'c']);
    assert(sibling@ =~= seq![b'a', b'.', b'b', b'c']);
    let parent = guarded_path_overlap(parent, protected);
    let child = guarded_path_overlap(child, protected);
    let sibling = guarded_path_overlap(sibling, protected);
    assert(parent && child && !sibling); // checks guarded_path_overlap_rule as guarded-path-overlap with check_guarded_path_overlap in guarded_boundary::guarded_refusals_preserve_error_order
}

pub fn check_guarded_fence_read(stored: Option<i64>, expected: Option<i64>) {
    let result = guarded_fence_read(stored, expected);
    assert((stored is Some && stored == expected) ==> result is Current); // checks guarded_fence_read_rule as guarded-fence-read with check_guarded_fence_read in guarded_boundary::guarded_filters_preserve_exact_predicates
    assert((stored is Some && stored != expected) ==> result is StaleFence);
    assert((stored is None) ==> result is Superseded);
    let current = guarded_fence_read(Some(7), Some(7));
    let stale = guarded_fence_read(Some(8), Some(7));
    let missing = guarded_fence_read(None, None);
    assert(current is Current && stale is StaleFence && missing is Superseded);
}

pub fn check_guarded_next_fence(fence: i64) {
    let next = guarded_next_fence(Some(fence));
    assert(fence < i64::MAX ==> (next is Some && next->Some_0 as int == fence as int + 1)); // checks guarded_next_fence_rule as guarded-next-fence with check_guarded_next_fence in guarded_boundary::guarded_filters_preserve_exact_predicates
    assert(fence == i64::MAX ==> next is None);
    let fresh = guarded_next_fence(None);
    let last = guarded_next_fence(Some(i64::MAX - 1));
    let full = guarded_next_fence(Some(i64::MAX));
    assert(fresh == Some(1) && last == Some(i64::MAX) && full == None);
}

pub fn check_guarded_transition_miss(fence: FenceCheck) {
    let miss = guarded_transition_miss(fence);
    assert((miss is StaleFence) == (fence is StaleFence)); // checks guarded_transition_miss_rule as guarded-transition-miss with check_guarded_transition_miss in guarded_boundary::guarded_filters_preserve_exact_predicates
    let stale = guarded_transition_miss(FenceCheck::StaleFence);
    let current = guarded_transition_miss(FenceCheck::Current);
    let missing = guarded_transition_miss(FenceCheck::Superseded);
    assert(stale is StaleFence && current is Superseded && missing is Superseded);
}

pub fn check_guarded_terminal() {
    proof {
        reveal_strlit("retired");
        reveal_strlit("deleted");
        reveal_strlit("removed");
        reveal_strlit("active");
    }
    let retired = guarded_terminal("retired");
    let deleted = guarded_terminal("deleted");
    let removed = guarded_terminal("removed");
    let active = guarded_terminal("active");
    assert(retired && deleted && removed && !active); // checks guarded_terminal_rule as guarded-terminal with check_guarded_terminal in guarded_boundary::guarded_filters_preserve_exact_predicates
}

pub fn check_guarded_generation_path(field: RuntimeGenerationField) {
    let path = guarded_generation_path(field);
    assert((field is AgentConversation) ==> path@ == "record.conversation.runtime_generation"@); // checks guarded_generation_path_rule as guarded-generation-path with check_guarded_generation_path in guarded_boundary::guarded_filters_preserve_exact_predicates
    assert((field is SandboxProvision) ==> path@ == "record.runtime.provision_generation"@);
    let agent = guarded_generation_path(RuntimeGenerationField::AgentConversation);
    let sandbox = guarded_generation_path(RuntimeGenerationField::SandboxProvision);
    assert(agent@ == "record.conversation.runtime_generation"@);
    assert(sandbox@ == "record.runtime.provision_generation"@);
    proof {
        reveal_strlit("record.conversation.runtime_generation");
        reveal_strlit("record.runtime.provision_generation");
    }
    assert(agent@ != sandbox@);
}

pub fn check_guarded_terminal_statuses() {
    let statuses = guarded_terminal_statuses();
    assert(statuses@[0]@ == "retired"@ && statuses@[1]@ == "deleted"@ && statuses@[2]@ == "removed"@); // checks guarded_terminal_statuses_rule as guarded-terminal-statuses with check_guarded_terminal_statuses in guarded_boundary::guarded_filters_preserve_exact_predicates
}

pub fn check_guarded_update_operator() {
    let wrong: &[u8] = &[b'r'];
    let rename: &[u8] = &[b'$', b'r', b'e', b'n', b'a', b'm', b'e'];
    let update: &[u8] = &[b'$', b's', b'e', b't'];
    assert(wrong@ =~= seq![b'r']);
    assert(rename@ =~= seq![b'$', b'r', b'e', b'n', b'a', b'm', b'e']);
    assert(update@ =~= seq![b'$', b's', b'e', b't']);
    let wrong_doc = guarded_update_operator(wrong, false);
    let wrong_name = guarded_update_operator(wrong, true);
    let rename = guarded_update_operator(rename, true);
    let update = guarded_update_operator(update, true);
    assert(wrong_doc is InvalidDocument && wrong_name is InvalidOperator && rename is Rename && update is Update); // checks guarded_update_operator_rule as guarded-update-operator with check_guarded_update_operator in guarded_boundary::guarded_refusals_preserve_error_order
}

pub fn check_guarded_write_matched(count: u64) {
    let applied = guarded_write_matched(count);
    assert(count == 0 || applied); // checks guarded_write_matched_rule as guarded-write-matched with check_guarded_write_matched in guarded_boundary::guarded_filters_preserve_exact_predicates
    assert(count > 0 || !applied);
    let zero = guarded_write_matched(0);
    let one = guarded_write_matched(1);
    assert(!zero && one);
}

pub fn check_guarded_side_write_outcome(count: u64) {
    let outcome = guarded_side_write_outcome(count);
    assert(count > 0 ==> outcome is Applied); // checks guarded_side_write_outcome_rule as guarded-side-write-outcome with check_guarded_side_write_outcome in guarded_boundary::guarded_filters_preserve_exact_predicates
    assert(count == 0 ==> outcome is Superseded);
    let zero = guarded_side_write_outcome(0);
    let one = guarded_side_write_outcome(1);
    assert(zero is Superseded && one is Applied);
}

pub fn check_guarded_preemption_miss(fence: FenceCheck) {
    let outcome = guarded_preemption_miss(fence);
    assert((fence is StaleFence) ==> outcome is StaleFence); // checks guarded_preemption_miss_rule as guarded-preemption-miss with check_guarded_preemption_miss in guarded_boundary::guarded_filters_preserve_exact_predicates
    assert(!(fence is StaleFence) ==> outcome is Superseded);
    let newer = guarded_preemption_miss(FenceCheck::StaleFence);
    let current = guarded_preemption_miss(FenceCheck::Current);
    assert(newer is StaleFence && current is Superseded);
}

pub fn check_guarded_lease_filter(fence: i64) {
    let exact = guarded_lease_filter(Some(fence));
    assert(exact == GuardedLeaseFilter::Exact(fence)); // checks guarded_lease_filter_rule as guarded-lease-filter with check_guarded_lease_filter in guarded_boundary::guarded_filters_preserve_exact_predicates
    let vacant = guarded_lease_filter(None);
    assert(vacant is Vacant);
    let zero = guarded_lease_filter(Some(0));
    assert(zero == GuardedLeaseFilter::Exact(0));
}

pub fn check_guarded_additional_predicate(value: u64) {
    let applied = guarded_additional_predicate(value, false);
    assert(applied == Some(value)); // checks guarded_additional_predicate_rule as guarded-additional-predicate with check_guarded_additional_predicate in guarded_boundary::guarded_filters_preserve_exact_predicates
    let absent = guarded_additional_predicate(7u64, true);
    let present = guarded_additional_predicate(7u64, false);
    assert(absent == None && present == Some(7u64));
}

pub fn check_record_version(observed: StoredRecordVersion<u64>, expected: i64) {
    let ghost original = observed;
    let result = record_version(observed, expected);
    assert((result is Err) ==> result->Err_0 == original); // checks record_version_rule as record-version with check_record_version in record_envelope_keeps_version_and_error_precedence
    let narrow = record_version(StoredRecordVersion::<u64>::Int32(-3), -3);
    let wide = record_version(StoredRecordVersion::<u64>::Int64(i64::MAX), i64::MAX);
    let mismatch = record_version(StoredRecordVersion::<u64>::Int64(4), 3);
    let missing = record_version(StoredRecordVersion::<u64>::Missing, 3);
    let wrong_type = record_version(StoredRecordVersion::Other(3u64), 3);
    assert(narrow is Ok && wide is Ok);
    assert(mismatch == Err(StoredRecordVersion::Int64(4)));
    assert(missing == Err(StoredRecordVersion::Missing));
    assert(wrong_type == Err(StoredRecordVersion::Other(3u64)));
}

pub fn check_guarded_lease_record(lease: u64) {
    let valid = guarded_lease_record(ObservedLease::Envelope(lease));
    assert(valid == Ok(Some(lease))); // checks guarded_lease_record_rule as guarded-lease-record with check_guarded_lease_record in guarded_boundary::guarded_refusals_preserve_error_order
    let vacant = guarded_lease_record::<u64>(ObservedLease::Vacant);
    let malformed = guarded_lease_record::<u64>(ObservedLease::Malformed);
    assert(vacant == Ok(None));
    assert(malformed is Err && malformed->Err_0@ == "invalid stored op_lease"@);
}

pub fn check_guarded_lease_integer() {
    proof {
        reveal_strlit("invalid stored op_fence");
        reveal_strlit("op_fence must not be negative");
    }
    let zero = guarded_lease_integer(Some(0));
    let maximum = guarded_lease_integer(Some(i64::MAX));
    let absent = guarded_lease_integer(None);
    let negative = guarded_lease_integer(Some(-1));
    assert(negative is Err && negative->Err_0@ == "op_fence must not be negative"@); // checks guarded_lease_integer_rule as guarded-lease-integer with check_guarded_lease_integer in guarded_boundary::guarded_refusals_preserve_error_order
    assert(zero == Ok(0) && maximum == Ok(i64::MAX));
    assert(absent is Err && absent->Err_0@ == "invalid stored op_fence"@);
    assert(negative->Err_0@ != absent->Err_0@);
}

pub fn check_guarded_preemption_write(fence: i64, has_set: bool) {
    let plan = guarded_preemption_write(Some(fence), has_set);
    assert(fence < i64::MAX ==> (plan is Some && plan->Some_0.next_fence as int == fence as int + 1 && plan->Some_0.create_set == !has_set)); // checks guarded_preemption_write_rule as guarded-preemption-write with check_guarded_preemption_write in guarded_boundary::guarded_filters_preserve_exact_predicates
    let vacant = guarded_preemption_write(None, false);
    let existing = guarded_preemption_write(Some(3), true);
    let overflow = guarded_preemption_write(Some(i64::MAX), true);
    assert(vacant is Some && vacant->Some_0.next_fence == 1 && vacant->Some_0.create_set);
    assert(existing is Some && existing->Some_0.next_fence == 4 && !existing->Some_0.create_set);
    assert(overflow is None);
}

pub fn check_guarded_update_touches() {
    let source: &[u8] = &[b'a'];
    let protected: &[u8] = &[b'b'];
    assert(source@ =~= seq![b'a']);
    assert(protected@ =~= seq![b'b']);
    let touches_source = guarded_update_touches(GuardedUpdateOperator::Update, protected, None, protected);
    let touches_rename = guarded_update_touches(GuardedUpdateOperator::Rename, source, Some(protected), protected);
    let data_only = guarded_update_touches(GuardedUpdateOperator::Update, source, Some(protected), protected);
    assert(touches_source && touches_rename && !data_only); // checks guarded_update_touches_rule as guarded-update-touches with check_guarded_update_touches in guarded_boundary::guarded_refusals_preserve_error_order
}

pub fn check_guarded_preemption_read(record: u64) {
    proof {
        reveal_strlit("retired");
        reveal_strlit("deleted");
        reveal_strlit("removed");
        reveal_strlit("running");
    }
    let live = guarded_preemption_read(Some((record, Some("running"))));
    let terminal = guarded_preemption_read(Some((record, Some("retired"))));
    let no_status = guarded_preemption_read(Some((record, None)));
    let no_record = guarded_preemption_read::<u64>(None);
    assert(live == Some(record) && no_status == Some(record)); // checks guarded_preemption_read_rule as guarded-preemption-read with check_guarded_preemption_read in guarded_boundary::guarded_refusals_precede_mongo_access
    assert(terminal == None && no_record == None);
}

} // verus!
