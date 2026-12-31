use vstd::prelude::proof;

verus! {

pub open spec fn nyxid_requestable_feed_result(status: u16,content_range: bool,link: bool,result: bool) -> bool {
    result == (status == 200 && !content_range && !link)
}

pub open spec fn nyxid_requestable_bound_result(offerings: usize,metadata: usize,limit: usize,result: bool) -> bool {
    result == (offerings <= limit && metadata <= limit)
}

pub open spec fn nyxid_requestable_keys_result(keys: &[&str],result: bool) -> bool {
    result == (forall|i:int| 0 <= i < keys@.len() ==> (#[trigger] keys@[i])@.len() > 0)
}

pub open spec fn nyxid_requestable_offering_result(kind: &str,inference: bool,result: bool) -> bool {
    result == (kind@ == "http"@ && !inference)
}

pub open spec fn nyxid_requestable_identity_result(active: bool,visibility: &str,category: &str,
    reserved: bool,result: bool) -> bool {
    result == (active && visibility@ == "public"@
        && (category@ == "connection"@ || category@ == "internal"@ && !reserved))
}

pub open spec fn nyxid_requestable_target_result(offering_kind: &str,canonical_kind: &str,
    same_origin: bool,result: bool) -> bool {
    result == (offering_kind@ == canonical_kind@ && same_origin)
}

pub open spec fn nyxid_requestable_endpoint_result(scheme: &str,host: bool,username: &str,
    password: bool,query: bool,fragment: bool,result: bool) -> bool {
    result == (scheme@ == "https"@ && host && username@.len() == 0 && !password && !query && !fragment)
}

pub open spec fn nyxid_requestable_auth_result(stored: &str,resolved: &str,result: NyxidRequestableAuth) -> bool {
    let stored_method = stored@ == resolved@
        && (stored@ == "bearer"@ || stored@ == "bot_bearer"@ || stored@ == "header"@
            || stored@ == "query"@ || stored@ == "basic"@ || stored@ == "body"@
            || stored@ == "token_exchange"@ || stored@ == "path"@ || stored@ == "aws_sigv4"@
            || stored@ == "ifttt_webhook"@ || stored@ == "ifttt_mcp"@ || stored@ == "none"@);
    let documented_override = stored@ == "none"@ && (resolved@ == "bearer"@ || resolved@ == "header"@
        || resolved@ == "query"@ || resolved@ == "path"@);
    &&& (result is Stored) == stored_method
    &&& (result is ProviderFallback) == documented_override
    &&& (result is Omit) == (!stored_method && !documented_override)
}

pub open spec fn nyxid_requestable_binding_result(slug: &str,catalog: &str,id: &str,row_slug: &str,
    row_catalog: Option<&str>,result: NyxidRequestableBinding) -> bool {
    let exact_catalog = row_catalog is Some && row_catalog->0@ == catalog@;
    let canonical = exact_catalog && row_slug@ == slug@;
    let collision = !exact_catalog && (row_slug@ == slug@ || id@ == slug@);
    &&& (result is Canonical) == canonical
    &&& (result is Collision) == collision
    &&& (result is Other) == (!canonical && !collision)
}

pub open spec fn nyxid_requestable_connection_result(canonical: Option<&str>,duplicate: bool,
    fallback: Option<&str>,result: Option<&str>) -> bool {
    &&& (result is Some) == (!duplicate && (canonical is Some || fallback is Some))
    &&& result is Some && canonical is Some ==> result->0@ == canonical->0@
    &&& result is Some && canonical is None ==> result->0@ == fallback->0@
}
}

verus! {

pub open spec fn nyxid_requestable_credential_result(
    presented: Option<&str>, result: NyxidRequestableCredential,
) -> bool {
    &&& (result is LookupOwner) == (presented is None)
    &&& match result {
        NyxidRequestableCredential::Presented { value } => presented is Some && value@ == presented->0@,
        NyxidRequestableCredential::LookupOwner => true,
    }
}
}
