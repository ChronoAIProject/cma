verus! {

pub open spec fn global_activation_read_rule(
    origin: HomeAdmissionOrigin, capacity: FreshHomeCapacity, read: bool,
) -> bool {
    read == (origin is Trigger || !(capacity is Unlimited))
}

pub open spec fn global_activation_rule<E>(activation: HomeActivation<E>, path: GlobalActivation<E>) -> bool {
    match activation {
        HomeActivation::Readable(active) => if active { path is Enforce } else { path is Legacy },
        HomeActivation::Unreadable => path is Refuse,
        HomeActivation::Driver(error) => path == GlobalActivation::Driver(error),
    }
}

pub open spec fn global_legacy_limit_rule(deployment: u16, limit: Option<u64>) -> bool {
    limit == if deployment == 0 { None } else { Some(deployment as u64) }
}

pub open spec fn global_admission_policy_rule(
    cause: AdmissionCause, origin: HomeAdmissionOrigin, bound: bool, reservation: GlobalReservationKind,
    settings: &Result<AdmissionCeilings, ()>, plan: GlobalAdmissionPolicy<'_>,
) -> bool {
    let mandatory = cause is Fresh || origin is Lifecycle;
    let uses_operator = mandatory || (bound && origin is Manual) || reservation is Reused;
    match plan {
        GlobalAdmissionPolicy::Operator(ceilings) => uses_operator && *settings == Ok(*ceilings),
        GlobalAdmissionPolicy::Deployment => !mandatory && (!uses_operator || settings is Err),
        GlobalAdmissionPolicy::Refuse => mandatory && settings is Err,
    }
}

pub open spec fn global_pending_read_rule(
    cause: AdmissionCause, origin: HomeAdmissionOrigin, bound: bool, reservation: GlobalReservationKind,
    read: bool,
) -> bool {
    read == (cause is Fresh || origin is Lifecycle || (bound && origin is Manual) || !(reservation is Legacy))
}

pub open spec fn global_admission_path_rule(
    bound: Option<(u32, u32)>, reservation: GlobalReservationKind, path: GlobalAdmissionPath,
) -> bool {
    match path {
        GlobalAdmissionPath::Skip => bound is None && reservation is Legacy,
        GlobalAdmissionPath::CompleteWithoutCount => bound is None && !(reservation is Legacy),
        GlobalAdmissionPath::Count { limit, reserve, fence } => {
            bound == Some((limit, reserve))
                && match fence {
                    GlobalFenceOrder::AfterCount => reservation is Legacy,
                    GlobalFenceOrder::CompleteBeforeCount => reservation is Reserved,
                    GlobalFenceOrder::CompleteAfterCount => reservation is Reused,
                }
        },
    }
}

pub open spec fn global_public_cohort_read_rule(reserve: u32, bound: bool, read: bool) -> bool {
    read == (reserve > 0 && !bound)
}

}
