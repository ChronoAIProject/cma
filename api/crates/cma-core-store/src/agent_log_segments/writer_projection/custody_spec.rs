verus! {
    pub open spec fn writer_projection_start_rule(
        source: SourceFormat,
        before_ordinal: i64,
        revision: (i64, i64),
        agents: (&str, &str, &str),
        allowed: bool,
    ) -> bool {
        let transition = match source {
            SourceFormat::Legacy => (before_ordinal, revision.1) == (0, 1),
            SourceFormat::Segmented => revision.1 as int == revision.0 as int + 1,
        };
        allowed == (transition && agents.0@ == agents.1@ && agents.2@ == agents.1@)
    }

    pub open spec fn writer_projection_progress_rule(
        before: ProjectionHead<'_>,
        after: ProjectionHead<'_>,
        incarnation: &str,
        conversation: (u64, u64),
        pending: usize,
        allowed: bool,
    ) -> bool {
        let lineage = (after.agent@, after.incarnation@, after.evidence_generation@)
            == (before.agent@, incarnation@, before.evidence_generation@)
            && before.incarnation@ == incarnation@;
        let position = (before.last_seq as int, after.last_seq as int)
            == (conversation.0 as int, conversation.1 as int)
            && after.last_seq as int == before.last_seq as int + pending as int;
        allowed == (lineage && position && pending <= 64)
    }
}
