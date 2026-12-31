verus! {

pub open spec fn workspace_effect_parent_rule(claimed_id: &str, parent_id: &str, claimed_owner: &str, parent_owner: &str, allowed: bool) -> bool {
    allowed <==> (claimed_id@, claimed_owner@) == (parent_id@, parent_owner@)
}

pub open spec fn workspace_effect_kind_rule(status: &str, operation: EffectOperation, kind: Option<(&'static str, &'static str)>) -> bool {
    let creates = status@ == "preparing"@ && operation is Create;
    let removes = status@ == "removing"@ && operation is Remove;
    &&& (kind is Some <==> creates || removes)
    &&& (kind matches Some((record_status, name)) ==> (
        record_status@ == status@
        && (creates ==> name@ == "create_workspace"@)
        && (removes ==> name@ == "remove_workspace"@)
    ))
}

pub open spec fn workspace_effect_generation_rule(observed: Option<u64>, retained: u64, generation: Option<u64>) -> bool {
    &&& (generation is Some <==> retained > 0 && observed == Some(retained))
    &&& (generation matches Some(value) ==> value == retained)
}

pub open spec fn workspace_effect_runtime_rule<H>(
    observed: Option<u64>, retained: u64, boot: Option<&str>, home: Option<H>, runtime: Option<EffectRuntime<'_, H>>,
) -> bool {
    &&& (runtime is Some <==> retained > 0 && observed == Some(retained) && home is Some
        && (boot matches Some(boot) && boot@.len() > 0))
    &&& (runtime matches Some(pinned) ==>
        observed == Some(pinned.generation) && boot == Some(pinned.boot) && home == Some(pinned.home))
}

/// How MongoDB decides the pin gate. `pin` is the stored target.
pub open spec fn pin_accepted<T>(window: EffectPinWindow, pin: Option<T>, target: T, now: int, deadline: int) -> bool {
    pin == Some(target) || match window {
        EffectPinWindow::AlreadyPinned => false,
        EffectPinWindow::AlreadyPinnedOrFirst { clock_operator } =>
            pin is None && (if clock_operator@ == "$lt"@ { now < deadline } else { arbitrary() }),
    }
}

/// Another pin is never replaced. A first pin needs the executing phase before its deadline.
pub open spec fn workspace_effect_window_rule(phase: OpExecPhase, window: EffectPinWindow) -> bool {
    forall |pin: Option<int>, target: int, now: int, deadline: int|
        #[trigger] pin_accepted(window, pin, target, now, deadline) <==> match pin {
            Some(stored) => stored == target,
            None => phase is Executing && now + 1 <= deadline,
        }
}

}
