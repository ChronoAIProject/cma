use super::{
    super::{read_cycle::indexed_read_key, shared_projection},
    *,
};
use layer2_core::sandbox::AgentResponseObservation;
use tracing::Instrument;

impl Open {
    pub(super) async fn observed_command(
        &self,
    ) -> Result<(AgentResponseReading, AgentEventStreamHeader), ReadFailure> {
        let id = self
            .receipt
            .response_id
            .as_ref()
            .ok_or(ReadFailure::Receipt)?;
        let (command, header, review_required) = self
            .state
            .commands
            .response_for_observed_stream(&self.state.reads, &self.authorization, id)
            .await
            .map_err(ReadFailure::from)?;
        if command.command.receipt != self.receipt {
            return Err(ReadFailure::Receipt);
        }
        if review_required {
            return Err(ReadFailure::ReviewRequired);
        }
        Ok((command, header))
    }

    pub(super) async fn refresh_once(&self) -> Result<Option<PreparedRefresh>, ReadFailure> {
        if self.observation.is_none() {
            review::check_with_preflight(
                &self.state,
                &self.authorization,
                &self.receipt,
                self.prepare_bound_page && self.first,
            )
            .await?;
        }
        let id = self
            .receipt
            .response_id
            .as_ref()
            .ok_or(ReadFailure::Receipt)?;
        // Always re-read current command state and authority, including on quiet
        // heads: queued rejection and revocation need not append Agent events.
        let (command, header) = if self.observation.is_some() {
            self.observed_command().await?
        } else {
            let command = self
                .state
                .commands
                .response_for_stream(&self.authorization, id)
                .await
                .map_err(ReadFailure::Command)?;
            let header = self
                .state
                .reads
                .event_stream_header(&self.authorization)
                .await
                .map_err(ReadFailure::Header)?;
            (command, header)
        };
        if command.command.receipt != self.receipt {
            return Err(ReadFailure::Receipt);
        }
        if (self.prepare_bound_page && self.first && command.output_binding.is_none())
            || (self.buffered_binding.is_some() && command.output_binding != self.buffered_binding)
        {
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
            let key =
                indexed_read_key(&reading, Some(next), self.authorization.is_personal_owner())?;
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
                        seen: (!page.more && page.through == current.header.head)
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
        if self.observation.is_some() || self.durable_recovery.is_some() {
            let mut bytes = 0;
            for event in events.into_iter().filter(|event| {
                event["sequence_number"]
                    .as_u64()
                    .is_some_and(|seq| seq >= self.next)
            }) {
                let size = serde_json::to_vec(&event)
                    .map_err(|_| ReadFailure::Projection)?
                    .len();
                if size > layer2_core::sandbox::agent_observation::MAX_PAGE_BYTES {
                    prepared.pagination_required = true;
                    prepared.terminal = false;
                    break;
                }
                if prepared.pending.len() == 200
                    || bytes + size > layer2_core::sandbox::agent_observation::MAX_PAGE_BYTES
                {
                    prepared.more = true;
                    prepared.terminal = false;
                    break;
                }
                bytes += size;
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
        prepared.seen = (!prepared.more && history.head == current.header.head).then_some(current);
        Ok(Some(prepared))
    }
}
