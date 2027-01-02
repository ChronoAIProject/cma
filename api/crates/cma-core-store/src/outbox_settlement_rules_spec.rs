verus! {

pub open spec fn unreserved_link_matches(
    fence: u64,
    recorded: &RetireLink,
    operation_valid: bool,
    requested: Option<&RetireLink>,
) -> bool {
    fence < recorded.fence && operation_valid
        && (requested matches Some(wanted) ==> (
            wanted.fence == recorded.fence && wanted.op_id@ == recorded.op_id@
        ))
}

pub open spec fn reference_settlement_rule<T>(
    stage: ReferenceSettlementStage<'_, T>,
    action: ReferenceSettlementAction<'_, T>,
) -> bool {
    match stage {
        ReferenceSettlementStage::Phase(phase) =>
            if phase is Settled { action is ValidateState } else { action is Pending },
        ReferenceSettlementStage::StateValid(valid) =>
            if valid { action is ReadSourceKey } else { action is Pending },
        ReferenceSettlementStage::SourceKey(key) => match key {
            Some(key) => action matches ReferenceSettlementAction::ReadSource(actual) && actual == key,
            None => action is ReadResolution,
        },
        ReferenceSettlementStage::SourceLinked(linked) =>
            if (linked matches Some(valid) && valid) { action is ReadResolution } else { action is Pending },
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
            Some(row) => action matches ReferenceSettlementAction::DecodeTransferredSuccessor(actual)
                && actual == row,
            None => action is Pending,
        },
        ReferenceSettlementStage::TransferredSourceLinked(linked) =>
            if linked { action is ReadExternalReceipt } else { action is Pending },
        ReferenceSettlementStage::NeverReservedKind(kind) =>
            if kind is CredentialRevoke { action is VerifyNeverReservedMint } else { action is Pending },
        ReferenceSettlementStage::NeverReservedMint(found) =>
            if found { action is ReadNeverReservedPrepared } else { action is Pending },
        ReferenceSettlementStage::NeverReservedPrepared(prepared, link) => {
            if prepared {
                action is Pending
            } else {
                match link {
                    Some(link) => action matches ReferenceSettlementAction::VerifyNeverReservedLink(actual)
                        && actual == link,
                    None => action is Settled,
                }
            }
        },
        ReferenceSettlementStage::NeverReservedLink { original_fence, recorded, operation_valid, requested } =>
            if unreserved_link_matches(original_fence, recorded, operation_valid, requested) {
                action is Settled
            } else {
                action is Pending
            },
    }
}

pub open spec fn transferred_debt_authority_rule(
    destination: Option<SettlementAuthority<'_>>,
    recorded: &RetireLink,
    requested: Option<(SettlementAuthority<'_>, bool)>,
    valid: bool,
) -> bool {
    let eligible = destination matches Some(to) && to.fence == recorded.fence
        && to.op_id@ == recorded.op_id@
        && (requested matches Some((wanted, same_resource)) ==> (
            wanted.fence == recorded.fence && wanted.op_id@ == recorded.op_id@
                && same_resource && wanted.owner_id@ == to.owner_id@ && wanted.sandbox_id@ == to.sandbox_id@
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
