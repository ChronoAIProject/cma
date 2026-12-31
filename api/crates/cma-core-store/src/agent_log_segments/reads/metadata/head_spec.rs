use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn captured_metadata_audit_rule(
    incarnation: &str, audit: AuditObservation<'_>, result: AuditPlan,
) -> bool {
    let exact = audit matches AuditObservation::Record(Some(seen)) && incarnation@ == seen@;
    &&& (result is Quarantined) == exact
    &&& (result is Clear) == (audit is Absent)
}

pub open spec fn captured_metadata_head_rule(
    expected: HeadIdentity<'_, u64>, observed: HeadIdentity<'_, i64>, entries: i64, bytes: i64,
    limits: Option<(i64, i64)>, result: HeadDecision,
) -> bool {
    let identity = (expected.agent@, expected.incarnation@, expected.revision, expected.sequence as int)
        == (observed.agent@, observed.incarnation@, observed.revision, observed.sequence as int);
    let inside = limits matches Some((max_entries, max_bytes)) ==> entries <= max_entries && bytes <= max_bytes;
    &&& (result is Foreign) == !identity
    &&& (result is Current) == (identity && inside)
}

pub open spec fn captured_metadata_seals_rule(
    prefetched: Option<bool>, inventory_empty: bool, ordinal: i64, result: SealObservation,
) -> bool {
    &&& (result is Unexpected) == (prefetched == Some(true))
    &&& (result is Clear) == (prefetched == Some(false)
        || (prefetched is None && inventory_empty && ordinal == 0))
}

pub open spec fn captured_metadata_creation_rule<Row>(
    ordinal: i64, sequence: i64, prefetched: Option<Option<Row>>, result: CreationPlan<Row>,
) -> bool {
    let needs_creation = ordinal == 0 && sequence > 0;
    match result {
        CreationPlan::Skip => !needs_creation,
        CreationPlan::Read => needs_creation && prefetched is None,
        CreationPlan::Missing => needs_creation && prefetched == Some(None),
        CreationPlan::Validate(row) => needs_creation && prefetched == Some(Some(row)),
    }
}

}
