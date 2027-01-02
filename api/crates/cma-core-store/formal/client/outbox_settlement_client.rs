use cma_core_store::outbox_debt_state::{GuardResolution, RetireLink};
use cma_core_store::outbox_settlement_rules::*;
use cma_types::operation_keys::{CompensationDebtKind, OutboxStatus};
use vstd::prelude::*;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub fn reference_evidence(
    recorded: &RetireLink,
    other: &RetireLink,
    source_key: &str,
    successor: u64,
    original_fence: u64,
    kind: CompensationDebtKind,
    transfer_resolution: &GuardResolution,
    guard_error: u8,
    read_error: u8,
    valid_operation: &str,
    blank_operation: &str,
    control_operation: &str,
) {
    use ReferenceSettlementAction as Action;
    use ReferenceSettlementStage as Stage;
    let pending = reference_settlement_action::<u64, u8>(Stage::Phase(OutboxStatus::Pending));
    let settled = reference_settlement_action::<u64, u8>(Stage::Phase(OutboxStatus::Settled));
    let invalid_state = reference_settlement_action::<u64, u8>(Stage::State(Err(guard_error)));
    let valid_state = reference_settlement_action::<u64, u8>(Stage::State(Ok(())));
    let source = reference_settlement_action::<u64, u8>(Stage::SourceKey(Some(source_key)));
    let unlinked = reference_settlement_action::<u64, u8>(Stage::SourceKey(None));
    let bad_link = reference_settlement_action::<u64, u8>(Stage::SourceLinked(Ok(false)));
    let good_link = reference_settlement_action::<u64, u8>(Stage::SourceLinked(Ok(true)));
    let missing_link = reference_settlement_action::<u64, u8>(Stage::SourceRead(Ok(None)));
    let failed_guard = reference_settlement_action::<u64, u8>(Stage::SourceLinked(Err(guard_error)));
    let failed_read = reference_settlement_action::<u64, u8>(Stage::SourceRead(Err(read_error)));
    let read_source = reference_settlement_action::<u64, u8>(Stage::SourceRead(Ok(Some(successor))));
    let good_resolution = GuardResolution::GuardClearedOnSuccess;
    let cleared = reference_settlement_action::<u64, u8>(Stage::Resolution(Some(&good_resolution)));
    let rollback_resolution = GuardResolution::RollbackActivated;
    let rollback = reference_settlement_action::<u64, u8>(Stage::Resolution(Some(&rollback_resolution)));
    let external = reference_settlement_action::<u64, u8>(Stage::Resolution(None));
    let transfer = reference_settlement_action::<u64, u8>(Stage::Resolution(Some(transfer_resolution)));
    let never_resolution = GuardResolution::DispatchNeverReserved { retirement: None };
    let never = reference_settlement_action::<u64, u8>(Stage::Resolution(Some(&never_resolution)));
    let missing_successor = reference_settlement_action::<u64, u8>(Stage::SuccessfulSuccessor(None));
    let found_successor = reference_settlement_action::<u64, u8>(Stage::SuccessfulSuccessor(Some(successor)));
    let missing_transfer = reference_settlement_action::<u64, u8>(Stage::TransferredSuccessor(Ok(None)));
    let found_transfer = reference_settlement_action::<u64, u8>(Stage::TransferredSuccessor(Ok(Some(successor))));
    let invalid_transfer = reference_settlement_action::<u64, u8>(Stage::TransferredSourceLinked(Ok(false)));
    let validated_transfer = reference_settlement_action::<u64, u8>(Stage::TransferredSourceLinked(Ok(true)));
    let reverse_error = reference_settlement_action::<u64, u8>(Stage::TransferredSourceLinked(Err(guard_error)));
    let transfer_read_error = reference_settlement_action::<u64, u8>(Stage::TransferredSuccessor(Err(read_error)));
    let mint_kind = reference_settlement_action::<u64, u8>(Stage::NeverReservedKind(kind));
    let no_origin = reference_settlement_action::<u64, u8>(Stage::NeverReservedMint(None));
    let no_mint = reference_settlement_action::<u64, u8>(Stage::NeverReservedMint(Some(None)));
    let mint = reference_settlement_action::<u64, u8>(Stage::NeverReservedMint(Some(Some(source_key))));
    let prepared = reference_settlement_action::<u64, u8>(Stage::NeverReservedPrepared(Some(successor), None));
    let no_retire = reference_settlement_action::<u64, u8>(Stage::NeverReservedPrepared(None, None));
    let linked = reference_settlement_action::<u64, u8>(Stage::NeverReservedPrepared(None, Some(recorded)));
    let tied = reference_settlement_action::<u64, u8>(Stage::NeverReservedLink {
        original_fence: recorded.fence, recorded: (recorded.fence, recorded.op_id.as_str()), requested: None,
    });
    let scoped = reference_settlement_action::<u64, u8>(Stage::NeverReservedLink {
        original_fence, recorded: (recorded.fence, recorded.op_id.as_str()), requested: Some((other.fence, other.op_id.as_str())),
    });
    let wrong_fence = reference_settlement_action::<u64, u8>(Stage::NeverReservedLink {
        original_fence: recorded.fence, recorded: (recorded.fence, recorded.op_id.as_str()), requested: Some((other.fence, other.op_id.as_str())),
    });
    let valid_link = reference_settlement_action::<u64, u8>(Stage::NeverReservedLink {
        original_fence: 8, recorded: (9, valid_operation), requested: Some((9, valid_operation)),
    });
    let blank_link = reference_settlement_action::<u64, u8>(Stage::NeverReservedLink {
        original_fence: 8, recorded: (9, blank_operation), requested: None,
    });
    let control_link = reference_settlement_action::<u64, u8>(Stage::NeverReservedLink {
        original_fence: 8, recorded: (9, control_operation), requested: None,
    });
    let ghost has_name = exists|i: int| 0 <= i < valid_operation@.len()
        && !(#[trigger] valid_operation@[i]).is_whitespace();
    let ghost clean_name = forall|i: int| 0 <= i < valid_operation.spec_bytes().len()
        ==> !#[trigger] cma_core_store::agent_access_requests::owner_authority::encoded_control_at(valid_operation.spec_bytes(), i);
    let ghost only_whitespace = forall|i: int| 0 <= i < blank_operation@.len()
        ==> (#[trigger] blank_operation@[i]).is_whitespace();
    let ghost contains_control = exists|i: int| 0 <= i < control_operation.spec_bytes().len()
        && #[trigger] cma_core_store::agent_access_requests::owner_authority::encoded_control_at(control_operation.spec_bytes(), i);
    let ghost exact = {
        &&& (valid_link is Settled <==> has_name && clean_name)
        &&& (only_whitespace ==> blank_link is Pending)
        &&& (contains_control ==> control_link is Pending)
        &&& pending is Pending && settled is ValidateState
        &&& invalid_state is Pending && valid_state is ReadSourceKey
        &&& (source matches Action::ReadSource(actual) && actual == source_key)
        &&& unlinked is ReadResolution && bad_link is Pending && missing_link is Pending && good_link is ReadResolution
        &&& failed_guard is Pending && reverse_error is Pending
        &&& (read_source matches Action::CheckSource(row) && row == successor)
        &&& (failed_read matches Action::ReadFailed(error) && error == read_error)
        &&& (transfer_read_error matches Action::ReadFailed(error) && error == read_error)
        &&& cleared is ReadSuccessfulSuccessor && rollback is ReadExternalReceipt && external is ReadExternalReceipt
        &&& (transfer_resolution matches GuardResolution::TransferredTo { retirement, successor_key } ==>
            (transfer matches Action::ReadTransferred(link, key) && link == retirement && key@ == successor_key@))
        &&& (never matches Action::ReadNeverReservedPayload(link) && link.is_none())
        &&& missing_successor is Pending
        &&& (found_successor matches Action::DecodeSuccessfulSuccessor(row) && row == successor)
        &&& missing_transfer is Pending && invalid_transfer is Pending && validated_transfer is ReadExternalReceipt
        &&& (found_transfer matches Action::DecodeTransferredSuccessor(row) && row == successor)
        &&& (if kind is CredentialRevoke { mint_kind is VerifyNeverReservedMint } else { mint_kind is Pending })
        &&& no_origin is Pending && no_mint is Pending && mint is ReadNeverReservedPrepared
        &&& prepared is Pending && no_retire is Settled
        &&& (linked matches Action::VerifyNeverReservedLink(actual) && actual == recorded)
        &&& tied is Pending && wrong_fence is Pending
        &&& (scoped is Settled ==> original_fence < recorded.fence
            && other.fence == recorded.fence && other.op_id@ == recorded.op_id@)
    };
    assert(exact); // checks reference_settlement_rule with outbox_settlement_client::reference_evidence in outbox_settlement::reference_requires_the_original_settlement_evidence
}

pub fn successor_authority(
    recorded: &RetireLink, to: SettlementAuthority<'_>, asked: SettlementAuthority<'_>,
    resource_id: &str, other_id: &str,
) {
    let actual = transferred_debt_authority(Some(to), recorded, Some(asked));
    let destination = SettlementAuthority { resource: SettlementResource::Sandbox(resource_id), ..to };
    let foreign_kind = SettlementAuthority { resource: SettlementResource::Agent(resource_id), ..destination };
    let foreign_id = SettlementAuthority { resource: SettlementResource::Sandbox(other_id), ..destination };
    let wrong_kind = transferred_debt_authority(Some(destination), recorded, Some(foreign_kind));
    let wrong_text = transferred_debt_authority(Some(destination), recorded, Some(foreign_id));
    let absent = transferred_debt_authority(None, recorded, None);
    let unscoped = transferred_debt_authority(Some(to), recorded, None);
    let ghost scope = match (to.resource, asked.resource) {
        (SettlementResource::Sandbox(to), SettlementResource::Sandbox(asked))
        | (SettlementResource::Workspace(to), SettlementResource::Workspace(asked))
        | (SettlementResource::Agent(to), SettlementResource::Agent(asked)) => to@ == asked@,
        _ => !(to.resource is Sandbox || to.resource is Workspace || to.resource is Agent),
    };
    let ghost link = to.fence == recorded.fence && to.op_id@ == recorded.op_id@;
    let ghost requested = asked.fence == to.fence && asked.op_id@ == to.op_id@
        && asked.owner_id@ == to.owner_id@ && asked.sandbox_id@ == to.sandbox_id@ && scope;
    let ghost exact = !absent && !wrong_kind && (wrong_text ==> resource_id@ == other_id@)
        && (unscoped <==> link) && (actual <==> (link && requested));
    assert(exact); // checks transferred_debt_authority_rule with outbox_settlement_client::successor_authority in outbox_settlement::transferred_reference_requires_exact_scoped_destination
}

pub fn mint_key(resource_id: &str, issued: &str, stored: &str) {
    let exact = outbox_mint_guard_key(SettlementResource::Sandbox(resource_id), 1, Ok::<&str, u8>(issued), issued);
    let wrong = outbox_mint_guard_key(SettlementResource::Sandbox(resource_id), 1, Ok::<&str, u8>(stored), issued);
    let agent = outbox_mint_guard_key(SettlementResource::Agent(resource_id), 1, Ok::<&str, u8>(issued), issued);
    let extra = outbox_mint_guard_key(SettlementResource::Sandbox(resource_id), 2, Ok::<&str, u8>(issued), issued);
    let missing = outbox_mint_guard_key(SettlementResource::Sandbox(resource_id), 1, Err(1u8), issued);
    let wrong_type = outbox_mint_guard_key(SettlementResource::Sandbox(resource_id), 1, Err(2u8), issued);
    let ghost qualified = exact == Some(issued) && agent is None && extra is None && missing is None && wrong_type is None
        && (if issued@ == stored@ { wrong == Some(stored) } else { wrong is None });
    assert(qualified); // checks outbox_mint_guard_rule with outbox_settlement_client::mint_key in outbox_settlement::mint_key_retains_the_exact_original_sandbox_issuance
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
