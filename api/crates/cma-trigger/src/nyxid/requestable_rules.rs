//! Admission and owner binding for requestable NyxID catalog rows.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("requestable_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum NyxidRequestableCredential<'a> {
    Presented { value: &'a str },
    LookupOwner,
}

// Rule — Presented authority is used unchanged whenever it exists. Consult the owner's retained authority only when it is absent.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_credential_result(presented,result)))]
pub fn nyxid_requestable_credential(presented: Option<&str>) -> NyxidRequestableCredential<'_> {
    match presented {
        Some(value) => NyxidRequestableCredential::Presented { value },
        None => NyxidRequestableCredential::LookupOwner,
    }
}

// Verus uses the prelude macro. Ordinary Rust erases proof hints.
mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

// Rule — The catalog requires a complete HTTP 200 representation without pagination headers.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_feed_result(status,content_range,link,result)))]
pub fn nyxid_requestable_feed_complete(status: u16, content_range: bool, link: bool) -> bool {
    status == 200 && !content_range && !link
}

// Rule — Both catalog feeds must fit independently within the configured row limit.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_bound_result(offerings,metadata,limit,result)))]
pub fn nyxid_requestable_feeds_bounded(offerings: usize, metadata: usize, limit: usize) -> bool {
    offerings <= limit && metadata <= limit
}

// Rule — Every catalog slug and canonical identity key must contain text.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_keys_result(keys,result)))]
pub fn nyxid_requestable_keys_present(keys: &[&str]) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= keys.len(),
        forall|i:int| 0 <= i < index ==> (#[trigger] keys@[i])@.len() > 0,
        decreases keys.len() - index,
    ))]
    while index < keys.len() {
        if keys[index].is_empty() {
            proof! {
                assert(exists|i:int| 0 <= i < keys@.len() && (#[trigger] keys@[i])@.len() == 0);
            }
            return false;
        }
        index += 1;
    }
    true
}

// Rule — Only HTTP offerings without inference are candidates for a canonical identity join.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_offering_result(kind,inference,result)))]
pub fn nyxid_requestable_offering(kind: &str, inference: bool) -> bool {
    kind == "http" && !inference
}

// Rule — Canonical metadata must advertise an explicitly active, public
// connection or unreserved internal service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_identity_result(active,visibility,category,reserved,result)))]
pub fn nyxid_requestable_identity(
    active: bool,
    visibility: &str,
    category: &str,
    reserved: bool,
) -> bool {
    active
        && visibility == "public"
        && (category == "connection" || (category == "internal" && !reserved))
}

// Rule — Catalog entries and canonical metadata must agree on service kind and HTTPS origin.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_target_result(offering_kind,canonical_kind,same_origin,result)))]
pub fn nyxid_requestable_target_matches(
    offering_kind: &str,
    canonical_kind: &str,
    same_origin: bool,
) -> bool {
    offering_kind == canonical_kind && same_origin
}

// Rule — Require HTTPS and a host without embedded credentials, parameters or fragments.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_endpoint_result(scheme,host,username,password,query,fragment,result)))]
pub fn nyxid_requestable_endpoint_allowed(
    scheme: &str,
    host: bool,
    username: &str,
    password: bool,
    query: bool,
    fragment: bool,
) -> bool {
    scheme == "https" && host && username.is_empty() && !password && !query && !fragment
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NyxidRequestableAuth {
    Stored,
    ProviderFallback,
    Omit,
}

// Rule — Preserve a recognized stored method when it agrees with the resolved
// method. A stored none method may resolve to bearer, header, query or path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_auth_result(stored,resolved,result)))]
pub fn nyxid_requestable_auth(stored: &str, resolved: &str) -> NyxidRequestableAuth {
    proof! {
        assert("none"@ != "bearer"@ && "none"@ != "header"@
            && "none"@ != "query"@ && "none"@ != "path"@) by(compute);
    }
    if stored == resolved
        && (stored == "bearer"
            || stored == "bot_bearer"
            || stored == "header"
            || stored == "query"
            || stored == "basic"
            || stored == "body"
            || stored == "token_exchange"
            || stored == "path"
            || stored == "aws_sigv4"
            || stored == "ifttt_webhook"
            || stored == "ifttt_mcp"
            || stored == "none")
    {
        NyxidRequestableAuth::Stored
    } else if stored == "none"
        && (resolved == "bearer"
            || resolved == "header"
            || resolved == "query"
            || resolved == "path")
    {
        NyxidRequestableAuth::ProviderFallback
    } else {
        NyxidRequestableAuth::Omit
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NyxidRequestableBinding {
    Canonical,
    Collision,
    Other,
}

// Rule — A binding is canonical by exact slug and catalog ID. An owner row
// addressing the slug with a different or missing catalog ID is a collision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_binding_result(slug,catalog,id,row_slug,row_catalog,result)))]
pub fn nyxid_requestable_binding(
    slug: &str,
    catalog: &str,
    id: &str,
    row_slug: &str,
    row_catalog: Option<&str>,
) -> NyxidRequestableBinding {
    if row_catalog == Some(catalog) {
        if row_slug == slug {
            NyxidRequestableBinding::Canonical
        } else {
            NyxidRequestableBinding::Other
        }
    } else if row_slug == slug || id == slug {
        NyxidRequestableBinding::Collision
    } else {
        NyxidRequestableBinding::Other
    }
}

// Rule — Refuse duplicate canonical bindings. A sole canonical ID outranks
// the unique catalog-ID fallback, which is used only when no canonical row exists.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_requestable_connection_result(canonical,duplicate,fallback,result)))]
pub fn nyxid_requestable_connection<'a>(
    canonical: Option<&'a str>,
    duplicate: bool,
    fallback: Option<&'a str>,
) -> Option<&'a str> {
    if duplicate {
        None
    } else if let Some(id) = canonical {
        Some(id)
    } else {
        fallback
    }
}
