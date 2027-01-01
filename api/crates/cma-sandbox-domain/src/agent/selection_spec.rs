use crate::retained_operation_recovery::blocking;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn effective_settings_rule(
    saved: Option<SettingsView<'_>>, profile: ProfileDefaults<'_>, settings: SettingsView<'_>,
) -> bool {
    if saved is Some {
        settings == saved->0
    } else {
        &&& settings.model@ == if profile.model is Some { profile.model->0@ } else { Seq::<char>::empty() }
        &&& settings.reasoning_effort == profile.reasoning_effort
        &&& settings.permission_mode == profile.permission_mode
        &&& settings.system_prompt is None
    }
}

pub open spec fn named_model_rule(model: &str, named: Option<&str>) -> bool {
    named == if model.spec_bytes().len() == 0 { None::<&str> } else { Some(model) }
}

pub open spec fn effective_prompt_rule(saved: Option<&str>, profile: &str, prompt: &str) -> bool {
    prompt == if saved is Some { saved->0 } else { profile }
}

pub open spec fn settings_replay_rule(
    kind: AgentOperationKind, state: AgentOperationDelivery, waits: bool,
) -> bool {
    waits <==> kind is UpdateSettings && blocking(state)
}

pub open spec fn context_replay_rule(
    kind: AgentOperationKind, state: AgentOperationDelivery, waits: bool,
) -> bool {
    waits <==> kind is RefreshContext && blocking(state)
}

} // verus!
