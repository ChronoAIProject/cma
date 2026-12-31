//! Shape checks for conditional edits forwarded to the current file owner.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("file_write_spec.rs");

use axum::{
    http::{HeaderValue, Method},
    response::Response,
};

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const NOT_ENTERED_HEADER: &str = "x-cma-file-write-not-entered";

#[derive(serde::Deserialize)]
struct EditPrecondition<'a> {
    expected_sha256: Option<&'a str>,
    #[serde(default)]
    directory: bool,
}

// Rule — An operation fragment must fit and agree at every byte position, including the final byte.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures route_literal_rule(path, token, start, result)))]
pub fn route_literal(path: &[u8], token: &[u8], start: usize) -> bool {
    if start > path.len() || token.len() > path.len() - start {
        return false;
    }
    let mut offset = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant path@.len() <= usize::MAX, start + token@.len() <= path@.len(), offset <= token@.len(),
            forall|i: int| 0 <= i < offset ==> #[trigger] path@[start + i] == token@[i],
        decreases token@.len() - offset,
    ))]
    while offset < token.len() {
        if path[start + offset] != token[offset] {
            return false;
        }
        offset += 1;
    }
    true
}

// Rule — Require POST and exactly one uninterpreted path component between the agent prefix and files.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures write_route_rule(method, path, result)))]
pub fn write_route(method: &[u8], path: &[u8]) -> bool {
    if !route_literal(method, b"POST", 0) || method.len() != 4 {
        return false;
    }
    let root: &[u8] = b"/api/v1/agents/";
    let tail: &[u8] = b"/files";
    if path.len() < root.len() + tail.len() || !route_literal(path, root, 0) {
        return false;
    }
    let end = path.len() - tail.len();
    if !route_literal(path, tail, end) {
        return false;
    }
    let mut at = root.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            method@.len() == 4, same_fragment(method@, b"POST"@, 0),
            root@ == b"/api/v1/agents/"@, tail@ == b"/files"@,
            root@.len() <= at <= end, end + tail@.len() == path@.len(),
            same_fragment(path@, root@, 0), same_fragment(path@, tail@, end as int),
            forall|i: int| root@.len() <= i < at ==> #[trigger] path@[i] != 47,
        decreases end - at,
    ))]
    while at < end {
        if path[at] == b'/' {
            return false;
        }
        at += 1;
    }
    true
}

// Rule — A directory never qualifies. File edits require exactly 64 ASCII hex bytes of either case.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures conditional_edit_rule(directory, digest, result)))]
pub fn conditional_edit(directory: bool, digest: Option<&[u8]>) -> bool {
    if directory {
        return false;
    }
    let Some(bytes) = digest else {
        return false;
    };
    if bytes.len() != 64 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            !directory, digest is Some, digest->Some_0@ == bytes@,
            bytes@.len() == 64, index <= 64,
            forall|i: int| 0 <= i < index ==> {
                let value = #[trigger] bytes@[i];
                48 <= value <= 57 || 65 <= value <= 70 || 97 <= value <= 102
            },
        decreases 64 - index,
    ))]
    while index < bytes.len() {
        let byte = bytes[index];
        if !((b'0' <= byte && byte <= b'9')
            || (b'a' <= byte && byte <= b'f')
            || (b'A' <= byte && byte <= b'F'))
        {
            return false;
        }
        index += 1;
    }
    true
}

// formal: core — Keep the existing borrowed JSON decoding after the route gate and pass both raw fields to the admission rule. | file_write::conditional_edit
pub fn eligible(path: &str, method: &Method, body: &[u8]) -> bool {
    if !write_route(method.as_str().as_bytes(), path.as_bytes()) {
        return false;
    }
    let Ok(input) = serde_json::from_slice::<EditPrecondition<'_>>(body) else {
        return false;
    };
    conditional_edit(input.directory, input.expected_sha256.map(str::as_bytes))
}

// Rule — The not-entered response bears the supplied owner receipt under the exact wire header.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures file_write_marker_rule(tag, result)))]
pub fn file_write_marker<T>(tag: T) -> (&'static str, T) {
    (NOT_ENTERED_HEADER, tag)
}

// formal: core — Attach the checked wire header and the original owner receipt to the supplied response. | file_write::file_write_marker
pub fn refusal(mut response: Response, tag: HeaderValue) -> Response {
    let (header, tag) = file_write_marker(tag);
    response.headers_mut().insert(header, tag);
    response
}
