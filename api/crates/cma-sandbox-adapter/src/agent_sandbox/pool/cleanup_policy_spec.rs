verus! {

pub open spec fn cleanup_unique_members_rule(members: usize, unique: usize, result: bool) -> bool {
    result <==> members == unique
}

pub open spec fn cleanup_name_rule(observed: &str, expected: &str, result: bool) -> bool {
    result <==> observed@ == expected@
}

pub open spec fn cleanup_names_exclude_prefix(names: Seq<&str>, expected: &str, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> (#[trigger] names[i])@ != expected@
}

pub open spec fn cleanup_first_named_member_rule(
    names: Seq<&str>, expected: &str, result: Option<usize>,
) -> bool {
    match result {
        Some(index) => index < names.len() && names[index as int]@ == expected@
            && cleanup_names_exclude_prefix(names, expected, index as int),
        None => cleanup_names_exclude_prefix(names, expected, names.len() as int),
    }
}

pub open spec fn cleanup_parent_effects_rule<Guard>(
    cause: CleanupCause<Guard>, result: CleanupParentEffects<Guard>,
) -> bool {
    match (cause, result) {
        (CleanupCause::PermanentRelease, CleanupParentEffects::StopPods) => true,
        (CleanupCause::Reclamation, CleanupParentEffects::Delete(None)) => true,
        (CleanupCause::CreateRollback(original), CleanupParentEffects::Delete(Some(guard))) => original == guard,
        _ => false,
    }
}

pub open spec fn cleanup_replan_rule(stage: CleanupPlanStage, unchanged: bool, result: Option<&str>) -> bool {
    match result {
        None => unchanged,
        Some(reason) => !unchanged && match stage {
            CleanupPlanStage::BeforeDelete => reason@ == "native cleanup identities must be persisted first"@,
            CleanupPlanStage::AfterDelete => reason@ == "native cleanup discovered another member"@,
        },
    }
}

pub open spec fn cleanup_parent_pending_rule(observed: CleanupParentObservation, result: Option<&str>) -> bool {
    match observed {
        CleanupParentObservation::Claim(present) => if present {
            match result { Some(reason) => reason@ == "native claim deletion remains pending"@, None => false }
        } else { result is None },
        CleanupParentObservation::Members(remaining) => if remaining == 0 {
            result is None
        } else {
            match result { Some(reason) => reason@ == "native member deletion remains pending"@, None => false }
        },
    }
}

pub open spec fn cleanup_plan_bound_rule(recorded: bool, members: usize, result: bool) -> bool {
    result == ((members == 0 || recorded) && members <= 16)
}

pub open spec fn cleanup_recorded_uid_rule(observed: Option<&str>, recorded: Option<&str>, result: bool) -> bool {
    result == match (observed, recorded) {
        (Some(observed), Some(recorded)) => observed@ == recorded@,
        _ => false,
    }
}

pub open spec fn cleanup_claim_capture_rule(
    recorded: Option<(&str, Option<&str>)>, observed: (&str, Option<&str>), result: ClaimCapture,
) -> bool {
    let valid_existing = match recorded {
        Some((uid, member)) => uid@ == observed.0@ && match member {
            Some(name) => match observed.1 { Some(actual) => actual@ == name@, None => false },
            None => true,
        },
        None => true,
    };
    result == if !valid_existing {
        ClaimCapture::Refuse
    } else if recorded.is_none() || (match recorded {
        Some((_, None)) => observed.1.is_some(),
        _ => false,
    }) {
        ClaimCapture::Replace
    } else {
        ClaimCapture::Keep
    }
}

pub open spec fn cleanup_member_capture_rule(
    recorded: (&str, Option<&str>), observed: (&str, Option<&str>), result: MemberCapture,
) -> bool {
    result == if recorded.0@ != observed.0@ || (match (recorded.1, observed.1) {
        (Some(recorded), Some(observed)) => recorded@ != observed@,
        _ => false,
    }) {
        MemberCapture::Refuse
    } else if recorded.1.is_none() {
        MemberCapture::Capture
    } else {
        MemberCapture::Keep
    }
}

pub open spec fn cleanup_volume_replaced_rule(recorded: Option<&str>, observed: &str, result: bool) -> bool {
    result == match recorded {
        Some(value) => value@ != observed@,
        None => false,
    }
}

pub open spec fn cleanup_volume_route_rule(native: bool, owner_count: usize, result: VolumeRoute) -> bool {
    result == if native {
        VolumeRoute::Native
    } else if owner_count == 0 {
        VolumeRoute::Retained
    } else {
        VolumeRoute::Owned
    }
}

pub open spec fn cleanup_retained_identity_rule(
    observed: (&str, &str, Option<&str>), expected: (&str, &str, &str), result: bool,
) -> bool {
    result == (observed.0@ == expected.0@ && observed.1@ == expected.1@ && match observed.2 {
        Some(value) => value@ == expected.2@,
        None => false,
    })
}

}
