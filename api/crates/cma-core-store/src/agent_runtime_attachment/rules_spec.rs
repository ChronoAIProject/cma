verus! {

pub open spec fn attachment_positive(number: Option<i64>) -> bool {
    number matches Some(stored) && stored > 0
}

pub open spec fn attachment_numbers_rule(numbers: AttachmentNumbers, result: bool) -> bool {
    result == {
        &&& numbers.version == Some(1i64)
        &&& attachment_positive(numbers.provision_generation)
        &&& attachment_positive(numbers.authority_fence)
        &&& attachment_positive(numbers.conversation_generation)
    }
}

pub open spec fn attachment_name_rule(bytes: usize, trimmed: bool, control: bool, result: bool) -> bool {
    result == (1 <= bytes <= 512 && trimmed && !control)
}

pub open spec fn attachment_texts_rule(runtime: bool, conversation: bool, boot: Seq<u8>, operation: Seq<u8>, result: bool) -> bool {
    result <==> {
        &&& runtime && conversation
        &&& attachment_hex_rule(boot, 32, true)
        &&& attachment_hex_rule(operation, 64, true)
    }
}

pub open spec fn attachment_hex_digit(byte: u8) -> bool {
    48 <= byte <= 57 || 97 <= byte <= 102
}

pub open spec fn attachment_hex_rule(bytes: Seq<u8>, length: usize, result: bool) -> bool {
    result == (bytes.len() == length && forall |i: int| 0 <= i < bytes.len() ==> attachment_hex_digit(#[trigger] bytes[i]))
}

pub open spec fn attachment_stream_field_rule(field: StoredStream<'_>, result: Result<Option<&str>, ()>) -> bool {
    match field {
        StoredStream::Null => result == Ok::<Option<&str>, ()>(None),
        StoredStream::Text(text) => result == Ok::<Option<&str>, ()>(Some(text)),
        StoredStream::Other => result is Err,
    }
}

pub open spec fn attachment_stream_rule(id: u128, canonical: bool, result: bool) -> bool {
    result == (id > 0 && canonical)
}

pub open spec fn attachment_generation_rule(stored: Option<i64>, result: Option<u64>) -> bool {
    match result {
        Some(number) => stored matches Some(kept) && kept == number,
        None => stored matches Some(kept) ==> kept < 0,
    }
}

pub open spec fn attachment_runtime_rule(bound: Option<BoundRuntime<'_>>, attached: AttachedRuntime<'_>, result: bool) -> bool {
    result == (bound matches Some(bound) && {
        &&& bound.runtime@ == attached.runtime@
        &&& bound.provision == Some(attached.provision)
        &&& bound.boot matches Some(boot)
        &&& boot@ == attached.boot@
    })
}

pub open spec fn attachment_agent_rule(status: AgentStatus, stopping: bool, deleted: bool, agent: &str, owned: &str, result: bool) -> bool {
    result == {
        &&& status is Ready || status is Working || status is WaitingApproval
        &&& !stopping
        &&& !deleted
        &&& agent@ == owned@
    }
}

pub open spec fn attachment_conversation_rule(
    stored: Option<&str>, generation: Option<u64>, attached: &str, attached_generation: u64, result: bool,
) -> bool {
    result == {
        &&& stored matches Some(kept)
        &&& kept@ == attached@
        &&& generation == Some(attached_generation)
    }
}

pub open spec fn attachment_startup_agent_rule(stored: StartupAgent<'_>, claimed: StartupAgent<'_>, result: bool) -> bool {
    result == {
        &&& stored.agent@ == claimed.agent@
        &&& stored.owner@ == claimed.owner@
        &&& stored.created_at@ == claimed.created_at@
        &&& stored.fingerprint@ == claimed.fingerprint@
        &&& stored.workspace@ == claimed.workspace@
        &&& stored.worktree@ == claimed.worktree@
        &&& stored.sandbox@ == claimed.sandbox@
    }
}

pub open spec fn attachment_receiver_rule(epoch: Option<u64>, member: &str, owner_epoch: u64, owner: &str, result: bool) -> bool {
    result == (epoch == Some(owner_epoch) && member@ == owner@)
}

pub open spec fn attachment_opened_rule(attached: OpenedConversation<'_>, proved: OpenedConversation<'_>, result: bool) -> bool {
    result == {
        &&& attached.agent@ == proved.agent@
        &&& attached.operation@ == proved.operation@
        &&& attached.fence == proved.fence
        &&& attached.conversation@ == proved.conversation@
        &&& attached.generation == proved.generation
    }
}

pub open spec fn attachment_startup_rule(
    stored: &StartupAgent<'_>, claimed: &StartupAgent<'_>, receiver: &StartupOwner<'_>,
    attached: &OpenedConversation<'_>, proved: &OpenedConversation<'_>, running: bool, result: bool,
) -> bool {
    result <==> {
        &&& attachment_startup_agent_rule(*stored, *claimed, true)
        &&& attachment_receiver_rule(receiver.epoch, receiver.member, receiver.owner_epoch, receiver.owner, true)
        &&& attachment_opened_rule(*attached, *proved, true)
        &&& running
    }
}

pub open spec fn attachment_settled_rule(stored: SettledStartup<'_>, fence: u64, operation: &str, result: bool) -> bool {
    result == {
        &&& stored.lease_fence == Some(fence)
        &&& !stored.lease_has_operation
        &&& stored.settled_fence == Some(fence)
        &&& stored.settled_operation matches Some(settled)
        &&& settled@ == operation@
    }
}

pub open spec fn attachment_named(stored: Option<&str>, expected: &str) -> bool {
    stored matches Some(kept) && kept@ == expected@
}

pub open spec fn attachment_receipt_rule(stored: StartupReceipt<'_>, claimed: ClaimedStartup<'_>, result: bool) -> bool {
    result == {
        &&& attachment_named(stored.operation, claimed.operation)
        &&& attachment_named(stored.member, claimed.member)
        &&& stored.epoch == Some(claimed.epoch)
        &&& stored.fence == Some(claimed.fence)
        &&& attachment_named(stored.created_at, claimed.created_at)
        &&& attachment_named(stored.request, claimed.request)
    }
}

pub open spec fn attachment_target_rule(sent: OpenTarget<'_>, expected: OpenTarget<'_>, result: bool) -> bool {
    result == {
        &&& sent.fence == expected.fence
        &&& sent.sandbox@ == expected.sandbox@
        &&& sent.generation == expected.generation
        &&& sent.boot@ == expected.boot@
        &&& sent.home@ == expected.home@
        &&& expected.workspace matches Some(workspace)
        &&& attachment_named(sent.workspace, workspace)
    }
}

pub open spec fn attachment_proved_rule(receipt: bool, target: bool, repeated: RepeatedValues, result: bool) -> bool {
    result == {
        &&& receipt && target
        &&& repeated.worktree && repeated.first_command
        &&& repeated.first_command_hold && repeated.proof
    }
}

pub open spec fn attachment_workspace_rule(ready: bool, stored: &str, sandbox: &str, result: bool) -> bool {
    result == (ready && stored@ == sandbox@)
}

pub open spec fn attachment_worktree_rule(ready: bool, stored: WorktreeParents<'_>, expected: WorktreeParents<'_>, result: bool) -> bool {
    result == {
        &&& ready
        &&& stored.sandbox@ == expected.sandbox@
        &&& stored.workspace@ == expected.workspace@
        &&& expected.agent matches Some(agent)
        &&& attachment_named(stored.agent, agent)
    }
}

pub open spec fn attachment_tree_rule(stored: (&str, &str, &str), proved: (&str, &str, &str), result: bool) -> bool {
    result == (stored.0@ == proved.0@ && stored.1@ == proved.1@ && stored.2@ == proved.2@)
}

pub open spec fn attachment_output_rule(same_agent: bool, checkpoint: u64, generation: u64, reopened: bool, provision: u64, result: bool) -> bool {
    result == {
        &&& same_agent
        &&& checkpoint == generation
        &&& reopened ==> checkpoint >= provision
    }
}

pub open spec fn attachment_pinned_rule(pinned: Option<u128>, observed: u128, result: bool) -> bool {
    result == (pinned is None || pinned == Some(observed))
}

pub open spec fn attachment_sandbox_rule(active: bool, runtime: bool, result: bool) -> bool {
    result == (active && runtime)
}

pub open spec fn attachment_owner_rule(check: Option<Result<(), OwnershipError>>, result: Result<bool, OwnershipError>) -> bool {
    match check {
        None => result == Ok::<bool, OwnershipError>(false),
        Some(Ok(())) => result == Ok::<bool, OwnershipError>(true),
        Some(Err(error)) => result == if error is Stale { Ok::<bool, OwnershipError>(false) } else { Err::<bool, OwnershipError>(error) },
    }
}

pub open spec fn attachment_release_rule(released: Option<bool>, result: bool) -> bool {
    result == (released is None || released == Some(true))
}

} // verus!
