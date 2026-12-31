use cma_api_rest::export_package_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_export_turn(turn: ExportTurn<'_>, retained: Option<bool>) {
    let result = export_turn(turn, retained);
    assert(result.additional_output_retained == (retained == Some(true))); // checks export_turn_rule with export_package_client::check_export_turn in export_package_keeps_turn_and_refusal_projections
    assert(result.finished_at.is_none() <==> turn is Active);
    let active = export_turn(ExportTurn::Active, None);
    let interrupted = export_turn(ExportTurn::Interrupted("fixture-time"), Some(true));
    assert(!active.known_output_gap && active.outcome == "active" && active.finished_at.is_none());
    assert(interrupted.finished_at == Some("fixture-time") && interrupted.outcome == "interrupted" && interrupted.additional_output_retained);
}

pub fn check_export_role(role: ExportRole) {
    let result = export_role(role);
    assert(role is Owner ==> result == "user"); // checks export_role_rule with export_package_client::check_export_role in export_package_keeps_turn_and_refusal_projections
    let user = export_role(ExportRole::Owner);
    let assistant = export_role(ExportRole::Agent);
    assert(user == "user" && assistant == "assistant");
}

pub fn check_record_failure(is_io: bool) {
    let result = export_record_failure(is_io);
    assert(is_io ==> result == RecordWriteError::DeliveryLimit); // checks export_record_failure_rule with export_package_client::check_record_failure in export_package_keeps_turn_and_refusal_projections
    let oversized = export_record_failure(true);
    let unavailable = export_record_failure(false);
    assert(oversized == RecordWriteError::DeliveryLimit && unavailable == RecordWriteError::Unavailable);
}

pub fn check_record_count(count: usize) {
    if count < usize::MAX {
        let result = export_record_count(count);
        assert(result as int == count as int + 1); // checks export_record_count_rule with export_package_client::check_record_count in export_package_keeps_turn_and_refusal_projections
    }
    let first = export_record_count(0);
    let next = export_record_count(981);
    assert(first == 1 && next == 982);
}

pub fn check_export_deadline(observed: Result<Result<u16,u8>,u32>) {
    let result = export_deadline(observed, 7u8);
    assert(observed is Err ==> result == Err(7u8)); // checks export_deadline_rule with export_package_client::check_export_deadline in export_package_keeps_turn_and_refusal_projections
    let accepted = export_deadline(Ok::<_,u32>(Ok::<_,u8>(17u16)), 7u8);
    let refused = export_deadline(Err::<Result<u16,u8>,u32>(99), 7u8);
    assert(accepted == Ok(17) && refused == Err(7));
}

pub fn check_export_refusal(reason: ExportRefusal<u8>) {
    let result = export_refusal(reason);
    assert(reason is OwnerSessionRequired ==> result == Ok((403, "privacy_export_owner_session_required", "Sign in as the personal owner to export account data."))); // checks export_refusal_rule with export_package_client::check_export_refusal in export_package_keeps_turn_and_refusal_projections
    let missing = export_refusal(ExportRefusal::Read(31u8));
    let changed = export_refusal(ExportRefusal::<u8>::SourceChanged);
    assert(missing == Err(31) && changed == Ok((409, "privacy_export_source_changed", "The export source changed. Start a fresh export.")));
}

}
