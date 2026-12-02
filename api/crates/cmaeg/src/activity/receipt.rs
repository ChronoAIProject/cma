use super::*;
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

impl ActivityStore {
    pub(in crate::activity) async fn persist_receipt(
        &self,
        owner: &str,
        record: &str,
        row: ChannelActivity,
        received: time::OffsetDateTime,
    ) -> Result<(), RecordError> {
        let _guard = self.writes[stripe(record)].lock().await;
        let mut day = utc_day(received);
        if day < today() - RETENTION_DAYS + 1 {
            return Err(malformed());
        }
        // Source retries may cross midnight. Find the retained first receipt
        // before choosing a daily bucket, so replay never looks newly received.
        let retained = try_join_all(
            (0..RETENTION_DAYS).map(|offset| self.read(owner, record, today() - offset)),
        )
        .await?;
        let legacy = retained.into_iter().flatten().find_map(|(bucket, _)| {
            let existing = bucket
                .items
                .into_iter()
                .find(|item| item.event_id == row.event_id)?;
            day = bucket.day;
            Some(existing)
        });
        if self.history.capturing() {
            if let Some(original) = legacy {
                self.history
                    .import_legacy(owner, record, original, (day + RETENTION_DAYS) * 86_400_000)
                    .await
                    .map_err(history_error)?;
            } else {
                self.history
                    .received(owner, record, row.clone())
                    .await
                    .map_err(history_error)?;
            }
        }
        let event_id = row.event_id.clone();
        self.modify_inner(owner, record, day, BucketWrite::Normal, move |bucket| {
            if let Some(existing) = bucket.items.iter_mut().find(|r| r.event_id == row.event_id) {
                for consumer in &row.consumers {
                    if !existing
                        .consumers
                        .iter()
                        .any(|c| c.consumer_id == consumer.consumer_id)
                    {
                        existing.consumers.push(consumer.clone());
                    }
                }
            } else {
                bucket.items.push(row.clone());
            }
        })
        .await?;
        let mut contexts = self.contexts.lock().unwrap();
        if contexts.len() >= 4096 {
            contexts.pop_first();
        }
        contexts.insert((record.into(), event_id), (owner.into(), day));
        Ok(())
    }
    pub(in crate::activity) async fn persist_refusal(
        &self,
        owner: &str,
        record: &str,
        receipt: &ChannelActivity,
    ) -> Result<(), RecordError> {
        let original_day = refusal_day(receipt)?;
        let today = today();
        let buckets = try_join_all(
            (0..RETENTION_DAYS).map(|offset| self.read(owner, record, today - offset)),
        )
        .await?;
        let retained: Vec<_> = buckets
            .into_iter()
            .rev()
            .flatten()
            .filter_map(|(bucket, _)| {
                find_receipt(bucket.items, receipt).map(|first| (bucket.day, first))
            })
            .collect();
        // Older writers could commit history before recent Activity, leaving
        // recent missing or reflecting a later delivery.
        let history = self
            .history
            .first_receipt(owner, record, &receipt.event_id)
            .await
            .map_err(history_error)?;
        if !retained.is_empty() {
            return self
                .confirm_refusal(owner, record, receipt, original_day, retained, history)
                .await;
        }
        if original_day < today - RETENTION_DAYS + 1 {
            return validate_refusal(receipt, &history.ok_or_else(malformed)?);
        }
        if original_day > today {
            return Err(malformed());
        }
        let row = history.as_ref().unwrap_or(receipt);
        validate_refusal(receipt, row)?;
        // The original UTC day sends all replicas to the same conditional write.
        let write = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            self.modify(owner, record, original_day, |bucket| {
                if !bucket
                    .items
                    .iter()
                    .any(|item| item.event_id == row.event_id)
                {
                    bucket.items.push(row.clone());
                }
            }),
        )
        .await;
        // Confirm the actual winner after conflicts or a lost acknowledgement.
        let first = self
            .read(owner, record, original_day)
            .await?
            .and_then(|(bucket, _)| find_receipt(bucket.items, receipt));
        let Some(first) = first else {
            write.map_err(|_| unavailable())??;
            return Err(unavailable());
        };
        self.confirm_refusal(
            owner,
            record,
            receipt,
            original_day,
            vec![(original_day, first)],
            history,
        )
        .await
    }

    async fn confirm_refusal(
        &self,
        owner: &str,
        record: &str,
        receipt: &ChannelActivity,
        original_day: i64,
        retained: Vec<(i64, ChannelActivity)>,
        mut history: Option<ChannelActivity>,
    ) -> Result<(), RecordError> {
        for (_, row) in &retained {
            validate_refusal(receipt, row)?;
        }
        if history.is_none() && self.history.capturing() {
            let (day, first) = retained.first().ok_or_else(malformed)?;
            if *day == original_day {
                self.history
                    .received(owner, record, first.clone())
                    .await
                    .map_err(history_error)?;
            } else {
                self.history
                    .import_legacy(
                        owner,
                        record,
                        first.clone(),
                        (day + RETENTION_DAYS) * 86_400_000,
                    )
                    .await
                    .map_err(history_error)?;
            }
            // A concurrent capture or import may have installed an earlier receipt.
            history = self
                .history
                .first_receipt(owner, record, &receipt.event_id)
                .await
                .map_err(history_error)?;
        }
        if let Some(history) = history {
            validate_refusal(receipt, &history)?;
            for (day, row) in retained {
                if row.received_at != history.received_at {
                    self.reconcile_refusal(owner, record, day, &history).await?;
                }
            }
        }
        Ok(())
    }

    async fn reconcile_refusal(
        &self,
        owner: &str,
        record: &str,
        day: i64,
        history: &ChannelActivity,
    ) -> Result<(), RecordError> {
        let _guard = self.writes[stripe(record)].lock().await;
        let write = self
            .modify_inner(owner, record, day, BucketWrite::PreserveItems, |bucket| {
                if let Some(row) = bucket.items.iter_mut().find(|row| {
                    row.event_id == history.event_id && validate_refusal(history, row).is_ok()
                }) {
                    row.received_at.clone_from(&history.received_at);
                }
            })
            .await;
        let confirmed = self
            .read(owner, record, day)
            .await?
            .and_then(|(bucket, _)| find_receipt(bucket.items, history));
        if let Some(row) = confirmed {
            validate_refusal(history, &row)?;
            if row.received_at == history.received_at {
                return Ok(());
            }
        }
        write?;
        Err(unavailable())
    }
}

fn refusal_day(receipt: &ChannelActivity) -> Result<i64, RecordError> {
    OffsetDateTime::parse(&receipt.occurred_at, &Rfc3339)
        .map(utc_day)
        .map_err(invalid)
}

fn utc_day(time: OffsetDateTime) -> i64 {
    time.unix_timestamp().div_euclid(86_400)
}

fn find_receipt(items: Vec<ChannelActivity>, receipt: &ChannelActivity) -> Option<ChannelActivity> {
    items
        .into_iter()
        .find(|item| item.event_id == receipt.event_id)
}

fn validate_refusal(receipt: &ChannelActivity, first: &ChannelActivity) -> Result<(), RecordError> {
    if receipt.source_refusal.is_none()
        || first.source_refusal != receipt.source_refusal
        || !first.consumers.is_empty()
    {
        return Err(malformed());
    }
    Ok(())
}
