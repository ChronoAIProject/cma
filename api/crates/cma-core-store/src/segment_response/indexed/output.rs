use super::*;
use layer2_core::sandbox::{
    agent_output_index::{AgentOutputTotals, AgentTextOutputTotals},
    store::indexed::OUTPUT_PAGE_BYTES,
};
use mongodb::options::Hint;

use crate::segment_output_page::rules::{
    observed_page_complete, output_page, row_budget, row_matches, OutputPage, OutputTotals,
    OutputTransition,
};

impl<P: ReadPort> Reader<P> {
    // formal: blocked — MongoDB SessionCursor, BSON serialization and the async evidence read supply the observed rows to the proved page decisions. | segment_output_page::rules::output_page | segment_output_page::rules::row_budget | segment_output_page::rules::row_matches | segment_output_page::rules::observed_page_complete
    pub(super) async fn output_changes(
        &mut self,
        from: u64,
        limit: u16,
    ) -> Result<Vec<AgentOutputChange>, SandboxStoreError> {
        self.store
            .validate_snapshot(&self.captured, &self.session)?;
        let index = self.metadata.index.as_ref().ok_or_else(corrupt)?;
        let (end, expected) = match output_page(from, limit, OUTPUT_PAGE_CHANGES, index.changes) {
            OutputPage::Invalid => return Err(SandboxStoreError::InvalidPage),
            OutputPage::Empty => return Ok(vec![]),
            OutputPage::Read { end, expected } => (end, expected),
        };
        let head = self.captured.active_head();
        let query = doc! {"agent_id":&head.agent_id,"incarnation":&head.incarnation,
        "evidence_generation":&head.evidence_generation,"kind":"output_change",
        "turn_sequence":index.turn_sequence as i64,"change_ordinal":{"$gte":from as i64,"$lt":end as i64}};
        let mut read = self.store.observe_read(self.store.evidence().name());
        let mut cursor = self
            .store
            .evidence()
            .find(query)
            .hint(Hint::Name("agent_log_output_change_seek".into()))
            .sort(doc! {"change_ordinal":1})
            .limit(expected as i64 + 1)
            // Leave room for the excess-evidence probe in the initial batch.
            .batch_size(u32::from(limit) + 1)
            .max_time(std::time::Duration::from_secs(2))
            .read_concern(ReadConcern::snapshot())
            .session(&mut self.session)
            .await
            .map_err(driver)?;
        let mut result = Vec::new();
        let mut bytes = 0_usize;
        while let Some(row) = read
            .next(&mut cursor, &mut self.session)
            .await
            .map_err(driver)?
        {
            let added = mongodb::bson::serialize_to_vec(&row)
                .map_err(|_| corrupt())?
                .len();
            let rows = result.len() as u64;
            bytes =
                row_budget(bytes, added, rows, expected, OUTPUT_PAGE_BYTES).ok_or_else(corrupt)?;
            let ordinal = from + rows;
            let key = format!("{}:{ordinal}", index.turn_sequence);
            let change = self
                .store
                .output_change(head, &key, row)?
                .ok_or_else(corrupt)?;
            if !row_matches(
                change.ordinal,
                ordinal,
                change.turn_sequence,
                index.turn_sequence,
                change.source_sequence,
                index.through_sequence,
            ) {
                return Err(corrupt());
            }
            result.push(change);
        }
        let observed: Vec<_> = result
            .iter()
            .map(|change| OutputTransition {
                before: output_totals(change.before),
                after: output_totals(change.after),
            })
            .collect();
        if !observed_page_complete(
            &observed,
            expected,
            from,
            end,
            index.changes,
            output_totals(index.totals),
        ) {
            return Err(corrupt());
        }
        read.complete();
        Ok(result)
    }
}

// formal: no decision — Project all counters from the decoded totals, preserving their values.
fn output_totals(totals: AgentOutputTotals) -> OutputTotals {
    let AgentOutputTotals {
        items,
        messages,
        nonempty_messages,
        tool_starts,
        tool_finishes,
        text:
            AgentTextOutputTotals {
                deltas,
                finished,
                open_bytes,
            },
    } = totals;
    [
        items,
        messages,
        nonempty_messages,
        tool_starts,
        tool_finishes,
        deltas,
        finished,
        u64::from(open_bytes),
    ]
}
