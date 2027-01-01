//! Fixed row and byte budgets for caller-owned transaction enumeration.
use crate::rules::{page_addition, transaction_page_limit, PageRefusal};
use futures_util::{Stream, TryStreamExt};
use mongodb::{bson::Document, error::Error};

// formal: core — Require a supported page size. | MongoDB driver error boundary | Render the original page limit refusal. | rules::transaction_page_limit
pub fn validate_limit(limit: u32) -> Result<(), Error> {
    transaction_page_limit(limit)
        .map_err(|()| Error::custom("transaction page limit must be 1..=256"))
}

// formal: core — Keep each row only inside the byte and row budgets. | MongoDB driver stream and BSON encoder | validate_limit checks the page size first. The driver gives the rows and the encoder their size, and the first error ends the page. | rules::page_addition
pub async fn collect(
    source: impl Stream<Item = Result<Document, Error>>,
    limit: u32,
) -> Result<Vec<Document>, Error> {
    validate_limit(limit)?;
    futures_util::pin_mut!(source);
    let mut rows = Vec::with_capacity(limit as usize);
    let mut bytes = 0_usize;
    while let Some(row) = source.try_next().await? {
        let size = mongodb::bson::serialize_to_vec(&row)
            .map_err(|_| Error::custom("transaction page BSON is invalid"))?
            .len();
        bytes = page_addition(bytes, size, rows.len(), limit).map_err(|refusal| match refusal {
            PageRefusal::Bytes => Error::custom("transaction page exceeds its byte budget"),
            PageRefusal::Rows => Error::custom("transaction page exceeds its row budget"),
        })?;
        rows.push(row);
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::MAX_PAGE_BYTES as MAX_BYTES;
    use futures_util::stream;
    use mongodb::bson::doc;

    #[tokio::test]
    async fn transaction_page_preserves_order_and_refuses_partial_driver_results() {
        let rows = vec![doc! {"_id":"a"}, doc! {"_id":"b"}];
        assert_eq!(
            collect(stream::iter(rows.clone().into_iter().map(Ok)), 2)
                .await
                .unwrap(),
            rows
        );
        assert!(collect(
            stream::iter([Ok(rows[0].clone()), Err(Error::custom("read unavailable"))]),
            2,
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn transaction_page_rejects_zero_unbounded_and_excess_rows() {
        for limit in [0, 257, u32::MAX] {
            assert!(collect(stream::empty(), limit).await.is_err());
        }
        assert!(collect(stream::iter([Ok(doc! {}), Ok(doc! {})]), 1)
            .await
            .is_err());
        assert!(
            collect(stream::iter((0..256).map(|n| Ok(doc! {"n":n}))), 256)
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn transaction_page_enforces_combined_bson_bytes_without_truncation() {
        // BSON includes its envelope; each row individually fits the budget.
        let row = doc! {"value":"x".repeat(MAX_BYTES / 2)};
        assert!(collect(stream::iter([Ok(row.clone())]), 1).await.is_ok());
        assert!(collect(stream::iter([Ok(row.clone()), Ok(row)]), 2)
            .await
            .is_err());
        assert!(
            collect(stream::iter([Ok(doc! {"value":"x".repeat(MAX_BYTES)})]), 1)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn transaction_page_reports_byte_refusal_before_row_refusal() {
        let source = stream::iter([Ok(doc! {}), Ok(doc! {"value":"x".repeat(4 * 1024 * 1024)})]);
        let error = collect(source, 1).await.unwrap_err();
        assert_eq!(
            error.get_custom::<&str>().copied(),
            Some("transaction page exceeds its byte budget")
        );
    }
}
