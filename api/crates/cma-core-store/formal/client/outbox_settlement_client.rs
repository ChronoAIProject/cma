use cma_core_store::outbox_debt_state::{GuardResolution, RetireLink};
use cma_core_store::outbox_settlement_rules::*;
use cma_types::operation_keys::{CompensationDebtKind, OutboxStatus};
use vstd::prelude::*;

verus! {

pub fn reference_evidence(
    recorded: &RetireLink,
    other: &RetireLink,
    source_key: &str,
    successor: u64,
    original_fence: u64,
    kind: CompensationDebtKind,
    transfer_resolution: &GuardResolution,
) {
    use ReferenceSettlementAction as Action;
    use ReferenceSettlementStage as Stage;
    let pending = reference_settlement_action::<u64>(Stage::Phase(OutboxStatus::Pending));
    let settled = reference_settlement_action::<u64>(Stage::Phase(OutboxStatus::Settled));
    let invalid_state = reference_settlement_action::<u64>(Stage::StateValid(false));
    let valid_state = reference_settlement_action::<u64>(Stage::StateValid(true));
    let source = reference_settlement_action::<u64>(Stage::SourceKey(Some(source_key)));
    let unlinked = reference_settlement_action::<u64>(Stage::SourceKey(None));
    let bad_link = reference_settlement_action::<u64>(Stage::SourceLinked(Some(false)));
    let good_link = reference_settlement_action::<u64>(Stage::SourceLinked(Some(true)));
    let missing_link = reference_settlement_action::<u64>(Stage::SourceLinked(None));
    let good_resolution = GuardResolution::GuardClearedOnSuccess;
    let cleared = reference_settlement_action::<u64>(Stage::Resolution(Some(&good_resolution)));
    let rollback_resolution = GuardResolution::RollbackActivated;
    let rollback = reference_settlement_action::<u64>(Stage::Resolution(Some(&rollback_resolution)));
    let external = reference_settlement_action::<u64>(Stage::Resolution(None));
    let transfer = reference_settlement_action::<u64>(Stage::Resolution(Some(transfer_resolution)));
    let never_resolution = GuardResolution::DispatchNeverReserved { retirement: None };
    let never = reference_settlement_action::<u64>(Stage::Resolution(Some(&never_resolution)));
    let missing_successor = reference_settlement_action::<u64>(Stage::SuccessfulSuccessor(None));
    let found_successor = reference_settlement_action(Stage::SuccessfulSuccessor(Some(successor)));
    let missing_transfer = reference_settlement_action::<u64>(Stage::TransferredSuccessor(None));
    let found_transfer = reference_settlement_action(Stage::TransferredSuccessor(Some(successor)));
    let invalid_transfer = reference_settlement_action::<u64>(Stage::TransferredSourceLinked(false));
    let validated_transfer = reference_settlement_action::<u64>(Stage::TransferredSourceLinked(true));
    let mint_kind = reference_settlement_action::<u64>(Stage::NeverReservedKind(kind));
    let no_mint = reference_settlement_action::<u64>(Stage::NeverReservedMint(false));
    let mint = reference_settlement_action::<u64>(Stage::NeverReservedMint(true));
    let prepared = reference_settlement_action::<u64>(Stage::NeverReservedPrepared(true, None));
    let no_retire = reference_settlement_action::<u64>(Stage::NeverReservedPrepared(false, None));
    let linked = reference_settlement_action::<u64>(Stage::NeverReservedPrepared(false, Some(recorded)));
    let tied = reference_settlement_action::<u64>(Stage::NeverReservedLink {
        original_fence: recorded.fence, recorded, operation_valid: true, requested: None,
    });
    let malformed = reference_settlement_action::<u64>(Stage::NeverReservedLink {
        original_fence, recorded, operation_valid: false, requested: None,
    });
    let scoped = reference_settlement_action::<u64>(Stage::NeverReservedLink {
        original_fence, recorded, operation_valid: true, requested: Some(other),
    });
    let ghost exact = {
        &&& pending is Pending && settled is ValidateState
        &&& invalid_state is Pending && valid_state is ReadSourceKey
        &&& (source matches Action::ReadSource(actual) && actual == source_key)
        &&& unlinked is ReadResolution && bad_link is Pending && missing_link is Pending && good_link is ReadResolution
        &&& cleared is ReadSuccessfulSuccessor && rollback is ReadExternalReceipt && external is ReadExternalReceipt
        &&& (transfer_resolution matches GuardResolution::TransferredTo { retirement, successor_key } ==>
            (transfer matches Action::ReadTransferred(link, key) && link == retirement && key@ == successor_key@))
        &&& (never matches Action::ReadNeverReservedPayload(link) && link.is_none())
        &&& missing_successor is Pending
        &&& (found_successor matches Action::DecodeSuccessfulSuccessor(row) && row == successor)
        &&& missing_transfer is Pending && invalid_transfer is Pending && validated_transfer is ReadExternalReceipt
        &&& (found_transfer matches Action::DecodeTransferredSuccessor(row) && row == successor)
        &&& (if kind is CredentialRevoke { mint_kind is VerifyNeverReservedMint } else { mint_kind is Pending })
        &&& no_mint is Pending && mint is ReadNeverReservedPrepared
        &&& prepared is Pending && no_retire is Settled
        &&& (linked matches Action::VerifyNeverReservedLink(actual) && actual == recorded)
        &&& tied is Pending && malformed is Pending
        &&& (if original_fence < recorded.fence && other.fence == recorded.fence && other.op_id@ == recorded.op_id@ {
            scoped is Settled
        } else {
            scoped is Pending
        })
    };
    assert(exact); // checks reference_settlement_rule with outbox_settlement_client::reference_evidence in outbox_settlement::reference_requires_the_original_settlement_evidence
}

pub fn successor_authority(recorded: &RetireLink, to: SettlementAuthority<'_>, asked: SettlementAuthority<'_>) {
    let actual = transferred_debt_authority(Some(to), recorded, Some((asked, true)));
    let wrong_resource = transferred_debt_authority(Some(to), recorded, Some((asked, false)));
    let absent = transferred_debt_authority(None, recorded, None);
    let unscoped = transferred_debt_authority(Some(to), recorded, None);
    let ghost destination = to.fence == recorded.fence && to.op_id@ == recorded.op_id@;
    let ghost requested = asked.fence == to.fence && asked.op_id@ == to.op_id@
        && asked.owner_id@ == to.owner_id@ && asked.sandbox_id@ == to.sandbox_id@;
    let ghost exact = !absent && !wrong_resource && (unscoped <==> destination)
        && (actual <==> (destination && requested));
    assert(exact); // checks transferred_debt_authority_rule with outbox_settlement_client::successor_authority in outbox_settlement::transferred_reference_requires_exact_scoped_destination
}

pub fn pool_cursor(row: u64, read_error: u8, settlement_error: u8) {
    use PoolDebtCursorAction as Action;
    use PoolDebtCursorObservation as Observation;
    let next = retirement_pool_debt_cursor::<u64, u8>(Observation::Next(Ok(Some(row))));
    let end = retirement_pool_debt_cursor::<u64, u8>(Observation::Next(Ok(None)));
    let settled = retirement_pool_debt_cursor::<u64, u8>(Observation::Checked(Ok(true)));
    let pending = retirement_pool_debt_cursor::<u64, u8>(Observation::Checked(Ok(false)));
    let cursor_failed = retirement_pool_debt_cursor::<u64, u8>(Observation::Next(Err(read_error)));
    let check_failed = retirement_pool_debt_cursor::<u64, u8>(Observation::Checked(Err(settlement_error)));
    let ghost exact = (next matches Action::Check(actual) && actual == row)
        && end is Clear && settled is ReadNext && pending is Pending
        && (cursor_failed matches Action::Refused(actual) && actual == read_error)
        && (check_failed matches Action::Refused(actual) && actual == settlement_error);
    assert(exact); // checks retirement_pool_debt_cursor_rule with outbox_settlement_client::pool_cursor in outbox_settlement::pool_cursor_checks_every_row_until_first_pending_or_failure
}

}
