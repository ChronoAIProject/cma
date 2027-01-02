verus! {

pub open spec fn startup_ready_reconcile_rule<Row>(
    fence: Option<ReadyReadFence>, row: Option<Option<&Row>>, step: ReadyReconcileStep<'_, Row>,
) -> bool {
    let current = fence == Some(ReadyReadFence::Current);
    &&& (step is CheckFence <==> fence is None)
    &&& (step is StaleFence <==> fence == Some(ReadyReadFence::Stale))
    &&& (step is Superseded <==> fence == Some(ReadyReadFence::Superseded))
    &&& (step is ReadRow <==> current && row is None)
    &&& (step is Unresolved <==> current && row == Some(None))
    &&& (step matches ReadyReconcileStep::ReadReceipt(value) ==> current && row == Some(Some(value)))
}

pub open spec fn startup_ready_log_head_rule(
    claim: u64, recorded_claim: ReadyLogHead, source: ReadyLogHead, head: Option<u64>,
) -> bool {
    match (recorded_claim, source) {
        (ReadyLogHead::Missing, ReadyLogHead::Missing) => head == Some(claim),
        (ReadyLogHead::Recorded(prior), ReadyLogHead::Recorded(fresh)) =>
            if prior as int == claim as int && fresh >= prior {
                head == Some(fresh as u64)
            } else {
                head is None
            },
        _ => head is None,
    }
}

pub open spec fn confirms(value: Option<bool>) -> bool {
    value matches Some(accepted) && accepted
}

pub open spec fn startup_ready_readback_rule<Command>(
    facts: &ReadyReadback<'_, Command>, step: ReadyReadbackStep<'_, Command>,
) -> bool {
    let exact_claim = facts.receipt matches Some(ReadyReceiptRead::ExactClaim);
    let parents_stand = exact_claim && confirms(facts.parents);
    let publication_stands = parents_stand && confirms(facts.publication);
    let tree_stands = publication_stands && confirms(facts.worktree);
    let command_stands = tree_stands && confirms(facts.first_command);
    let release_stands = command_stands && (facts.expected_command is None || confirms(facts.release));
    let event_stands = release_stands && confirms(facts.event);
    let log_authorized = event_stands && confirms(facts.log_authority);
    let legacy = log_authorized && facts.segmented_log == Some(ReadyLogRead::Legacy);
    let legacy_first = legacy && confirms(facts.legacy_first);
    &&& (step is ReadReceipt <==> facts.receipt is None)
    &&& (step is Superseded <==> facts.receipt == Some(ReadyReceiptRead::ForeignClaim))
    &&& (step is ReadParents <==> exact_claim && facts.parents is None)
    &&& (step is ReadPublication <==> parents_stand && facts.publication is None)
    &&& (step is ReadWorktree <==> publication_stands && facts.worktree is None)
    &&& (step is ReadFirstCommand <==> tree_stands && facts.first_command is None)
    &&& (step is CheckRelease <==> command_stands && facts.expected_command is Some && facts.release is None)
    &&& (step matches ReadyReadbackStep::CheckRelease(command) ==> facts.expected_command == Some(command))
    &&& (step is ReadEvent <==> release_stands && facts.event is None)
    &&& (step is PrepareLogRead <==> event_stands && facts.log_authority is None)
    &&& (step is ReadSegmentedLog <==> log_authorized && facts.segmented_log is None)
    &&& (step is ReadLegacyFirst <==> legacy && facts.legacy_first is None)
    &&& (step is ReadLegacySecond <==> legacy_first && facts.legacy_second is None)
    &&& (step is Replayed <==> (log_authorized && facts.segmented_log == Some(ReadyLogRead::Exact))
        || (legacy_first && confirms(facts.legacy_second)))
}


pub open spec fn expected_receipt_text(stored: Option<&str>, wanted: &str) -> bool {
    stored matches Some(text) && text@ == wanted@
}

pub open spec fn exact_ready_agent(stored: ReadyAgentIdentity<'_>, wanted: ReadyAgentIdentity<'_>) -> bool {
    (stored.created_at@, stored.creation_fingerprint@, stored.owner@, stored.sandbox@, stored.workspace@, stored.worktree@)
        == (wanted.created_at@, wanted.creation_fingerprint@, wanted.owner@, wanted.sandbox@, wanted.workspace@, wanted.worktree@)
}

pub open spec fn startup_ready_receipt_identity_rule(
    claim: &ReadyReceiptIdentity<'_>, stored: &ReadyReceiptFields<'_>, step: ReadyReceiptIdentityStep,
) -> bool {
    let operation = expected_receipt_text(stored.operation, claim.operation) && stored.origin == claim.origin;
    let source = operation && (stored.worktree_source matches Some(equal) && equal);
    let member = source && expected_receipt_text(stored.member, claim.member);
    let epoch = member && (stored.receiver_epoch matches Some(equal) && equal);
    let published = stored.status is Ready || stored.status is Working || stored.status is WaitingApproval;
    let evidence = expected_receipt_text(stored.created_at, claim.agent.created_at)
        && exact_ready_agent(stored.agent, claim.agent)
        && expected_receipt_text(stored.request_digest, claim.request_digest)
        && stored.proof_matches && stored.first_command_matches && stored.first_command_hold_matches
        && published && expected_receipt_text(stored.conversation, claim.conversation)
        && stored.generation == Some(claim.generation);
    &&& (step is CompareWorktreeSource <==> operation && stored.worktree_source is None)
    &&& (step is CompareReceiverEpoch <==> member && stored.receiver_epoch is None)
    &&& (step is ExactClaim <==> epoch && evidence)
}


pub open spec fn startup_ready_publication_read_rule(
    fields: &ReadyPublicationFields, step: ReadyPublicationRead,
) -> bool {
    let provenance = fields.provenance matches Some(equal) && equal;
    let attachment = provenance && (fields.attachment matches Some(equal) && equal);
    let cleared = attachment && !fields.pending_provenance && !fields.pending_payload
        && !fields.pending_skills;
    &&& (step is CompareProvenance <==> fields.provenance is None)
    &&& (step is CompareAttachment <==> provenance && fields.attachment is None)
    &&& (step is CompareSkills <==> cleared && fields.has_recorded_skills && fields.resolved_skills is None)
    &&& (step is Exact <==> cleared && (!fields.has_recorded_skills || (fields.resolved_skills matches Some(equal) && equal)))
}

pub open spec fn startup_ready_worktree_read_rule(
    parents: bool, status: cma_sandbox_domain::status::WorktreeStatus,
    worktree: ReadyWorktreePath<'_>, expected: ReadyWorktreePath<'_>,
    comparison: Option<bool>, step: ReadyWorktreeRead,
) -> bool {
    let coordinates = (worktree.path@, worktree.branch@, worktree.base_commit@)
        == (expected.path@, expected.branch@, expected.base_commit@);
    let same_worktree = parents && status is Ready && coordinates;
    &&& (step is EncodeWorktree <==> same_worktree && comparison is None)
    &&& (step is Exact <==> same_worktree && (comparison matches Some(equal) && equal))
}


pub open spec fn startup_ready_event_read_rule(
    sandbox: &str, agent: &str, event: Option<ReadyEvent<'_>>,
    compared: Option<bool>, step: ReadyEventRead,
) -> bool {
    let selected = event matches Some(event)
        && event.sandbox@ == sandbox@
        && (event.change matches Some(change)
            && change.agent@ == agent@ && change.from is Starting && change.to is Ready);
    &&& (step is ReadStored <==> selected && compared is None)
    &&& (step matches ReadyEventRead::ReadStored(sequence) ==> (event matches Some(event) && sequence == event.sequence))
    &&& (step is Exact <==> selected && (compared matches Some(equal) && equal))
}

}
