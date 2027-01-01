verus! {

pub open spec fn lifecycle_cancel_admission_rule(
    fenced_availability: Option<bool>, result: LifecycleCancelAdmission,
) -> bool {
    match result {
        LifecycleCancelAdmission::MissingFence => fenced_availability.is_none(),
        LifecycleCancelAdmission::Unavailable => fenced_availability == Some(false),
        LifecycleCancelAdmission::Cancel => fenced_availability == Some(true),
    }
}

pub open spec fn lifecycle_cancel_settlement_rule<E>(
    raw: Result<bool, E>, result: LifecycleCancelSettlement,
) -> bool {
    match result {
        LifecycleCancelSettlement::ReadBack => raw == Ok(true),
        LifecycleCancelSettlement::AllocationStarted => raw == Ok(false),
        LifecycleCancelSettlement::Unavailable => raw is Err,
    }
}

}
