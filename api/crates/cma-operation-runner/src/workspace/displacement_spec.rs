verus! {

pub open spec fn workspace_stop_source_rule(
    locked_revision: u64, has_recorded_stop: bool, observation: Option<WorkspaceObservedParent>,
    source: WorkspaceStopSource,
) -> bool {
    let locked_observation = match observation {
        None => true,
        Some(parent) => (parent.revision, parent.same_runtime, parent.same_home, parent.same_status)
            == (locked_revision, true, true, true),
    };
    &&& (source is Recorded <==> locked_observation && has_recorded_stop)
    &&& (source is Observed <==> locked_observation && !has_recorded_stop && observation is Some)
}

pub open spec fn same_workspace_runtime_rule(
    expected: WorkspaceRuntimePin<'_>, observed: WorkspaceRuntimePin<'_>, result: bool,
) -> bool {
    result <==> (expected.sandbox_id@, expected.runtime_id@, expected.generation,
        expected.boot_id@, expected.home_identity@)
        == (observed.sandbox_id@, observed.runtime_id@, observed.generation,
            observed.boot_id@, observed.home_identity@)
}

pub open spec fn contains_pin(
    pinned: WorkspaceRuntimePin<'_>, observed: Option<WorkspaceRuntimePin<'_>>,
) -> bool {
    match observed {
        Some(runtime) => same_workspace_runtime_rule(pinned, runtime, true),
        None => false,
    }
}

pub open spec fn workspace_displacement_rule(
    pinned: Option<WorkspaceRuntimePin<'_>>,
    current: Option<WorkspaceRuntimePin<'_>>,
    stopped: Option<WorkspaceRuntimePin<'_>>,
    result: WorkspaceDisplacement,
) -> bool {
    match pinned {
        None => result is Continue,
        Some(pin) => {
            if contains_pin(pin, current) {
                result is Continue
            } else if contains_pin(pin, stopped) {
                result is SettleInterrupted
            } else {
                result is WaitForStop
            }
        }
    }
}

pub open spec fn workspace_resume_stop_rule(
    forward: bool, resume: bool, runtime_loss: bool, evidence: bool, pinned: Option<bool>, result: WorkspaceResumeStop,
) -> bool {
    if forward && resume && runtime_loss && !evidence {
        match pinned {
            None => result is ObservePins,
            Some(true) => result is WaitForStop,
            Some(false) => result is Admit,
        }
    } else {
        result is Admit
    }
}

pub open spec fn interruption_readback_rule(receipt: bool, aggregate: bool, confirmed: bool) -> bool {
    if receipt && aggregate { confirmed } else { !confirmed }
}

pub open spec fn workspace_stop_claim_rule(
    expected: Option<WorkspaceStopClaim<'_>>, observed: WorkspaceStopClaim<'_>,
    exact_target: bool, accepted: bool,
) -> bool {
    accepted <==> match expected {
        Some(expected) => exact_target
            && (expected.workspace@, expected.owner@, expected.originating_fence)
                == (observed.workspace@, observed.owner@, observed.originating_fence),
        None => false,
    }
}

pub open spec fn workspace_recorded_pause_rule(
    expected: Option<WorkspaceStopClaim<'_>>, recorded: WorkspaceStopClaim<'_>,
    exact_target: bool, pinned: WorkspaceRuntimePin<'_>, outer: WorkspaceRuntimePin<'_>,
    physical: Option<WorkspaceRuntimePin<'_>>, accepted: bool,
) -> bool {
    accepted <==> workspace_stop_claim_rule(expected, recorded, exact_target, true)
        && same_workspace_runtime_rule(pinned, outer, true)
        && contains_pin(pinned, physical)
}

pub open spec fn workspace_pause_stop_rule(
    pinned: WorkspaceRuntimePin<'_>, paused: WorkspaceRuntimePin<'_>, accepted: bool,
) -> bool {
    same_workspace_runtime_rule(pinned, paused, accepted)
}

pub open spec fn workspace_capture_rule(
    operation: &str, pin: WorkspaceRuntimePin<'_>, expected_member: &str,
    capture: WorkspaceCapturedPod<'_>, accepted: bool,
) -> bool {
    accepted <==> {
        &&& same_workspace_runtime_rule(pin, capture.runtime, true)
        &&& (capture.operation@, capture.member_uid@) == (operation@, expected_member@)
        &&& capture.member_uid@.len() > 0 && capture.pod_uid@.len() > 0
        &&& capture.request_digest@.len() > 0
    }
}

pub open spec fn native_workspace_pin_rule(
    target: Option<bool>, stored: Option<bool>, fresh: Option<bool>, result: NativeWorkspacePin,
) -> bool {
    &&& (result is SaveCapture <==> target != Some(false) && stored is None && fresh == Some(true))
    &&& (result is ReuseCapture <==> target == Some(true) && stored == Some(true) && fresh != Some(false))
    &&& (result is WaitForCapture <==> stored is None && fresh is None)
}

pub open spec fn workspace_runtime_loss_predecessor_rule(
    stopped: WorkspacePredecessorIdentity<'_>, captured: WorkspacePredecessorIdentity<'_>,
    retained_member: &str, stopped_version: &str, permit_version: &str, accepted: bool,
) -> bool {
    accepted <==> {
        &&& stopped.member_uid@.len() > 0
        &&& stopped.member_uid@ == retained_member@
        &&& (stopped.member_uid@, stopped.generation, stopped.home_identity@, stopped.request_sha256@)
            == (captured.member_uid@, captured.generation, captured.home_identity@, captured.request_sha256@)
        &&& stopped.request_sha256@.len() > 0
        &&& permit_version@.len() > 0
        &&& stopped_version@ == permit_version@
    }
}

pub open spec fn workspace_replacement_stop_rule(
    pinned: WorkspaceRuntimePin<'_>, current: WorkspaceRuntimePin<'_>, member_uid: &str,
    predecessor: (&str, &str), observed: WorkspaceReplacementObservation<'_>, accepted: bool,
) -> bool {
    accepted <==> {
        &&& (pinned.sandbox_id@, pinned.runtime_id@, pinned.home_identity@)
            == (current.sandbox_id@, current.runtime_id@, current.home_identity@)
        &&& 0 < pinned.generation < current.generation
        &&& pinned.boot_id@.len() > 0 && current.boot_id@.len() > 0
        &&& pinned.boot_id@ != current.boot_id@
        &&& member_uid@.len() > 0 && (predecessor.0@, observed.member_uid@) == (member_uid@, member_uid@)
        &&& predecessor.1@.len() > 0 && predecessor.1@ != observed.pod_uid@
        &&& observed.provider_version@.len() > 0 && observed.pod_uid@.len() > 0
        &&& (observed.generation, observed.boot_id@, observed.home_identity@)
            == (current.generation, current.boot_id@, current.home_identity@)
    }
}

pub open spec fn pinned_stop_covered(stop: WorkspacePinnedStop) -> bool {
    stop.recorded_pause || stop.recorded_runtime_loss
}

pub open spec fn workspace_pinned_stops_rule(pins: &[WorkspacePinnedStop], covered: bool) -> bool {
    covered <==> forall|i: int| 0 <= i < pins@.len() ==> #[trigger] pinned_stop_covered(pins@[i])
}

pub open spec fn predecessor_capture_step(
    pins: Seq<WorkspacePinnedCapture<'_>>, index: usize, previous: WorkspacePredecessorCapture,
) -> WorkspacePredecessorCapture {
    use WorkspacePredecessorCapture::{Absent, Conflict, Unconfirmed, Use};
    let pin = pins[index as int];
    match (previous, pin.recorded_pause, pin.capture) {
        (Absent | Use(_), false, None) => Unconfirmed(index),
        (Absent, false, Some(_)) => Use(index),
        (Use(first), false, Some((member, pod, digest))) => match pins[first as int].capture {
            Some((original_member, original_pod, original_digest))
                if (original_member@, original_pod@, original_digest@) == (member@, pod@, digest@) => Use(first),
            _ => Conflict,
        },
        _ => previous,
    }
}

pub open spec fn predecessor_capture_prefix(
    pins: Seq<WorkspacePinnedCapture<'_>>, end: nat,
) -> WorkspacePredecessorCapture
    decreases end,
{
    if end == 0 {
        WorkspacePredecessorCapture::Absent
    } else {
        predecessor_capture_step(
            pins, (end - 1) as usize, predecessor_capture_prefix(pins, (end - 1) as nat),
        )
    }
}

pub open spec fn workspace_pinned_capture_rule(
    pins: &[WorkspacePinnedCapture<'_>], result: WorkspacePredecessorCapture,
) -> bool {
    result == predecessor_capture_prefix(pins@, pins@.len())
}

pub open spec fn workspace_transition_path_rule(
    replay: bool, resume: bool, stopped: Option<(&str, &str)>, proposal: Option<(&str, &str)>,
    runtime_loss: bool, observed_stop: Option<bool>, path: WorkspaceTransitionPath,
) -> bool {
    if replay {
        path is Replay
    } else if resume && stopped is None {
        path is ReadStopped
    } else {
        match (stopped, proposal) {
            (_, None) => path is Prepare,
            (Some((uid, version)), Some((proposed_uid, proposed_version))) => {
                if (uid@, version@) != (proposed_uid@, proposed_version@) {
                    path is Refuse
                } else if resume && runtime_loss {
                    &&& (path is ObserveStop <==> observed_stop is None)
                    &&& (path is Reserve <==> observed_stop == Some(false))
                    &&& (path is ReserveWithStop <==> observed_stop == Some(true))
                } else {
                    path is Reserve
                }
            },
            (None, Some(_)) => path is Reserve,
        }
    }
}

pub open spec fn workspace_displacement_claim_rule(
    expected: WorkspaceDisplacementClaim<'_>, observed: Option<WorkspaceDisplacementClaim<'_>>,
    channel_cleanup: bool, owned_cleanup: bool, accepted: bool,
) -> bool {
    accepted <==> match observed {
        Some(actual) => {
            &&& !channel_cleanup && !owned_cleanup
            &&& workspace_stop_claim_rule(Some(expected.stored_claim), actual.stored_claim, true, true)
            &&& (actual.owner_member@, actual.ordinary_holder@, actual.ordinary_fence, actual.operation@, actual.phase@)
                == (expected.owner_member@, expected.ordinary_holder@, expected.ordinary_fence, expected.operation@, expected.phase@)
            &&& (actual.fence, actual.deadline, actual.revision) == (expected.fence, expected.deadline, expected.revision)
        },
        None => false,
    }
}

pub open spec fn workspace_runtime_loss_source_rule(
    runtime_loss_revive: bool, source: WorkspaceRuntimeLossSource<'_>,
    stopped: WorkspacePredecessorIdentity<'_>, captured: WorkspacePredecessorIdentity<'_>,
    member: &str, stopped_version: &str, permit_version: &str, accepted: bool,
) -> bool {
    accepted <==> {
        &&& runtime_loss_revive && source.boot_id@.len() > 0
        &&& source.binding_generation == Some(stopped.generation)
        &&& (source.binding_image@, source.home_identity@, source.permit_member@)
            == (source.stopped_image@, stopped.home_identity@, stopped.member_uid@)
        &&& workspace_runtime_loss_predecessor_rule(stopped, captured, member, stopped_version, permit_version, true)
    }
}

pub open spec fn workspace_interruption_write_rule(
    aggregate_matches: bool, disposition: Option<WorkspaceDisplacement>, action: WorkspaceInterruptionWrite,
) -> bool {
    &&& (action is CheckStop <==> aggregate_matches && disposition is None)
    &&& (action is Publish <==> aggregate_matches && disposition == Some(WorkspaceDisplacement::SettleInterrupted))
}

pub open spec fn workspace_pin_candidate_rule(
    candidate: WorkspacePinCandidate<'_>, pinned: WorkspaceRuntimePin<'_>, owner: &str, selected: bool,
) -> bool {
    selected <==> {
        &&& (candidate.sandbox@, candidate.record_sandbox@) == (pinned.sandbox_id@, pinned.sandbox_id@)
        &&& (candidate.owner@, candidate.record_owner@) == (owner@, owner@)
        &&& (candidate.status@, candidate.kind@) == ("preparing"@, "create_workspace"@)
        &&& candidate.operation@ == candidate.target_operation@
        &&& candidate.has_originating_fence
        &&& same_workspace_runtime_rule(pinned, candidate.runtime, true)
    }
}

pub open spec fn workspace_historical_pause_rule(
    pinned: WorkspaceRuntimePin<'_>, paused: WorkspaceRuntimePin<'_>,
    successor_home: &str, pause_matches_lease: bool, pause_precedes_revive: bool, accepted: bool,
) -> bool {
    accepted <==> {
        &&& pause_matches_lease && pause_precedes_revive
        &&& successor_home@ == pinned.home_identity@
        &&& same_workspace_runtime_rule(pinned, paused, true)
    }
}

pub open spec fn workspace_recorded_runtime_loss_rule(
    claim: Option<WorkspaceStopClaim<'_>>, recorded: WorkspaceStopClaim<'_>,
    exact_target: bool, exact_stop: bool, expected: WorkspaceCapturedPod<'_>,
    actual: Option<WorkspaceCapturedPod<'_>>, accepted: bool,
) -> bool {
    accepted <==> {
        &&& workspace_stop_claim_rule(claim, recorded, exact_target, true)
        &&& exact_stop
        &&& match actual {
            Some(actual) => {
                &&& same_workspace_runtime_rule(expected.runtime, actual.runtime, true)
                &&& (expected.operation@, expected.member_uid@, expected.pod_uid@, expected.request_digest@)
                    == (actual.operation@, actual.member_uid@, actual.pod_uid@, actual.request_digest@)
            },
            None => false,
        }
    }
}


pub open spec fn active_successor(parent: WorkspaceSuccessor<'_>) -> bool {
    parent.status is Active && (parent.binding matches Some(binding) && binding.boot_id is Some)
}

pub open spec fn workspace_replacement_match_rule(
    pinned: WorkspaceRuntimePin<'_>, parent: WorkspaceSuccessor<'_>,
    predecessor: (&str, &str), observed: WorkspaceReplacementObservation<'_>,
    result: WorkspaceReplacementMatch,
) -> bool {
    let eligible = active_successor(parent) && parent.native_member is Some
        && (parent.binding matches Some(binding) && binding.generation is Some);
    &&& (result is ReadIdentity <==> eligible && parent.home_identity is None)
    &&& (result is Matched <==> eligible && (parent.binding matches Some(binding)
        && parent.home_identity matches Some(home)
        && workspace_replacement_stop_rule(
            pinned,
            WorkspaceRuntimePin {
                sandbox_id: parent.sandbox_id, runtime_id: binding.runtime_id,
                generation: binding.generation->Some_0, boot_id: binding.boot_id->Some_0,
                home_identity: home,
            },
            parent.native_member->Some_0, predecessor, observed, true,
        )))
}

pub open spec fn workspace_replacement_probe_rule<'a>(
    policy: bool, parent: WorkspaceSuccessor<'a>,
    target: Option<(WorkspaceRuntimePin<'_>, bool)>, action: WorkspaceReplacementProbe<'a>,
) -> bool {
    let eligible = policy && active_successor(parent);
    let available = eligible && parent.native_member is Some
        && (target matches Some((_, captured)) && captured);
    &&& (action is ReadTarget <==> eligible && target is None)
    &&& (action is ReadIdentity <==> available && parent.home_identity is None)
    &&& (action is Query <==> available && (target matches Some((pin, _))
        && parent.binding matches Some(binding)
        && parent.home_identity matches Some(home)
        && binding.generation matches Some(generation)
        && generation > pin.generation && binding.runtime_id@ == pin.runtime_id@
        && home@ == pin.home_identity@ && binding.boot_id->Some_0@ != pin.boot_id@))
    &&& (action matches WorkspaceReplacementProbe::Query(boot) ==> parent.binding->Some_0.boot_id == Some(boot))
}


pub open spec fn workspace_replay_step_rule(
    paused: bool, replay: bool, decoded: Option<bool>, step: WorkspaceReplayStep,
) -> bool {
    &&& (step is CoveredByPause <==> paused)
    &&& (step is Decode <==> !paused && replay && decoded is None)
    &&& (step is CheckLoss <==> !paused && replay && (decoded matches Some(accepted) && accepted))
    &&& (step is Missing <==> !paused && (!replay || (decoded matches Some(accepted) && !accepted)))
}

pub open spec fn workspace_observation_rule(
    workspace: (&str, &str), parent: (&str, &str),
    status: cma_sandbox_domain::status::SandboxStatus,
    target: Option<Option<&str>>, operation: &str, action: WorkspaceObservation,
) -> bool {
    let same = (workspace.0@, workspace.1@) == (parent.0@, parent.1@);
    let retiring = status is Retiring || status is Retired;
    let wrong = target matches Some(Some(saved)) && saved@ != operation@;
    &&& (action is Conflict <==> !same || (same && !retiring && wrong))
    &&& (action is Continue <==> same && (retiring || target is None))
    &&& (action is Decode <==> same && !retiring && target == Some(None))
    &&& (action is CheckStop <==> same && !retiring
        && (target matches Some(Some(saved)) && saved@ == operation@))
}

pub open spec fn workspace_stop_action_rule<T>(
    observed: WorkspaceStopObservation<T>, action: WorkspaceStopAction<T>,
) -> bool {
    &&& (action is ReadHistorical <==> observed == WorkspaceStopObservation::Current(None))
    &&& (action is ObserveReplacement <==> observed == WorkspaceStopObservation::Historical(None))
    &&& (action is Wait <==> (observed == WorkspaceStopObservation::Current(Some(None))
        || observed == WorkspaceStopObservation::Replacement(None)))
    &&& (action matches WorkspaceStopAction::Publish(stop) ==>
        observed == WorkspaceStopObservation::Current(Some(Some(stop)))
        || observed == WorkspaceStopObservation::Historical(Some(stop))
        || observed == WorkspaceStopObservation::Replacement(Some(stop)))
}

pub open spec fn exact_workspace_pod(
    captured: WorkspaceCapturedPod<'_>, stored: Option<WorkspaceCapturedPod<'_>>,
) -> bool {
    stored matches Some(stored)
        && same_workspace_runtime_rule(captured.runtime, stored.runtime, true)
        && (captured.operation@, captured.member_uid@, captured.pod_uid@, captured.request_digest@)
            == (stored.operation@, stored.member_uid@, stored.pod_uid@, stored.request_digest@)
}

pub open spec fn qualifies_workspace_loss(
    captured: WorkspaceCapturedPod<'_>, stored: Option<WorkspaceCapturedPod<'_>>,
    operation: &str, fence: u64, member: Option<&str>,
    predecessor: WorkspacePredecessorIdentity<'_>, stopped_version: &str, permit_version: &str,
) -> bool {
    &&& exact_workspace_pod(captured, stored)
    &&& operation@.len() > 0 && fence > 0
    &&& (member matches Some(uid) && workspace_runtime_loss_predecessor_rule(
        predecessor,
        WorkspacePredecessorIdentity {
            member_uid: captured.member_uid, generation: captured.runtime.generation,
            home_identity: captured.runtime.home_identity, request_sha256: captured.request_digest,
        },
        uid, stopped_version, permit_version, true,
    ))
}

pub open spec fn workspace_physical_action_rule(
    pinned: WorkspaceRuntimePin<'_>, evidence: WorkspacePhysicalEvidence<'_>,
    action: WorkspacePhysicalAction,
) -> bool {
    match evidence {
        WorkspacePhysicalEvidence::Pause(observed) => {
            &&& (action is Accept <==> contains_pin(pinned, observed))
            &&& (action is Conflict <==> !contains_pin(pinned, observed))
        }
        WorkspacePhysicalEvidence::Replacement { captured, stored, verified } => {
            let exact = exact_workspace_pod(captured, stored);
            &&& (action is CheckReplacement <==> exact && verified is None)
            &&& (action is Accept <==> exact && (verified matches Some(accepted) && accepted))
            &&& (action is Conflict <==> !exact || (verified matches Some(accepted) && !accepted))
        }
        WorkspacePhysicalEvidence::Loss {
            captured, stored, revive_operation, originating_fence, member,
            predecessor, stopped_version, permit_version, permit,
        } => {
            let exact = qualifies_workspace_loss(
                captured, stored, revive_operation, originating_fence, member,
                predecessor, stopped_version, permit_version,
            );
            &&& (action is CheckPermit <==> exact && permit is None)
            &&& (action is Accept <==> exact && (permit matches Some(accepted) && accepted))
            &&& (action is Conflict <==> !exact || (permit matches Some(accepted) && !accepted))
        }
    }
}


pub open spec fn workspace_reconcile_rule(
    pinned: bool, observed: Option<WorkspaceDisplacement>, action: WorkspaceReconcile,
) -> bool {
    &&& (action is Continue <==> (!pinned || observed == Some(WorkspaceDisplacement::Continue)))
    &&& (action is ReadParent <==> pinned && observed is None)
    &&& (action is PublishStored <==> pinned && observed == Some(WorkspaceDisplacement::SettleInterrupted))
    &&& (action is ReadPause <==> pinned && observed == Some(WorkspaceDisplacement::WaitForStop))
}

pub open spec fn workspace_needs_loss_rule(stops: &[WorkspacePinnedStop], required: bool) -> bool {
    required <==> exists|i: int| 0 <= i < stops@.len() && !#[trigger] pinned_stop_covered(stops@[i])
}
}
