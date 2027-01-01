verus! {

pub open spec fn shard_is_unknown(shards: Seq<u16>, known: u16) -> bool {
    exists|i: int| 0 <= i < shards.len() && #[trigger] shards[i] >= known
}

pub open spec fn outbox_page_rule(shards: Seq<u16>, known: u16, limit: u16, result: OutboxPage) -> bool {
    match result {
        OutboxPage::UnknownShard => shard_is_unknown(shards, known),
        OutboxPage::TooLarge => !shard_is_unknown(shards, known) && limit > 32,
        OutboxPage::Empty => !shard_is_unknown(shards, known) && limit <= 32 && (limit == 0 || shards.len() == 0),
        OutboxPage::Read => !shard_is_unknown(shards, known) && 0 < limit <= 32 && shards.len() > 0,
    }
}

pub open spec fn claim_admitted_rule(now_ms: i64, lease_until_ms: i64, next_at_ms: i64, result: bool) -> bool {
    result == (lease_until_ms > now_ms && next_at_ms <= now_ms)
}

pub open spec fn retry_due_rule(now_ms: i64, next_at_ms: i64, result: bool) -> bool {
    result == (next_at_ms > now_ms)
}

}
