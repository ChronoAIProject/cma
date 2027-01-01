verus! {

pub open spec fn monitoring_base_rule(base: MonitoringBase, allowed: bool) -> bool {
    allowed == ((base.scheme@ == "http"@ || base.scheme@ == "https"@)
        && base.host is Some
        && base.username@.len() == 0
        && base.password is None
        && base.path@ == "/select/0/prometheus/"@
        && base.query is None
        && base.fragment is None)
}

pub open spec fn monitoring_response_rule(status: u16, declared: Option<u64>, allowed: bool) -> bool {
    allowed == (200 <= status < 300
        && (declared is None || declared->Some_0 <= MAX_RESPONSE_BYTES))
}

pub open spec fn monitoring_chunk_rule(retained: usize, incoming: usize, allowed: bool) -> bool {
    allowed == (retained as int + incoming as int <= MAX_RESPONSE_BYTES as int)
}

}
