use super::*;

impl RuntimeActivitySourceContext {
    // formal: core — Pass the source's eight named fields and process observations to the qualified source check. | activity_context_rule
    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        if !valid_activity_source_context(
            self.serving_processes,
            self.replica_mode,
            self.clock_uncertainty_ms,
            &self.coverage,
            &[
                &self.source_id,
                &self.adapter_version,
                &self.policy_id,
                &self.producer_id,
                &self.database_id,
                &self.api_image,
                &self.source_revision,
                &self.process_incarnation,
            ],
        ) {
            return Err(invalid());
        }
        Ok(())
    }
}

impl PartialEq for RuntimeActivitySnapshot {
    // formal: blocked — The vector's BTreeMap rows supply exact ordered counter observations. | retained_activity_stamp_rule, activity_source_equality_rule, activity_desktop_equality_rule, activity_row_equality_rule
    fn eq(&self, other: &Self) -> bool {
        let left = self.retained_stamp();
        let right = other.retained_stamp();
        left.matches_retained(&right)
            && self.source.matches_observation(&other.source)
            && self.desktop.matches_observation(&other.desktop)
            && self.vector.matches_observation(&other.vector)
    }
}

impl RuntimeActivitySnapshot {
    // formal: no decision — Borrow the storage identity and copy this snapshot's time and watermark.
    fn retained_stamp(&self) -> RuntimeActivityStamp<'_> {
        RuntimeActivityStamp {
            capture_started_at_ms: self.capture_started_at_ms,
            capture_completed_at_ms: self.capture_completed_at_ms,
            watermark_seconds: self.watermark.seconds,
            watermark_increment: self.watermark.increment,
            storage_incarnation: &self.storage_incarnation,
        }
    }

    pub fn validate(&self) -> Result<(), SandboxStoreError> {
        self.source.validate()?;
        self.vector.validate()?;
        if !valid_activity_header(
            self.capture_started_at_ms,
            self.capture_completed_at_ms,
            self.watermark.seconds,
            &self.storage_incarnation,
            &self.source.process_incarnation,
            &self.desktop.process_incarnation,
            &self.desktop.tracking_incarnation,
        )
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn has_activity(&self) -> bool {
        self.desktop.opening_or_open != 0 || self.vector.has_activity()
    }
}

impl RuntimeActivityProof {
    pub fn source_context(&self) -> &RuntimeActivitySourceContext {
        &self.final_observation.source
    }

    /// The caller supplies authoritative admission time. This method never
    /// refreshes observations or replaces their original context after drift.
    pub fn validate_at(&self, at_ms: i64) -> Result<(), SandboxStoreError> {
        self.initial.validate()?;
        self.final_observation.validate()?;
        let first = &self.initial;
        let last = &self.final_observation;
        let current = activity_window_is_current(
            first.capture_completed_at_ms,
            last.capture_started_at_ms,
            last.capture_completed_at_ms,
            last.source.clock_uncertainty_ms,
            at_ms,
        );
        if self.schema_version != 1
            || !first.source.matches_observation(&last.source)
            || !first.vector.matches_observation(&last.vector)
            || !first.desktop.matches_observation(&last.desktop)
            || first.storage_incarnation != last.storage_incarnation
            || !activity_watermark_preserved(
                first.watermark.seconds,
                first.watermark.increment,
                last.watermark.seconds,
                last.watermark.increment,
            )
            || first.has_activity()
            || last.has_activity()
            || !current
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn compare_current(
        &self,
        current: &RuntimeActivitySnapshot,
        at_ms: i64,
    ) -> Result<(), SandboxStoreError> {
        self.validate_at(at_ms)?;
        current.validate()?;
        if !current.source.matches_observation(self.source_context())
            || !current.vector.matches_observation(&self.final_observation.vector)
            || !current.desktop.matches_observation(&self.final_observation.desktop)
            || current.storage_incarnation != self.final_observation.storage_incarnation
            || current.has_activity()
            || !activity_watermark_preserved(
                self.final_observation.watermark.seconds,
                self.final_observation.watermark.increment,
                current.watermark.seconds,
                current.watermark.increment,
            )
        {
            return Err(invalid());
        }
        Ok(())
    }
}
