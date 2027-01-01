//! Compare the installed index semantics, including explicit nonunique indexes.
use super::rules::{collations_match, index_matches, primary_unique, IndexComparison, IndexFlags};
use mongodb::{
    bson,
    options::{Collation, IndexOptions},
    IndexModel,
};

// formal: core — Compare an index with the primary index of every collection. | MongoDB index model | Read an omitted unique flag as set, then compare the complete options. | agent_log_segments::schema::rules::primary_unique
pub(super) fn primary_matches(actual: &IndexModel) -> bool {
    let mut actual = actual.clone();
    if let Some(options) = actual.options.as_mut() {
        options.unique = Some(primary_unique(options.unique));
    }
    matches(
        &actual,
        &IndexModel::builder()
            .keys(bson::doc! {"_id":1})
            .options(
                IndexOptions::builder()
                    .name("_id_".to_owned())
                    .unique(true)
                    .build(),
            )
            .build(),
    )
}

// formal: core — Compare the installed options with the defined ones. | MongoDB index model and BSON equality | Observe each option, and nothing when one side has no options. | agent_log_segments::schema::rules::index_matches
pub(super) fn matches(actual: &IndexModel, expected: &IndexModel) -> bool {
    let options = actual.options.as_ref().zip(expected.options.as_ref());
    index_matches(options.map(|(installed, defined)| IndexComparison {
        same_keys: actual.keys.iter().eq(expected.keys.iter()),
        same_name: installed.name == defined.name,
        same_filter: installed.partial_filter_expression == defined.partial_filter_expression,
        same_expiry: installed.expire_after == defined.expire_after,
        same_collation: collation_matches(installed.collation.as_ref(), defined.collation.as_ref()),
        installed: flags(installed),
        defined: flags(defined),
    }))
}

// formal: no decision — Name the three flags as they are reported.
fn flags(options: &IndexOptions) -> IndexFlags {
    IndexFlags {
        unique: options.unique,
        sparse: options.sparse,
        hidden: options.hidden,
    }
}

// formal: core — Compare two collations as stored documents. | MongoDB collation and BSON | A collation that cannot be encoded equals no other one. | agent_log_segments::schema::rules::collations_match
fn collation_matches(actual: Option<&Collation>, expected: Option<&Collation>) -> bool {
    let simple = |defined: &Collation| {
        bson::serialize_to_document(defined)
            .is_ok_and(|value| value == bson::doc! {"locale":"simple"})
    };
    let equal = |installed: &Collation, defined: &Collation| {
        let defined = bson::serialize_to_document(defined);
        bson::serialize_to_document(installed)
            .is_ok_and(|installed| defined.is_ok_and(|defined| installed == defined))
    };
    collations_match(actual, expected, simple, equal)
}
