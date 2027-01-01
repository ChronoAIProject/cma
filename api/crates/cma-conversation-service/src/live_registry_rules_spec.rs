verus! {

pub open spec fn registry_reaches_recording(
    expected_generation: u64,
    generation: u64,
    expected_owner: Option<OwnerStamp>,
    owner: Option<OwnerStamp>,
) -> bool {
    generation == expected_generation
        && (expected_owner matches Some(expected)
            && crate::ownership::exact_owner_rule(expected, owner, true))
}

#[verifier::prophetic]
pub open spec fn registry_one_finished<Finished: FnOnce() -> bool>(
    expected_generation: u64,
    generation: u64,
    expected_owner: Option<OwnerStamp>,
    owner: Option<OwnerStamp>,
    is_finished: Finished,
) -> bool {
    registry_reaches_recording(expected_generation, generation, expected_owner, owner)
        ==> is_finished.requires(()) && is_finished.ensures((), true) != is_finished.ensures((), false)
}

#[verifier::prophetic]
pub open spec fn registry_owner_ready_rule<Finished: FnOnce() -> bool>(
    expected_generation: u64,
    generation: u64,
    expected_owner: Option<OwnerStamp>,
    owner: Option<OwnerStamp>,
    is_finished: Finished,
    allowed: bool,
) -> bool {
    allowed <==> generation == expected_generation
        && (expected_owner is None || (
            registry_reaches_recording(expected_generation, generation, expected_owner, owner)
                && is_finished.ensures((), false)
        ))
}


#[verifier::prophetic]
pub open spec fn registry_one_publication_read<Writer: FnOnce() -> bool, Owner: FnOnce() -> bool>(
    published: bool, writer: Writer, owner: Owner,
) -> bool {
    (published ==> writer.requires(()) && writer.ensures((), true) != writer.ensures((), false))
        && (published && writer.ensures((), true)
            ==> owner.requires(()) && owner.ensures((), true) != owner.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn registry_published_current_rule<Writer: FnOnce() -> bool, Owner: FnOnce() -> bool>(
    published: bool, writer: Writer, owner: Owner, available: bool,
) -> bool {
    available <==> published && writer.ensures((), true) && owner.ensures((), true)
}

#[verifier::prophetic]
pub open spec fn registry_one_current<Owner: FnOnce() -> bool>(
    expected: &str, retained: &str, published: bool, owner: Owner,
) -> bool {
    published && expected@ == retained@
        ==> owner.requires(()) && owner.ensures((), true) != owner.ensures((), false)
}

#[verifier::prophetic]
pub open spec fn registry_resolve_identity_rule<Owner: FnOnce() -> bool>(
    expected: &str, retained: &str, published: bool, owner: Owner,
    result: RegistryLookup,
) -> bool {
    let exact = published && expected@ == retained@;
    match result {
        RegistryLookup::Ready => exact && owner.ensures((), true),
        RegistryLookup::MissingConnection => !exact,
        RegistryLookup::StaleManager => exact && owner.ensures((), false),
    }
}

#[verifier::prophetic]
pub open spec fn registry_one_target_read<Writer: FnOnce() -> bool, Owner: FnOnce() -> bool>(
    expected: (&str, u64), retained: (&str, u64), published: bool, writer: Writer, owner: Owner,
) -> bool {
    (published ==> writer.requires(()) && writer.ensures((), true) != writer.ensures((), false))
        && (published && writer.ensures((), true)
            && crate::live_recovery_selection::reconnect_target_matches_rule(expected, retained, true)
            ==> owner.requires(()) && owner.ensures((), true) != owner.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn registry_target_available_rule<Writer: FnOnce() -> bool, Owner: FnOnce() -> bool>(
    expected: (&str, u64),
    retained: (&str, u64),
    published: bool,
    writer: Writer,
    owner: Owner,
    available: bool,
) -> bool {
    available <==> published && writer.ensures((), true) && owner.ensures((), true)
        && expected.0@ == retained.0@ && expected.1 == retained.1
}

pub open spec fn registry_prune_locks_rule(count: usize, prune: bool) -> bool {
    !prune <==> count < 64
}

pub open spec fn registry_keep_lock_rule(strong: usize, keep: bool) -> bool {
    keep <==> strong != 0
}

pub open spec fn registry_rollback_staged_rule(
    inserted: bool, expected: AttachmentIdentity, retained: Option<AttachmentIdentity>, remove: bool,
) -> bool {
    remove <==> inserted && (retained matches Some(actual)
        && actual.conversation@ == expected.conversation@
        && actual.generation == expected.generation && actual.fence == expected.fence
        && actual.nonce == expected.nonce)
}

#[verifier::prophetic]
pub open spec fn registry_one_watermark<Read: FnOnce() -> Option<u64>>(
    requested: Option<u64>, read: Read,
) -> bool {
    requested.is_none() ==> read.requires(()) && (
        exists |selected: Option<u64>| read.ensures((), selected) && (
            forall |other: Option<u64>| read.ensures((), other) ==> other == selected
        )
    )
}

#[verifier::prophetic]
pub open spec fn registry_fence_generation_rule<Read: FnOnce() -> Option<u64>>(
    requested: Option<u64>, read: Read, generation: u64,
) -> bool {
    match requested {
        Some(explicit) => generation == explicit,
        None => read.ensures((), Some(generation)) || (generation == 0 && read.ensures((), None)),
    }
}

pub open spec fn registry_settings_read_rule<Value>(
    observed: &Result<Value, AgentRuntimeError>, next: &RegistrySettingsRead<Value>,
) -> bool {
    match next {
        RegistrySettingsRead::Recover => observed matches Err(AgentRuntimeError::NotFound),
        RegistrySettingsRead::Return(result) =>
            !(observed matches Err(AgentRuntimeError::NotFound)) && result == observed,
    }
}

pub open spec fn registry_settings_wait_rule<Deadline>(
    wait: &Result<(), Deadline>, result: &Result<(), AgentRuntimeError>,
) -> bool {
    if wait is Ok {
        result is Ok
    } else {
        result == &Err(AgentRuntimeError::NotFound)
    }
}

pub open spec fn registry_runtime_fence_rule(fence: u64, accepted: bool) -> bool {
    accepted <==> fence > 0
}

pub open spec fn registry_stage_owner_rule<Handle>(
    observed: &Option<Handle>, incoming: &Option<(Handle, bool)>, next: &RegistryStageOwner<Handle>,
) -> bool {
    match next {
        RegistryStageOwner::Local => observed is None && incoming is None,
        RegistryStageOwner::Adopting => observed is None && incoming matches Some((_, true)),
        RegistryStageOwner::Compare { retained, requested } =>
            (observed matches Some(original) && retained == original)
                && (incoming matches Some((current, true)) && requested == current),
        RegistryStageOwner::Unavailable =>
            !(incoming matches Some((_, true))) && !(observed is None && incoming is None),
    }
}

#[verifier::prophetic]
pub open spec fn registry_one_related_owner<Finished: FnOnce() -> bool, Current: FnOnce() -> bool>(
    same_handle: bool, reuse: bool, finished: Finished, former_current: Current,
) -> bool {
    (same_handle && reuse ==> finished.requires(()) && finished.ensures((), true) != finished.ensures((), false))
        && (!same_handle ==> former_current.requires(())
            && former_current.ensures((), true) != former_current.ensures((), false))
}

#[verifier::prophetic]
pub open spec fn registry_related_owner_rule<Finished: FnOnce() -> bool, Current: FnOnce() -> bool>(
    same_handle: bool, reuse: bool, old: OwnerStamp, new: OwnerStamp,
    finished: Finished, former_current: Current, owner: StagingOwner,
) -> bool {
    match owner {
        StagingOwner::Same { task_finished } => same_handle && match task_finished {
            Some(done) => reuse && finished.ensures((), done),
            None => !reuse,
        },
        StagingOwner::Different { former_current: current, same_token } => !same_handle
            && former_current.ensures((), current)
            && (same_token <==> !current && crate::ownership::exact_owner_rule(old, Some(new), true)),
        _ => false,
    }
}

pub open spec fn registry_next_nonce_rule(previous: u64, next: Option<u64>) -> bool {
    if previous < u64::MAX {
        next matches Some(value) && value as int == previous as int + 1
    } else {
        next is None
    }
}

pub open spec fn registry_open_writer_rule<Writer>(closed: bool, writer: &Writer, result: Option<&Writer>) -> bool {
    match result {
        None => closed,
        Some(selected) => !closed && selected == writer,
    }
}

}
