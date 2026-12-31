use cma_api_rest::admin_access_rules::*;
use vstd::prelude::*;
use vstd::string::{is_ascii_spec_bytes, StringSliceAdditionalSpecFns};

verus! {

pub fn check_command_admission(authority: Result<(),u16>, body: Result<u32,u16>, service: Option<u64>) {
    let decision = command_admission(authority, body, service);
    assert(authority is Err ==> decision == Err(CommandAdmissionError::Authority(authority->Err_0))); // checks command_admission_rule with admin_access_client::check_command_admission in admin_access_keeps_operator_identity_and_audit_visibility
    assert(authority is Ok && body is Err ==> decision == Err(CommandAdmissionError::Body(body->Err_0)));
    let accepted = command_admission(Ok::<(),u16>(()), Ok::<u32,u16>(13), Some(45u64));
    let refused = command_admission(Err(9u16), Err::<u32,u16>(7), None::<u64>);
    assert(accepted == Ok((13,45)) && refused == Err(CommandAdmissionError::Authority(9)));
}

pub fn check_runtime_observer(authority: Result<(),u8>, service: Option<u32>) {
    let observed = runtime_observer(authority, service);
    assert(authority is Ok ==> observed == Ok(service)); // checks runtime_observer_rule with admin_access_client::check_runtime_observer in admin_access_keeps_operator_identity_and_audit_visibility
    assert(authority is Err ==> observed == Err(authority->Err_0));
    let accepted = runtime_observer(Ok::<(),u8>(()), None::<u32>);
    let refused = runtime_observer(Err(12u8), Some(11u32));
    assert(accepted == Ok(None) && refused == Err(12));
}

pub fn check_runtime_switch_caller(subject: &str, grants: &[u8], context: Option<(&str, &[u8], RuntimeSwitchSource)>) {
    let allowed = runtime_switch_caller(subject, grants, context);
    assert(allowed ==> context.is_some() && grants@ == context.unwrap().1@); // checks runtime_switch_caller_rule with admin_access_client::check_runtime_switch_caller in admin_access_keeps_operator_identity_and_audit_visibility
    assert(allowed ==> subject@ == context.unwrap().0@);
    let retained = runtime_switch_caller(subject, grants, Some((subject, grants, RuntimeSwitchSource::Retained)));
    let delegated = runtime_switch_caller(subject, grants, Some((subject, grants, RuntimeSwitchSource::Delegated)));
    assert(retained && !delegated);
}

pub fn check_runtime_reader(reader: Option<u8>) {
    let result = runtime_switch_reader(reader);
    assert(result == reader.is_some()); // checks runtime_switch_reader_rule with admin_access_client::check_runtime_reader in admin_access_keeps_operator_identity_and_audit_visibility
    let admitted = runtime_switch_reader(Some(11u8));
    let absent = runtime_switch_reader::<u8>(None);
    assert(admitted && !absent);
}

pub fn check_switch_oversize(status: u16) {
    let result = switch_oversize(status);
    assert(result == (status == 413)); // checks switch_oversize_rule with admin_access_client::check_switch_oversize in admin_access_keeps_operator_identity_and_audit_visibility
    let admitted = switch_oversize(413);
    let refused = switch_oversize(422);
    assert(admitted && !refused);
}

pub fn check_switch_receipt(operation: Result<u16,u8>, epoch: Result<u32,u8>) {
    let result = switch_receipt_id(operation, epoch);
    assert(result.is_some() ==> result.unwrap().0 == operation->Ok_0 && result.unwrap().1 == epoch->Ok_0); // checks switch_receipt_id_rule with admin_access_client::check_switch_receipt in admin_access_keeps_operator_identity_and_audit_visibility
    assert(result.is_none() <==> operation is Err || epoch is Err);
    let accepted = switch_receipt_id(Ok::<u16,u8>(17), Ok::<u32,u8>(19));
    let refused = switch_receipt_id(Err::<u16,u8>(17), Ok::<u32,u8>(19));
    assert(accepted == Some((17,19)) && refused.is_none());
}

pub fn check_audit_visible(allowed: bool, value: u64) {
    let result = audit_visible(allowed, value);
    assert(result.is_some() == allowed); // checks audit_visible_rule with admin_access_client::check_audit_visible in admin_access_keeps_operator_identity_and_audit_visibility
    assert(result.is_some() ==> result.unwrap() == value);
    let visible = audit_visible(true, 33u64);
    let hidden = audit_visible(false, 33u64);
    assert(visible == Some(33) && hidden.is_none());
}

pub fn check_audit_names(allowed: bool, count: usize) {
    let result = audit_names(allowed, count);
    assert(result == (allowed && count != 0)); // checks audit_names_rule with admin_access_client::check_audit_names in admin_access_keeps_operator_identity_and_audit_visibility
    let visible = audit_names(true, 1);
    let hidden = audit_names(false, 1);
    let empty = audit_names(true, 0);
    assert(visible && !hidden && !empty);
}

pub fn check_actor_authority(audit: Result<(),u8>, directory: Result<(),u8>) {
    let result = audit_actor_authority(audit, directory);
    assert(audit is Err ==> result == Err(audit->Err_0)); // checks audit_actor_authority_rule with admin_access_client::check_actor_authority in admin_access_keeps_operator_identity_and_audit_visibility
    assert(audit is Ok ==> result == directory);
    let accepted = audit_actor_authority(Ok::<(),u8>(()), Ok::<(),u8>(()));
    let refused = audit_actor_authority(Err(7u8), Err(8u8));
    assert(accepted == Ok(()) && refused == Err(7));
}

pub fn check_actor_search(text: &str) {
    let result = actor_search(text);
    let ghost expected = 2 <= text.spec_bytes().len() <= 128
        && forall|i: int| 0 <= i < text@.len() ==> {
            let scalar = #[trigger] text@[i] as u32;
            scalar >= 32 && !(127 <= scalar <= 159)
        };
    assert(result == expected); // checks actor_search_rule with admin_access_client::check_actor_search in admin_access_keeps_operator_identity_and_audit_visibility
    proof {
        reveal_strlit("ab");
        reveal_strlit("");
        assert("ab"@ =~= seq!['a', 'b']);
        is_ascii_spec_bytes("ab");
        assert("ab".spec_bytes() =~= seq![b'a', b'b']);
        assert(""@ =~= Seq::<char>::empty());
        is_ascii_spec_bytes("");
        assert("".spec_bytes() =~= Seq::<u8>::empty());
        assert forall|i: int| 0 <= i < "ab"@.len() implies !actor_control(#[trigger] "ab"@[i]) by {
            assert("ab"@[0] == 'a' && "ab"@[1] == 'b');
        };
    }
    let accepted = actor_search("ab");
    let refused = actor_search("");
    assert(accepted && !refused);
}

pub fn check_audit_list_plan(view: AuditListView) {
    let plan = audit_list_plan(view);
    assert(plan.0 == (view != AuditListView::Full)); // checks audit_list_plan_rule with admin_access_client::check_audit_list_plan in admin_access_keeps_operator_identity_and_audit_visibility
    assert(plan.1 == (view == AuditListView::Requests));
    let full = audit_list_plan(AuditListView::Full);
    let requests = audit_list_plan(AuditListView::Requests);
    assert(full == (false,false) && requests == (true,true));
}

pub fn check_audit_cursor() {
    let plain: &[u8] = &[b'x'];
    let filter: &[u8] = &[b'a'];
    let legacy = audit_cursor_position(plain, filter, false, false, false, false, false);
    assert(legacy == Some(0)); // checks audit_cursor_rule with admin_access_client::check_audit_cursor in admin_access_keeps_operator_identity_and_audit_visibility
    let refused = audit_cursor_position(plain, filter, true, false, false, false, false);
    assert(refused.is_none());
    let cursor: &[u8] = &[b'v', b'2', b':', b'a', b':', b'x'];
    proof {
        assert(cursor@.len() == 6 && filter@.len() == 1);
        assert forall|i: int| 0 <= i < filter@.len() implies #[trigger] filter@[i] != b':' && cursor@[i+3] == filter@[i] by {
            assert(filter@[0] == b'a' && cursor@[3] == b'a');
        };
    }
    let accepted = audit_cursor_position(cursor, filter, true, false, false, false, false);
    assert(accepted == Some(5));
}

pub fn check_pause_command(confirmed: bool, service: Option<u16>) {
    let result = pause_command(confirmed, service);
    assert(!confirmed ==> result == Err(PauseCommandError::Unconfirmed)); // checks pause_command_rule with admin_access_client::check_pause_command in admin_access_keeps_operator_identity_and_audit_visibility
    assert(confirmed && service.is_some() ==> result == Ok(service.unwrap()));
    let accepted = pause_command(true, Some(31u16));
    let refused = pause_command(false, None::<u16>);
    assert(accepted == Ok(31) && refused == Err(PauseCommandError::Unconfirmed));
}

}
