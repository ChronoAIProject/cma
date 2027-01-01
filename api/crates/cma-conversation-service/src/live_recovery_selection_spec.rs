verus! {

pub open spec fn reconnect_source_is(channel_matches: Option<bool>, result: Option<ConnectionEnd>) -> bool {
    match result {
        Some(ConnectionEnd::Recorder) => matches!(channel_matches, Some(true)),
        Some(ConnectionEnd::ReconnectRequest) => channel_matches.is_none(),
        None => matches!(channel_matches, Some(false)),
    }
}

pub open spec fn reconnect_target_matches_rule(
    expected: (&str, u64),
    retained: (&str, u64),
    result: bool,
) -> bool {
    result <==> (expected.0@, expected.1) == (retained.0@, retained.1)
}

pub open spec fn live_recovery_attachment_rule(
    expected: AttachmentIdentity<'_>,
    retained: AttachmentIdentity<'_>,
    slot: AttachmentSlot,
    result: bool,
) -> bool {
    let exact = (expected.conversation@, expected.generation, expected.fence, expected.nonce)
        == (retained.conversation@, retained.generation, retained.fence, retained.nonce);
    result <==> exact && match slot {
        AttachmentSlot::Receipt => true,
        AttachmentSlot::Published { visible } => visible,
        AttachmentSlot::Staged { activated } => !activated,
    }
}

pub open spec fn live_recovery_watermark_rule(
    generation: u64, fence: u64, watermark: Option<(u64, u64, bool)>, result: bool,
) -> bool {
    result <==> watermark == Some((generation, fence, false))
}

pub open spec fn registry_before(candidate: (u64, u64), retained: (u64, u64)) -> bool {
    candidate.0 < retained.0 || candidate.0 == retained.0 && candidate.1 < retained.1
}

pub open spec fn registry_watermark_order_rule(
    candidate: (u64, u64),
    retained: (u64, u64),
    result: RegistryWatermarkOrder,
) -> bool {
    match result {
        RegistryWatermarkOrder::Older => registry_before(candidate, retained),
        RegistryWatermarkOrder::Same => candidate == retained,
        RegistryWatermarkOrder::Newer => registry_before(retained, candidate),
    }
}

pub open spec fn registry_authority_admitted_rule(
    candidate: (u64, u64),
    watermark: Option<(u64, u64, bool)>,
    result: bool,
) -> bool {
    result <==> candidate.0 > 0 && candidate.1 > 0 && match watermark {
        None => true,
        Some((generation, fence, fenced)) => registry_before((generation, fence), candidate)
            || !fenced && candidate == (generation, fence),
    }
}

pub open spec fn lost_recording_rule(
    expected: (&str, u64, u64), watermark: (Option<&str>, u64, u64, bool), result: bool,
) -> bool {
    let (name, generation, fence, fenced) = watermark;
    result <==> fenced && (generation, fence) == (expected.1, expected.2)
        && name is Some && name->Some_0@ == expected.0@
}

pub open spec fn publication_lost_rule(
    published: bool, staged: bool, authority: (u64, u64),
    watermark: Option<(u64, u64, bool)>, result: bool,
) -> bool {
    result <==> !published && !staged && watermark == Some((authority.0, authority.1, true))
}

pub open spec fn registry_replacement_rule(
    candidate: (&str, u64, u64), retained: (&str, u64, u64), result: RegistryReplacement,
) -> bool {
    let stale = registry_before((candidate.1, candidate.2), (retained.1, retained.2));
    let different = candidate.1 == retained.1 && candidate.0@ != retained.0@;
    match result {
        RegistryReplacement::Stale => stale,
        RegistryReplacement::ConversationMismatch => !stale && different,
        RegistryReplacement::Allowed => !stale && !different,
    }
}

pub open spec fn registry_remove_fenced_rule(
    retained: (u64, u64), generation: Option<u64>, fence: u64, result: bool,
) -> bool {
    result <==> (generation is None || generation == Some(retained.0)) && retained.1 <= fence
}

pub open spec fn published_connection_identity_rule(
    expected: &str, retained: &str, published: bool, result: bool,
) -> bool {
    result <==> published && expected@ == retained@
}

pub open spec fn published_target_available_rule(
    expected: (&str, u64), retained: (&str, u64), published: bool, writer: bool, result: bool,
) -> bool {
    result <==> published && writer && (expected.0@, expected.1) == (retained.0@, retained.1)
}

pub open spec fn existing_publication_rule(
    writer_open: Option<bool>, result: ExistingPublication,
) -> bool {
    match result {
        ExistingPublication::Active => writer_open == Some(true),
        ExistingPublication::Closed => writer_open == Some(false),
        ExistingPublication::InspectStaged => writer_open is None,
    }
}

pub open spec fn staged_publication_ready_rule(
    input_closed: bool, task_finished: Option<bool>, ready: bool,
) -> bool {
    match task_finished {
        Some(false) => ready == !input_closed,
        _ => !ready,
    }
}

pub open spec fn recovery_candidate_key(fields: RecoveryCandidateFields<'_>)
    -> (Seq<char>, Seq<char>, Seq<char>, u64, u64, bool, bool, u64, bool)
{
    (
        fields.agent@, fields.sandbox@, fields.conversation@,
        fields.generation, fields.revision, fields.eligible, fields.active_work,
        fields.guidance_revision, fields.context_eligible,
    )
}

pub open spec fn retained_recovery_candidate_rule(
    expected: RecoveryCandidateFields<'_>,
    observed: Option<RecoveryCandidateFields<'_>>,
    same: bool,
) -> bool {
    same <==> (observed matches Some(candidate)
        && recovery_candidate_key(expected) == recovery_candidate_key(candidate))
}

pub open spec fn unresolved_receiver_rule(
    observed: ReceiverObservation, reason: Option<&str>,
) -> bool {
    match reason {
        None => observed matches ReceiverObservation::Retained { published: true, sender_open: true },
        Some(label) =>
            (label@ == "missing_receiver"@ && observed matches ReceiverObservation::Absent { staged: false })
            || (label@ == "unpublished"@ && (
                (observed matches ReceiverObservation::Absent { staged: true })
                || (observed matches ReceiverObservation::Retained { published: false, .. })
            ))
            || (label@ == "stale_target"@ && observed is StaleTarget)
            || (label@ == "stale_owner"@ && observed is StaleOwner)
            || (label@ == "closed_sender"@
                && observed matches ReceiverObservation::Retained { published: true, sender_open: false }),
    }
}

pub open spec fn prune_attachment_demand_rule(requested: usize, prune: bool) -> bool {
    !prune <==> requested < 1024
}

pub open spec fn durable_recovery_fence_rule(
    retired: u64, durable: u64, expected: Option<u64>, allowed: bool,
) -> bool {
    allowed <==> retired < durable && (expected is None || expected == Some(durable))
}

pub open spec fn retirement_action_rule(
    published: bool, staged: bool, current: bool, source: ConnectionEnd, action: RetirementAction,
) -> bool {
    match action {
        RetirementAction::Keep => !published && !staged,
        RetirementAction::RemoveStaged => !published && staged,
        RetirementAction::RemovePublished => published && !current,
        RetirementAction::FenceRecorder => published && current && source is Recorder,
        RetirementAction::FenceReconnect => published && current && source is ReconnectRequest,
    }
}


pub open spec fn runtime_placement_matches_rule(
    expected: (&str, &str),
    observed: Option<(&str, &str)>,
    matched: bool,
) -> bool {
    matched <==> (observed matches Some((agent, sandbox)) && (agent@, sandbox@) == (expected.0@, expected.1@))
}

pub open spec fn staging_action_rule(reuse: bool, owner: StagingOwner, action: StagingAction) -> bool {
    let reusable = reuse && (owner is Local || (owner matches StagingOwner::Same { task_finished }
        && task_finished == Some(false)));
    let replaceable = owner is Adopting || owner is Same
        || owner matches StagingOwner::Different { former_current: false, same_token: false };
    match action {
        StagingAction::Reuse => reusable,
        StagingAction::Insert => !reusable && replaceable,
        StagingAction::Refuse => !reusable && !replaceable,
    }
}

}
