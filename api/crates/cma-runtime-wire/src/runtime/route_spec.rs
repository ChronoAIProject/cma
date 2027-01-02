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

#[verifier::prophetic]
pub open spec fn one_route_answer<'a, T, F: FnOnce(&'a T, &'a str) -> bool>(
    service: &'a str, catalog: &str, scope: Option<&'a T>, check: F,
) -> bool {
    (proxy_selector_rule(service.spec_bytes()) && proxy_selector_rule(catalog.spec_bytes())
        && scope is Some) ==> {
        let args = (scope->0, service);
        &&& check.requires(args)
        &&& forall |answer: bool| #[trigger] check.ensures(args, answer)
            <==> !check.ensures(args, !answer)
    }
}

#[verifier::prophetic]
pub open spec fn credential_route_rule<'a, T, F: FnOnce(&'a T, &'a str) -> bool>(
    service: &'a str, catalog: &str, scope: Option<&'a T>,
    alternatives: Seq<PlatformServiceRoute>, check: F, result: bool,
) -> bool {
    if proxy_selector_rule(service.spec_bytes()) && proxy_selector_rule(catalog.spec_bytes())
        && alternative_service_routes_rule(service, catalog, alternatives) {
        match scope {
            None => result,
            Some(repository) => check.ensures((repository, service), result),
        }
    } else {
        !result
    }
}

}
