use cma_usage::allocation_bucket_schema_plan::{
    allocation_bucket_control_keys, allocation_bucket_lanes, allocation_bucket_schema,
    allocation_bucket_seed, Lane, SchemaStep,
};
use vstd::prelude::*;

verus! {

pub fn worker_lanes_never_exchange_control_keys() {
    let live = Lane::Live.key();
    let backfill = Lane::Backfill.key();
    assert(live@ == "allocation-buckets-v1:live"@ && backfill@ == "allocation-buckets-v1:backfill"@); // checks lane_key_rule as bucket_schema_lane_key with allocation_bucket_schema_client::worker_lanes_never_exchange_control_keys in allocation_bucket_schema_boundary::inspection_and_workers_keep_the_same_order_and_labels
}

pub fn telemetry_names_preserve_their_lane() {
    let live = Lane::Live.label();
    let backfill = Lane::Backfill.label();
    assert(live@ == "live"@ && backfill@ == "backfill"@); // checks lane_label_rule as bucket_schema_lane_label with allocation_bucket_schema_client::telemetry_names_preserve_their_lane in allocation_bucket_schema_boundary::inspection_and_workers_keep_the_same_order_and_labels
}

pub fn bootstrap_uses_collection_then_unique_then_expiry() {
    let steps = allocation_bucket_schema();
    assert(steps@[0] matches SchemaStep::Collection(name) && name@ == "sandbox_usage_allocation_buckets_v1"@);
    assert(steps@[1] matches SchemaStep::Index(index) && index.collection@ == "sandbox_usage_allocation_buckets_v1"@
        && index.first.0@ == "sandbox_id"@
        && index.first.1 == 1 && (index.second matches Some(key) && key.0@ == "day"@ && key.1 == 1)
        && index.unique && !index.ttl);
    assert(steps@[2] matches SchemaStep::Index(index) && index.collection@ == "sandbox_usage_allocation_buckets_v1"@ // checks allocation_bucket_schema_rule as bucket_schema_steps with allocation_bucket_schema_client::bootstrap_uses_collection_then_unique_then_expiry in allocation_bucket_schema_boundary::schema_creates_collection_then_unique_index_then_expiry_index
        && index.first.0@ == "expires_at"@
        && index.first.1 == 1 && index.second.is_none() && !index.unique && index.ttl);
}

pub fn bootstrap_lists_live_then_backfill() {
    let lanes = allocation_bucket_lanes();
    assert(lanes@[0] is Live && lanes@[1] is Backfill); // checks allocation_bucket_lanes_rule as bucket_schema_lanes with allocation_bucket_schema_client::bootstrap_lists_live_then_backfill in allocation_bucket_schema_boundary::inspection_and_workers_keep_the_same_order_and_labels
}

pub fn inspection_keys_follow_the_seed_order() {
    let keys = allocation_bucket_control_keys();
    assert(keys@[0]@ == "allocation-buckets-v1:live"@ && keys@[1]@ == "allocation-buckets-v1:backfill"@); // checks allocation_bucket_control_keys_rule as bucket_schema_control_keys with allocation_bucket_schema_client::inspection_keys_follow_the_seed_order in allocation_bucket_schema_boundary::inspection_and_workers_keep_the_same_order_and_labels
}

pub fn control_seed_uses_the_original_lane_and_zero_timestamps() {
    let first = allocation_bucket_seed(Lane::Live);
    let second = allocation_bucket_seed(Lane::Backfill);
    assert(first.key@ == "allocation-buckets-v1:live"@ && second.key@ == "allocation-buckets-v1:backfill"@);
    assert(first.version == 1 && first.generation == 0 && first.lease_until_ms == 0 // checks allocation_bucket_seed_rule as bucket_schema_seed with allocation_bucket_schema_client::control_seed_uses_the_original_lane_and_zero_timestamps in allocation_bucket_schema_boundary::seed_leaves_existing_rows_alone_and_starts_both_lease_rows_at_zero
        && first.next_at_ms == 0 && first.holder@ == ""@ && first.upsert && !first.multi);
}

}
