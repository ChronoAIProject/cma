verus! {

pub open spec fn agent_log_retention_scan(sandbox: &str, scan: RetentionScan) -> bool {
    scan.either@ == "$or"@ && scan.sandbox@ == sandbox@
        && scan.owners@[0]@ == "sandbox_id"@ && scan.owners@[1]@ == "record.sandbox_id"@
        && scan.id@ == "_id"@ && scan.schema@ == "document_schema_version"@
        && scan.markers@[0]@ == "agent_log_format"@
        && scan.markers@[1]@ == "agent_log_incarnation"@
        && scan.markers@[2]@ == "agent_log_head_revision"@
        && scan.include == 1 && scan.batch == 16
}

pub open spec fn agent_log_retention_row(
    schema: ObservedSchema, markers: (bool, bool, bool), id: Option<&str>, agent: Option<&str>,
) -> bool {
    let legacy = match schema {
        ObservedSchema::Missing => true,
        ObservedSchema::Int32(version) => version == 1,
        ObservedSchema::Int64(version) => version == 1,
        ObservedSchema::Other => false,
    };
    agent == (if legacy && !markers.0 && !markers.1 && !markers.2 { id } else { None })
}

pub open spec fn agent_log_retention_scan_step(
    witness: bool, row: Option<(ObservedSchema, (bool, bool, bool), Option<&str>)>, step: ScanStep,
) -> bool {
    match step {
        ScanStep::Retain => witness || (row is Some
            && agent_log_retention_row(row->Some_0.0, row->Some_0.1, row->Some_0.2, None)),
        ScanStep::Release => !witness && row is None,
        ScanStep::Probe(agent) => !witness && row is Some
            && agent_log_retention_row(row->Some_0.0, row->Some_0.1, row->Some_0.2, Some(agent)),
    }
}

pub open spec fn agent_log_retention_step(
    names: Seq<&str>, start: usize, global: &str, found: bool, step: SidecarStep,
) -> bool {
    match step {
        SidecarStep::Keep => found,
        SidecarStep::Complete => !found
            && (forall |i: int| start <= i < names.len() ==> names[i]@ == global@),
        SidecarStep::Probe { collection, field, projection, next } => {
            let i = next as int - 1;
            let uses_id = collection@ == "agent_log_heads"@ || collection@ == "agent_log_projections"@;
            &&& !found
            &&& start <= i < names.len()
            &&& collection@ == names[i]@
            &&& collection@ != global@
            &&& forall |prior: int| start <= prior < i ==> names[prior]@ == global@
            &&& field@ == (if uses_id { "_id"@ } else { "agent_id"@ })
            &&& projection.0@ == "_id"@ && projection.1 == 1
        },
    }
}

pub open spec fn agent_log_retention_first(names: Seq<&str>, global: &str, step: SidecarStep) -> bool {
    agent_log_retention_step(names, 0, global, false, step)
}

}
