//! Check the parsed GitHub repository location and the original checkout reference.

use crate::lifecycle_validation_rules::{lifecycle_repository_url, RepositoryUrlFacts};
#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("lifecycle_repository_source_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug)]
pub struct RepositorySource<'a> {
    pub scheme: &'a str,
    pub host: Option<&'a str>,
    pub username: &'a str,
    pub password: bool,
    pub port: bool,
    pub query: bool,
    pub fragment: bool,
    pub segments: &'a [&'a str],
}

// Rule — A task segment is a nonempty repository name component and never a dot, dot-dot, or .git segment.
#[allow(
    clippy::needless_as_bytes,
    reason = "Use Verus's byte-slice length specification"
)]
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_task_repository_segment_rule(segment, result)))]
pub fn lifecycle_task_repository_segment(segment: &str) -> bool {
    if segment == "." || segment == ".." || segment == ".git" {
        return false;
    }
    let bytes = segment.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        0 <= i <= bytes.len(),
        bytes@ == segment.spec_bytes(),
        forall|j: int| 0 <= j < i ==> task_repository_segment_byte(#[trigger] bytes@[j]),
        decreases bytes.len() - i,
    ))]
    while i < bytes.len() {
        let byte = bytes[i];
        if !crate::lifecycle_admission_rules::image_ascii_alphanumeric(byte)
            && !matches!(byte, b'_' | b'-' | b'.')
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let j = i as int;
                assert(!task_repository_segment_byte(bytes@[j]));
                assert(!qualifies_task_repository_segment(segment)) by {
                    if qualifies_task_repository_segment(segment) {
                        assert(task_repository_segment_byte(segment.spec_bytes()[j]));
                    }
                };
            }
            return false;
        }
        i += 1;
    }
    true
}

// Rule — Require an exact GitHub HTTPS repository. In task mode both actual path segments must be admissible.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_repository_source_rule(source, task, result)))]
pub fn lifecycle_repository_source(source: RepositorySource<'_>, task: bool) -> bool {
    let is_github = match source.host {
        Some(host) => host == "github.com",
        None => false,
    };
    let valid_task_segments = !task
        || (source.segments.len() == 2
            && lifecycle_task_repository_segment(source.segments[0])
            && lifecycle_task_repository_segment(source.segments[1]));
    lifecycle_repository_url(RepositoryUrlFacts {
        https: source.scheme == "https",
        github: is_github,
        no_username: source.username == "",
        no_password: !source.password,
        no_port: !source.port,
        no_query: !source.query,
        no_fragment: !source.fragment,
        segments: source.segments.len(),
        strict_task: task,
        valid_task_segments,
    })
}

// The control ranges are Unicode General_Category=Cc, used by Rust char::is_control.
// Rule — Supply 1–255 bytes of ref text with no Unicode control characters, and use the checkout-safe grammar for tasks.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures lifecycle_checkout_ref_rule(reference, task, result)))]
pub fn lifecycle_checkout_ref(reference: &str, task: bool) -> bool {
    let bytes = reference.as_bytes();
    if bytes.is_empty() || bytes.len() > 255 {
        return false;
    }
    if reference.chars().any(
        #[cfg_attr(verus_keep_ghost, verus_spec(blocked: bool => ensures blocked == forbidden_ref_scalar(scalar, task)))]
        |scalar: char| {
            let n = scalar as u32;
            n <= 0x1f || (0x7f <= n && n <= 0x9f)
                || (task && (scalar.is_whitespace() || matches!(scalar, '~' | '^' | ':' | '?' | '*' | '[' | '\\')))
        },
    ) {
        return false;
    }
    if !task {
        return true;
    }
    if bytes[0] == b'-' {
        return false;
    }
    let mut i = 1;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        1 <= i <= bytes.len() <= 255,
        task,
        bytes@ == reference.spec_bytes(),
        forall|j: int| 1 <= j < i ==> !forbidden_ref_pair(bytes@[j - 1], #[trigger] bytes@[j]),
        decreases bytes.len() - i,
    ))]
    while i < bytes.len() {
        if (bytes[i - 1] == b'.' && bytes[i] == b'.') || (bytes[i - 1] == b'@' && bytes[i] == b'{')
        {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                let j = i as int;
                let raw = reference.spec_bytes();
                assert(1 <= j < raw.len());
                assert(forbidden_ref_pair(raw[j - 1], raw[j]));
                assert(!(forall|k: int| 1 <= k < raw.len()
                    ==> !forbidden_ref_pair(raw[k - 1], #[trigger] raw[k]))) by {
                    if forall|k: int| 1 <= k < raw.len()
                        ==> !forbidden_ref_pair(raw[k - 1], #[trigger] raw[k])
                    {
                        assert(!forbidden_ref_pair(raw[j - 1], raw[j]));
                    }
                };
            }
            return false;
        }
        i += 1;
    }
    true
}
