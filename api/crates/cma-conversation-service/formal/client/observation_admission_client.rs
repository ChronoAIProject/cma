use cma_conversation_service::observation_admission::{
    negotiated_read, visible_read_field, visible_read_headers, head_limit, record_limit, head_status, peer_head,
    acknowledgement_header, event_mime, observation_route, record_chunk, telemetry_contract,
};

verus! {

pub fn check_acknowledgement_header() {
    let marker = acknowledgement_header();
    assert(marker.0@ == "x-cma-read-admission"@); // checks acknowledgement_header_rule with check_acknowledgement_header in observation_admission_boundaries
    assert(marker.1@ == "1"@);
}

pub fn check_negotiated_read(count: usize, version: Option<&str>) {
    let actual = negotiated_read(count, version);
    proof { reveal_strlit("1"); reveal_strlit("11"); }
    let sample0 = negotiated_read(1, Some("1"));
    let sample1 = negotiated_read(2, Some("1"));
    let sample2 = negotiated_read(1, Some("11"));
    let sample3 = negotiated_read(0, None);
    assert(sample0 && !sample1 && !sample2 && !sample3 && (actual <==> (version is Some && version->Some_0@ == "1"@ && count == 1))); // checks negotiated_read_rule with check_negotiated_read in observation_admission_boundaries
}

pub fn check_visible_read_field(name: &str) {
    let actual = visible_read_field(name);
    proof { reveal_strlit("x-cma-read-admission"); reveal_strlit("connection"); reveal_strlit("transfer-encoding"); reveal_strlit("keep-alive"); reveal_strlit("upgrade"); reveal_strlit("proxy-authenticate"); reveal_strlit("proxy-authorization"); reveal_strlit("trailer"); reveal_strlit("set-cookie"); }
    let sample0 = visible_read_field("set-cookie");
    let sample1 = visible_read_field("x-cma-read-admission");
    let sample2 = visible_read_field("upgrade");
    assert(sample0 && !sample1 && !sample2 && (actual <==> (!(name@ == "x-cma-read-admission"@ || name@ == "connection"@ || name@ == "transfer-encoding"@ || name@ == "keep-alive"@ || name@ == "upgrade"@ || name@ == "proxy-authenticate"@ || name@ == "proxy-authorization"@ || name@ == "trailer"@)))); // checks visible_read_field_rule with check_visible_read_field in observation_admission_boundaries
}

pub fn check_head_limit(length: usize) {
    let actual = head_limit(length);
    let sample0 = head_limit(0);
    let sample1 = head_limit(65536);
    let sample2 = head_limit(65537);
    assert(sample0 && sample1 && !sample2 && (actual <==> (length < 65537))); // checks head_limit_rule with check_head_limit in observation_admission_boundaries
}

pub fn check_record_limit(length: usize) {
    let actual = record_limit(length);
    let sample0 = record_limit(0);
    let sample1 = record_limit(1);
    let sample2 = record_limit(65536);
    let sample3 = record_limit(65537);
    assert(!sample0 && sample1 && sample2 && !sample3 && (actual <==> (1 <= length <= 65536))); // checks record_limit_rule with check_record_limit in observation_admission_boundaries
}

pub fn check_head_status(status: u16) {
    let actual = head_status(status);
    let sample0 = head_status(100);
    let sample1 = head_status(199);
    let sample2 = head_status(200);
    let sample3 = head_status(599);
    assert(!sample0 && !sample1 && sample2 && sample3 && (actual <==> (!(100 <= status < 200)))); // checks head_status_rule with check_head_status in observation_admission_boundaries
}

pub fn check_peer_head(status: u16, count: usize, version: Option<&str>) {
    let actual = peer_head(status, count, version);
    proof { reveal_strlit("1"); reveal_strlit("2"); }
    let sample0 = peer_head(503, 0, None);
    let sample1 = peer_head(200, 1, Some("1"));
    let sample2 = peer_head(201, 1, Some("1"));
    let sample3 = peer_head(200, 2, Some("1"));
    let sample4 = peer_head(200, 1, Some("2"));
    assert(sample0 is Legacy && sample1 is Decode && sample2 is Refuse && sample3 is Refuse && sample4 is Refuse && (actual is Legacy <==> count == 0) && (actual is Decode ==> status == 200 && count == 1 && version is Some && version->Some_0@ == "1"@)); // checks peer_head_rule with check_peer_head in observation_admission_boundaries
}

pub fn check_event_mime(status: u16, media: Option<&str>) {
    let actual = event_mime(status, media);
    proof { reveal_strlit("text/event-stream"); reveal_strlit("text/plain"); }
    let sample0 = event_mime(200, Some("text/event-stream"));
    let sample1 = event_mime(299, Some("text/event-stream"));
    let sample2 = event_mime(300, Some("text/event-stream"));
    let sample3 = event_mime(200, None);
    let sample4 = event_mime(200, Some("text/plain"));
    assert(sample0 && sample1 && !sample2 && !sample3 && !sample4 && (actual <==> (media is Some && media->Some_0@ == "text/event-stream"@ && 200 <= status < 300))); // checks event_mime_rule with check_event_mime in observation_admission_boundaries
}

pub fn check_observation_route(first: &str, root: &str, version: &str, collection: &str, component: Option<&str>, suffix: Option<&str>) {
    let actual = observation_route(first, root, version, collection, component, suffix);
    proof { reveal_strlit(""); reveal_strlit("api"); reveal_strlit("v1"); reveal_strlit("v2"); reveal_strlit("agui"); reveal_strlit("agents"); reveal_strlit("responses"); reveal_strlit("events"); reveal_strlit("run"); reveal_strlit("a"); }
    let sample0 = observation_route("", "api", "v1", "agui", Some("run"), None);
    let sample1 = observation_route("", "api", "v2", "agents", Some("a"), Some("responses"));
    let sample2 = observation_route("", "api", "v2", "responses", None, None);
    let sample3 = observation_route("", "api", "v2", "agents", Some("a"), Some("events"));
    assert(sample0 && sample1 && sample2 && !sample3 && (actual <==> (first@.len() == 0 && root@ == "api"@ && ( (version@ == "v1"@ && collection@ == "agui"@ && component is Some && suffix is None && (component->Some_0@ == "events"@ || component->Some_0@ == "run"@)) || (version@ == "v2"@ && collection@ == "responses"@ && component is None && suffix is None) || (version@ == "v2"@ && component is Some && suffix is Some && ((collection@ == "responses"@ && suffix->Some_0@ == "events"@) || (collection@ == "agents"@ && suffix->Some_0@ == "responses"@))))))); // checks observation_route_rule with check_observation_route in observation_admission_boundaries
}

pub fn check_record_chunk(pending: usize, needed: usize) {
    let actual = record_chunk(pending, needed);
    let partial = record_chunk(2,4);
    let extra = record_chunk(8,4);
    assert(partial == 2 && extra == 4 && actual <= pending && actual <= needed && (actual == pending || actual == needed)); // checks record_chunk_rule with check_record_chunk in observation_admission_boundaries
}

pub fn check_telemetry_contract(version: &str, agui: u8, responses: u8) {
    proof { reveal_strlit("v1"); reveal_strlit("v2"); }
    let actual = telemetry_contract(version, agui, responses);
    let run = telemetry_contract("v1", 1u8, 2u8);
    let events = telemetry_contract("v2", 1u8, 2u8);
    assert(run == 1 && events == 2 && actual == (if version@ == "v1"@ { agui } else { responses })); // checks telemetry_contract_rule with check_telemetry_contract in observation_admission_boundaries
}

pub fn read_headers_keep_duplicate_public_fields_and_omit_internal_fields() {
    proof {
        reveal_strlit("warning");
        reveal_strlit("proxy-authorization");
        reveal_strlit("x-cma-read-admission");
    }
    let headers: [(&str, &[u8]); 4] = [
        ("warning", b"first"),
        ("proxy-authorization", b"private"),
        ("warning", b"second"),
        ("x-cma-read-admission", b"1"),
    ];
    let result = visible_read_headers(&headers);
    proof {
        reveal_with_fuel(Seq::filter, 5);
    }
    assert(result@ == seq![headers@[0], headers@[2]]); // checks visible_read_headers_rule with observation_admission_client::read_headers_keep_duplicate_public_fields_and_omit_internal_fields in observation_read_headers::read_headers_keep_duplicate_public_fields_and_omit_internal_fields
}
}
