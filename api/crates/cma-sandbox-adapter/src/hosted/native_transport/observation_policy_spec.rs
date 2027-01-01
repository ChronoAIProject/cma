verus! {

pub open spec fn native_observed_status_rule(raw: u16, status: Option<u16>) -> bool {
    if raw == 0 { status is None } else { status == Some(raw) }
}

pub open spec fn native_connection_failed_rule(connection: bool, time_out: bool, mark: bool) -> bool {
    !mark <==> !connection && !time_out
}

pub open spec fn native_wait_observed_rule(previous: bool, pending: bool, queued: bool) -> bool {
    !queued <==> !previous && !pending
}

}
