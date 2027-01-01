verus! {

pub open spec fn checkpoint_tombstone_schedule_rule(
    attempts: i64,
    next_attempt_ms: Option<i64>,
    fenced_at_ms: Option<i64>,
    valid: bool,
) -> bool {
    valid == (0 <= attempts <= 20 && (
        (next_attempt_ms is Some && next_attempt_ms->Some_0 > 0 && fenced_at_ms is None)
        || (fenced_at_ms is Some && fenced_at_ms->Some_0 > 0 && next_attempt_ms is None)
    ))
}

pub open spec fn checkpoint_tombstone_attempt_rule(attempts: i64, next: i64) -> bool {
    next as int == if attempts as int + 1 < 20 { attempts as int + 1 } else { 20 }
}

pub open spec fn checkpoint_tombstone_delay_ms(attempts: i64) -> int {
    if attempts <= 0 { 60_000 }
    else if attempts == 1 { 120_000 }
    else if attempts == 2 { 240_000 }
    else if attempts == 3 { 480_000 }
    else if attempts == 4 { 960_000 }
    else if attempts == 5 { 1_920_000 }
    else { 3_600_000 }
}

pub open spec fn checkpoint_tombstone_retry_time_rule(now_ms: i64, attempts: i64, next: i64) -> bool {
    let exact = now_ms as int + checkpoint_tombstone_delay_ms(attempts);
    next as int == if exact <= i64::MAX { exact } else { i64::MAX as int }
}

pub open spec fn checkpoint_tombstone_hex_digit(byte: u8) -> bool {
    b'0' <= byte <= b'9' || b'a' <= byte <= b'f'
}

pub open spec fn checkpoint_tombstone_id_rule(id: Seq<u8>, valid: bool) -> bool {
    valid == (
        id.len() == 36 && id[0] == b'c' && id[1] == b'p' && id[2] == b'a' && id[3] == b'_'
        && (forall |i: int| 4 <= i < 36 ==> checkpoint_tombstone_hex_digit(#[trigger] id[i]))
    )
}

pub open spec fn checkpoint_tombstone_key_rule(base: &str, id: &str, matches: bool) -> bool {
    matches == (base@ == id@ + ".cma"@)
}

pub open spec fn checkpoint_tombstone_reconciliation_rule(
    manifest_absent: bool,
    retained: Option<&str>,
    expected: &str,
    reconciled: bool,
) -> bool {
    reconciled == (manifest_absent && retained is Some && retained->Some_0@ == expected@)
}


pub open spec fn checkpoint_tombstone_manifest_removed_rule(deleted: u64, removed: bool) -> bool {
    removed == (deleted == 1)
}

pub open spec fn checkpoint_tombstone_archive_hold_rule<E>(
    reply: Result<bool, E>, finalize: Result<bool, E>,
) -> bool {
    finalize == match reply {
        Ok(held) => Ok(held == false),
        Err(error) => Err(error),
    }
}

pub open spec fn checkpoint_tombstone_finalization_rule<E>(
    reply: &Result<bool, E>, confirmed: bool,
) -> bool {
    confirmed == ((*reply) is Ok && (*reply)->Ok_0)
}


pub open spec fn checkpoint_tombstone_schema_rule(version: i64, valid: bool) -> bool {
    valid == (version == 1)
}

pub open spec fn checkpoint_tombstone_object_name_rule(key: Seq<u8>, name: Option<usize>) -> bool {
    let prefix = b"cma/checkpoints/"@;
    let owner_end = 80;
    name == if key.len() > owner_end && key[owner_end] == b'/'
        && (forall |i: int| 0 <= i < 16 ==> #[trigger] key[i] == prefix[i])
        && crate::rules::lower_hex_rule(key.subrange(16, owner_end), true)
    {
        Some(81)
    } else {
        None
    }
}

pub open spec fn due_tombstones_rule<T>(now: T, page: DueTombstones<T>) -> bool {
    &&& page.field@ == "next_attempt_at"@
    &&& page.comparison@ == "$lte"@
    &&& page.through == now
    &&& page.order@[0].0@ == "next_attempt_at"@ && page.order@[0].1 == 1
    &&& page.order@[1].0@ == "_id"@ && page.order@[1].1 == 1
    &&& page.limit == 64
}

pub open spec fn tombstone_settlement_rule<T>(
    id: &str, object_key: &str, attempts: i64, retry: Option<T>, now: T, settlement: TombstoneSettlement<'_, T>,
) -> bool {
    &&& settlement.id.0@ == "_id"@ && settlement.id.1@ == id@
    &&& settlement.object_key.0@ == "object_key"@ && settlement.object_key.1@ == object_key@
    &&& settlement.attempts.0@ == "attempts"@ && settlement.attempts.1 == attempts
    &&& settlement.retry.0@ == "next_attempt_at"@ && settlement.retry.1 == retry
    &&& settlement.fence.0@ == "deletion_fenced_at"@ && settlement.fence.1 == now
    &&& settlement.cleared@ == "next_attempt_at"@
}

use vstd::string::StringSliceAdditionalSpecFns;
#[verifier::prophetic]
pub open spec fn checkpoint_tombstone_accepted_rule<'a, B: FnOnce(usize) -> Option<&'a str>>(
    version: i64, id: &str, key: &[u8], base: B, attempts: i64,
    next_attempt_ms: Option<i64>, fenced_at_ms: Option<i64>, accepted: bool,
) -> bool {
    let named = checkpoint_tombstone_schema_rule(version, true)
        && checkpoint_tombstone_id_rule(id.spec_bytes(), true)
        && checkpoint_tombstone_object_name_rule(key@, Some(81usize));
    if !named {
        !accepted
    } else {
        exists |found: Option<&'a str>| #[trigger] base.ensures((81usize,), found) && match found {
            Some(base) => accepted == (checkpoint_tombstone_key_rule(base, id, true)
                && checkpoint_tombstone_schedule_rule(attempts, next_attempt_ms, fenced_at_ms, true)),
            None => !accepted,
        }
    }
}

// The object name is read only for a known schema, a valid identity and a well formed key.
pub open spec fn checkpoint_tombstone_named(version: i64, id: &str, key: &[u8]) -> bool {
    checkpoint_tombstone_schema_rule(version, true) && checkpoint_tombstone_id_rule(id.spec_bytes(), true)
        && checkpoint_tombstone_object_name_rule(key@, Some(81usize))
}

// The object name can be read at its place in the key, with one result.
#[verifier::prophetic]
pub open spec fn single_base_answer<'a, B: FnOnce(usize) -> Option<&'a str>>(base: B) -> bool {
    base.requires((81usize,))
        && (forall |a: Option<&'a str>, b: Option<&'a str>| #[trigger] base.ensures((81usize,), a) && #[trigger] base.ensures((81usize,), b) ==> a == b)
}

}
