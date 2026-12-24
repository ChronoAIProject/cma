//! Definitions that move to `cma-core-store`.

use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReadyProofRequest {
    pub(crate) id: SandboxId,
    pub(crate) revision: u64,
}

pub(in super::super) const RETIREMENT_SETTLED_FIELD: &str = "retirement_settled";

pub(in super::super) async fn ensure_indexes(
    collection: &Collection<Document>,
) -> Result<(), layer2_core::StoreError> {
    let partial = |keys: Document, filter: Document, name: Option<&str>| {
        let mut opts = IndexOptions::builder()
            .partial_filter_expression(filter)
            .build();
        opts.name = name.map(str::to_owned);
        IndexModel::builder().keys(keys).options(opts).build()
    };
    crate::store::schema::startup_indexes(
        collection,
        [
            IndexModel::builder()
                .keys(doc! {"kind":1,"state":1,"check_after":1,"lease_until":1})
                .build(),
            IndexModel::builder()
                .keys(doc! {
                    "kind": 1,
                    RETIREMENT_SETTLED_FIELD: 1,
                    "state": 1,
                    "record.payload.state": 1,
                })
                .build(),
            partial(
                doc! { RETIREMENT_SETTLED_FIELD: 1 },
                non_int_marker_filter(),
                Some("retirement_settled_non_int_numeric"),
            ),
            partial(doc! {"kind.0":1}, doc! {"kind.0":{"$exists":true}}, None),
            partial(
                doc! {"retirement_settled.0":1},
                doc! {"retirement_settled.0":{"$exists":true}},
                None,
            ),
            partial(doc! {"state.0":1}, doc! {"state.0":{"$exists":true}}, None),
            partial(
                doc! {"record.payload.state.0":1},
                doc! {"record.payload.state.0":{"$exists":true}},
                None,
            ),
        ],
    )
    .await
    .map(|_| ())
    .map_err(|e| layer2_core::StoreError::Unavailable(e.to_string()))
}

pub(super) fn unavailable(error: mongodb::error::Error) -> SandboxStoreError {
    SandboxStoreError::Unavailable(error.to_string())
}
