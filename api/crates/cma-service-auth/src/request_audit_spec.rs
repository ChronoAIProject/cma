verus! {

pub open spec fn audit_request_id_rule(event: &Event, result: &str) -> bool {
    match event {
        Event::Reserve { request_id, .. }
        | Event::Bind { request_id, .. }
        | Event::Finish { request_id, .. } => result@ == request_id@,
    }
}

}
