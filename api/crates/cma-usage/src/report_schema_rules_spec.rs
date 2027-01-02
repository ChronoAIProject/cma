verus! {

pub open spec fn report_schema_order_rule(phases: Seq<ReportSchemaPhase>) -> bool {
    &&& phases.len() == 7
    &&& phases[0] is CollectionExpiry
    &&& phases[1] is JobsAndRows
    &&& phases[2] is SortedRows
    &&& phases[3] is Charts
    &&& phases[4] is Bindings
    &&& phases[5] is MetricRollups
    &&& phases[6] is AllocationRollups
}

pub open spec fn report_index_options_rule(unique: bool, ttl: bool, options: ReportIndexOptions) -> bool {
    &&& options.unique == unique
    &&& options.expiry_seconds == Some(0) <==> ttl
    &&& options.expiry_seconds.is_none() <==> !ttl
}

pub open spec fn report_sort_pair_rule(sort: &str, pair: &ReportSortPair<'_>) -> bool {
    &&& pair.sort@ == sort@
    &&& pair.directions@[0] == 1
    &&& pair.directions@[1] == -1
    &&& pair.presence_direction == 1
}

pub open spec fn report_control_seed_rule(key: &str, seed: &ReportControlSeed<'_>) -> bool {
    &&& seed.key@ == key@
    &&& seed.version == 1
    &&& seed.revision == 0
    &&& seed.lease_until == 0
    &&& seed.holder@ == ""@
    &&& seed.upsert && !seed.multi
}

}
