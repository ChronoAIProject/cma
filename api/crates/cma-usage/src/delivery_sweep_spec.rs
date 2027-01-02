verus! {

pub open spec fn delivery_pages_rule(inventory_due: bool, result: (DeliveryPage, DeliveryPage)) -> bool {
    if inventory_due {
        result.0 is Inventory && result.1 is Waiting
    } else {
        result.0 is Waiting && result.1 is Inventory
    }
}

pub open spec fn delivery_visit_rule(
    elapsed_ms: u128, already_visited: bool, stream: &str, namespace: &str,
    member: Option<&DeliveryMember>, result: VisitAdmission,
) -> bool {
    let active = (member matches Some(DeliveryMember::Allocated { id, namespace: stored })
        && id@ == stream@ && stored@ == namespace@)
        || (member matches Some(DeliveryMember::Measured {
            schema, canonical_stream, canonical_source, key, expected_key, stream: id, source,
            metadata_id, metadata_source, namespace: stored,
        }) && schema == &Some(1i64) && *canonical_stream && *canonical_source
            && key@ == expected_key@ && id@ == stream@ && metadata_id@ == stream@
            && source@ == metadata_source@ && stored@ == namespace@);
    match result {
        VisitAdmission::EndTick => elapsed_ms >= 4_000,
        VisitAdmission::ReadMember => elapsed_ms < 4_000 && !already_visited && member.is_none(),
        VisitAdmission::Visit => elapsed_ms < 4_000 && !already_visited && active,
        VisitAdmission::Skip => elapsed_ms < 4_000 && (already_visited || (member.is_some() && !active)),
    }
}

pub open spec fn delivery_head_rule<T>(
    page: DeliveryPage, visited: u32, pending: Option<T>, result: DeliveryRead<T>,
) -> bool {
    match result {
        DeliveryRead::Pending(row) => pending == Some(row),
        DeliveryRead::Audit => pending.is_none() && page is Inventory && visited == 0,
        DeliveryRead::Skip => pending.is_none() && (page is Waiting || visited != 0),
    }
}

pub open spec fn delivery_step_rule<R>(
    elapsed_ms: u128, visited: u32, limit: u32, disposition: Option<&EventDisposition<R>>,
    audit: bool, recorded: bool, step: DeliveryStep,
) -> bool {
    let stop = elapsed_ms >= 4_000 || (disposition matches Some(event) && event is ProducerForbidden);
    let advance = recorded && !audit && visited < 32 && visited < limit
        && (disposition matches Some(event) && event is Accepted);
    match step {
        DeliveryStep::EndTick => stop,
        DeliveryStep::NextStream => !stop && !advance,
        DeliveryStep::NextEvent => !stop && advance,
    }
}

}
