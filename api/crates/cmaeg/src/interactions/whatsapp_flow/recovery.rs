//! Consumed cards are the encrypted outbox: no second write is needed for discoverability.
use super::super::{Error, InteractionStore};
use serde::Deserialize;
use std::borrow::Cow;

#[derive(Default)]
pub(crate) struct RecoveryPage {
    pub cards: Vec<(String, String)>,
    pub next: Option<String>,
}

#[derive(Deserialize)]
struct PhaseProbe<'a> {
    #[serde(default, borrow)]
    phase: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct PendingProbe {
    #[serde(default)]
    admitted: Option<bool>,
}

#[derive(Deserialize)]
struct WhatsappFlowProbe<'a> {
    #[serde(default, borrow)]
    phase: Option<PhaseProbe<'a>>,
    #[serde(default)]
    pending: Option<PendingProbe>,
}

#[derive(Deserialize)]
struct RecoveryProbe<'a> {
    #[serde(default)]
    expires_at: Option<i64>,
    #[serde(default)]
    superseded: bool,
    #[serde(default)]
    whatsapp_flow_reply_pending: bool,
    #[serde(default, borrow)]
    native_whatsapp_flow: Option<WhatsappFlowProbe<'a>>,
}

impl InteractionStore {
    pub(crate) async fn whatsapp_flow_recovery_page(
        &self,
        after: Option<&str>,
    ) -> Result<RecoveryPage, Error> {
        let records = self.channels.clone().whatsapp_flows();
        let rows = records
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
            // Prepared cards start at v1 with pending=None; ConfirmedUnbound/pending require v>=2.
            if entry.is_replica || head.version < 2 {
                continue;
            }
            let url = records
                .record_url(&head.record_id)
                .map_err(|_| Error::Unavailable)?;
            let row = match records.get(url.as_str()).await {
                Ok(row) => row,
                Err(crate::records::RecordError::NotFound) => continue,
                Err(_) => return Err(Error::Unavailable),
            };
            let Ok((bytes, named)) = self.open_card_blob(&head.record_id, &row.blob) else {
                continue;
            };
            let Ok(probe) = serde_json::from_slice::<RecoveryProbe<'_>>(&bytes) else {
                continue;
            };
            let Some(flow) = probe.native_whatsapp_flow else {
                continue;
            };
            let phase = flow.phase.as_ref().and_then(|phase| phase.phase.as_deref());
            let confirmed_unbound = phase == Some("confirmed_unbound");
            let pending_unadmitted = flow.pending.and_then(|p| p.admitted) == Some(false);
            let reply_pending =
                probe.whatsapp_flow_reply_pending && matches!(phase, Some("bound" | "declined"));
            if probe.superseded
                || probe
                    .expires_at
                    .is_none_or(|expires| expires <= super::super::now())
                || (!confirmed_unbound && !pending_unadmitted && !reply_pending)
            {
                continue;
            }
            let (card, _) =
                match self.decode_whatsapp_flow_card(&head.record_id, &bytes, named, row.version) {
                    Ok(card) => card,
                    Err(Error::Denied) => continue,
                    Err(e) => return Err(e),
                };
            if card.owner != head.owner {
                continue;
            }
            if !card.superseded
                && card.native_whatsapp_flow.as_ref().is_some_and(|a| {
                    matches!(a.phase, super::Phase::ConfirmedUnbound { .. })
                        || a.pending.as_ref().is_some_and(|p| !p.admitted)
                        || (card.whatsapp_flow_reply_pending
                            && matches!(
                                a.phase,
                                super::Phase::Bound { .. } | super::Phase::Declined { .. }
                            ))
                })
            {
                result.cards.push((card.id, card.channel_id.to_string()));
            }
        }
        Ok(result)
    }
}

impl InteractionStore {
    pub(crate) async fn recover_whatsapp_flow_binding(&self, id: &str) -> Result<(), Error> {
        let (mut card, version) = self.load_whatsapp_flow(id).await?;
        self.refresh_whatsapp_flow(&card).await?;
        if card
            .native_whatsapp_flow
            .as_ref()
            .is_some_and(|a| matches!(a.phase, super::Phase::ConfirmedUnbound { .. }))
        {
            self.bind_whatsapp_flow(&mut card, version).await?;
        }
        Ok(())
    }
}
