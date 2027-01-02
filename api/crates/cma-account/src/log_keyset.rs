//! Reuse frozen carrier indexes without preparing or changing their DDL.

use crate::log_keyset_policy::{
    installed_log_order, log_continuation, log_key_values, log_order, missing_log_namespace,
    LogIndex, LogIndexOptions, LogOrder,
};
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Bson, Document},
    error::ErrorKind,
    options::Hint,
    Database, IndexModel,
};

#[derive(Clone, Copy)]
pub struct Order(LogOrder);

#[derive(Debug)]
pub struct InvalidLogKey(pub &'static str);

// formal: core — Select the exact usable installed index for the carrier. | MongoDB index model | Give the checked rule every observed index in driver order. | log_keyset_policy::installed_log_order
pub fn installed(name: &str, indexes: &[IndexModel]) -> bool {
    let Some(order) = log_order(name) else {
        return false;
    };
    installed_log_order(
        order,
        &indexes.iter().map(observe_index).collect::<Vec<_>>(),
    )
    .is_some()
}

// formal: blocked — The MongoDB driver lists indexes or returns the actual command error to the checked fallback. | store::account_erasure::round4_query_tests::segmented_effect_keysets_reuse_frozen_indexes_with_bounded_explains
pub async fn available(db: &Database, name: &str) -> mongodb::error::Result<Option<Order>> {
    let Some(order) = log_order(name) else {
        return Ok(None);
    };
    let indexes = match db.collection::<Document>(name).list_indexes().await {
        Ok(cursor) => cursor.try_collect::<Vec<_>>().await?,
        Err(error) => {
            let code = match error.kind.as_ref() {
                ErrorKind::Command(command) => Some(command.code),
                _ => None,
            };
            if missing_log_namespace(code) {
                return Ok(None);
            }
            return Err(error);
        }
    };
    Ok(installed_log_order(
        order,
        &indexes.iter().map(observe_index).collect::<Vec<_>>(),
    )
    .map(Order))
}

// formal: no decision — Project the driver's ordered BSON keys and index options into observations for the checked rule.
fn observe_index(index: &IndexModel) -> LogIndex<'_> {
    LogIndex {
        keys: index
            .keys
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_i32()))
            .collect(),
        options: index.options.as_ref().map(|options| LogIndexOptions {
            sparse: options.sparse,
            hidden: options.hidden,
            partial_filter_present: options.partial_filter_expression.is_some(),
            unique: options.unique,
        }),
    }
}

impl Order {
    // formal: no decision — Encode the planned key order and direction in the driver hint.
    pub fn hint(self) -> Hint {
        let mut hint = doc! {(self.0.prefix): self.0.direction};
        hint.extend(self.sort());
        Hint::Keys(hint)
    }

    // formal: no decision — Encode the planned non-Agent fields and direction in the driver sort.
    pub fn sort(self) -> Document {
        self.0
            .fields
            .iter()
            .map(|key| ((*key).into(), Bson::Int32(self.0.direction)))
            .collect()
    }

    // formal: core — Encode every checked exclusive lexicographic range. | BSON cursor codec | Forward the validated fields and the planned comparison scope. | log_keyset_policy::log_continuation
    pub fn query(
        self,
        mut filter: Document,
        after: Option<&Bson>,
    ) -> Result<Document, InvalidLogKey> {
        const CURSOR: &str = "log keyset cursor";
        if let Some(after) = after {
            let position = after.as_document().ok_or(InvalidLogKey(CURSOR))?;
            let values = self.values(position, CURSOR)?;
            let continuation = log_continuation(&values);
            let ranges: Vec<Document> = continuation
                .ranges
                .into_iter()
                .map(|range| {
                    let mut clause: Document = range
                        .equal
                        .iter()
                        .map(|(key, value)| ((*key).into(), (*value).clone()))
                        .collect();
                    let (key, value) = range.greater;
                    clause.insert(key, doc! {(continuation.comparison): value});
                    clause
                })
                .collect();
            filter.insert(continuation.alternatives, ranges);
        }
        Ok(filter)
    }

    // formal: core — Encode the entire checked cursor position. | BSON cursor codec | Preserve the input field order and values. | log_keyset_policy::log_key_values
    pub fn position(self, row: &Document, name: &'static str) -> Result<Bson, InvalidLogKey> {
        let fields = self.values(row, name)?;
        Ok(Bson::Document(
            fields
                .into_iter()
                .map(|(key, value)| (key.into(), value.clone()))
                .collect(),
        ))
    }

    // formal: core — Require every declared cursor value. | BSON cursor codec | Pass every lookup, including missing entries, to the checked rule. | log_keyset_policy::log_key_values
    fn values<'a>(
        self,
        row: &'a Document,
        invalid: &'static str,
    ) -> Result<Vec<(&'static str, &'a Bson)>, InvalidLogKey> {
        let observed: Vec<_> = self.0.fields.iter().map(|key| row.get(*key)).collect();
        log_key_values(self.0, &observed).ok_or(InvalidLogKey(invalid))
    }
}
