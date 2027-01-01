verus! {

pub open spec fn explicit_wire_header(name: Seq<char>) -> bool {
    set!["authorization"@, "cookie"@, "content-type"@, "accept"@, "origin"@,
        "last-event-id"@, "idempotency-key"@, "x-request-id"@, "prefer"@,
        "x-cma-browser-client"@, "x-cma-document-share-token"@,
        "x-nyxid-resource-request"@, "x-nyxid-identity-token"@].contains(name)
}

pub open spec fn forwarded_header_rule(name: &str, result: bool) -> bool {
    result <==> explicit_wire_header(name@)
        || (crate::file_write::same_fragment(vstd::utf8::encode_utf8(name@), b"x-cma-"@, 0)
            && name@ != "x-cma-agent-manager-relay"@)
}

pub open spec fn wire_header_source_rule<T>(captured: Option<T>, request: T, result: T) -> bool {
    (captured is Some && captured == Some(result)) || (captured is None && result == request)
}

pub open spec fn eligible_proof_rule(count: usize, length: usize, result: bool) -> bool {
    result <==> count == 1 && 0 <= length <= 4096
}

pub open spec fn preview_reuse_rule(proof_count: usize, result: bool) -> bool {
    result <==> proof_count == 0
}

pub open spec fn preserve_body_budget_rule(signed: bool, mixed: bool, observation: bool, result: bool) -> bool {
    result <==> signed && !(observation && !mixed)
}

pub open spec fn refused_observer_rule(mixed: bool, observation: bool, result: bool) -> bool {
    result <==> observation && !mixed
}
}
