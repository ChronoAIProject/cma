use vstd::string::StringSliceAdditionalSpecFns;
use vstd::utf8::encode_utf8;

verus! {

pub open spec fn proxy_selector_byte(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'A' <= byte <= b'Z' || b'a' <= byte <= b'z'
        || byte == b'-' || byte == b'_'
}

pub open spec fn proxy_selector_rule(bytes: Seq<u8>) -> bool {
    1 <= bytes.len() <= 128
        && forall |i: int| 0 <= i < bytes.len() ==> proxy_selector_byte(#[trigger] bytes[i])
}

pub open spec fn alternative_route_rule(service: &str, catalog: &str, route: &PlatformServiceRoute) -> bool {
    &&& proxy_selector_rule(encode_utf8(route.service_id@))
    &&& proxy_selector_rule(encode_utf8(route.slug@))
    &&& route.service_id@ != service@
    &&& route.slug@ != "api-github"@
    &&& match route.catalog_id {
        Some(ref id) => proxy_selector_rule(encode_utf8(id@)) && id@ != catalog@,
        None => true,
    }
}

pub open spec fn alternative_service_routes_rule(service: &str, catalog: &str, alternatives: Seq<PlatformServiceRoute>) -> bool {
    alternatives.len() <= 32 && forall |i: int| 0 <= i < alternatives.len() ==>
        alternative_route_rule(service, catalog, #[trigger] &alternatives[i])
}

}
