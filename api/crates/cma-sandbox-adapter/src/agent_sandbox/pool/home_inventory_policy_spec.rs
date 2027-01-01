verus! {

pub open spec fn home_inventory_prefix_rule(
    zero_list: bool, legacy: bool, claims: bool, result: HomeInventoryPrefix,
) -> bool {
    match result {
        HomeInventoryPrefix::Refuse => zero_list,
        HomeInventoryPrefix::Legacy => !zero_list && legacy,
        HomeInventoryPrefix::Claims => !zero_list && !legacy && claims,
        HomeInventoryPrefix::Native => !zero_list && !legacy && !claims,
    }
}

pub open spec fn home_inventory_reads_child_rule<T>(
    cached: &Option<Option<T>>, result: bool,
) -> bool {
    result <==> cached.is_none()
}

pub open spec fn home_inventory_attachment_refusal_rule<E>(
    refusal: AttachmentRefusal<E>, result: (E, bool),
) -> bool {
    match refusal {
        AttachmentRefusal::Rejected(error) => result == (error, true),
        AttachmentRefusal::Retry(error) => result == (error, false),
    }
}

pub open spec fn home_inventory_claim_request_rule<T>(native: bool, request: &T, result: Option<&T>) -> bool {
    result == if native { Some(request) } else { None }
}

}
