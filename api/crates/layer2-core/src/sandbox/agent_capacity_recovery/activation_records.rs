//! Compare the actual records read after native receiver confirmation.

use super::readback::capacity_activation_readback;

#[cfg(verus_keep_ghost)]
use super::readback::capacity_activation_readback_rule;
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("activation_records_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum RecordedValue<'a> {
    Text(&'a str),
    OptionalText(Option<&'a str>),
    Count(u64),
    OptionalCount(Option<u64>),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivationTarget<'a, Open> {
    pub fields: &'a [RecordedValue<'a>],
    pub open: &'a Open,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivationWork<'a, Open> {
    pub fields: &'a [RecordedValue<'a>],
    pub target: ActivationTarget<'a, Open>,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivationAgent<'a, Retained> {
    pub fields: &'a [RecordedValue<'a>],
    pub retained: &'a Retained,
    pub fence: u64,
    pub revision: u64,
    pub seq: u64,
    pub updated_at: &'a str,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ActivationRecord<'a, Open, Retained> {
    pub completed: ActivationWork<'a, Open>,
    pub target: ActivationTarget<'a, Open>,
    pub agent: ActivationAgent<'a, Retained>,
}

/// Compare every field at its original position and retain absence and variant identity.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    ensures activation_fields_equal_rule(left@, right@, equal)
))]
pub fn same_activation_fields(left: &[RecordedValue<'_>], right: &[RecordedValue<'_>]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= left.len(),
            left.len() == right.len(),
            forall |i: int| 0 <= i < index ==> activation_field_equal(
                #[trigger] left@[i], #[trigger] right@[i]),
        decreases left.len() - index,
    ))]
    while index < left.len() {
        use RecordedValue::*;
        let equal = match (left[index], right[index]) {
            (Text(left), Text(right)) => left == right,
            (OptionalText(left), OptionalText(right)) => match (left, right) {
                (Some(left), Some(right)) => left == right,
                (None, None) => true,
                _ => false,
            },
            (Count(left), Count(right)) => left == right,
            (OptionalCount(left), OptionalCount(right)) => left == right,
            _ => false,
        };
        if !equal {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(!activation_field_equal(left@[index as int], right@[index as int]));
                assert(!activation_fields_match(left@, right@));
            }
            return false;
        }
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            assert(activation_field_equal(left@[index as int], right@[index as int]));
        }
        index += 1;
    }
    true
}

/// Carry the complete original target, including its Open receipt.
#[cfg_attr(verus_keep_ghost, verus_spec(equal =>
    requires activation_comparison_answer(left.open, right.open, same_open),
    ensures activation_target_equal(left, right, same_open, equal)
))]
pub fn same_activation_target<'a, Open, Compare>(
    left: &ActivationTarget<'a, Open>,
    right: &ActivationTarget<'a, Open>,
    same_open: Compare,
) -> bool
where
    Compare: Fn(&'a Open, &'a Open) -> bool,
{
    same_activation_fields(left.fields, right.fields) && same_open(left.open, right.open)
}

/// Whole readback: exactly the same publication or verified monotone journal progress.
#[cfg_attr(verus_keep_ghost, verus_spec(accepted =>
    requires activation_record_answers(original, current, same_open, same_agent),
    ensures activation_record_readback_rule(original, current, verified, same_open, same_agent, accepted)
))]
pub fn activation_record_readback<'a, Open, Retained, SameOpen, SameAgent>(
    original: &ActivationRecord<'a, Open, Retained>,
    current: &ActivationRecord<'a, Open, Retained>,
    verified: bool,
    same_open: SameOpen,
    same_agent: SameAgent,
) -> bool
where
    SameOpen: Fn(&'a Open, &'a Open) -> bool + Copy,
    SameAgent: Fn(&'a Retained, &'a Retained) -> bool,
{
    let same_work = same_activation_fields(original.completed.fields, current.completed.fields)
        && same_activation_target(
            &original.completed.target,
            &current.completed.target,
            same_open,
        );
    let same_target = same_activation_target(&original.target, &current.target, same_open);
    let before = &original.agent;
    let after = &current.agent;
    let same_normalized_agent = same_activation_fields(before.fields, after.fields)
        && same_agent(before.retained, after.retained);
    let exact = same_work
        && same_target
        && same_normalized_agent
        && before.fence == after.fence
        && before.revision == after.revision
        && before.seq == after.seq
        && before.updated_at == after.updated_at;
    capacity_activation_readback(
        exact,
        verified,
        same_work,
        same_target,
        before.fence,
        after.fence,
        same_normalized_agent,
        before.revision,
        after.revision,
        before.seq,
        after.seq,
    )
}
