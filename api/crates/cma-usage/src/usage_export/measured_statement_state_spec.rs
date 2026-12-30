verus! {

pub open spec fn measured_statement_data_rule(
    before: Statement, contributions: Vec<Contribution>, revision: u64,
    position: Position, fact: FactRef, after: Statement,
) -> bool {
    &&& after.schema_version == before.schema_version
    &&& after.statement_id == before.statement_id
    &&& after.revision == before.revision
    &&& after.previous_statement_digest == before.previous_statement_digest
    &&& after.producer_namespace == before.producer_namespace
    &&& after.sandbox_id == before.sandbox_id
    &&& after.source_epoch == before.source_epoch
    &&& after.owner == before.owner
    &&& after.minute_start_ms == before.minute_start_ms
    &&& after.scope == before.scope
    &&& after.start_boundary == before.start_boundary
    &&& after.end_boundary == before.end_boundary
    &&& after.capture_revision == before.capture_revision
    &&& after.projected_revision == before.projected_revision
    &&& after.capture_through_ms == before.capture_through_ms
    &&& after.timeline == before.timeline
    &&& after.basis is Measured
    &&& after.producer_hold.is_none()
    &&& after.measured_mapping_revision == Some(Number(revision))
    &&& after.positions@ == before.positions@.push(position)
    &&& after.facts@ == seq![fact]
    &&& after.contributions@ == contributions@
}

}
