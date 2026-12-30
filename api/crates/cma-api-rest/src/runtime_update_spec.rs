verus! {

pub open spec fn runtime_update_rule(facts: RuntimeUpdateFacts, result: UpdateDecision) -> bool {
    let newer = facts.current_version.is_some()
        && facts.current_version.unwrap()@ != facts.latest_version@;
    let report = !facts.followup && !facts.pending;
    let in_flight = !facts.followup && facts.pending && !facts.failed;
    &&& (result.can_update <==> facts.service_allows_update && !facts.followup)
    &&& (result.update_available <==> newer && facts.confirmed && facts.qualified && facts.same_home)
    &&& ((result.state is Failed) <==> !facts.followup && facts.pending && facts.failed)
    &&& ((result.state is Updating) <==> in_flight && facts.started && !facts.reviving)
    &&& ((result.state is Queued) <==> facts.followup || (in_flight && (!facts.started || facts.reviving)))
    &&& ((result.state is Available) <==> report && result.update_available)
    &&& ((result.state is UpToDate) <==> report && !result.update_available)
}


pub open spec fn update_notice_rule(facts: UpdateNotice, result: Option<&str>) -> bool {
    let ordinary = !facts.followup && !facts.user_selected && !facts.unknown_origin;
    let retained = ordinary && (facts.same_home || facts.can_update);
    let permitted = retained && !facts.requires_grant;
    let idle = permitted && !facts.pending;
    let verified = idle && facts.confirmed && !facts.machine_blocked;
    &&& (facts.followup ==> result == Some("Resuming the retained runtime on its original image before updating."))
    &&& (!facts.followup && facts.user_selected ==> result == Some("Managed runtime updates require a managed Sandbox image."))
    &&& (!facts.followup && !facts.user_selected && facts.unknown_origin ==> result == Some("The original source of this Sandbox image is unknown. Managed runtime updates require a confirmed origin. If you used the platform's default image, contact the deployment operator to check this Sandbox's image origin and update eligibility."))
    &&& (ordinary && !retained ==> result == Some("Runtime updates require a retained managed home and its original runtime identity."))
    &&& (retained && facts.requires_grant ==> result == Some("Runtime updates for this retained startup policy require a deployment operator grant."))
    &&& (permitted && facts.pending && facts.failed ==> result.is_none())
    &&& (permitted && facts.pending && !facts.failed && facts.reviving ==> result == Some("Resuming the retained runtime on its original image before updating."))
    &&& (permitted && facts.pending && !facts.failed && !facts.reviving && facts.queued ==> result == Some("Waiting for all active turns and queued messages to finish."))
    &&& (permitted && facts.pending && !facts.failed && !facts.reviving && !facts.queued ==> result == Some("Updating runtime software while keeping the same home and conversations."))
    &&& (idle && !facts.confirmed ==> result == Some("The current Desktop runtime could not be confirmed."))
    &&& (idle && facts.confirmed && facts.machine_blocked ==> result == Some("Managed Machine runtime updates are disabled for this Sandbox."))
    &&& (verified && !facts.qualified && facts.machine ==> result == Some("A verified Machine runtime release is unavailable."))
    &&& (verified && !facts.qualified && !facts.machine ==> result == Some("The latest Agent runtime has not been verified for Desktop."))
    &&& (verified && facts.qualified && facts.can_update ==> result.is_none())
    &&& (verified && facts.qualified && !facts.can_update ==> result == facts.status_reason)
}

pub open spec fn retry_guidance_rule(can_update: bool, same_home: bool, working: bool, result: &str) -> bool {
    &&& (can_update ==> result == "Retry the runtime update after reviewing the target image.")
    &&& (!can_update && !same_home ==> result == "Retry requires a confirmed retained managed home. Contact the deployment operator for recovery help.")
    &&& (!can_update && same_home && working ==> result == "Retry is currently unavailable. Check the Sandbox status again after the current work finishes.")
    &&& (!can_update && same_home && !working ==> result == "Retry is unavailable. Contact the deployment operator for help recovering your retained home.")
}

}
