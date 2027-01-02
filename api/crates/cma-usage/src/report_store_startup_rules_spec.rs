verus! {

pub open spec fn reporting_pool_settings_rule(pool_size: u32, settings: &ReportingPoolSettings) -> bool {
    &&& settings.max_pool_size == pool_size
    &&& settings.min_pool_size == 0
    &&& settings.max_connecting == 1
    &&& settings.connect_timeout_seconds == 2
    &&& settings.server_selection_timeout_seconds == 2
}

pub open spec fn report_bulk_update_allowed_rule(updates: usize, allowed: bool) -> bool {
    allowed <==> updates <= 200
}

pub open spec fn report_bulk_update_applied_rule(
    write_errors: Option<usize>, write_concern_present: bool, applied: bool,
) -> bool {
    applied <==> (write_errors.is_none() || write_errors == Some(0)) && !write_concern_present
}

}
