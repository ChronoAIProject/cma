//! Permanently refuse retained personal attribution until identity codecs ship.
use super::reference_hold_rules::{
    first_attributed_subject, identity_reference_paths, AttributedSubject,
};
use super::{references::Redaction, Error};
use layer2_core::account_deletion::ErasureBlock;
use mongodb::{bson::Document, Database};
use std::collections::BTreeSet;

// formal: core — Hold the first exact retained identity that belongs to the erasure cohort. | BSON schema paths | Supply all declared paths in order and attribute the hold to the exact observed cohort subject. | store::account_erasure::reference_hold_rules::first_attributed_subject
pub(super) async fn redact(
    _db: &Database,
    collection: &str,
    row: &Document,
    subjects: &BTreeSet<String>,
) -> Result<Redaction, Error> {
    match identity_block_subject(collection, row, subjects) {
        Some(subject) => Err(Error::blocked(
            subject,
            ErasureBlock::IdentityRedactionPending {
                collection: collection.into(),
            },
        )),
        None => Ok(Redaction::Unchanged),
    }
}

// formal: core — Detect retained identity only at declared schema paths. | BSON schema paths | Scan the checked paths and their array values in order, then return the first checked subject. | store::account_erasure::reference_hold_rules::identity_reference_paths
fn identity_block_subject<'a>(
    collection: &str,
    row: &'a Document,
    subjects: &BTreeSet<String>,
) -> Option<&'a str> {
    let paths = identity_reference_paths(collection);
    // This is an exact schema-field refusal, never a search of arbitrary text.
    // Keep all catalog identity scans active so unsupported residue cannot be
    // silently reported as complete. This adapter performs no storage writes.
    let observations: Vec<_> = paths
        .iter()
        .flat_map(|path| super::selectors::strings(row, path))
        .map(|subject| AttributedSubject {
            subject,
            in_cohort: subjects.contains(subject),
        })
        .collect();
    first_attributed_subject(&observations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mongodb::bson::doc;

    #[test]
    fn retained_identity_holds_the_first_exact_cohort_subject() {
        let subjects = BTreeSet::from(["first".into(), "last".into()]);
        let row = doc! {"record": {
            "actor":{"subject":"first"},
            "resources":{"observations":{"basis":{"subject":"last"}}},
        }};
        assert_eq!(
            identity_block_subject("command_authorization_audits", &row, &subjects),
            Some("first")
        );
        let last = doc! {"record":{"resources":{"observations":[{"basis":{"subject":"other"}},{"basis":{"subject":"last"}}]}}};
        assert_eq!(
            identity_block_subject("command_authorization_audits", &last, &subjects),
            Some("last")
        );
        assert_eq!(identity_block_subject("unrelated", &last, &subjects), None);
        let text = doc! {"record":{"title":"last"}};
        assert_eq!(
            identity_block_subject("command_authorization_audits", &text, &subjects),
            None
        );
    }
}
