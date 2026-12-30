use super::super::evidence_error;
use super::*;
use crate::store::{sandbox_metric_bindings, usage_reports};
use cma_usage::usage_export::{
    measured::preparation::{measured_source_matches, MinutePreparation},
    measured_selection::{measured_window, select_measured_minute},
};
use layer2_core::sandbox_metrics::{Binding, Range};
use std::collections::BTreeMap;

impl CaptureStore {
    pub(crate) async fn prepare_measured(
        &self,
        lease: &MeasuredLease,
    ) -> Result<Option<MeasuredInput>, SandboxStoreError> {
        let stream = &lease.stream;
        let (cutoff, retention_floor) = measured_window(lease.now);
        let Some(selected) = select_measured_minute(
            stream.next_minute,
            stream.replay_minute,
            stream.replay_turn,
            stream.capture_start,
            cutoff,
            retention_floor,
        ) else {
            return Ok(None);
        };
        self.read_measured_input(stream, selected.minute, selected.replay)
            .await
            .map(Some)
    }

    async fn read_measured_input(
        &self,
        stream: &MeasuredStream,
        minute: u64,
        replay: bool,
    ) -> Result<MeasuredInput, SandboxStoreError> {
        let mut session = self
            .client
            .start_session()
            .snapshot(true)
            .await
            .map_err(unavailable)?;
        let control = self
            .collection(usage_reports::CONTROL)
            .find_one(doc! {"_id":"observer"})
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .ok_or_else(corrupt)?;
        let revision = control.get_i64("revision").map_err(unavailable)?;
        if revision < 0 {
            return Err(corrupt());
        }
        let source = Stream::read(
            &self
                .collection(STREAMS)
                .find_one(doc! {"_id":&stream.source_stream})
                .session(&mut session)
                .await
                .map_err(unavailable)?
                .ok_or_else(corrupt)?,
        )
        .map_err(evidence_error)?;
        if !measured_source_matches(&source, stream) {
            return Err(corrupt());
        }
        let window = Range {
            from: minute,
            to: minute + 60,
        };
        let mut cursor = self.collection(CAPTURES).find(doc! {"stream_id":&stream.source_stream,
            "record.source.started_at":{"$lt":number(window.to)?},"record.source.ended_at":{"$gt":number(minute)?}})
            .sort(doc! {"revision":1}).limit(65).max_time(std::time::Duration::from_secs(2))
            .session(&mut session).await.map_err(unavailable)?;
        let mut captures = Vec::new();
        while let Some(row) = cursor
            .next(&mut session)
            .await
            .transpose()
            .map_err(unavailable)?
        {
            captures.push(super::super::project::read_capture(&row)?);
        }
        if captures.len() > 64 {
            return Err(unavailable("minute source bound"));
        }
        let mut prepared = MinutePreparation::from_captures(stream, &source, window, &captures)
            .map_err(format_error)?;
        let time = doc! {"valid_from":{"$lt":number(window.to)?},"$or":[{"valid_until":null},{"valid_until":{"$gt":number(minute)?}}]};
        let mut filter = time.clone();
        filter.insert("sandbox_id", &stream.sandbox_id);
        let mut bindings = self.measured_bindings(filter, &mut session).await?;
        let physical: Vec<_> = bindings.values().map(Binding::physical_key).collect();
        if !physical.is_empty() {
            let mut filter = time;
            filter.insert("physical_key", doc! {"$in":physical});
            bindings.extend(self.measured_bindings(filter, &mut session).await?);
        }
        if bindings.len() > 64 {
            return Err(unavailable("minute binding bound"));
        }
        let mut bridges = Vec::new();
        for binding in bindings
            .values()
            .filter(|b| b.sandbox_id == stream.sandbox_id && b.owner_subject == stream.owner)
        {
            let mut filter = keys::page(&keys::bridge(&binding.id), None).map_err(format_error)?;
            filter.insert("record.verified_from", doc! {"$lt":number(window.to)?});
            filter.insert("record.verified_until", doc! {"$gt":number(minute)?});
            let mut cursor = self
                .collection(INVENTORY)
                .find(filter)
                .limit(65)
                .max_time(std::time::Duration::from_secs(2))
                .session(&mut session)
                .await
                .map_err(unavailable)?;
            while let Some(row) = cursor
                .next(&mut session)
                .await
                .transpose()
                .map_err(unavailable)?
            {
                if bridges.len() >= 64 {
                    return Err(unavailable("bridge interval bound"));
                }
                let bridge: BindingProof = decode(&row)?;
                if prepared.retain_bridge(&captures, binding, &bridge) {
                    bridges.push(bridge);
                }
            }
        }
        let predecessor = self
            .collection(INVENTORY)
            .find_one(doc! {"_id":keys::id(&keys::head(&stream.id,minute))})
            .session(&mut session)
            .await
            .map_err(unavailable)?
            .as_ref()
            .map(decode)
            .transpose()?;
        let previous_evidence = match &predecessor {
            Some(head) => Some(
                self.previous_measured_evidence(stream, minute, head, &mut session)
                    .await?,
            ),
            None => None,
        };
        Ok(MeasuredInput {
            stream: stream.clone(),
            minute,
            replay,
            mapping_revision: revision,
            captures,
            bindings: bindings.into_values().collect(),
            bridges,
            expected: prepared.expected,
            resource: prepared.resource,
            hold: prepared.hold.map(str::to_owned),
            predecessor,
            previous_evidence,
        })
    }

    async fn measured_bindings(
        &self,
        filter: Document,
        session: &mut ClientSession,
    ) -> Result<BTreeMap<String, Binding>, SandboxStoreError> {
        let mut cursor = self
            .collection(sandbox_metric_bindings::COLLECTION)
            .find(filter)
            .limit(65)
            .max_time(std::time::Duration::from_secs(2))
            .session(&mut *session)
            .await
            .map_err(unavailable)?;
        let mut result = BTreeMap::new();
        while let Some(row) = cursor
            .next(&mut *session)
            .await
            .transpose()
            .map_err(unavailable)?
        {
            let binding: Binding = decode(&row)?;
            if row.get_str("_id").ok() != Some(&binding.id)
                || row.get_i64("revision").ok() != Some(number(binding.revision)?)
                || row.get_str("physical_key").ok() != Some(binding.physical_key().as_str())
            {
                return Err(corrupt());
            }
            result.insert(binding.id.clone(), binding);
        }
        if result.len() > 64 {
            return Err(unavailable("minute binding bound"));
        }
        Ok(result)
    }
}
