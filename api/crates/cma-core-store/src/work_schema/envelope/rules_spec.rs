verus! {

pub open spec fn work_version_rule(renewed: bool, prepared: bool, version: i64) -> bool {
    &&& (version == 4 <==> prepared)
    &&& (version == 3 <==> renewed && !prepared)
    &&& (version == 1 <==> !renewed && !prepared)
}

pub open spec fn sandbox_version_rule(fields: WriterFields, version: i64) -> bool {
    &&& (version == 7 <==> fields.machine_lane)
    &&& (version == 6 <==> !fields.machine_lane && fields.image_origin)
    &&& (version == 5 <==> !fields.machine_lane && !fields.image_origin && fields.migration)
    &&& (!fields.machine_lane && !fields.image_origin && !fields.migration
        ==> work_version_rule(fields.renewed, fields.prepared, version))
}

pub open spec fn supported_version_rule(version: Option<i64>, supported: bool) -> bool {
    supported <==> (version matches Some(number) && 1 <= number <= 7 && number != 2)
}

pub open spec fn stored_protocol_rule(value: Option<&str>, protocol: StoredProtocol) -> bool {
    &&& (protocol is Renewed <==> (value matches Some(text) && text@ == "renewed_v1"@))
    &&& !(protocol is Absent)
}

pub open spec fn stored_origin_rule(value: Option<&str>, origin: StoredOrigin) -> bool {
    &&& (origin is Image <==> (value matches Some(text) && (text@ == "managed_desktop"@ || text@ == "user_selected"@)))
    &&& (origin is Machine <==> (value matches Some(text) && text@ == "managed_machine"@))
    &&& !(origin is Absent)
}

pub open spec fn origin_agrees(stored: StoredEnvelope) -> bool {
    &&& (stored.origin is Image <==> stored.version == 6)
    &&& (stored.origin is Machine <==> stored.version == 7)
    &&& !(stored.origin is Unknown)
    &&& (stored.version == 7 ==> !stored.migration)
}

pub open spec fn writer_agrees(stored: StoredEnvelope) -> bool {
    &&& !(stored.protocol is Unknown)
    &&& supported_version_rule(Some(stored.version), true)
    &&& (stored.version < 6 ==> (stored.migration <==> stored.version == 5))
    &&& (stored.version < 5 ==> (stored.prepared <==> stored.version == 4))
    &&& (stored.version < 4 ==> (stored.protocol is Renewed <==> stored.version == 3))
}

pub open spec fn envelope_rule(stored: StoredEnvelope, reading: EnvelopeReading) -> bool {
    &&& (reading is OriginDisagrees <==> !origin_agrees(stored))
    &&& (reading is Accepted <==> origin_agrees(stored) && writer_agrees(stored))
}

pub open spec fn generation_column_rule(
    status: SandboxStatus, bound: Option<u64>, high_water: u64, column: GenerationColumn,
) -> bool {
    &&& (column is Unprojected <==> !(status is Active) && !(status is Paused))
    &&& (status is Paused ==> column == GenerationColumn::Generation(high_water))
    &&& (status is Active ==> match bound {
        Some(generation) => column == GenerationColumn::Generation(generation),
        None => column is Empty,
    })
}

pub open spec fn generation_agreement_rule(
    expected: Option<Option<i64>>, stored: StoredGeneration, agrees: bool,
) -> bool {
    agrees <==> {
        ||| expected is None
        ||| stored is Absent
        ||| (expected == Some(None::<i64>) && stored is Null)
        ||| (expected matches Some(Some(number)) && stored == StoredGeneration::Integer(number))
    }
}

pub open spec fn stored_fence_rule(fence: Option<i64>, allowed: bool) -> bool {
    allowed <==> (fence matches Some(number) && 0 <= number)
}

pub open spec fn lease_identity_rule(
    operation: &str, owner: &str, fence: u64, originating: u64, complete: bool,
) -> bool {
    complete <==> operation@.len() > 0 && owner@.len() > 0 && 1 <= originating <= fence
}

pub open spec fn envelope_text_rule(stored: StoredText, blank_allowed: bool, kept: Option<bool>) -> bool {
    &&& (kept is None <==> stored is Other || (stored is Blank && !blank_allowed))
    &&& (kept matches Some(text) ==> (text <==> !(stored is Absent)))
}

pub open spec fn stored_flag_rule(stored: StoredFlag, flag: Option<bool>) -> bool {
    &&& (flag is None <==> stored is Other)
    &&& (flag == Some(true) <==> stored == StoredFlag::Set(true))
}

pub open spec fn widened_version_rule(version: Option<i64>, widened: bool) -> bool {
    widened <==> version == Some(1i64)
}

pub open spec fn envelope_collection_rule(collection: &str, carries: bool) -> bool {
    carries <==> collection@ == "sandboxes"@ || collection@ == "workspaces"@
}

pub open spec fn lease_fields_rule(kind: bool, phase: bool, named: bool) -> bool {
    named <==> kind && phase
}


pub open spec fn checked_envelope_record_result<T>(reading: Result<EnvelopeReading, &'static str>, record: T, result: Result<T, &'static str>) -> bool {
    match reading {
        Ok(EnvelopeReading::Accepted) => result == Ok(record),
        Ok(EnvelopeReading::OriginDisagrees) => result matches Err(error) && error@ == "runtime image origin disagrees with ordinary-work envelope"@,
        Ok(EnvelopeReading::WriterDisagrees) => result matches Err(error) && error@ == "ordinary-work writer floor disagrees with envelope"@,
        Err(error) => result matches Err(actual) && actual@ == error@,
    }
}

}
