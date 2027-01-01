use cma_sandbox_adapter::monitoring_transport_policy::{
    monitoring_base_allowed, monitoring_chunk_fits, monitoring_response_allowed, MonitoringBase,
};
use vstd::prelude::*;

verus! {

pub fn check_monitoring_base(base: MonitoringBase) {
    let ghost observed = base;
    let allowed = monitoring_base_allowed(base);
    assert(!allowed == ((observed.scheme@ != "https"@ && observed.scheme@ != "http"@) // checks monitoring_base_rule with check_monitoring_base in monitoring_transport::monitoring_url_preserves_exact_parsed_components
        || observed.host is None || observed.username@.len() > 0 || observed.password is Some
        || observed.path@ != "/select/0/prometheus/"@ || observed.query is Some
        || observed.fragment is Some));
    let ordinary = monitoring_base_allowed(MonitoringBase {
        scheme: "http", host: Some("monitor"), username: "", password: None,
        path: "/select/0/prometheus/", query: None, fragment: None,
    });
    let wrong_tenant = monitoring_base_allowed(MonitoringBase {
        scheme: "https", host: Some("monitor"), username: "", password: None,
        path: "/select/1/prometheus/", query: None, fragment: None,
    });
    proof {
        reveal_strlit("");
        reveal_strlit("/select/0/prometheus/");
        reveal_strlit("/select/1/prometheus/");
        assert("/select/0/prometheus/"@[8] != "/select/1/prometheus/"@[8]);
    }
    assert(ordinary && !wrong_tenant);
}

pub fn check_monitoring_response(status: u16, declared: Option<u64>) {
    let allowed = monitoring_response_allowed(status, declared);
    assert(!allowed == (status < 200 || status >= 300 // checks monitoring_response_rule with check_monitoring_response in monitoring_transport::monitoring_response_and_retained_body_keep_the_ceiling
        || (declared is Some && declared->Some_0 > 33_554_432)));
    let lower = monitoring_response_allowed(199, None);
    let first = monitoring_response_allowed(200, Some(33_554_432));
    let last = monitoring_response_allowed(299, None);
    let redirect = monitoring_response_allowed(300, None);
    let oversize = monitoring_response_allowed(200, Some(33_554_433));
    assert(!lower && first && last && !redirect && !oversize);
}

pub fn check_monitoring_chunk(retained: usize, incoming: usize) {
    let allowed = monitoring_chunk_fits(retained, incoming);
    assert(!allowed == (retained as int + incoming as int > 33_554_432)); // checks monitoring_chunk_rule with check_monitoring_chunk in monitoring_transport::monitoring_response_and_retained_body_keep_the_ceiling
    let last = monitoring_chunk_fits(33_554_431, 1);
    let oversize = monitoring_chunk_fits(33_554_432, 1);
    let overflow = monitoring_chunk_fits(usize::MAX, 1);
    assert(last && !oversize && !overflow);
}

}
