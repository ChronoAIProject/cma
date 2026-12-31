use super::{
    super::{read_cycle::indexed_read_key, shared_projection},
    *,
};
use crate::replay_rules::{
    binding_refresh, receipt_read, response_page_entry, response_page_seen, ReceiptRead,
    ResponsePageEntry,
};
use layer2_core::sandbox::AgentResponseObservation;
use tracing::Instrument;

impl Open {
    // formal: core — Check the complete receipt before applying the current review hold. | replay_rules::receipt_read
    pub(super) async fn current_command(
        &self,
        preflight: bool,
    ) -> Result<(AgentResponseReading, AgentEventStreamHeader), ReadFailure> {
        let (command, header, review_required) = if self.observation.is_some() {
            let id = self
                .receipt
                .response_id
                .as_ref()
                .ok_or(ReadFailure::Receipt)?;
            self.state
                .commands
                .response_for_observed_stream(&self.state.reads, &self.authorization, id)
                .await
        } else {
            self.state
                .commands
                .response_for_receipt_stream(
                    &self.state.reads,
                    &self.authorization,
                    &self.receipt,
                    preflight,
                )
                .await
        }
        .map_err(ReadFailure::from)?;
        match receipt_read(
            (&self.receipt).into(),
            (&command.command.receipt).into(),
            review_required,
        ) {
            ReceiptRead::Mismatch => return Err(ReadFailure::Receipt),
            ReceiptRead::Review => return Err(ReadFailure::ReviewRequired),
            ReceiptRead::Continue => {}
        }
        Ok((command, header))
    }

    pub(super) async fn refresh_once(&self) -> Result<Option<PreparedRefresh>, ReadFailure> {
        // Always re-read current command state and authority, including on quiet
        // heads: queued rejection and revocation need not append Agent events.
        let (command, header) = self
            .current_command(self.prepare_bound_page && self.first)
            .await?;
        if !binding_refresh(
            self.prepare_bound_page,
            self.first,
            self.buffered_binding.as_ref().map(ResponseDispatch::from),
            command.output_binding.as_ref().map(ResponseDispatch::from),
        ) {
            return Err(ReadFailure::ReviewRequired);
        }
        let current = Seen { command, header };
        if self.seen.as_ref() == Some(&current) {
            return Ok(None);
        }
        let history = if let Some(binding) = current.command.output_binding.as_ref() {
            let turn = binding.turn_sequence;
            let origin = self.state.agent_page_origin.clone();
            let reading = current.command.clone();
            let next = self.next;
            let key = indexed_read_key(&reading, Some(next), &self.authorization)?;
            let observation = self
                .state
                .reads
                .read_response_stream_page(
                    &self.authorization,
                    turn,
                    key,
                    self.prepare_bound_page && self.first,
                    Some(binding),
                    move |source| {
                        Box::pin(async move { indexed::read(source, &origin, reading, next).await })
                    },
                )
                .instrument(self.failures.capture_span(next))
                .await
                .map_err(ReadFailure::from)?;
            match observation {
                AgentResponseObservation::Indexed(page) => {
                    return Ok(Some(PreparedRefresh {
                        binding: current.command.output_binding.clone(),
                        terminal: page.terminal,
                        more: page.more,
                        last: Some(page.last),
                        pagination_required: page.pagination_required,
                        pending: page.events.into(),
                        seen: response_page_seen(page.more, page.through, current.header.head)
                            .then_some(current),
                    }));
                }
                AgentResponseObservation::Legacy(history) => history,
            }
        } else {
            self.state
                .reads
                .read_unbound_response_snapshot(&self.authorization)
                .await
                .map_err(ReadFailure::from)?
        };
        let bound = current.command.command.turn_sequence.is_some();
        let response = shared_projection::project(&self.state, current.command.clone(), &history)
            .ok_or(ReadFailure::Projection)?;
        let events = projection::events(&response, bound);
        let last = events.last().and_then(|v| v["sequence_number"].as_u64());
        let mut prepared = PreparedRefresh {
            binding: current.command.output_binding.clone(),
            pending: VecDeque::new(),
            terminal: response.terminal(),
            more: false,
            last,
            pagination_required: false,
            seen: None,
        };
        if self.observation.is_some() || self.durable_recovery {
            let mut bytes = 0;
            for event in events.into_iter().filter(|event| {
                event["sequence_number"]
                    .as_u64()
                    .is_some_and(|seq| seq >= self.next)
            }) {
                let size = serde_json::to_vec(&event)
                    .map_err(|_| ReadFailure::Projection)?
                    .len();
                match response_page_entry(
                    prepared.pending.len(),
                    bytes,
                    size,
                    layer2_core::sandbox::agent_observation::MAX_PAGE_BYTES,
                ) {
                    ResponsePageEntry::Add(total) => bytes = total,
                    ResponsePageEntry::TooLarge => {
                        prepared.pagination_required = true;
                        prepared.terminal = false;
                        break;
                    }
                    ResponsePageEntry::NextPage => {
                        prepared.more = true;
                        prepared.terminal = false;
                        break;
                    }
                }
                prepared.pending.push_back(event);
            }
        } else {
            prepared.pending = events.into();
        }
        self.state
            .reads
            .validate_event_stream(&self.authorization)
            .await
            .map_err(ReadFailure::Release)?;
        prepared.seen =
            response_page_seen(prepared.more, history.head, current.header.head).then_some(current);
        Ok(Some(prepared))
    }
}
