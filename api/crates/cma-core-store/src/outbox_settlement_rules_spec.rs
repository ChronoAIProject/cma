use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn unreserved_link_matches(
    fence: u64,
    recorded: (u64, &str),
    requested: Option<(u64, &str)>,
) -> bool {
    let operation = recorded.1@;
    fence < recorded.0
        && (exists|i: int| 0 <= i < operation.len() && !(#[trigger] operation[i]).is_whitespace())
        && (forall|i: int| 0 <= i < recorded.1.spec_bytes().len()
            ==> !#[trigger] crate::agent_access_requests::owner_authority::encoded_control_at(recorded.1.spec_bytes(), i))
        && (requested matches Some(wanted) ==> (
            wanted.0 == recorded.0 && wanted.1@ == recorded.1@
        ))
}

pub open spec fn reference_settlement_rule<T, E>(
    stage: ReferenceSettlementStage<'_, T, E>,
    action: ReferenceSettlementAction<'_, T, E>,
) -> bool {
    match stage {
        ReferenceSettlementStage::Phase(phase) =>
            if phase is Settled { action is ValidateState } else { action is Pending },
        ReferenceSettlementStage::State(state) =>
            if state is Ok { action is ReadSourceKey } else { action is Pending },
        ReferenceSettlementStage::SourceKey(key) => match key {
            Some(key) => action matches ReferenceSettlementAction::ReadSource(actual) && actual == key,
            None => action is ReadResolution,
        },
        ReferenceSettlementStage::SourceRead(read) => match read {
            Ok(Some(source)) => action matches ReferenceSettlementAction::CheckSource(actual) && actual == source,
            Ok(None) => action is Pending,
            Err(error) => action matches ReferenceSettlementAction::ReadFailed(actual) && actual == error,
        },
        ReferenceSettlementStage::SourceLinked(linked) =>
            if (linked matches Ok(valid) && valid) { action is ReadResolution } else { action is Pending },
        ReferenceSettlementStage::Resolution(resolution) => match resolution {
            Some(GuardResolution::GuardClearedOnSuccess) => action is ReadSuccessfulSuccessor,
            Some(GuardResolution::DispatchNeverReserved { retirement }) =>
                action matches ReferenceSettlementAction::ReadNeverReservedPayload(link)
                    && (match retirement {
                        Some(expected) => link matches Some(actual) && actual == expected,
                        None => link.is_none(),
                    }),
            Some(GuardResolution::TransferredTo { retirement, successor_key }) =>
                action matches ReferenceSettlementAction::ReadTransferred(link, key)
                    && link == retirement && key@ == successor_key@,
            Some(GuardResolution::RollbackActivated) | None => action is ReadExternalReceipt,
        },
        ReferenceSettlementStage::SuccessfulSuccessor(successor) => match successor {
            Some(row) => action matches ReferenceSettlementAction::DecodeSuccessfulSuccessor(actual)
                && actual == row,
            None => action is Pending,
        },
        ReferenceSettlementStage::TransferredSuccessor(successor) => match successor {
            Ok(Some(row)) => action matches ReferenceSettlementAction::DecodeTransferredSuccessor(actual)
                && actual == row,
            Ok(None) => action is Pending,
            Err(error) => action matches ReferenceSettlementAction::ReadFailed(actual) && actual == error,
        },
        ReferenceSettlementStage::TransferredSourceLinked(linked) =>
            if (linked matches Ok(valid) && valid) { action is ReadExternalReceipt } else { action is Pending },
        ReferenceSettlementStage::NeverReservedKind(kind) =>
            if kind is CredentialRevoke { action is VerifyNeverReservedMint } else { action is Pending },
        ReferenceSettlementStage::NeverReservedMint(found) =>
            if (found matches Some(Some(_))) { action is ReadNeverReservedPrepared } else { action is Pending },
        ReferenceSettlementStage::NeverReservedPrepared(prepared, link) => {
            if prepared.is_some() {
                action is Pending
            } else {
                match link {
                    Some(link) => action matches ReferenceSettlementAction::VerifyNeverReservedLink(actual)
                        && actual == link,
                    None => action is Settled,
                }
            }
        },
        ReferenceSettlementStage::NeverReservedLink { original_fence, recorded, requested } =>
            if unreserved_link_matches(original_fence, recorded, requested) {
                action is Settled
            } else {
                action is Pending
            },
    }
}

pub open spec fn outbox_mint_guard_rule(
    resource: SettlementResource<'_>, fields: usize, observed: Option<&str>,
    expected: &str, key: Option<&str>,
) -> bool {
    if resource is Sandbox && fields == 1 && (observed matches Some(value) && value@ == expected@) {
        key == observed
    } else {
        key.is_none()
    }
}

pub open spec fn settlement_resource_matches(first: SettlementResource<'_>, second: SettlementResource<'_>) -> bool {
    match (first, second) {
        (SettlementResource::Sandbox(x), SettlementResource::Sandbox(y))
        | (SettlementResource::Workspace(x), SettlementResource::Workspace(y))
        | (SettlementResource::Agent(x), SettlementResource::Agent(y)) => x@ == y@,
        _ => (first is Sandbox && second is Sandbox)
            || (first is Workspace && second is Workspace)
            || (first is Agent && second is Agent),
    }
}

pub open spec fn transferred_debt_authority_rule(
    destination: Option<SettlementAuthority<'_>>,
    recorded: &RetireLink,
    requested: Option<SettlementAuthority<'_>>,
    valid: bool,
) -> bool {
    let eligible = destination matches Some(to) && to.fence == recorded.fence
        && to.op_id@ == recorded.op_id@
        && (requested matches Some(wanted) ==> (
            wanted.fence == recorded.fence && wanted.op_id@ == recorded.op_id@
                && settlement_resource_matches(wanted.resource, to.resource) && wanted.owner_id@ == to.owner_id@ && wanted.sandbox_id@ == to.sandbox_id@
        ));
    valid <==> eligible
}

pub open spec fn retirement_pool_debt_cursor_rule<T, E>(
    observation: PoolDebtCursorObservation<T, E>,
    action: PoolDebtCursorAction<T, E>,
) -> bool {
    match observation {
        PoolDebtCursorObservation::Next(Ok(row)) => match row {
            Some(row) => action matches PoolDebtCursorAction::Check(actual) && actual == row,
            None => action is Clear,
        },
        PoolDebtCursorObservation::Checked(Ok(settled)) =>
            if settled { action is ReadNext } else { action is Pending },
        PoolDebtCursorObservation::Next(Err(reason)) | PoolDebtCursorObservation::Checked(Err(reason)) =>
            action matches PoolDebtCursorAction::Refused(actual) && actual == reason,
    }
}

}
