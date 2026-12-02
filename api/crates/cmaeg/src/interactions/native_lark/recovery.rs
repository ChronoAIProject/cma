//! Consumed cards are the encrypted outbox: no second write is needed for discoverability.
use super::super::{Error, InteractionStore};
use serde::Deserialize;

#[derive(Default)]
pub(crate) struct RecoveryPage {
    pub cards: Vec<(String, String)>,
    pub next: Option<String>,
}

#[derive(Deserialize)]
struct PendingProbe {
    #[serde(default)]
    admitted: Option<bool>,
}

#[derive(Deserialize)]
struct NativeLarkProbe {
    #[serde(default)]
    pending: Option<PendingProbe>,
}

#[derive(Deserialize)]
struct RecoveryProbe {
    #[serde(default)]
    expires_at: Option<i64>,
    #[serde(default)]
    superseded: bool,
    #[serde(default)]
    native_lark: Option<NativeLarkProbe>,
}

impl InteractionStore {
    pub(crate) async fn native_lark_recovery_page(
        &self,
        after: Option<&str>,
    ) -> Result<RecoveryPage, Error> {
        let rows = self
            .records
            .list_discovery(None, after, 32)
            .await
            .map_err(|_| Error::Unavailable)?;
        let mut result = RecoveryPage {
            cards: vec![],
            next: (rows.len() == 32).then(|| rows.last().unwrap().head.record_id.clone()),
        };
        let mut previous = after.map(str::to_owned);
        if rows.len() > 32 {
            return Err(Error::Unavailable);
        }
        for entry in rows {
            let head = entry.head;
            if previous.as_ref().is_some_and(|p| head.record_id <= *p) {
                return Err(Error::Unavailable);
            }
            previous = Some(head.record_id.clone());
            // Prepare/replacement write v1 and bind writes v>=2; consume writes v>=3.
            if entry.is_replica || head.version < 3 {
                continue;
            }
            let url = self
                .records
                .record_url(&head.record_id)
                .map_err(|_| Error::Unavailable)?;
            let row = match self.records.get(url.as_str()).await {
                Ok(row) => row,
                Err(crate::records::RecordError::NotFound) => continue,
                Err(_) => return Err(Error::Unavailable),
            };
            let Ok((bytes, consumer_kind)) = self.open_card_blob(&head.record_id, &row.blob) else {
                continue;
            };
            let Ok(probe) = serde_json::from_slice::<RecoveryProbe>(&bytes) else {
                continue;
            };
            if probe.superseded
                || probe
                    .expires_at
                    .is_none_or(|expires| expires <= super::super::now())
                || probe
                    .native_lark
                    .and_then(|a| a.pending)
                    .and_then(|p| p.admitted)
                    != Some(false)
            {
                continue;
            }
            let (card, _) =
                match self.decode_card(&head.record_id, &bytes, consumer_kind, row.version) {
                    Ok(card) => card,
                    Err(Error::Denied) => continue,
                    Err(e) => return Err(e),
                };
            if card.owner != head.owner {
                continue;
            }
            if !card.superseded
                && card
                    .native_lark
                    .as_ref()
                    .and_then(|a| a.pending.as_ref())
                    .is_some_and(|p| !p.admitted)
            {
                result.cards.push((card.id, card.channel_id.to_string()));
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "recovery_tests.rs"]
mod tests;
