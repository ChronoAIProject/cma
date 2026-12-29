//! Bind delegated admission decisions to the received target and method.
use super::{
    canonical_route_segment, creation_owner_allowed, delegated_request_allowed,
    delegated_routes::delegated_route, personal_creation_route, target_text::contains_control,
};

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("delegated_admission_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum HttpVerb {
    Get,
    Post,
    Put,
    Delete,
    Other,
}

// Rule — Only GET, POST, PUT and DELETE have a delegated route class.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delegated_verb_rule(method, result)))]
pub fn delegated_verb(method: &str) -> HttpVerb {
    if method == "GET" {
        HttpVerb::Get
    } else if method == "POST" {
        HttpVerb::Post
    } else if method == "PUT" {
        HttpVerb::Put
    } else if method == "DELETE" {
        HttpVerb::Delete
    } else {
        HttpVerb::Other
    }
}

// Rule — Match each submitted path component at its exact source offset.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures target_component_rule(source@, offset, part@, result)))]
pub fn match_target_component(source: &[u8], offset: usize, part: &[u8]) -> Option<usize> {
    if offset > source.len() || part.len() > source.len() - offset {
        return None;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= part.len(), offset <= source.len(), part.len() <= source.len() - offset,
            forall |j: int| 0 <= j < i ==> component_byte_matches(source@, offset as int, part@, j),
        decreases part.len() - i
    ))]
    while i < part.len() {
        let byte = part[i];
        if byte == b'/' || byte == b'?' || source[offset + i] != byte {
            proof! {
                assert(!component_byte_matches(source@, offset as int, part@, i as int));
                assert(exists |j: int| 0 <= j < part.len() && !component_byte_matches(source@, offset as int, part@, j));
            }
            return None;
        }
        i += 1;
    }
    Some(offset + part.len())
}

// Rule — The supplied parts cover exactly the path before the first query delimiter.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delegated_path_projection_rule(target, parts@, result)))]
pub fn projected_path_matches(target: &str, parts: &[&str]) -> bool {
    let bytes = target.as_bytes();
    let mut offset = 0;
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant i <= parts.len(), offset <= bytes.len(), bytes@ == target.spec_bytes(),
            reflected_path_prefix(bytes@, parts@, i as nat) == Some(offset as int),
        decreases parts.len() - i
    ))]
    while i < parts.len() {
        let _previous = offset;
        proof! { reveal_with_fuel(reflected_path_prefix, 2); }
        if i != 0 {
            if offset == bytes.len() || bytes[offset] != b'/' {
                proof! {
                    assert(reflected_path_prefix(bytes@, parts@, (i + 1) as nat) is None);
                    no_more_reflected_parts(bytes@, parts@, (i + 1) as nat, parts.len() as nat);
                }
                return false;
            }
            offset += 1;
        }
        let Some(end) = match_target_component(bytes, offset, parts[i].as_bytes()) else {
            proof! {
                assert(reflected_path_prefix(bytes@, parts@, i as nat) == Some(_previous as int));
                assert(reflected_path_prefix(bytes@, parts@, (i + 1) as nat) is None);
                no_more_reflected_parts(bytes@, parts@, (i + 1) as nat, parts.len() as nat);
            }
            return false;
        };
        offset = end;
        i += 1;
        proof! { assert(reflected_path_prefix(bytes@, parts@, i as nat) == Some(offset as int)); }
    }
    !parts.is_empty() && (offset == bytes.len() || bytes[offset] == b'?')
}

// Rule — Every segment after the root must be a nonempty ASCII route component.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures canonical_parts_rule(parts@, result)))]
pub fn canonical_parts(parts: &[&str]) -> bool {
    let mut i = 1usize;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant 1 <= i, i <= parts.len() || i == 1,
            forall |j: int| 1 <= j < i ==> canonical_path_part(parts@[j]),
        decreases parts.len() - i
    ))]
    while i < parts.len() {
        if !canonical_route_segment(parts[i].as_bytes()) {
            return false;
        }
        i += 1;
    }
    true
}

// Rule — Mutations require a nonempty ASCII graphic idempotency key within the byte bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures graphic_key_rule(key, result)))]
pub fn graphic_key(key: Option<&str>) -> bool {
    let Some(key) = key else {
        return false;
    };
    let bytes = key.as_bytes();
    if bytes.is_empty() || bytes.len() > 256 {
        return false;
    }
    bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == graphic_byte(*byte)))]
        |byte: &u8| -> bool { (b'!'..=b'~').contains(byte) },
    )
}

// Rule — The whole target, including its query, must satisfy the delegated text limits.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delegated_target_text_rule(target, result)))]
pub fn delegated_target_text(target: &str) -> bool {
    let bytes = target.as_bytes();
    bytes.len() <= 4096 && !contains_control(target) && bytes.iter().all(
        #[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == target_punctuation(*byte)))]
        |byte: &u8| -> bool { !matches!(*byte, b'#' | b'\\') },
    )
}

// Rule — Permit the exact local path for the projected verb, with mutation identity when required.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delegated_admission_rule(method, target, parts@, key, result)))]
pub fn delegated_admission(
    method: HttpVerb,
    target: &str,
    parts: &[&str],
    key: Option<&str>,
) -> bool {
    if !delegated_target_text(target)
        || !projected_path_matches(target, parts)
        || !canonical_parts(parts)
    {
        return false;
    }
    let (read, post, put, delete) = match method {
        HttpVerb::Get => (true, false, false, false),
        HttpVerb::Post => (false, true, false, false),
        HttpVerb::Put => (false, false, true, false),
        HttpVerb::Delete => (false, false, false, true),
        HttpVerb::Other => (false, false, false, false),
    };
    let permitted = delegated_route(parts, read, post, put, delete);
    let key_length = match key {
        Some(value) => value.len(),
        None => 0,
    };
    delegated_request_allowed(
        read,
        permitted,
        key.is_some(),
        key_length,
        permitted && !read && graphic_key(key),
    )
}

// Rule — Only organization-owned POSTs to personal creation paths are refused.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures delegated_owner_rule(method, organization, target, parts@, result)))]
pub fn delegated_owner(method: HttpVerb, organization: bool, target: &str, parts: &[&str]) -> bool {
    if !organization || !matches!(method, HttpVerb::Post) {
        return true;
    }
    projected_path_matches(target, parts)
        && creation_owner_allowed(true, organization, personal_creation_route(parts))
}
