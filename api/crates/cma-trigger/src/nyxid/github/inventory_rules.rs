//! Exact binding and status rules for observed provider inventory.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_rules_spec.rs");

mod proof_annotations {
    #[allow(unused_macros)]
    macro_rules! proof {
        ($($tokens:tt)*) => {};
    }
    pub(super) use proof;
}
#[allow(unused_imports)]
use proof_annotations::*;

// Rule — A catalog slug must identify one row before its ID can be used.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_catalog_result(slug,rows,result)))]
pub fn github_catalog_index(slug: &str, rows: &[&str]) -> Option<usize> {
    let mut found = None;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= rows.len(),
            found is None ==> forall|j:int| 0 <= j < index ==> (#[trigger] rows@[j])@ != slug@,
            found is Some ==> github_catalog_single(slug,rows@,index as int,found->0 as int),
        decreases rows.len() - index,
    ))]
    while index < rows.len() {
        if rows[index] == slug {
            if found.is_some() {
                proof! {
                    let previous = found->0 as int;
                    assert(rows@[previous]@ == slug@);
                    assert(rows@[index as int]@ == slug@);
                    assert forall|i:int| 0 <= i < rows@.len() implies
                        !(#[trigger] github_catalog_single(slug,rows@,rows@.len() as int,i)) by {
                        if i == previous {
                            assert(rows@[index as int]@ == slug@);
                        } else {
                            assert(rows@[previous]@ == slug@);
                        }
                    }
                }
                return None;
            }
            found = Some(index);
        }
        proof! {
            if found is Some {
                assert(github_catalog_single(slug,rows@,(index+1) as int,found->0 as int));
            }
        }
        index += 1;
    }
    proof! {
        if found is Some {
            assert(exists|i:int| #[trigger] github_catalog_single(slug,rows@,rows@.len() as int,i));
        }
    }
    found
}

// Rule — Read evidence must agree on all three bindings and retain usable labels and scopes.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_detail_result(expected,actual,label_valid,scopes,result)))]
pub fn github_detail_binding(
    expected: (&str, &str, &str),
    actual: (&str, &str, Option<&str>),
    label_valid: bool,
    scopes: Option<(usize, bool)>,
) -> bool {
    expected.0 == actual.0
        && expected.1 == actual.1
        && actual.2 == Some(expected.2)
        && label_valid
        && match scopes {
            None => true,
            Some((count, valid)) => count <= 100 && valid,
        }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubEvidenceState {
    Active,
    Inactive,
    Unknown,
}

// Rule — A disabled row is inactive. Active requires all three exact OAuth status values.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_evidence_result(active,kind,status,connection,result)))]
pub fn github_evidence_state(
    active: Option<bool>,
    kind: Option<&str>,
    status: Option<&str>,
    connection: Option<&str>,
) -> GitHubEvidenceState {
    match active {
        Some(false) => GitHubEvidenceState::Inactive,
        Some(true)
            if kind == Some("oauth2")
                && status == Some("active")
                && connection == Some("active") =>
        {
            GitHubEvidenceState::Active
        }
        _ => GitHubEvidenceState::Unknown,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitHubBindingDecision {
    Exact,
    Missing,
    Unverified,
}

// Rule — A default can name only the singleton permitted row from the exact catalog.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_default_evidence_result(catalog,count,first,result)))]
pub fn github_default_evidence(
    catalog: &str,
    count: usize,
    first: Option<(bool, Option<&str>, Option<bool>)>,
) -> GitHubBindingDecision {
    if count == 0 {
        return GitHubBindingDecision::Missing;
    }
    match (count, first) {
        (1, Some((true, Some(actual), active))) if actual == catalog => match active {
            Some(true) => GitHubBindingDecision::Exact,
            Some(false) => GitHubBindingDecision::Missing,
            None => GitHubBindingDecision::Unverified,
        },
        _ => GitHubBindingDecision::Unverified,
    }
}

// Rule — A singleton explicit connection must be usable and match the requested catalog.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures github_exact_evidence_result(catalog,actual,usable,result)))]
pub fn github_exact_evidence(catalog: &str, actual: Option<&str>, usable: bool) -> bool {
    usable && actual == Some(catalog)
}
