//! Candidate selection for runtime answer-deliverable file reads.

use crate::rules::byte_prefix;

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("deliverable_path_policy_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
const PATH_SEPARATOR: u8 = b'/';
#[cfg_attr(verus_keep_ghost, verus_verify)]
const CURRENT_DIRECTORY: u8 = b'.';

/// First lookup route. Offsets refer to the original UTF-8 bytes.
#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliverablePathRoute {
    RefuseRoot,
    HomeRelative(usize),
    Relative(usize),
}

/// Rule — An absolute path under the Sandbox home retains its cma directory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_home_offset_result(path@, sandbox_home@, result)))]
pub fn deliverable_home_offset(path: &[u8], sandbox_home: &[u8]) -> Option<usize> {
    if byte_prefix(path, sandbox_home)
        && byte_prefix(
            path,
            &[PATH_SEPARATOR, b'h', b'o', b'm', b'e', PATH_SEPARATOR],
        )
    {
        Some(6)
    } else {
        None
    }
}

/// Rule — Refuse roots, otherwise select the exact initial relative path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_path_route_result(path@, sandbox_home@, result)))]
pub fn deliverable_path_route(path: &[u8], sandbox_home: &[u8]) -> DeliverablePathRoute {
    let dot = path.len() == 1 && byte_prefix(path, &[CURRENT_DIRECTORY]);
    let dot_slash = path.len() == 2 && byte_prefix(path, &[CURRENT_DIRECTORY, PATH_SEPARATOR]);
    let mut end = sandbox_home.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        end <= sandbox_home.len(),
        home_slash_tail(sandbox_home@, end as int),
        decreases end))]
    while end != 0 && sandbox_home[end - 1] == PATH_SEPARATOR {
        end -= 1;
    }
    let at_root = path.len() == end && byte_prefix(sandbox_home, path);
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(end == 0 || sandbox_home@[end as int - 1] != b'/');
        assert(at_root <==> crate::rules::is_prefix(sandbox_home@, path@)
            && home_slash_tail(sandbox_home@, path@.len() as int)
            && (path@.len() == 0 || path@.last() != b'/')) by {
            if crate::rules::is_prefix(sandbox_home@, path@) {
                if path@.len() > 0 {
                    assert(path@.last() == sandbox_home@[path@.len() as int - 1]);
                }
                if path@.len() < end && home_slash_tail(sandbox_home@, path@.len() as int) {
                    assert(sandbox_home@[end as int - 1] == b'/');
                }
                if path@.len() > end {
                    assert(sandbox_home@[path@.len() as int - 1] == b'/');
                }
            }
        };
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(dot <==> path@ == [b'.']@) by {
            if dot {
                assert(path@ =~= [b'.']@);
            }
        }
        assert((path@.len() == sandbox_home@.len() && crate::rules::is_prefix(path@, sandbox_home@))
            <==> path@ == sandbox_home@) by {
            if path@.len() == sandbox_home@.len() && crate::rules::is_prefix(path@, sandbox_home@) {
                assert(path@ =~= sandbox_home@);
            }
        }
        assert(dot_slash <==> path@ == [b'.', b'/']@) by {
            if dot_slash {
                assert(path@ =~= [b'.', b'/']@);
            }
        }
    }
    let at_home = path.len() == sandbox_home.len() && byte_prefix(path, sandbox_home);
    if path.is_empty() || dot || dot_slash || at_root || at_home {
        return DeliverablePathRoute::RefuseRoot;
    }
    if let Some(offset) = deliverable_home_offset(path, sandbox_home) {
        DeliverablePathRoute::HomeRelative(offset)
    } else if byte_prefix(path, &[CURRENT_DIRECTORY, PATH_SEPARATOR]) {
        DeliverablePathRoute::Relative(2)
    } else {
        DeliverablePathRoute::Relative(0)
    }
}

/// Rule — Only a missing first file may try the worktree-relative candidate.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures deliverable_fallback_result(relative@, prefix, first_not_found, result)))]
pub fn deliverable_fallback(relative: &[u8], prefix: Option<&[u8]>, first_not_found: bool) -> bool {
    if let Some(prefix) = prefix {
        if !first_not_found || relative.is_empty() {
            return false;
        }
        let prefixed = relative.len() > prefix.len()
            && byte_prefix(relative, prefix)
            && relative[prefix.len()] == b'/';
        #[cfg(verus_keep_ghost)]
        ::vstd::prelude::proof! {
            use crate::rules::is_prefix;
            let bounded = prefix@ + seq![b'/'];
            assert(bounded.len() == prefix@.len() + 1);
            assert(bounded[prefix@.len() as int] == b'/');
            assert(prefixed <==> is_prefix(relative@, bounded)) by {
                if is_prefix(relative@, bounded) {
                    assert forall|i: int| 0 <= i < prefix@.len() implies
                        #[trigger] relative@[i] == prefix@[i] by {
                        assert(relative@[i] == bounded[i]);
                    }
                    assert(relative@[prefix@.len() as int] == bounded[prefix@.len() as int]);
                } else if prefixed {
                    assert forall|i: int| 0 <= i < bounded.len() implies
                        #[trigger] relative@[i] == bounded[i] by {
                        if i < prefix@.len() {
                            assert(relative@[i] == prefix@[i]);
                        }
                    }
                }
            }
        }
        !prefixed
    } else {
        false
    }
}
