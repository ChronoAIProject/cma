#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("inventory_gate_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryClaimRecord<'a> {
    Foreign,
    Missing,
    Decode(&'a str),
}

// Rule — Only an owned Claim with a bounded allocation annotation supplies bytes for decoding.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_claim_record_rule(owner, deployment, annotation, result)))]
pub fn inventory_claim_record<'a>(
    owner: Option<&str>,
    deployment: &str,
    annotation: Option<&'a str>,
) -> InventoryClaimRecord<'a> {
    match owner {
        Some(owner) if owner == deployment => {}
        _ => return InventoryClaimRecord::Foreign,
    }
    match annotation {
        Some(record) if record.as_bytes().len() <= 128 * 1024 => {
            InventoryClaimRecord::Decode(record)
        }
        _ => InventoryClaimRecord::Missing,
    }
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum InventoryPageRefusal {
    MissingVersion,
    ChangedVersion,
    DidNotAdvance,
    PageBound,
}

impl InventoryPageRefusal {
    // formal: no decision — Carry the existing literal message for each refusal tag.
    pub fn message(self) -> &'static str {
        match self {
            Self::MissingVersion => "native cleanup inventory has no version",
            Self::ChangedVersion => "native cleanup inventory changed between pages",
            Self::DidNotAdvance => "native cleanup inventory did not advance",
            Self::PageBound => "native cleanup inventory exceeds its page bound",
        }
    }
}

// Rule — Require a nonempty page version and preserve the version retained from the first page.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_page_version_rule(retained, observed, result)))]
pub fn inventory_page_version<'a>(
    retained: Option<&str>,
    observed: Option<&'a str>,
) -> Result<&'a str, InventoryPageRefusal> {
    let observed = match observed {
        Some(version) if !version.is_empty() => version,
        _ => return Err(InventoryPageRefusal::MissingVersion),
    };
    match retained {
        Some(version) if version != observed => Err(InventoryPageRefusal::ChangedVersion),
        _ => Ok(observed),
    }
}

// Rule — An absent or empty token completes the list. A present token must fit its byte bound.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_page_token_rule(observed, result)))]
pub fn inventory_page_token(observed: Option<&str>) -> Result<Option<&str>, InventoryPageRefusal> {
    match observed {
        Some(token) if token.as_bytes().len() > 16_384 => Err(InventoryPageRefusal::DidNotAdvance),
        Some(token) if !token.is_empty() => Ok(Some(token)),
        _ => Ok(None),
    }
}

// Rule — Refuse a repeated continuation before enforcing the limit on nonterminal pages.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_page_progress_rule(retained@, observed, pages, result)))]
pub fn inventory_page_progress(
    retained: &[String],
    observed: &str,
    pages: usize,
) -> Result<(), InventoryPageRefusal> {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= retained.len(),
            forall |i: int| 0 <= i < index ==> (#[trigger] retained@[i])@ != observed@,
        decreases retained.len() - index,
    ))]
    while index < retained.len() {
        if retained[index].as_str() == observed {
            #[cfg(verus_keep_ghost)]
            ::vstd::prelude::proof! {
                assert(exists |i: int| 0 <= i < retained@.len()
                    && (#[trigger] retained@[i])@ == observed@) by {
                    assert(0 <= (index as int) < retained@.len());
                    assert(retained@[index as int]@ == observed@);
                };
            }
            return Err(InventoryPageRefusal::DidNotAdvance);
        }
        index += 1;
    }
    if pages >= 100 {
        return Err(InventoryPageRefusal::PageBound);
    }
    Ok(())
}

// Rule — At most 10,000 distinct identities may be retained by one inventory.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures inventory_identity_count_rule(count, result)))]
pub fn inventory_identity_count_allowed(count: usize) -> bool {
    count <= 10_000
}
