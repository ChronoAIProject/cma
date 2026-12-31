use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn command_admission_rule<B, S, E, BE>(
    authority: Result<(), E>, body: Result<B, BE>, service: Option<S>,
    result: Result<(B, S), CommandAdmissionError<E, BE>>,
) -> bool {
    &&& (authority is Err ==> result == Err(CommandAdmissionError::Authority(authority->Err_0)))
    &&& (authority is Ok && body is Err ==> result == Err(CommandAdmissionError::Body(body->Err_0)))
    &&& (result == Err(CommandAdmissionError::ServiceUnavailable) <==> authority is Ok && body is Ok && service.is_none())
    &&& (result is Ok <==> authority is Ok && body is Ok && service.is_some())
    &&& (result is Ok ==> result->Ok_0 == (body->Ok_0, service.unwrap()))
}

pub open spec fn runtime_observer_rule<S,E>(authority: Result<(),E>, service: Option<S>, result: Result<Option<S>,E>) -> bool {
    &&& (authority is Err ==> result == Err(authority->Err_0))
    &&& (authority is Ok ==> result == Ok(service))
}

pub open spec fn runtime_switch_caller_rule(
    subject: &str, grants: &[u8], context: Option<(&str, &[u8], RuntimeSwitchSource)>, result: bool,
) -> bool {
    result <==> context.is_some()
        && (context.unwrap().2 == RuntimeSwitchSource::Retained || context.unwrap().2 == RuntimeSwitchSource::Independent)
        && subject@ == context.unwrap().0@
        && grants@ == context.unwrap().1@
}

pub open spec fn runtime_switch_reader_rule<T>(reader: Option<T>, result: bool) -> bool {
    result <==> reader.is_some()
}

pub open spec fn switch_oversize_rule(status: u16, result: bool) -> bool {
    result <==> status == 413
}

pub open spec fn switch_receipt_id_rule<O,E,OE,EE>(
    operation: Result<O, OE>, epoch: Result<E, EE>, result: Option<(O,E)>,
) -> bool {
    &&& (result.is_some() <==> operation is Ok && epoch is Ok)
    &&& (result.is_some() ==> result.unwrap() == (operation->Ok_0, epoch->Ok_0))
}

pub open spec fn audit_visible_rule<T>(allowed: bool, value: T, result: Option<T>) -> bool {
    &&& (result.is_some() <==> allowed)
    &&& (result.is_some() ==> result.unwrap() == value)
}

pub open spec fn audit_names_rule(allowed: bool, change_count: usize, result: bool) -> bool {
    result <==> allowed && change_count > 0
}

pub open spec fn audit_actor_authority_rule<E>(audit: Result<(),E>, directory: Result<(),E>, result: Result<(),E>) -> bool {
    &&& (audit is Err ==> result == Err(audit->Err_0))
    &&& (audit is Ok ==> result == directory)
}

pub open spec fn actor_control(c: char) -> bool {
    (c as u32) < 32 || (127 <= (c as u32) <= 159)
}

pub open spec fn inspected_actor_text(text: Seq<char>, rest: Seq<char>) -> bool {
    let consumed = text.len() - rest.len();
    &&& 0 <= consumed
    &&& rest =~= text.skip(consumed)
    &&& forall|i: int| 0 <= i < consumed ==> !actor_control(#[trigger] text[i])
}

pub open spec fn actor_search_rule(text: &str, result: bool) -> bool {
    result <==> 2 <= text.spec_bytes().len() <= 128
        && forall|i: int| 0 <= i < text@.len() ==> !actor_control(#[trigger] text@[i])
}

pub open spec fn audit_list_plan_rule(view: AuditListView, result: (bool, bool)) -> bool {
    &&& (result.0 <==> view != AuditListView::Full)
    &&& (result.1 <==> view == AuditListView::Requests)
}

pub open spec fn versioned_audit_cursor(cursor: Seq<u8>) -> bool {
    cursor.len() >= 3 && cursor[0] == b'v' && cursor[1] == b'2' && cursor[2] == b':'
}

pub open spec fn cursor_filter_matches(cursor: Seq<u8>, filter: Seq<u8>) -> bool {
    &&& cursor.len() >= filter.len() + 4
    &&& cursor[filter.len() as int + 3] == b':'
    &&& forall|i: int| 0 <= i < filter.len() ==> #[trigger] filter[i] != b':' && cursor[i+3] == filter[i]
}

pub open spec fn audit_cursor_rule(
    cursor: Seq<u8>, filter: Seq<u8>, requests: bool, channel: bool, outcome: bool, from: bool,
    before: bool, result: Option<usize>,
) -> bool {
    let legacy = !versioned_audit_cursor(cursor) && !(requests || channel || outcome || from || before);
    let versioned = versioned_audit_cursor(cursor) && cursor_filter_matches(cursor, filter);
    &&& (result.is_some() <==> legacy || versioned)
    &&& (legacy ==> result == Some(0))
    &&& (versioned ==> result.unwrap() as int == filter.len() + 4)
}

pub open spec fn pause_command_rule<S>(confirmed: bool, service: Option<S>, result: Result<S, PauseCommandError>) -> bool {
    &&& (result == Err(PauseCommandError::Unconfirmed) <==> !confirmed)
    &&& (result == Err(PauseCommandError::Unavailable) <==> confirmed && service.is_none())
    &&& (result is Ok <==> confirmed && service.is_some())
    &&& (result is Ok ==> result->Ok_0 == service.unwrap())
}

}
