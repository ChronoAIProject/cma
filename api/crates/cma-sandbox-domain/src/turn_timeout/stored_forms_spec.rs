verus! {

pub open spec fn cause_form_rule(cause: TurnTimeoutCause, form: (u32, &str)) -> bool {
    match cause {
        TurnTimeoutCause::ServiceDeadline => form.0 == 0 && form.1@ == "service_deadline"@,
        TurnTimeoutCause::ApprovalBudget => form.0 == 1 && form.1@ == "approval_budget"@,
        TurnTimeoutCause::ApprovalDenied => form.0 == 2 && form.1@ == "approval_denied"@,
        TurnTimeoutCause::ApprovalExpired => form.0 == 3 && form.1@ == "approval_expired"@,
        TurnTimeoutCause::ApprovalDisconnected => form.0 == 4 && form.1@ == "approval_disconnected"@,
    }
}

pub open spec fn stored_cause_rule(place: u32, cause: Option<TurnTimeoutCause>) -> bool {
    match cause {
        Some(TurnTimeoutCause::ServiceDeadline) => place == 0,
        Some(TurnTimeoutCause::ApprovalBudget) => place == 1,
        Some(TurnTimeoutCause::ApprovalDenied) => place == 2,
        Some(TurnTimeoutCause::ApprovalExpired) => place == 3,
        Some(TurnTimeoutCause::ApprovalDisconnected) => place == 4,
        None => place >= 5,
    }
}

pub open spec fn effect_form_rule(effect: TimeoutEffectState, form: (u32, &str)) -> bool {
    match effect {
        TimeoutEffectState::Unknown => form.0 == 0 && form.1@ == "unknown"@,
        TimeoutEffectState::Dispatched => form.0 == 1 && form.1@ == "dispatched"@,
        TimeoutEffectState::NotSent => form.0 == 2 && form.1@ == "not_sent"@,
    }
}

pub open spec fn stored_effect_rule(place: u32, effect: Option<TimeoutEffectState>) -> bool {
    match effect {
        Some(TimeoutEffectState::Unknown) => place == 0,
        Some(TimeoutEffectState::Dispatched) => place == 1,
        Some(TimeoutEffectState::NotSent) => place == 2,
        None => place >= 3,
    }
}

pub open spec fn resolution_form_rule(resolution: ApprovalResolution, form: (u32, &str)) -> bool {
    match resolution {
        ApprovalResolution::Approved => form.0 == 0 && form.1@ == "approved"@,
        ApprovalResolution::Denied => form.0 == 1 && form.1@ == "denied"@,
        ApprovalResolution::Expired => form.0 == 2 && form.1@ == "expired"@,
        ApprovalResolution::Disconnected => form.0 == 3 && form.1@ == "disconnected"@,
    }
}

pub open spec fn stored_resolution_rule(place: u32, resolution: Option<ApprovalResolution>) -> bool {
    match resolution {
        Some(ApprovalResolution::Approved) => place == 0,
        Some(ApprovalResolution::Denied) => place == 1,
        Some(ApprovalResolution::Expired) => place == 2,
        Some(ApprovalResolution::Disconnected) => place == 3,
        None => place >= 4,
    }
}

pub open spec fn disposition_form_rule(
    disposition: TimeoutDisposition, form: (&str, Option<(i64, TimeoutEffectState)>),
) -> bool {
    match disposition {
        TimeoutDisposition::Dormant => form.0@ == "dormant"@ && form.1 is None,
        TimeoutDisposition::Armed => form.0@ == "armed"@ && form.1 is None,
        TimeoutDisposition::Terminal { committed_at_ms, effect } =>
            form.0@ == "terminal"@ && form.1 == Some((committed_at_ms, effect)),
        TimeoutDisposition::Superseded => form.0@ == "superseded"@ && form.1 is None,
    }
}

pub open spec fn stored_disposition_rule(
    place: u32, terminal: Option<(i64, TimeoutEffectState)>, disposition: Option<TimeoutDisposition>,
) -> bool {
    match disposition {
        Some(TimeoutDisposition::Dormant) => place == 0,
        Some(TimeoutDisposition::Armed) => place == 1,
        Some(TimeoutDisposition::Terminal { committed_at_ms, effect }) =>
            place == 2 && terminal == Some((committed_at_ms, effect)),
        Some(TimeoutDisposition::Superseded) => place == 3,
        None => place > 3 || (place == 2 && terminal is None),
    }
}

} // verus!
