use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn capture_index_rule(
    index: CaptureIndex<'_>,
    capture: CaptureIdentity<'_>,
    accepted: bool,
) -> bool {
    accepted <==> {
        &&& (index.id matches Some(id) && id.spec_bytes() == capture.id.spec_bytes())
        &&& (index.sandbox matches Some(sandbox) && sandbox.spec_bytes() == capture.sandbox.spec_bytes())
        &&& (index.owner matches Some(owner) && owner.spec_bytes() == capture.owner.spec_bytes())
        &&& (index.stream matches Some(stream) && stream.spec_bytes() == capture.stream.spec_bytes())
        &&& (index.revision matches Some(revision) && revision as int == capture.revision as int)
    }
}

pub open spec fn projection_scope_rule(
    stream: StreamScope<'_>,
    capture_owner: &str,
    capture_sandbox: &str,
    revision: u64,
    accepted: bool,
) -> bool {
    accepted <==> {
        &&& stream.owner.spec_bytes() == capture_owner.spec_bytes()
        &&& stream.sandbox.spec_bytes() == capture_sandbox.spec_bytes()
        &&& stream.first_revision <= revision <= stream.last_revision
    }
}

pub open spec fn projection_needs_binding(source: ProjectionSource) -> bool {
    &&& source.started_at < source.ended_at
    &&& ((source.running && !(source.runtime_id && source.runtime_generation))
        || (source.disk_gib > 0 && !(source.home_id && source.home_generation)))
}

pub open spec fn projection_step_rule(
    source: ProjectionSource,
    projected: Option<u64>,
    step: ProjectionStep,
) -> bool {
    &&& (source.gap ==> (step matches ProjectionStep::Hold(reason) && reason@ == "source_gap"@))
    &&& (!source.gap && projection_needs_binding(source)
        ==> (step matches ProjectionStep::Hold(reason) && reason@ == "binding_missing"@))
    &&& (!source.gap && !projection_needs_binding(source) && projected != source.previous_revision
        ==> step is Wait)
    &&& (!source.gap && !projection_needs_binding(source) && projected == source.previous_revision
        ==> step is Project)
}

pub open spec fn projection_decision_rule(
    stream: StreamScope<'_>,
    capture: SourceScope<'_>,
    source: ProjectionSource,
    projected: Option<u64>,
    result: Result<ProjectionStep, EvidenceError>,
) -> bool {
    match result {
        Ok(step) => {
            &&& stream.owner.spec_bytes() == capture.owner.spec_bytes()
            &&& stream.sandbox.spec_bytes() == capture.sandbox.spec_bytes()
            &&& stream.first_revision <= capture.revision <= stream.last_revision
            &&& projection_step_rule(source, projected, step)
        },
        Err(error) => {
            &&& error is Corrupt
            &&& (stream.owner.spec_bytes() != capture.owner.spec_bytes()
                || stream.sandbox.spec_bytes() != capture.sandbox.spec_bytes()
                || capture.revision < stream.first_revision
                || capture.revision > stream.last_revision)
        },
    }
}

pub open spec fn projection_outbox_rule(
    scope: EventScope<'_>,
    part: i64,
    previous: u64,
    bytes: usize,
    event_id: Option<&str>,
    result: Result<OutboxFields<'_>, EvidenceError>,
) -> bool {
    match result {
        Ok(fields) => {
            &&& bytes <= 524288
            &&& (event_id matches Some(id) && fields.event_id@ == id@)
            &&& fields.scope.stream@ == scope.stream@
            &&& fields.scope.owner@ == scope.owner@
            &&& fields.scope.sandbox@ == scope.sandbox@
            &&& fields.scope.source@ == scope.source@
            &&& fields.part == part
            &&& fields.sequence as int == previous as int + 1
            &&& fields.format == 1
            &&& fields.charge_disposition@ == "nonbillable_shadow"@
        }
        Err(error) => {
            &&& error is Corrupt
            &&& (bytes > 524288 || previous >= i64::MAX || event_id is None)
        }
    }
}

}
