verus! {

pub open spec fn activation_field_equal(left: RecordedValue, right: RecordedValue) -> bool {
    use RecordedValue::*;
    match (left, right) {
        (Text(left), Text(right)) => left@ == right@,
        (OptionalText(left), OptionalText(right)) => {
            &&& (left is Some) == (right is Some)
            &&& left is Some ==> left->0@ == right->0@
        }
        (Count(left), Count(right)) => left == right,
        (OptionalCount(left), OptionalCount(right)) => left == right,
        (left, right) => left == right,
    }
}

pub open spec fn activation_fields_match(left: Seq<RecordedValue>, right: Seq<RecordedValue>) -> bool {
    left.len() == right.len()
        && forall |i: int| 0 <= i < left.len() ==> activation_field_equal(#[trigger] left[i], #[trigger] right[i])
}

#[verifier::prophetic]
pub open spec fn activation_comparison_answer<'a, T, Compare: Fn(&'a T, &'a T) -> bool>(
    left: &'a T, right: &'a T, same: Compare,
) -> bool {
    &&& same.requires((left, right))
    &&& same.ensures((left, right), true) || same.ensures((left, right), false)
    &&& !(same.ensures((left, right), true) && same.ensures((left, right), false))
}

#[verifier::prophetic]
pub open spec fn activation_target_matches<'a, Open, SameOpen: Fn(&'a Open, &'a Open) -> bool>(
    left: &ActivationTarget<'a, Open>, right: &ActivationTarget<'a, Open>, same_open: SameOpen,
) -> bool {
    activation_fields_match(left.fields@, right.fields@)
        && same_open.ensures((left.open, right.open), true)
}

#[verifier::prophetic]
pub open spec fn activation_record_answers<'a, Open, Retained, SameOpen, SameAgent>(
    original: &ActivationRecord<'a, Open, Retained>, current: &ActivationRecord<'a, Open, Retained>,
    same_open: SameOpen, same_agent: SameAgent,
) -> bool
where SameOpen: Fn(&'a Open, &'a Open) -> bool + Copy,
    SameAgent: Fn(&'a Retained, &'a Retained) -> bool,
{
    &&& activation_comparison_answer(original.completed.target.open, current.completed.target.open, same_open)
    &&& activation_comparison_answer(original.target.open, current.target.open, same_open)
    &&& activation_comparison_answer(original.agent.retained, current.agent.retained, same_agent)
}

#[verifier::prophetic]
pub open spec fn activation_record_readback_matches<'a, Open, Retained, SameOpen, SameAgent>(
    original: &ActivationRecord<'a, Open, Retained>, current: &ActivationRecord<'a, Open, Retained>,
    verified: bool, same_open: SameOpen, same_agent: SameAgent,
) -> bool
where SameOpen: Fn(&'a Open, &'a Open) -> bool + Copy,
    SameAgent: Fn(&'a Retained, &'a Retained) -> bool,
{
    let before = &original.agent;
    let after = &current.agent;
    let same_records = activation_fields_match(original.completed.fields@, current.completed.fields@)
        && activation_target_matches(&original.completed.target, &current.completed.target, same_open)
        && activation_target_matches(&original.target, &current.target, same_open)
        && activation_fields_match(before.fields@, after.fields@)
        && same_agent.ensures((before.retained, after.retained), true)
        && before.fence == after.fence;
    let exact_journal = before.revision == after.revision && before.seq == after.seq
        && before.updated_at@ == after.updated_at@;
    same_records && (exact_journal || (verified && before.revision <= after.revision && before.seq <= after.seq))
}

pub open spec fn activation_fields_equal_rule(
    left: Seq<RecordedValue>, right: Seq<RecordedValue>, equal: bool,
) -> bool {
    equal == activation_fields_match(left, right)
}

#[verifier::prophetic]
pub open spec fn activation_target_equal<'a, Open, SameOpen: Fn(&'a Open, &'a Open) -> bool>(
    left: &ActivationTarget<'a, Open>, right: &ActivationTarget<'a, Open>, same_open: SameOpen,
    equal: bool,
) -> bool {
    equal == activation_target_matches(left, right, same_open)
}

#[verifier::prophetic]
pub open spec fn activation_record_readback_rule<'a, Open, Retained, SameOpen, SameAgent>(
    original: &ActivationRecord<'a, Open, Retained>, current: &ActivationRecord<'a, Open, Retained>,
    verified: bool, same_open: SameOpen, same_agent: SameAgent, accepted: bool,
) -> bool
where SameOpen: Fn(&'a Open, &'a Open) -> bool + Copy,
    SameAgent: Fn(&'a Retained, &'a Retained) -> bool,
{
    accepted == activation_record_readback_matches(original, current, verified, same_open, same_agent)
}

}
