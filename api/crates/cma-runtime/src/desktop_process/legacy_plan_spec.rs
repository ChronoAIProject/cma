verus! {

pub open spec fn desktop_legacy_command_rule(launch: LegacyLaunch) -> bool {
    &&& launch.executable@ == "/usr/local/bin/cma-desktop-session"@
    &&& launch.remove@[0]@ == "CMA_DESKTOP_GENERATION_DIR"@
    &&& launch.remove@[1]@ == "CMA_DESKTOP_TOKEN_FILE"@
    &&& launch.kill_on_drop
}

pub open spec fn desktop_spawn_token_rule(token: &str, binding: (&str, &str)) -> bool {
    &&& binding.0@ == "CMA_DESKTOP_TOKEN"@
    &&& binding.1@ == token@
}

pub open spec fn desktop_spawn_permit_rule<T>(claim: Option<T>, kills_on_drop: bool, launch: Option<(T, bool)>) -> bool {
    &&& (launch is None) <==> claim is None
    &&& launch matches Some((permit, policy)) ==> claim == Some(permit) && policy == kills_on_drop
}

pub open spec fn desktop_observed_invalidation_rule<E>(observed: Option<Result<bool, E>>, status: Option<Result<bool, ()>>) -> bool {
    &&& observed is None ==> status is None
    &&& observed matches Some(Ok(changed)) ==> status == Some(Ok(changed))
    &&& observed matches Some(Err(_)) ==> status == Some(Err(()))
}

pub open spec fn legacy_probe_step_rule(exited: bool, connected: Option<bool>, after_connect: Option<bool>, action: LegacyProbe) -> bool {
    &&& (action is Exited) <==> (exited || (connected == Some(true) && after_connect == Some(true)))
    &&& (action is Connect) <==> (!exited && connected is None)
    &&& (action is Confirm) <==> (!exited && connected == Some(true) && after_connect is None)
    &&& (action is Ready) <==> (!exited && connected == Some(true) && after_connect == Some(false))
    &&& action matches LegacyProbe::Wait(millis) ==> millis == 100
}

pub open spec fn legacy_ready_token_rule<T>(process: Option<T>, fixture: Option<T>, token: Option<T>) -> bool {
    &&& process is Some ==> token == process
    &&& process is None ==> token == fixture
}

pub open spec fn legacy_startup_action_rule(outcome: LegacyStartup, action: LegacyStartupAction) -> bool {
    &&& (action is Publish) <==> outcome is Ready
    &&& (action is ReportExit) <==> outcome is Exited
    &&& (action is ReportTimeout) <==> outcome is Timeout
}

pub open spec fn legacy_release_effects_rule(record_failure: bool, effects: [LegacyReleaseEffect; 2]) -> bool {
    &&& record_failure ==> effects@[0] is Fail && effects@[1] is Release
    &&& !record_failure ==> effects@[0] is Release && effects@[1] is Finish
}

pub open spec fn legacy_end_report_rule(end: LegacyEnd, report: bool) -> bool {
    report <==> end is Exited
}

pub open spec fn desktop_shutdown_effects_rule(effects: [DesktopShutdownEffect; 2]) -> bool {
    &&& effects@[0] is CloseLaunch
    &&& effects@[1] == DesktopShutdownEffect::SetShutdown(true)
}

pub open spec fn legacy_exit_poll_rule(watch_child: bool, observe: Option<u64>) -> bool {
    &&& (observe is None) <==> !watch_child
    &&& observe is Some ==> observe == Some(50u64)
}

pub open spec fn desktop_join_error_rule<T, E>(join: Result<T, E>, error: Option<E>) -> bool {
    &&& (error is None) <==> join is Ok
    &&& error matches Some(original) ==> join == Err(original)
}

pub open spec fn desktop_guardian_unavailable_rule(detail: &str) -> bool {
    detail@ == "desktop supervision requires Linux child custody"@
}

pub open spec fn desktop_invalidation_binding_rule<T, R>(owner: T, receiver: R, bound: (T, Option<R>)) -> bool {
    bound == (owner, Some(receiver))
}

pub open spec fn legacy_initial_rule<C, P>(config: Option<C>, process: Option<P>, initial: LegacyInitial<C, P>) -> bool {
    &&& initial.config == config
    &&& initial.process == process
    &&& !initial.shutdown
}

}
