verus! {

pub open spec fn lane_key_rule(lane: Lane, key: &'static str) -> bool {
    &&& lane is Live ==> key@ == "allocation-buckets-v1:live"@
    &&& lane is Backfill ==> key@ == "allocation-buckets-v1:backfill"@
}

pub open spec fn lane_label_rule(lane: Lane, label: &'static str) -> bool {
    &&& lane is Live ==> label@ == "live"@
    &&& lane is Backfill ==> label@ == "backfill"@
}

pub open spec fn allocation_bucket_schema_rule(steps: Seq<SchemaStep>) -> bool {
    &&& steps.len() == 3
    &&& steps[0] matches SchemaStep::Collection(name) && name@ == "sandbox_usage_allocation_buckets_v1"@
    &&& steps[1] matches SchemaStep::Index(index) && index.collection@ == "sandbox_usage_allocation_buckets_v1"@
        && index.first.0@ == "sandbox_id"@
        && index.first.1 == 1 && (index.second matches Some(day) && day.0@ == "day"@ && day.1 == 1)
        && index.unique && !index.ttl
    &&& steps[2] matches SchemaStep::Index(index) && index.collection@ == "sandbox_usage_allocation_buckets_v1"@
        && index.first.0@ == "expires_at"@
        && index.first.1 == 1 && index.second.is_none() && !index.unique && index.ttl
}

pub open spec fn allocation_bucket_lanes_rule(lanes: Seq<Lane>) -> bool {
    lanes.len() == 2 && lanes[0] is Live && lanes[1] is Backfill
}

pub open spec fn allocation_bucket_control_keys_rule(keys: Seq<&'static str>) -> bool {
    &&& keys.len() == 2
    &&& lane_key_rule(Lane::Live, keys[0])
    &&& lane_key_rule(Lane::Backfill, keys[1])
}

pub open spec fn allocation_bucket_seed_rule(lane: Lane, seed: ControlSeed) -> bool {
    &&& lane_key_rule(lane, seed.key)
    &&& seed.version == 1
    &&& seed.generation == 0
    &&& seed.lease_until_ms == 0 && seed.next_at_ms == 0
    &&& seed.holder@ == ""@
    &&& seed.upsert && !seed.multi
}

}
