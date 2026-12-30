//! Authority checks for hosted NyxID connect-link evidence.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("handoff_rules_spec.rs");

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

// Rule — A hosted link must have a valid provider ID, the configured origin,
// a connect-token path, and no user information or URL suffix.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_handoff_url_result(id_valid,same_origin,username,has_password,has_query,has_fragment,valid_path,result)))]
pub fn nyxid_handoff_url_allowed(
    id_valid: bool,
    same_origin: bool,
    username: &str,
    has_password: bool,
    has_query: bool,
    has_fragment: bool,
    valid_path: bool,
) -> bool {
    id_valid
        && same_origin
        && username.is_empty()
        && !has_password
        && !has_query
        && !has_fragment
        && valid_path
}

// Rule — Bind refresh evidence to both the exact requested link and service.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_handoff_binding_result(requested,observed,result)))]
pub fn nyxid_handoff_binding(requested: (&str, &str), observed: (&str, &str)) -> bool {
    requested.0 == observed.0 && requested.1 == observed.1
}

// Rule — Completed evidence requires precisely one owner-visible row with the
// asserted ID, and that row must have the exact slug and be usable.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_handoff_completion_result(id,slug,rows,result)))]
pub fn nyxid_handoff_completion_row(id: &str, slug: &str, rows: &[(&str, &str, bool)]) -> bool {
    let mut found = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(invariant
        index <= rows.len(),
        found is None ==> forall|i:int| 0 <= i < index ==> (#[trigger] rows@[i]).0@ != id@,
        found is Some ==> nyxid_handoff_unique(id,rows@,index as int,found->0 as int)
            && rows@[found->0 as int].1@ == slug@ && rows@[found->0 as int].2,
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        let row = rows[index];
        if row.0 == id {
            if found.is_some() {
                proof! {
                    let previous = found->0 as int;
                    assert forall|i:int| 0 <= i < rows@.len() implies
                        !(#[trigger] nyxid_handoff_unique(id,rows@,rows@.len() as int,i)) by {
                        if i == index {
                            assert(rows@[previous].0@ == id@);
                        } else {
                            assert(rows@[index as int].0@ == id@);
                        }
                    }
                }
                return false;
            }
            if row.1 != slug || !row.2 {
                proof! {
                    assert forall|i:int| 0 <= i < rows@.len() &&
                        (#[trigger] nyxid_handoff_unique(id,rows@,rows@.len() as int,i)) implies
                        !(rows@[i].1@ == slug@ && rows@[i].2) by {
                        assert(rows@[index as int].0@ == id@);
                    }
                }
                return false;
            }
            found = Some(index);
        }
        proof! {
            if found is Some {
                assert(nyxid_handoff_unique(id,rows@,(index + 1) as int,found->0 as int));
            }
        }
        index += 1;
    }
    found.is_some()
}

// Rule — Only the canonical GitHub service requires the readiness read.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures nyxid_handoff_readiness_result(slug,result)))]
pub fn nyxid_handoff_needs_readiness(slug: &str) -> bool {
    slug == "api-github"
}
