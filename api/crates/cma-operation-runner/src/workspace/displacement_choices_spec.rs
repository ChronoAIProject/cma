verus! {

pub open spec fn workspace_pod_for_effect_rule(
    operation: &str,
    recorded_operation: &str,
    parent_id: &str,
    saved_runtime_id: &str,
    saved_generation: u64,
    saved_boot_id: &str,
    saved_home_identity: &str,
    retained_member: Option<&str>,
    pod: ObservedPod<'_>,
    result: bool,
) -> bool {
    let member = match retained_member {
        Some(uid) => uid,
        None => "",
    };
    super::displacement::workspace_capture_rule(
        operation,
        WorkspaceRuntimePin {
            sandbox_id: parent_id,
            runtime_id: saved_runtime_id,
            generation: saved_generation,
            boot_id: saved_boot_id,
            home_identity: saved_home_identity,
        },
        member,
        super::displacement::WorkspaceCapturedPod {
            operation: recorded_operation,
            runtime: WorkspaceRuntimePin {
                sandbox_id: pod.sandbox_id,
                runtime_id: pod.runtime_id,
                generation: pod.generation,
                boot_id: pod.boot_id,
                home_identity: pod.home_identity,
            },
            member_uid: pod.member_uid,
            pod_uid: pod.pod_uid,
            request_digest: pod.request_digest,
        },
        result,
    )
}

pub open spec fn stopped_predecessor_matches_rule(
    stopped_member: &str,
    stopped_generation: u64,
    stopped_home: &str,
    stopped_request: &str,
    captured_member: &str,
    captured_generation: u64,
    captured_home: &str,
    captured_request: &str,
    retained_member: &str,
    stopped_version: &str,
    permit_version: &str,
    result: bool,
) -> bool {
    super::displacement::workspace_runtime_loss_predecessor_rule(
        super::displacement::WorkspacePredecessorIdentity {
            member_uid: stopped_member,
            generation: stopped_generation,
            home_identity: stopped_home,
            request_sha256: stopped_request,
        },
        super::displacement::WorkspacePredecessorIdentity {
            member_uid: captured_member,
            generation: captured_generation,
            home_identity: captured_home,
            request_sha256: captured_request,
        },
        retained_member,
        stopped_version,
        permit_version,
        result,
    )
}

pub open spec fn pause_runtime_projection_rule(
    binding_runtime_id: &str,
    proof_sandbox_id: &str,
    proof_generation: u64,
    proof_boot_id: &str,
    proof_home_identity: &str,
    result: PauseRuntimeProjection<'_>,
) -> bool {
    &&& result.sandbox_id@ == proof_sandbox_id@
    &&& result.runtime_id@ == binding_runtime_id@
    &&& result.generation == proof_generation
    &&& result.boot_id@ == proof_boot_id@
    &&& result.home_identity@ == proof_home_identity@
}

pub open spec fn pinned_clause_at(clauses: [PinnedClause; 14], index: int, clause: PinnedClause) -> bool {
    0 <= index < 14 && clauses@[index] == clause
}

pub open spec fn pinned_initialization_selector_rule(
    owner: &str,
    predecessor: WorkspaceRuntimePin<'_>,
    result: PinnedInitialization<'_>,
) -> bool {
    &&& (result is GenerationExceedsBsonRange <==> predecessor.generation as int > i64::MAX as int)
    &&& (result matches PinnedInitialization::Selector(selector) ==> {
        &&& predecessor.generation as int <= i64::MAX as int
        &&& selector.generation as int == predecessor.generation as int
        &&& selector.sandbox_id@ == predecessor.sandbox_id@
        &&& selector.owner@ == owner@
        &&& selector.status@ == "preparing"@
        &&& selector.op_kind@ == "create_workspace"@
        &&& selector.runtime_id@ == predecessor.runtime_id@
        &&& selector.boot_id@ == predecessor.boot_id@
        &&& selector.home_identity@ == predecessor.home_identity@
        &&& pinned_clause_at(selector.clauses, 0, PinnedClause::SandboxId)
        &&& pinned_clause_at(selector.clauses, 1, PinnedClause::StatusPreparing)
        &&& pinned_clause_at(selector.clauses, 2, PinnedClause::SandboxIdLiteral)
        &&& pinned_clause_at(selector.clauses, 3, PinnedClause::RecordSandboxEqualsSandbox)
        &&& pinned_clause_at(selector.clauses, 4, PinnedClause::OwnerLiteral)
        &&& pinned_clause_at(selector.clauses, 5, PinnedClause::RecordOwnerEqualsOwner)
        &&& pinned_clause_at(selector.clauses, 6, PinnedClause::StatusEqualsPreparing)
        &&& pinned_clause_at(selector.clauses, 7, PinnedClause::KindCreateWorkspace)
        &&& pinned_clause_at(selector.clauses, 8, PinnedClause::TargetOperationEqualsLease)
        &&& pinned_clause_at(selector.clauses, 9, PinnedClause::RuntimeLiteral)
        &&& pinned_clause_at(selector.clauses, 10, PinnedClause::GenerationSigned)
        &&& pinned_clause_at(selector.clauses, 11, PinnedClause::BootLiteral)
        &&& pinned_clause_at(selector.clauses, 12, PinnedClause::HomeLiteral)
        &&& pinned_clause_at(selector.clauses, 13, PinnedClause::FenceTypeIntOrLong)
    })
}

pub open spec fn pinned_pause_is_recorded_rule(
    physical: RecordedPhysical<'_>,
    expected: Option<WorkspaceStopClaim<'_>>,
    recorded: WorkspaceStopClaim<'_>,
    exact_target: bool,
    pinned: WorkspaceRuntimePin<'_>,
    outer: WorkspaceRuntimePin<'_>,
    result: bool,
) -> bool {
    &&& (physical matches RecordedPhysical::Pause(observed) ==>
        super::displacement::workspace_recorded_pause_rule(
            expected, recorded, exact_target, pinned, outer, observed, result,
        ))
    &&& ((physical is Unreadable || physical is Other) ==> !result)
}

pub open spec fn claimed_clause_at(clauses: [ClaimedClause; 14], index: int, clause: ClaimedClause) -> bool {
    0 <= index < 14 && clauses@[index] == clause
}

pub open spec fn claimed_effect_selector_rule(
    id: &str,
    revision: u64,
    operation: &str,
    owner_member: &str,
    phase: LeasePhase,
    deadline_at_ms: i64,
    op_fence: u64,
    originating_fence: u64,
    result: ClaimedEffect<'_>,
) -> bool {
    &&& (result is RevisionExceedsBsonRange <==> revision as int > i64::MAX as int)
    &&& (result is FenceExceedsBsonRange <==>
        (revision as int <= i64::MAX as int && originating_fence as int > i64::MAX as int))
    &&& (result matches ClaimedEffect::Selector(selector) ==> {
        &&& revision as int <= i64::MAX as int
        &&& originating_fence as int <= i64::MAX as int
        &&& selector.revision as int == revision as int
        &&& selector.originating_fence as int == originating_fence as int
        &&& selector.id@ == id@
        &&& selector.op_fence == op_fence
        &&& selector.status@ == "preparing"@
        &&& selector.operation@ == operation@
        &&& selector.op_kind@ == "create_workspace"@
        &&& selector.owner_member@ == owner_member@
        &&& selector.phase == phase
        &&& selector.deadline_at_ms == deadline_at_ms
        &&& claimed_clause_at(selector.clauses, 0, ClaimedClause::AdmissionId)
        &&& claimed_clause_at(selector.clauses, 1, ClaimedClause::AdmissionFence)
        &&& claimed_clause_at(selector.clauses, 2, ClaimedClause::AdmissionStatusPreparing)
        &&& claimed_clause_at(selector.clauses, 3, ClaimedClause::WorkspaceClaim)
        &&& claimed_clause_at(selector.clauses, 4, ClaimedClause::Revision)
        &&& claimed_clause_at(selector.clauses, 5, ClaimedClause::Operation)
        &&& claimed_clause_at(selector.clauses, 6, ClaimedClause::KindCreateWorkspace)
        &&& claimed_clause_at(selector.clauses, 7, ClaimedClause::OwnerMember)
        &&& claimed_clause_at(selector.clauses, 8, ClaimedClause::Phase)
        &&& claimed_clause_at(selector.clauses, 9, ClaimedClause::Deadline)
        &&& claimed_clause_at(selector.clauses, 10, ClaimedClause::OriginatingFence)
        &&& claimed_clause_at(selector.clauses, 11, ClaimedClause::ChannelReuseAbsent)
        &&& claimed_clause_at(selector.clauses, 12, ClaimedClause::OwnedCleanupAbsent)
        &&& claimed_clause_at(selector.clauses, 13, ClaimedClause::LiveOperationClaim)
    })
}

pub open spec fn range_refusal_text_rule(field: BsonRangeField, result: &str) -> bool {
    &&& (field is StoppedRuntimeGeneration ==>
        result@ == "stopped Runtime generation exceeds the BSON integer range"@)
    &&& (field is WorkspaceClaimRevision ==>
        result@ == "Workspace claim revision exceeds the BSON integer range"@)
    &&& (field is WorkspaceOriginatingFence ==>
        result@ == "Workspace originating fence exceeds the BSON integer range"@)
}

pub open spec fn claimed_effect_failure_rule(
    source: StoredAdmissionFailure,
    result: ReportedAdmissionFailure,
) -> bool {
    &&& (result is Domain <==> source is Domain)
    &&& (result is Unavailable <==> (source is Driver || source is Retry))
}

pub open spec fn target_key_state(present: bool) -> Option<Option<&'static str>> {
    if present { Some(None) } else { None }
}

pub open spec fn observe_target_presence_rule(
    workspace_sandbox: &str,
    workspace_owner: &str,
    parent_sandbox: &str,
    parent_owner: &str,
    status: cma_sandbox_domain::status::SandboxStatus,
    target_key_present: bool,
    operation: &str,
    result: ObserveStep,
) -> bool {
    let target = target_key_state(target_key_present);
    &&& !super::displacement::workspace_observation_rule(
        (workspace_sandbox, workspace_owner),
        (parent_sandbox, parent_owner),
        status,
        target,
        operation,
        super::displacement::WorkspaceObservation::CheckStop,
    )
    &&& (result is Conflict <==> super::displacement::workspace_observation_rule(
        (workspace_sandbox, workspace_owner),
        (parent_sandbox, parent_owner),
        status,
        target,
        operation,
        super::displacement::WorkspaceObservation::Conflict,
    ))
    &&& (result is Continue <==> super::displacement::workspace_observation_rule(
        (workspace_sandbox, workspace_owner),
        (parent_sandbox, parent_owner),
        status,
        target,
        operation,
        super::displacement::WorkspaceObservation::Continue,
    ))
    &&& (result is DecodeTarget <==> super::displacement::workspace_observation_rule(
        (workspace_sandbox, workspace_owner),
        (parent_sandbox, parent_owner),
        status,
        target,
        operation,
        super::displacement::WorkspaceObservation::Decode,
    ))
}

pub open spec fn observe_decoded_target_rule(
    workspace_sandbox: &str,
    workspace_owner: &str,
    parent_sandbox: &str,
    parent_owner: &str,
    status: cma_sandbox_domain::status::SandboxStatus,
    saved_operation: &str,
    operation: &str,
    result: ObserveStep,
) -> bool {
    let check = super::displacement::workspace_observation_rule(
        (workspace_sandbox, workspace_owner),
        (parent_sandbox, parent_owner),
        status,
        Some(Some(saved_operation)),
        operation,
        super::displacement::WorkspaceObservation::CheckStop,
    );
    &&& (result is ReadCurrentTarget <==> check)
    &&& (result is Conflict <==> !check)
}

pub open spec fn observe_current_target_rule(read: CurrentRead, result: ObserveStep) -> bool {
    &&& (result is DecodeCurrentDocument <==> read is Ready)
    &&& (result is CurrentAbsent <==> read is NotReady)
    &&& (result is ReturnCurrentFailure <==> read is Failed)
}

pub open spec fn observe_stop_shape_rule(shape: StopShape, result: ObserveStep) -> bool {
    &&& (result is MissingStop <==> shape is Absent)
    &&& (result is CorruptStopDocument <==> shape is NotDocument)
    &&& (result is DecodeStop <==> shape is Document)
}

pub open spec fn observe_stop_claim_rule(
    expected: Option<WorkspaceStopClaim<'_>>,
    recorded: WorkspaceStopClaim<'_>,
    exact_target: bool,
    result: ObserveStep,
) -> bool {
    &&& super::displacement::workspace_stop_claim_rule(
        expected, recorded, exact_target, result is DecodePhysical,
    )
    &&& (result is Conflict <==> !(result is DecodePhysical))
}

pub open spec fn observe_physical_entry_rule(class: PhysicalClass<'_>, result: ObserveStep) -> bool {
    &&& (result is UsePause <==> class is Pause)
    &&& (result is ReadReplacementPod <==> class is Replacement)
    &&& (result is ConflictBeforePod <==> (class matches PhysicalClass::Loss { member } && member is None))
    &&& (result is ReadLossPod <==> (class matches PhysicalClass::Loss { member } && member is Some))
}

pub open spec fn observe_physical_followup_rule(
    path: PhysicalPath,
    action: WorkspacePhysicalAction,
    rechecked: bool,
    result: PhysicalFollowup,
) -> bool {
    let check_replacement = path is Replacement && !rechecked && action is CheckReplacement;
    let check_permit = path is Loss && !rechecked && action is CheckPermit;
    &&& (result is CheckReplacement <==> check_replacement)
    &&& (result is CheckPermit <==> check_permit)
    &&& (result is Accept <==> (action is Accept && !check_replacement && !check_permit))
    &&& (result is Conflict <==> (!(action is Accept) && !check_replacement && !check_permit))
}

pub open spec fn observe_displacement_rule(
    pinned: WorkspaceRuntimePin<'_>,
    current: Option<WorkspaceRuntimePin<'_>>,
    stopped: Option<WorkspaceRuntimePin<'_>>,
    result: WorkspaceDisplacement,
) -> bool {
    super::displacement::workspace_displacement_rule(Some(pinned), current, stopped, result)
}

}
