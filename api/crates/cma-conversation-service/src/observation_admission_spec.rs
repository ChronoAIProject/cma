use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn acknowledgement_header_rule(result: (&str, &str)) -> bool {
    result.0@ == "x-cma-read-admission"@ && result.1@ == "1"@
}

pub open spec fn negotiated_read_rule(count: usize, version: Option<&str>, result: bool) -> bool {
    result <==> (version is Some && version->Some_0@ == "1"@ && count == 1)
}

pub open spec fn visible_read_field_rule(name: &str, result: bool) -> bool {
    result <==> (!(name@ == "x-cma-read-admission"@
        || name@ == "connection"@
        || name@ == "transfer-encoding"@
        || name@ == "keep-alive"@
        || name@ == "upgrade"@
        || name@ == "proxy-authenticate"@
        || name@ == "proxy-authorization"@
        || name@ == "trailer"@))
}

pub open spec fn head_limit_rule(length: usize, result: bool) -> bool {
    result <==> (length < 65537)
}

pub open spec fn record_limit_rule(length: usize, result: bool) -> bool {
    result <==> (1 <= length <= 65536)
}

pub open spec fn head_status_rule(status: u16, result: bool) -> bool {
    result <==> (!(100 <= status < 200))
}

pub open spec fn peer_head_rule(status: u16, count: usize, version: Option<&str>, result: PeerHead) -> bool {
    let framed = status == 200 && count == 1 && version is Some && version->Some_0@ == "1"@;
    match result {
        PeerHead::Legacy => count == 0,
        PeerHead::Decode => framed,
        PeerHead::Refuse => count != 0 && !framed,
    }
}

pub open spec fn event_mime_rule(status: u16, media: Option<&str>, result: bool) -> bool {
    result <==> (media is Some && media->Some_0@ == "text/event-stream"@ && 200 <= status < 300)
}

pub open spec fn observation_route_rule(first: &str, root: &str, version: &str, collection: &str, component: Option<&str>, suffix: Option<&str>, result: bool) -> bool {
    result <==> (first@.len() == 0 && root@ == "api"@ && (
        (version@ == "v1"@ && collection@ == "agui"@ && component is Some && suffix is None
            && (component->Some_0@ == "events"@ || component->Some_0@ == "run"@))
        || (version@ == "v2"@ && collection@ == "responses"@ && component is None && suffix is None)
        || (version@ == "v2"@ && component is Some && suffix is Some
            && ((collection@ == "responses"@ && suffix->Some_0@ == "events"@)
                || (collection@ == "agents"@ && suffix->Some_0@ == "responses"@)))))
}

pub open spec fn record_chunk_rule(pending: usize, needed: usize, result: usize) -> bool {
    result <= needed && result <= pending && (result == needed || result == pending)
}

pub open spec fn telemetry_contract_rule<T>(version: &str, agui: T, responses: T, result: T) -> bool {
    (version@ == "v1"@ ==> result == agui) && (version@ != "v1"@ ==> result == responses)
}

pub open spec fn visible_read_header_pred<'a>() -> spec_fn((&'a str, &'a [u8])) -> bool {
    |row: (&'a str, &'a [u8])| visible_read_field_rule(row.0, true)
}

pub open spec fn visible_read_headers_rule(input: Seq<(&str, &[u8])>, selected: Seq<(&str, &[u8])>) -> bool {
    selected == input.filter(visible_read_header_pred())
}

}
