use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn request_field_rule(name: &str, result: bool) -> bool {
    result <==> !(name@ == "x-cma-file-owner-handoff"@
        || name@ == "x-cma-file-write-not-entered"@
        || name@ == "x-cma-file-preview-identity"@)
}

pub open spec fn response_field_rule(name: &str, result: bool) -> bool {
    result <==> !(name@ == "connection"@
        || name@ == "transfer-encoding"@
        || name@ == "keep-alive"@
        || name@ == "upgrade"@
        || name@ == "proxy-authenticate"@
        || name@ == "proxy-authorization"@
        || name@ == "trailer"@
        || name@ == "x-cma-file-owner-handoff"@
        || name@ == "x-cma-file-write-not-entered"@)
}

pub open spec fn track_write_rule(settings: bool, enabled: bool, eligible: bool, result: bool) -> bool {
    result <==> ((settings || enabled) && (settings || eligible))
}

pub open spec fn peer_refused_rule(status: u16, verified: bool, result: bool) -> bool {
    result <==> (verified && status == 503)
}

pub open spec fn peer_error_rule(status: u16, result: bool) -> bool {
    result <==> (400 <= status < 600)
}

pub open spec fn read_recovery_rule(connect_failure: bool, status: Option<u16>, reported: bool, result: bool) -> bool {
    result <==> ((status is None && connect_failure) || (status is Some && status->Some_0 == 503 && reported))
}
}
