use layer2_core::sandbox::agent_capacity_recovery::activation::*;
use vstd::prelude::*;

verus! {

pub fn check_activation_fields() {
    proof { reveal_strlit("original"); reveal_strlit("different"); }
    use RecordedValue::*;
    let left = [Text("original"), OptionalText(None), Count(7), OptionalCount(Some(1))];
    let wrong_text = [Text("different"), OptionalText(None), Count(7), OptionalCount(Some(1))];
    let wrong_presence = [Text("original"), OptionalText(Some("original")), Count(7), OptionalCount(Some(1))];
    let wrong_count = [Text("original"), OptionalText(None), Count(8), OptionalCount(Some(1))];
    let wrong_kind = [Text("original"), OptionalText(None), Count(7), Count(1)];
    let short = [Text("original"), OptionalText(None), Count(7)];
    let same = same_activation_fields(&left, &left);
    let text = same_activation_fields(&left, &wrong_text);
    let presence = same_activation_fields(&left, &wrong_presence);
    let count = same_activation_fields(&left, &wrong_count);
    let kind = same_activation_fields(&left, &wrong_kind);
    let fewer = same_activation_fields(&left, &short);
    assert(same && !text && !presence && !count && !kind && !fewer); // checks activation_fields_equal_rule with capacity_activation_records_client::check_activation_fields in sandbox::agent_capacity_recovery::tests::recovery_restart::current::activation_comparison_matches_the_original_record_equality
}

pub fn check_activation_target() {
    let same_open = |a: &u64, b: &u64| -> (same: bool)
        ensures same == (*a == *b)
    { *a == *b };
    let original_fields = [RecordedValue::Count(3)];
    let other_fields = [RecordedValue::Count(4)];
    let original = ActivationTarget { fields: &original_fields, open: &2u64 };
    let target = ActivationTarget { fields: &other_fields, open: &2u64 };
    let open = ActivationTarget { fields: &original_fields, open: &3u64 };
    let exact = same_activation_target(&original, &original, same_open);
    let changed_field = same_activation_target(&original, &target, same_open);
    let changed_open = same_activation_target(&original, &open, same_open);
    assert(exact && !changed_field && !changed_open); // checks activation_target_equal with capacity_activation_records_client::check_activation_target in sandbox::agent_capacity_recovery::tests::recovery_restart::current::activation_comparison_matches_the_original_record_equality
}

fn sample<'a>(
    work: &'a [RecordedValue<'a>],
    completed_target: &'a [RecordedValue<'a>],
    target: &'a [RecordedValue<'a>],
    agent: &'a [RecordedValue<'a>],
    opened: &'a u64,
    retained: &'a u64,
    fence: u64,
    revision: u64,
    seq: u64,
    updated_at: &'a str,
) -> (row: ActivationRecord<'a, u64, u64>)
    ensures
        row.completed.fields == work,
        row.completed.target.fields == completed_target,
        *row.completed.target.open == 5,
        row.target.fields == target,
        row.target.open == opened,
        row.agent.fields == agent,
        row.agent.retained == retained,
        row.agent.fence == fence,
        row.agent.revision == revision,
        row.agent.seq == seq,
        row.agent.updated_at == updated_at,
{
    ActivationRecord {
        completed: ActivationWork {
            fields: work,
            target: ActivationTarget { fields: completed_target, open: &5u64 },
        },
        target: ActivationTarget { fields: target, open: opened },
        agent: ActivationAgent { fields: agent, retained, fence, revision, seq, updated_at },
    }
}

pub fn check_activation_readback_records() {
    proof { reveal_strlit("original"); reveal_strlit("later"); }
    let same_open = |a: &u64, b: &u64| -> (same: bool)
        ensures same == (*a == *b)
    { *a == *b };
    let same_agent = |a: &u64, b: &u64| -> (same: bool)
        ensures same == (*a == *b)
    { *a == *b };
    let work_fields = [RecordedValue::Count(1)];
    let target_fields = [RecordedValue::Count(2)];
    let agent_fields = [RecordedValue::Count(3)];
    let other_fields = [RecordedValue::Count(4)];
    let original = sample(&work_fields, &target_fields, &target_fields, &agent_fields, &5u64, &6u64, 7, 8, 9, "original");
    let later = sample(&work_fields, &target_fields, &target_fields, &agent_fields, &5u64, &6u64, 7, 9, 10, "later");
    let changed_work = sample(&other_fields, &target_fields, &target_fields, &agent_fields, &5u64, &6u64, 7, 9, 10, "later");
    let changed_target = sample(&work_fields, &target_fields, &other_fields, &agent_fields, &5u64, &6u64, 7, 9, 10, "later");
    let changed_agent = sample(&work_fields, &target_fields, &target_fields, &other_fields, &5u64, &6u64, 7, 9, 10, "later");
    let changed_open = sample(&work_fields, &target_fields, &target_fields, &agent_fields, &4u64, &6u64, 7, 9, 10, "later");
    let changed_nested = sample(&work_fields, &target_fields, &target_fields, &agent_fields, &5u64, &8u64, 7, 9, 10, "later");
    let changed_fence = sample(&work_fields, &target_fields, &target_fields, &agent_fields, &5u64, &6u64, 8, 9, 10, "later");
    let exact = activation_record_readback(&original, &original, false, same_open, same_agent);
    let verified = activation_record_readback(&original, &later, true, same_open, same_agent);
    let unverified = activation_record_readback(&original, &later, false, same_open, same_agent);
    let rewound = activation_record_readback(&later, &original, true, same_open, same_agent);
    let work = activation_record_readback(&original, &changed_work, true, same_open, same_agent);
    let target = activation_record_readback(&original, &changed_target, true, same_open, same_agent);
    let agent = activation_record_readback(&original, &changed_agent, true, same_open, same_agent);
    let open = activation_record_readback(&original, &changed_open, true, same_open, same_agent);
    let nested = activation_record_readback(&original, &changed_nested, true, same_open, same_agent);
    let fence = activation_record_readback(&original, &changed_fence, true, same_open, same_agent);
    assert(exact && verified && !unverified && !rewound && !work && !target && !agent && !open && !nested && !fence); // checks activation_record_readback_rule with capacity_activation_records_client::check_activation_readback_records in sandbox::agent_capacity_recovery::tests::recovery_restart::current::activation_comparison_matches_the_original_record_equality
}

}
