verus! {

pub open spec fn lifecycle_reasoning_for(
    legacy: bool, reasoning: Option<&str>,
) -> Option<ThinkingEffort> {
    match reasoning {
        None => Some(if legacy { ThinkingEffort::Medium } else { ThinkingEffort::High }),
        Some(value) => {
            let text = value@;
            if text == "minimal"@ { Some(ThinkingEffort::Minimal) }
            else if text == "low"@ { Some(ThinkingEffort::Low) }
            else if text == "medium"@ { Some(ThinkingEffort::Medium) }
            else if text == "high"@ { Some(ThinkingEffort::High) }
            else if text == "x_high"@ { Some(ThinkingEffort::XHigh) }
            else { None }
        },
    }
}

pub open spec fn lifecycle_permission_for(
    legacy: bool, permission: Option<&str>,
) -> Option<PermissionLevel> {
    match permission {
        None => Some(if legacy { PermissionLevel::Guarded } else { PermissionLevel::Autonomous }),
        Some(value) => {
            if value@ == "guarded"@ { Some(PermissionLevel::Guarded) }
            else if value@ == "autonomous"@ { Some(PermissionLevel::Autonomous) }
            else { None }
        },
    }
}

pub open spec fn lifecycle_profile_modes_rule(
    behavior: SetupBehavior, reasoning: Option<&str>, permission: Option<&str>,
    result: Result<(ThinkingEffort, PermissionLevel), LifecycleProfileModeError<'_>>,
) -> bool {
    let legacy = behavior is Legacy;
    let effort = lifecycle_reasoning_for(legacy, reasoning);
    let mode = lifecycle_permission_for(legacy, permission);
    match result {
        Ok((actual_effort, actual_mode)) => effort == Some(actual_effort) && mode == Some(actual_mode),
        Err(LifecycleProfileModeError::Reasoning(reason)) =>
            effort.is_none() && reasoning == Some(reason),
        Err(LifecycleProfileModeError::Permission(reason)) =>
            effort.is_some() && mode.is_none() && permission == Some(reason),
    }
}

pub open spec fn lifecycle_profile_model_rule(
    behavior: SetupBehavior, model: Option<&str>, result: Option<&str>,
) -> bool {
    &&& (model.is_some() ==> result == model)
    &&& ((model.is_none() && behavior is Legacy) ==> result.is_none())
    &&& ((model.is_none() && !(behavior is Legacy)) ==> result == Some("gpt-6"))
}

}
