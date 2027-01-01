use cma_kit_mongo::guarded::{FenceCheck, LifecycleSchema, NestedGeneration};
use cma_kit_mongo::{
    guarded_additional_predicate, guarded_error_view, guarded_fence_read, guarded_fields_touched,
    guarded_generation_fields, guarded_generation_path, guarded_lease_filter,
    guarded_lease_integer, guarded_lease_record, guarded_lifecycle_read, guarded_nested_fields,
    guarded_next_fence, guarded_path_contains, guarded_path_overlap, guarded_path_overlap_rule, guarded_preemption_miss,
    guarded_preemption_read, guarded_preemption_write, guarded_side_write_outcome,
    guarded_terminal, guarded_terminal_statuses, guarded_transition_miss, guarded_update_operator,
    guarded_update_touches, guarded_write_matched, GuardedErrorPayload, GuardedLeaseFilter,
    GuardedUpdateOperator, ObservedLease,
};
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn check_guarded_error_view<I, M: Copy>(message: I, driver: M) {
    let invalid = guarded_error_view::<I, M>(GuardedErrorPayload::Invalid(message));
    let mongo = guarded_error_view::<I, M>(GuardedErrorPayload::Mongo(driver));
    assert(invalid.displayed == GuardedErrorPayload::Invalid(message) && invalid.source is None && mongo.displayed == GuardedErrorPayload::Mongo(driver) && mongo.source == Some(driver)); // checks guarded_error_view_rule as guarded-error with check_guarded_error_view in guarded_writes::guarded_errors_keep_the_display_and_original_source
}

pub fn check_guarded_lifecycle_read(id: &str) {
    let read = guarded_lifecycle_read(id);
    let ghost fields: Seq<(&str, i32)> = seq![("_id", 0), ("op_lease", 1), ("status", 1)];
    assert(read.id == id && read.projection@ =~= fields && read.comment == "lifecycle.read_fence"); // checks guarded_lifecycle_read_rule as guarded-lifecycle-read with check_guarded_lifecycle_read in guarded_writes::guarded_refusals_precede_mongo_access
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
    assert(child && !sibling); // checks guarded_path_contains_rule as guarded-path-contains with check_guarded_path_contains in guarded_writes::guarded_refusals_preserve_error_order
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
    assert(parent && child && !sibling); // checks guarded_path_overlap_rule as guarded-path-overlap with check_guarded_path_overlap in guarded_writes::guarded_refusals_preserve_error_order
}

pub fn check_guarded_fence_read(stored: Option<i64>, expected: Option<i64>) {
    let result = guarded_fence_read(stored, expected);
    assert((stored is Some && stored == expected) ==> result is Current); // checks guarded_fence_read_rule as guarded-fence-read with check_guarded_fence_read in guarded_writes::guarded_filters_preserve_exact_predicates
    assert((stored is Some && stored != expected) ==> result is StaleFence);
    assert((stored is None) ==> result is Superseded);
    let current = guarded_fence_read(Some(7), Some(7));
    let stale = guarded_fence_read(Some(8), Some(7));
    let missing = guarded_fence_read(None, None);
    assert(current is Current && stale is StaleFence && missing is Superseded);
}

pub fn check_guarded_next_fence(fence: i64) {
    let next = guarded_next_fence(Some(fence));
    assert(fence < i64::MAX ==> (next is Some && next->Some_0 as int == fence as int + 1)); // checks guarded_next_fence_rule as guarded-next-fence with check_guarded_next_fence in guarded_writes::guarded_filters_preserve_exact_predicates
    assert(fence == i64::MAX ==> next is None);
    let fresh = guarded_next_fence(None);
    let last = guarded_next_fence(Some(i64::MAX - 1));
    let full = guarded_next_fence(Some(i64::MAX));
    assert(fresh == Some(1) && last == Some(i64::MAX) && full == None);
}

pub fn check_guarded_transition_miss(fence: FenceCheck) {
    let miss = guarded_transition_miss(fence);
    assert((miss is StaleFence) == (fence is StaleFence)); // checks guarded_transition_miss_rule as guarded-transition-miss with check_guarded_transition_miss in guarded_writes::guarded_filters_preserve_exact_predicates
    let stale = guarded_transition_miss(FenceCheck::StaleFence);
    let current = guarded_transition_miss(FenceCheck::Current);
    let missing = guarded_transition_miss(FenceCheck::Superseded);
    assert(stale is StaleFence && current is Superseded && missing is Superseded);
}

pub fn check_guarded_terminal(schema: &LifecycleSchema, status: &str) {
    let listed = guarded_terminal(schema, status);
    assert(listed == (status@ == schema.terminal@[0]@ || status@ == schema.terminal@[1]@ || status@ == schema.terminal@[2]@)); // checks guarded_terminal_rule as guarded-terminal with check_guarded_terminal in guarded_writes::guarded_terminal_writes_accept_only_the_listed_statuses
}

pub fn check_guarded_generation_path(schema: &LifecycleSchema) {
    let first = guarded_generation_path(schema, NestedGeneration::First);
    let second = guarded_generation_path(schema, NestedGeneration::Second);
    assert(first@ == schema.nested_generations@[0]@ && second@ == schema.nested_generations@[1]@); // checks guarded_generation_path_rule as guarded-generation-path with check_guarded_generation_path in guarded_writes::guarded_filters_preserve_exact_predicates
}

pub fn check_guarded_terminal_statuses(schema: &LifecycleSchema) {
    let excluded = guarded_terminal_statuses(schema);
    assert(excluded@[0]@ == schema.terminal@[0]@ && excluded@[1]@ == schema.terminal@[1]@ && excluded@[2]@ == schema.terminal@[2]@); // checks guarded_terminal_statuses_rule as guarded-terminal-statuses with check_guarded_terminal_statuses in guarded_writes::guarded_filters_preserve_exact_predicates
}

pub fn check_guarded_generation_fields(schema: &LifecycleSchema) {
    let fields = guarded_generation_fields(schema);
    assert(fields@[0]@ == "op_lease"@ && fields@[1]@ == "status"@ && fields@[2]@ == schema.generation@); // checks guarded_generation_fields_rule as guarded-generation-fields with check_guarded_generation_fields in guarded_writes::guarded_metadata_writes_protect_both_nested_generations
}

pub fn check_guarded_nested_fields(schema: &LifecycleSchema, field: NestedGeneration) {
    let compared = guarded_generation_path(schema, field);
    let fields = guarded_nested_fields(schema);
    assert(fields@[0]@ == "op_lease"@ && fields@[1]@ == "status"@ && fields@[2]@ == schema.generation@ && fields@[3]@ == "record.op_lease"@ && fields@[4]@ == "record.status"@ && fields@[5]@ == schema.nested_generations@[0]@ && fields@[6]@ == schema.nested_generations@[1]@); // checks guarded_nested_fields_rule as guarded-nested-fields with check_guarded_nested_fields in guarded_writes::guarded_metadata_writes_protect_both_nested_generations
    assert(compared@ == fields@[5]@ || compared@ == fields@[6]@);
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
    assert(wrong_doc is InvalidDocument && wrong_name is InvalidOperator && rename is Rename && update is Update); // checks guarded_update_operator_rule as guarded-update-operator with check_guarded_update_operator in guarded_writes::guarded_refusals_preserve_error_order
}

pub fn check_guarded_write_matched(count: u64) {
    let applied = guarded_write_matched(count);
    assert(count == 0 || applied); // checks guarded_write_matched_rule as guarded-write-matched with check_guarded_write_matched in guarded_writes::guarded_filters_preserve_exact_predicates
    assert(count > 0 || !applied);
    let zero = guarded_write_matched(0);
    let one = guarded_write_matched(1);
    assert(!zero && one);
}

pub fn check_guarded_side_write_outcome(count: u64) {
    let outcome = guarded_side_write_outcome(count);
    assert(count > 0 ==> outcome is Applied); // checks guarded_side_write_outcome_rule as guarded-side-write-outcome with check_guarded_side_write_outcome in guarded_writes::guarded_filters_preserve_exact_predicates
    assert(count == 0 ==> outcome is Superseded);
    let zero = guarded_side_write_outcome(0);
    let one = guarded_side_write_outcome(1);
    assert(zero is Superseded && one is Applied);
}

pub fn check_guarded_preemption_miss(fence: FenceCheck) {
    let outcome = guarded_preemption_miss(fence);
    assert((fence is StaleFence) ==> outcome is StaleFence); // checks guarded_preemption_miss_rule as guarded-preemption-miss with check_guarded_preemption_miss in guarded_writes::guarded_filters_preserve_exact_predicates
    assert(!(fence is StaleFence) ==> outcome is Superseded);
    let newer = guarded_preemption_miss(FenceCheck::StaleFence);
    let current = guarded_preemption_miss(FenceCheck::Current);
    assert(newer is StaleFence && current is Superseded);
}

pub fn check_guarded_lease_filter(fence: i64) {
    let exact = guarded_lease_filter(Some(fence));
    assert(exact == GuardedLeaseFilter::Exact(fence)); // checks guarded_lease_filter_rule as guarded-lease-filter with check_guarded_lease_filter in guarded_writes::guarded_filters_preserve_exact_predicates
    let vacant = guarded_lease_filter(None);
    assert(vacant is Vacant);
    let zero = guarded_lease_filter(Some(0));
    assert(zero == GuardedLeaseFilter::Exact(0));
}

pub fn check_guarded_additional_predicate(value: u64) {
    let applied = guarded_additional_predicate(value, false);
    assert(applied == Some(value)); // checks guarded_additional_predicate_rule as guarded-additional-predicate with check_guarded_additional_predicate in guarded_writes::guarded_filters_preserve_exact_predicates
    let absent = guarded_additional_predicate(7u64, true);
    let present = guarded_additional_predicate(7u64, false);
    assert(absent == None && present == Some(7u64));
}

pub fn check_guarded_lease_record(lease: u64) {
    let valid = guarded_lease_record(ObservedLease::Envelope(lease));
    assert(valid == Ok(Some(lease))); // checks guarded_lease_record_rule as guarded-lease-record with check_guarded_lease_record in guarded_writes::guarded_refusals_preserve_error_order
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
    assert(negative is Err && negative->Err_0@ == "op_fence must not be negative"@); // checks guarded_lease_integer_rule as guarded-lease-integer with check_guarded_lease_integer in guarded_writes::guarded_refusals_preserve_error_order
    assert(zero == Ok(0) && maximum == Ok(i64::MAX));
    assert(absent is Err && absent->Err_0@ == "invalid stored op_fence"@);
    assert(negative->Err_0@ != absent->Err_0@);
}

pub fn check_guarded_preemption_write(fence: i64, has_set: bool) {
    let plan = guarded_preemption_write(Some(fence), has_set);
    assert(fence < i64::MAX ==> (plan is Some && plan->Some_0.next_fence as int == fence as int + 1 && plan->Some_0.create_set == !has_set)); // checks guarded_preemption_write_rule as guarded-preemption-write with check_guarded_preemption_write in guarded_writes::guarded_filters_preserve_exact_predicates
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
    assert(touches_source && touches_rename && !data_only); // checks guarded_update_touches_rule as guarded-update-touches with check_guarded_update_touches in guarded_writes::guarded_refusals_preserve_error_order
}

pub fn check_guarded_fields_touched(free: &str, held: &str)
    requires
        !guarded_path_overlap_rule(held.spec_bytes(), free.spec_bytes(), true),
{
    let path = held.as_bytes();
    let last: [&str; 2] = [free, held];
    let first: [&str; 2] = [held, free];
    let other: [&str; 1] = [free];
    let after = guarded_fields_touched(GuardedUpdateOperator::Update, path, None, &last);
    let before = guarded_fields_touched(GuardedUpdateOperator::Update, path, None, &first);
    let open = guarded_fields_touched(GuardedUpdateOperator::Update, path, None, &other);
    assert(last@[1] == held && first@[0] == held && other@[0] == free);
    assert(after && before && !open); // checks guarded_fields_touched_rule as guarded-fields-touched with check_guarded_fields_touched in guarded_writes::every_protected_field_is_compared
}

pub fn check_guarded_preemption_read(schema: &LifecycleSchema, record: u64, status: &str) {
    let listed = guarded_terminal(schema, status);
    let observed = guarded_preemption_read(schema, Some((record, Some(status))));
    let no_status = guarded_preemption_read(schema, Some((record, None)));
    let no_record = guarded_preemption_read::<u64>(schema, None);
    assert((!listed ==> observed == Some(record)) && no_status == Some(record)); // checks guarded_preemption_read_rule as guarded-preemption-read with check_guarded_preemption_read in guarded_writes::guarded_refusals_precede_mongo_access
    assert((listed ==> observed is None) && no_record is None);
}

} // verus!
