use cma_sandbox_adapter::deployment_route_policy::*;
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

proof fn override_entry_has_one_answer<F: Fn(&str) -> bool>(
    entry: (&str, &str), already_present: F, one: EnvironmentEntry, other: EnvironmentEntry,
)
    requires
        !(already_present.ensures((entry.0,), true) && already_present.ensures((entry.0,), false)),
        deployment_override_entry_rule(entry, already_present, one),
        deployment_override_entry_rule(entry, already_present, other),
    ensures
        one == other,
{
    let first = choose|present: bool| already_present.ensures((entry.0,), present)
        && environment_entry_rule(present, entry.0.spec_bytes(), entry.1.spec_bytes(), one);
    let second = choose|present: bool| already_present.ensures((entry.0,), present)
        && environment_entry_rule(present, entry.0.spec_bytes(), entry.1.spec_bytes(), other);
    assert(first == second);
}

/// The same ordered environment rows have one first refusal.
proof fn deployment_overrides_has_one_answer<F: Fn(&str) -> bool>(
    entries: &[(&str, &str)], already_present: F, one: Result<(), DeploymentOverrideRefusal>, other: Result<(), DeploymentOverrideRefusal>,
)
    requires
        deployment_override_lookup_defined(entries@, already_present),
        deployment_overrides_rule(entries@, already_present, one),
        deployment_overrides_rule(entries@, already_present, other),
    ensures
        one == other,
{
    let (first_index, first_reason) = match one {
        Ok(()) => (entries@.len() as int, EnvironmentEntry::Allowed),
        Err(DeploymentOverrideRefusal::Reserved(index)) => (index as int, EnvironmentEntry::Reserved),
        Err(DeploymentOverrideRefusal::Invalid(index)) => (index as int, EnvironmentEntry::Invalid),
    };
    let (second_index, second_reason) = match other {
        Ok(()) => (entries@.len() as int, EnvironmentEntry::Allowed),
        Err(DeploymentOverrideRefusal::Reserved(index)) => (index as int, EnvironmentEntry::Reserved),
        Err(DeploymentOverrideRefusal::Invalid(index)) => (index as int, EnvironmentEntry::Invalid),
    };
    match one {
        Ok(()) => {},
        Err(DeploymentOverrideRefusal::Reserved(index) | DeploymentOverrideRefusal::Invalid(index)) => {
            assert(index < entries@.len());
            assert(first_index < entries@.len());
        },
    }
    match other {
        Ok(()) => {},
        Err(DeploymentOverrideRefusal::Reserved(index) | DeploymentOverrideRefusal::Invalid(index)) => {
            assert(index < entries@.len());
            assert(second_index < entries@.len());
        },
    }
    assert forall|i: int| 0 <= i < first_index implies
        #[trigger] deployment_override_entry_rule(entries@[i], already_present, EnvironmentEntry::Allowed) by {};
    assert forall|i: int| 0 <= i < second_index implies
        #[trigger] deployment_override_entry_rule(entries@[i], already_present, EnvironmentEntry::Allowed) by {};
    if first_index < second_index {
        assert(first_index < entries@.len());
        assert(deployment_override_entry_rule(entries@[first_index], already_present, first_reason));
        override_entry_has_one_answer(entries@[first_index], already_present, first_reason, EnvironmentEntry::Allowed);
        assert(first_reason != EnvironmentEntry::Allowed);
        assert(false);
    } else if second_index < first_index {
        assert(second_index < entries@.len());
        assert(deployment_override_entry_rule(entries@[second_index], already_present, second_reason));
        override_entry_has_one_answer(entries@[second_index], already_present, second_reason, EnvironmentEntry::Allowed);
        assert(second_reason != EnvironmentEntry::Allowed);
        assert(false);
    } else if first_index < entries@.len() {
        assert(deployment_override_entry_rule(entries@[first_index], already_present, first_reason));
        assert(deployment_override_entry_rule(entries@[first_index], already_present, second_reason));
        override_entry_has_one_answer(entries@[first_index], already_present, first_reason, second_reason);
        assert(first_reason == second_reason);
        assert(one == other) by {
            match (one, other) {
                (Err(DeploymentOverrideRefusal::Reserved(left)), Err(DeploymentOverrideRefusal::Reserved(right)))
                | (Err(DeploymentOverrideRefusal::Invalid(left)), Err(DeploymentOverrideRefusal::Invalid(right))) => {
                    assert(left == right);
                },
                _ => assert(false),
            }
        }
    } else {
        assert(first_index >= entries@.len());
        assert(second_index >= entries@.len());
        assert(one is Ok) by {
            if let Err(DeploymentOverrideRefusal::Reserved(index) | DeploymentOverrideRefusal::Invalid(index)) = one {
                assert(index as int == first_index);
                assert(index < entries@.len());
            }
        }
        assert(other is Ok) by {
            if let Err(DeploymentOverrideRefusal::Reserved(index) | DeploymentOverrideRefusal::Invalid(index)) = other {
                assert(index as int == second_index);
                assert(index < entries@.len());
            }
        }
        assert(one->Ok_0 == other->Ok_0);
        assert(one == other);
    }
}
}
