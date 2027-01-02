verus! {

pub open spec fn registry_owner_for_target_result<Owner>(
    configured: bool,
    target: &str,
    observed: Option<(&str, &Owner)>,
    selected: Option<&Owner>,
) -> bool {
    let matching = configured && (observed matches Some((agent, _)) && agent@ == target@);
    &&& (selected is Some <==> matching)
    &&& (selected is Some ==> (observed matches Some((_, owner)) && selected == Some(owner)))
}

pub open spec fn registry_watermark_result(
    generation: u64, fence: u64, watermark: Option<RegistryWatermark>, accepted: bool,
) -> bool {
    let displaced = watermark matches Some(mark) && (generation < mark.generation
        || (generation == mark.generation
            && (fence < mark.fence || (fence == mark.fence && mark.fenced))));
    accepted <==> generation > 0 && fence > 0 && !displaced
}

pub open spec fn registry_replacement_result(
    existing: RegistryAttachmentTarget<'_>, requested: RegistryAttachmentTarget<'_>,
    step: RegistryReplacement,
) -> bool {
    let stale = existing.generation > requested.generation
        || (existing.generation == requested.generation && existing.fence > requested.fence);
    let conversation_changed = existing.generation == requested.generation
        && existing.conversation@ != requested.conversation@;
    let equal = (existing.generation, existing.fence) == (requested.generation, requested.fence);
    &&& (step is Stale <==> stale)
    &&& (step is DifferentConversation <==> !stale && conversation_changed)
    &&& (step is Exact <==> equal && !conversation_changed)
    &&& (step is Earlier <==> !stale && !conversation_changed && !equal)
}

pub open spec fn registry_recording_result(
    observed: RegistryRecording<'_>, action: RegistryRecordingAction,
) -> bool {
    let living = observed.recording matches Some((recorder, sender)) && recorder && sender;
    let reusable = observed.reuse_allowed && living;
    let unowned = observed.incoming is None && observed.existing is None;
    let incoming_live = observed.incoming is Some
        && (observed.incoming_current matches Some(live) && live);
    let owned = incoming_live && observed.existing is Some;
    let needs_recording = (unowned && observed.reuse_allowed) || owned;
    let sampled = observed.recording is Some;
    let foreign = owned && sampled && !observed.same_instance;
    let equal = observed.incoming matches Some(incoming)
        && (observed.existing matches Some(existing)
            && (existing.agent_id@, existing.instance_id@, existing.epoch, existing.protocol)
              == (incoming.agent_id@, incoming.instance_id@, incoming.epoch, incoming.protocol));
    &&& (action is ReadIncoming <==> observed.incoming is Some && observed.incoming_current is None)
    &&& (action is ReadRecording <==> needs_recording && !sampled)
    &&& (action is ReadExisting <==> foreign && observed.existing_current is None)
    &&& (action is Reuse <==> reusable && (unowned || (owned && observed.same_instance)))
    &&& (action is Continue <==> (unowned && observed.reuse_allowed && sampled && !reusable)
        || (incoming_live && observed.existing is None)
        || (owned && sampled && observed.same_instance && !reusable)
        || (foreign && (observed.existing_current matches Some(live) && !live) && !equal))
    &&& (action is Stale <==> (observed.incoming is None && (!unowned || !observed.reuse_allowed))
        || (observed.incoming is Some && (observed.incoming_current matches Some(live) && !live))
        || (foreign && (observed.existing_current matches Some(live) && (live || equal))))
}

pub open spec fn registry_attach_owner_result(
    member: Option<&str>, target: &str, owner: Option<Option<OwnerIdentity<'_>>>,
    current: Option<bool>, ready: Option<bool>, step: RegistryAttachOwner,
) -> bool {
    let exact = member matches Some(member)
        && (owner matches Some(Some(owner)) && owner.agent_id@ == target@ && owner.instance_id@ == member@);
    let live = exact && (current matches Some(current) && current);
    &&& (step is Unowned <==> member is None)
    &&& (step is ReadAuthority <==> member is Some && owner is None)
    &&& (step is ReadCurrent <==> exact && current is None)
    &&& (step is ReadCoordinator <==> live && ready is None)
    &&& (step is Owned <==> live && (ready matches Some(ready) && ready))
    &&& (step is Stale <==> (member is Some && owner is Some && !exact)
        || (exact && (current matches Some(current) && !current))
        || (live && (ready matches Some(ready) && !ready)))
}

pub open spec fn registry_attachment_result(
    expected: RegistryAttachmentTarget<'_>, observed: RegistryAttachmentTarget<'_>,
    expected_nonce: u64, observed_nonce: u64, matches: bool,
) -> bool {
    matches <==> (expected.conversation@, expected.generation, expected.fence, expected_nonce)
        == (observed.conversation@, observed.generation, observed.fence, observed_nonce)
}

}
