use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn server_name_byte(byte: u8) -> bool {
    (b'a' <= byte <= b'z') || (b'A' <= byte <= b'Z') || (b'0' <= byte <= b'9')
        || byte == b'_' || byte == b'-'
}

pub open spec fn server_name_rule(bytes: Seq<u8>, result: bool) -> bool {
    result == (1 <= bytes.len() <= 64
        && forall |i: int| 0 <= i < bytes.len() ==> server_name_byte(#[trigger] bytes[i]))
}

pub open spec fn valid_binding_prefix(servers: Seq<(&str, Option<&str>)>, end: int) -> bool {
    &&& forall |i: int| 0 <= i < end ==> server_name_rule((#[trigger] servers[i]).0.spec_bytes(), true)
    &&& forall |i: int, j: int| 0 <= i < j < end ==> (#[trigger] servers[i]).0@ != (#[trigger] servers[j]).0@
}

pub open spec fn protected_binding_prefix(servers: Seq<(&str, Option<&str>)>, end: int) -> bool {
    exists |i: int| 0 <= i < end && {
        let server = #[trigger] servers[i];
        server.1.is_some() && server.1->Some_0@ == "http"@ && (
            server.0@ == "cma_access"@ || server.0@ == "cmaeg"@ || server.0@ == "cma_channel"@
        )
    }
}

pub open spec fn binding_servers_rule(servers: &[(&str, Option<&str>)], result: bool) -> bool {
    let end = servers@.len() as int;
    result == (end <= 32 && valid_binding_prefix(servers@, end) && protected_binding_prefix(servers@, end))
}

pub open spec fn open_completion_challenge_byte(byte: u8) -> bool {
    (65 <= byte <= 90) || (97 <= byte <= 122) || (48 <= byte <= 57)
        || byte == 95 || byte == 45
}

pub open spec fn open_completion_challenge_rule(bytes: Seq<u8>) -> bool {
    &&& 16 <= bytes.len() <= 128
    &&& forall |i: int| 0 <= i < bytes.len() ==> open_completion_challenge_byte(#[trigger] bytes[i])
}

}
