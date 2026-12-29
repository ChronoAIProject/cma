verus! {

pub open spec fn access_result(owner: bool, direct: Option<DocumentPermission>, link: Option<DocumentPermission>, result: Result<DocumentAccess, DocumentError>) -> bool {
    let comment = direct == Some(DocumentPermission::Comment) || link == Some(DocumentPermission::Comment);
    let read = direct == Some(DocumentPermission::Read) || link == Some(DocumentPermission::Read);
    (result == Ok(DocumentAccess::Owner)) == owner
        && (result == Ok(DocumentAccess::Comment)) == (!owner && comment)
        && (result == Ok(DocumentAccess::Read)) == (!owner && !comment && read)
        && (result == Err(DocumentError::NotFound)) == (!owner && !comment && !read)
}

pub open spec fn comment_result(access: DocumentAccess, result: Result<(), DocumentError>) -> bool {
    result == if access is Read { Err(DocumentError::NotFound) } else { Ok(()) }
}

pub open spec fn removal_result(owner: bool, author: bool, result: Result<(), DocumentError>) -> bool {
    result == if !owner && !author { Err(DocumentError::NotFound) } else { Ok(()) }
}

pub open spec fn recipient_result(bytes: usize, canonical: bool, own: bool, result: bool) -> bool {
    result == (1 <= bytes <= 255 && canonical && !own)
}

pub open spec fn publication_result(unchanged: bool, attribution: Option<(bool, bool)>, result: Result<(), DocumentError>) -> bool {
    let attributed = attribution == None || attribution == Some((true, true));
    result == if unchanged && attributed { Ok(()) } else { Err(DocumentError::NotFound) }
}

pub open spec fn source_result(bytes: usize, has_nul: bool, result: bool) -> bool {
    result == (1 <= bytes <= 1048576 && !has_nul)
}

pub open spec fn request_result(bytes: usize, valid: bool, result: Result<(), DocumentError>) -> bool {
    let size_ok = bytes <= 1048576;
    (result == Ok(())) == (size_ok && valid)
        && (result == Err(DocumentError::Invalid)) == (size_ok && !valid)
        && (result == Err(DocumentError::SourceTooLarge)) == !size_ok
}

pub open spec fn title_result(bytes: usize, visible: bool, controls: bool, result: bool) -> bool {
    result == (visible && !controls && bytes <= 240)
}

pub open spec fn body_result(bytes: usize, visible: bool, has_nul: bool, result: bool) -> bool {
    result == (visible && !has_nul && bytes <= 8192)
}

pub open spec fn operation_result(bytes: usize, printable: bool, result: Result<(), DocumentError>) -> bool {
    result == if 1 <= bytes <= 255 && printable { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn page_result(limit: u16, result: Result<(), DocumentError>) -> bool {
    result == if 1 <= limit <= 50 { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn revision_result(receipts: usize, reserve: bool, revoke: bool, previous: u64, expected: Option<u64>, result: Result<u64, DocumentError>) -> bool {
    let space = receipts < 1024 || (reserve && revoke);
    let current = expected == None || expected == Some(previous);
    match result {
        Ok(next) => space && current && next as int == previous as int + 1,
        Err(DocumentError::Conflict) => space && !current,
        Err(DocumentError::Capacity) => !space || (current && previous == u64::MAX),
        _ => false,
    }
}

pub open spec fn history_result(count: usize, result: Result<(), DocumentError>) -> bool {
    result == if count < 256 { Ok(()) } else { Err(DocumentError::Capacity) }
}

pub open spec fn grant_result(count: usize, existing: bool, result: Result<(), DocumentError>) -> bool {
    result == if existing || count < 128 { Ok(()) } else { Err(DocumentError::Capacity) }
}

pub open spec fn link_result(count: usize, duplicate: bool, result: Result<(), DocumentError>) -> bool {
    let space = count < 32;
    (result == Ok(())) == (space && !duplicate)
        && (result == Err(DocumentError::Conflict)) == (space && duplicate)
        && (result == Err(DocumentError::Capacity)) == !space
}

pub open spec fn target_result(count: usize, requested: Option<u64>, latest: u64, exists: bool, result: Result<u64, DocumentError>) -> bool {
    let target = match requested { Some(revision) => revision, None => latest };
    match result {
        Ok(revision) => count < 256 && exists && revision == target,
        Err(DocumentError::Invalid) => count < 256 && !exists,
        Err(DocumentError::Capacity) => count >= 256,
        _ => false,
    }
}

pub open spec fn order_result(previous: u64, revision: u64, current: u64, result: bool) -> bool {
    result == (previous < revision <= current)
}

pub open spec fn counts_result(revision: u64, source: u64, history: usize, grants: usize, links: usize, comments: usize, receipts: usize, result: bool) -> bool {
    result == (1 <= revision <= i64::MAX as u64 && source <= revision
        && 1 <= history <= 256 && grants <= 128 && links <= 32 && comments <= 256
        && receipts as int + grants as int + links as int <= 1184)
}

pub open spec fn metadata_result(grants: usize, links: usize, bytes: usize, result: bool) -> bool {
    result == (grants <= 128 && links <= 32
        && bytes as int + (grants as int + links as int) * 4096 <= 13238272)
}

pub open spec fn write_result(enabled: bool, revoke: bool, receipts: usize, bytes: usize, result: bool) -> bool {
    result == (!(receipts > 1024 || bytes > 12582912) || (enabled && revoke))
}

pub open spec fn replay_result(owner: bool, same: bool, result: Result<(), DocumentError>) -> bool {
    (result == Ok(())) == (owner && same)
        && (result == Err(DocumentError::NotFound)) == !owner
        && (result == Err(DocumentError::IdempotencyConflict)) == (owner && !same)
}

pub open spec fn deletion_result(current: u64, expected: u64, result: Result<u64, DocumentError>) -> bool {
    match result {
        Ok(next) => current == expected && next as int == expected as int + 1,
        Err(DocumentError::Conflict) => current != expected,
        Err(DocumentError::Capacity) => current == expected == u64::MAX,
        _ => false,
    }
}

pub open spec fn generation_result(generation: u64, result: bool) -> bool {
    result == (1 <= generation <= 9007199254740991)
}

pub open spec fn advance_result(value: u64, result: Result<u64, DocumentError>) -> bool {
    match result {
        Ok(next) => next as int == value as int + 1 && next <= 9007199254740991,
        Err(DocumentError::Capacity) => value >= 9007199254740991,
        _ => false,
    }
}

pub open spec fn quota_result(usage: [u64; 3], additions: [u64; 3], limits: [u64; 3], result: Result<(), DocumentError>) -> bool {
    let documents = usage[0] as int + additions[0] as int > limits[0];
    let bytes = usage[1] as int + additions[1] as int > limits[1];
    let objects = usage[2] as int + additions[2] as int > limits[2];
    if documents || bytes || objects {
        result == Err(DocumentError::QuotaExceeded(DocumentQuotaRefusal {
            document_count: documents, retained_bytes: bytes, retained_objects: objects,
        }))
    } else {
        result == Ok(())
    }
}

pub open spec fn hex_prefix(bytes: Seq<u8>, end: int) -> bool {
    forall|i: int| 0 <= i < end ==> (48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102)
}

pub open spec fn hex_result(bytes: Seq<u8>, width: usize, result: bool) -> bool {
    result == (bytes.len() == width && hex_prefix(bytes, bytes.len() as int))
}

pub open spec fn subject_result(bytes: usize, controls: bool, result: bool) -> bool {
    result == (1 <= bytes <= 255 && !controls)
}

pub open spec fn principal_result(subject: bool, authorized: bool, result: Result<(), DocumentError>) -> bool {
    result == if subject && authorized { Ok(()) } else { Err(DocumentError::NotFound) }
}

pub open spec fn update_result(title: Option<bool>, source: Option<bool>, result: bool) -> bool {
    result == ((title == Some(true) && source != Some(false))
        || (source == Some(true) && title != Some(false)))
}

pub open spec fn origin_result(attribution: Option<(bool, bool)>, result: bool) -> bool {
    result == (attribution == None || attribution == Some((true, true)))
}

pub open spec fn integrity_result(actual: usize, recorded: u64, matching: bool, result: Result<(), DocumentError>) -> bool {
    result == if matching && actual as int == recorded as int && recorded <= 1048576 {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

pub open spec fn last_result(current: u64, last: u64, same_title: bool, same_digest: bool, same_size: bool, result: bool) -> bool {
    result == (current == last && same_title && same_digest && same_size)
}

pub open spec fn tombstone_result(owner: bool, key: bool, revision: bool, result: Result<(), DocumentError>) -> bool {
    (result == Err(DocumentError::NotFound)) == !(owner && key)
        && (result == Err(DocumentError::IdempotencyConflict)) == (owner && key && !revision)
        && (result == Ok(())) == (owner && key && revision)
}

pub open spec fn replacement_result(previous: u64, proposed: u64, result: Result<(), DocumentError>) -> bool {
    result == if proposed as int == previous as int + 1 { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn frame_result(fenced: bool, version: u64, result: bool) -> bool {
    result == if fenced { version == 2 } else { 1 <= version <= 2 }
}

pub open spec fn deletion_receipt_result(error: bool, deleted: bool, key: bool, generation: bool, version: u64, result: Result<(), DocumentError>) -> bool {
    result == if !error && deleted && key && generation && version == 2 { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn delete_generation_result(generation: u64, result: bool) -> bool {
    result == (2 <= generation <= 9007199254740991)
}

pub open spec fn chunk_result(buffered: usize, incoming: usize, limit: usize, result: bool) -> bool {
    result == (limit == usize::MAX || buffered as int + incoming as int <= limit)
}

pub open spec fn page_size_result(limit: Option<u16>, result: usize) -> bool {
    result == match limit { Some(n) => n as usize, None => 25 }
}

pub open spec fn recipient_admission_result(valid: bool, erasing: bool, registered: bool, result: Result<(), DocumentError>) -> bool {
    (result == Err(DocumentError::InvalidShareRecipient)) == !valid
        && (result == Err(DocumentError::ShareRecipientUnavailable)) == (valid && (erasing || !registered))
        && (result == Ok(())) == (valid && registered && !erasing)
}

pub open spec fn publication_source_result(owner: bool, document: bool, current: u64, source: u64, edit: Option<u64>, result: Result<(), DocumentError>) -> bool {
    let next = match edit { None => 1int, Some(previous) => previous as int + 1 };
    result == if owner && document && source == current && next == current as int {
        Ok(())
    } else {
        Err(DocumentError::Corrupt)
    }
}

pub open spec fn write_generation_result(generation: Option<u64>, result: u64) -> bool {
    result == if generation is None { 1 } else { generation->Some_0 }
}

pub open spec fn reservation_result(owner: bool, id: bool, digest: bool, size: u64, result: Result<(), DocumentError>) -> bool {
    result == if owner && id && digest && 1 <= size <= 1048576 { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn tombstone_revision_result(previous: u64, deleted: u64, result: bool) -> bool {
    result == (previous > 0 && deleted as int == previous as int + 1)
}

pub open spec fn deletion_available_result(enabled: bool, ready: bool, result: bool) -> bool {
    result == (enabled && ready)
}

pub open spec fn activation_result(enabled: bool, required: bool, generations: bool, ready: Option<bool>, result: Result<bool, DocumentError>) -> bool {
    let active = enabled && ready == Some(true);
    let bypass = !(enabled || required || generations) && ready == None;
    (result == Ok(true)) == active && (result == Ok(false)) == bypass
        && (result == Err(DocumentError::Unavailable)) == !(active || bypass)
}

pub open spec fn fingerprint_result(matching: bool, result: Result<(), DocumentError>) -> bool {
    result == if matching { Ok(()) } else { Err(DocumentError::IdempotencyConflict) }
}

pub open spec fn revocation_result(present: bool, result: Result<(), DocumentError>) -> bool {
    result == if present { Ok(()) } else { Err(DocumentError::NotFound) }
}

pub open spec fn renewal_result(state: SourceState, publish: Option<(bool, bool)>, result: Result<(), DocumentError>) -> bool {
    let active = !(state is Settled || state is DeletePending);
    (result == Ok(())) == (active && (publish == None || publish == Some((true, true))))
        && (result == Err(DocumentError::Unavailable)) == (!active && publish == None)
        && (result == Err(DocumentError::Conflict)) == (publish != None && (!active || publish != Some((true, true))))
}

pub open spec fn claim_result(state: SourceState, lease_valid: bool, expired: bool, generation: u64, pending: Option<u64>, result: Result<u64, DocumentError>) -> bool {
    let fresh = state is Reserved || state is Published;
    let take_over = state is DeletePending && expired;
    match result {
        Ok(value) => lease_valid && (fresh && value as int == generation as int + 1 && value <= 9007199254740991
            || take_over && pending == Some(value)),
        Err(DocumentError::Capacity) => lease_valid && fresh && generation >= 9007199254740991,
        Err(DocumentError::Corrupt) => lease_valid && take_over && pending == None,
        Err(DocumentError::Invalid) => !lease_valid,
        Err(DocumentError::Conflict) => lease_valid && !fresh && !take_over,
        _ => false,
    }
}

pub open spec fn settlement_result(state: SourceState, generation: bool, holder: bool, result: Result<(), DocumentError>) -> bool {
    result == if generation && holder && state is DeletePending { Ok(()) } else { Err(DocumentError::Conflict) }
}

pub open spec fn recreation_result(state: SourceState, deleted: Option<u64>, result: Result<u64, DocumentError>) -> bool {
    match result {
        Ok(value) => state is Settled && deleted is Some && deleted->Some_0 as int + 1 == value as int && value <= 9007199254740991,
        Err(DocumentError::Corrupt) => state is Settled && deleted is None,
        Err(DocumentError::Capacity) => state is Settled && deleted is Some && deleted->Some_0 >= 9007199254740991,
        Err(DocumentError::Conflict) => !(state is Settled),
        _ => false,
    }
}

pub open spec fn charge_result(
    usage: [u64; 3],
    limits: [u64; 3],
    new_document: bool,
    bytes: u64,
    generations: bool,
    result: Result<[ChargeEffect; 5], DocumentError>,
) -> bool {
    use ChargeEffect::*;
    let documents = if new_document { 1u64 } else { 0u64 };
    match result {
        Err(error) => quota_result(usage, [documents, bytes, 1], limits, Err(error)),
        Ok(plan) => quota_result(usage, [documents, bytes, 1], limits, Ok(()))
            && (plan[0] == InsertDocument) == new_document
            && (plan[0] == Skip) == !new_document
            && (plan[1] == OpenSlot) == (new_document && generations)
            && (plan[1] == Skip) == !(new_document && generations)
            && plan[2] == InsertObject
            && plan[3] == ChargeOwner { documents, bytes, objects: 1 }
            && plan[4] == ReserveAuthority { generations },
    }
}

pub open spec fn commit_target_result(grant: bool, source: bool, result: CommitTarget) -> bool {
    (result is Recipient) == grant
        && (result is Source) == (!grant && source)
        && (result is Metadata) == (!grant && !source)
}

pub open spec fn mutation_policy_result(command: &Command, result: MutationPolicy) -> bool {
    &&& result.owner_only == !(command is Comment || command is RemoveComment)
    &&& result.revokes_access == (command is Revoke || command is RevokeLink)
    &&& result.expected == match command {
        Command::Update(v) => Some(v.expected_revision),
        Command::Grant(_, v) => Some(v.expected_revision),
        Command::Link(v) => Some(v.expected_revision),
        Command::Revoke(_, v) | Command::RevokeLink(_, v) | Command::RemoveComment(_, v) => Some(*v),
        Command::Comment(_) => None,
    }
    &&& (command is Update) == (result.operation@ == "update"@)
    &&& (command is Grant) == (result.operation@ == "grant"@)
    &&& (command is Revoke) == (result.operation@ == "revoke"@)
    &&& (command is Link) == (result.operation@ == "link"@)
    &&& (command is RevokeLink) == (result.operation@ == "revoke_link"@)
    &&& (command is Comment) == (result.operation@ == "comment"@)
    &&& (command is RemoveComment) == (result.operation@ == "remove_comment"@)
}

pub open spec fn no_share(shares: Seq<DocumentShare>, subject: &str, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> #[trigger] shares[i].subject@ != subject@
}
pub open spec fn direct_result(shares: Seq<DocumentShare>, subject: &str, result: Option<DocumentPermission>) -> bool {
    match result {
        None => no_share(shares, subject, shares.len() as int),
        Some(p) => exists|i:int| 0 <= i < shares.len() && #[trigger] shares[i].subject@ == subject@
            && shares[i].permission == p && no_share(shares, subject, i),
    }
}
pub open spec fn no_link(links: Seq<StoredLink>, digest: &str, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> #[trigger] links[i].token_sha256@ != digest@
}
pub open spec fn linked_result(links: Seq<StoredLink>, digest: &str, result: Option<DocumentPermission>) -> bool {
    match result {
        None => no_link(links, digest, links.len() as int),
        Some(p) => exists|i:int| 0 <= i < links.len() && #[trigger] links[i].token_sha256@ == digest@
            && links[i].metadata.permission == p && no_link(links, digest, i),
    }
}
pub open spec fn reference(rev: StoredRevision, revision: u64, sha: &str, bytes: u64, key: &str) -> bool {
    rev.metadata.revision == revision && rev.metadata.sha256@ == sha@
        && rev.metadata.size_bytes == bytes && rev.object_key@ == key@
}
pub open spec fn no_reference(rows: Seq<StoredRevision>, revision: u64, sha: &str, bytes: u64, key: &str, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> !reference(#[trigger] rows[i], revision, sha, bytes, key)
}
pub open spec fn reference_result(rows: Seq<StoredRevision>, revision: u64, sha: &str, bytes: u64, key: &str, result: bool) -> bool {
    result == (exists|i:int| 0 <= i < rows.len() && reference(#[trigger] rows[i], revision, sha, bytes, key))
}

pub open spec fn renew_authority_result(before: &Authority, after: &Authority, now: i64, publish: Option<(u64, &str)>, result: Result<(), DocumentError>) -> bool {
    let match_request = match publish { Some((g,r)) => Some((before.generation == g, before.reservation@ == r@)), None => None };
    let permitted = renewal_result(before.state, match_request, Ok(()));
    match result {
        Ok(()) => permitted && after.fence as int == before.fence as int + 1
            && after.fence <= 9007199254740991
            && after.updated_at == if before.updated_at >= now { before.updated_at } else { now }
            && after.state == if publish is Some { SourceState::Published } else { before.state }
            && *after == (Authority { fence: after.fence, updated_at: after.updated_at, state: after.state, ..*before }),
        Err(e) => *after == *before && (!permitted && renewal_result(before.state, match_request, Err(e))
            || permitted && e == DocumentError::Capacity && before.fence >= 9007199254740991),
    }
}

pub open spec fn claim_authority_result(before: &Authority, after: &Authority, lease: Lease, now: i64, result: Result<u64, DocumentError>) -> bool {
    let valid_bytes = hex_result(vstd::utf8::encode_utf8(lease.holder@), 64, true) && lease.until > now;
    let expired = before.lease is Some && before.lease->Some_0.until <= now;
    match result {
        Ok(generation) => claim_result(before.state, valid_bytes, expired, before.generation, before.delete_generation, Ok(generation))
            && advance_result(before.fence, Ok(after.fence))
            && *after == (Authority { fence: after.fence, state: SourceState::DeletePending, delete_generation: Some(generation), lease: Some(lease), ..*before }),
        Err(e) => *after == *before && (
            claim_result(before.state, valid_bytes, expired, before.generation, before.delete_generation, Err(e))
            || valid_bytes && ((before.state is Reserved || before.state is Published) && before.generation < 9007199254740991
                || before.state is DeletePending && expired && before.delete_generation is Some)
                && advance_result(before.fence, Err(e))),
    }
}

pub open spec fn settle_authority_result(before: &Authority, after: &Authority, generation: u64, holder: &str, result: Result<(), DocumentError>) -> bool {
    let permitted = settlement_result(before.state, before.delete_generation == Some(generation), before.lease is Some && before.lease->Some_0.holder@ == holder@, Ok(()));
    match result {
        Ok(()) => permitted && advance_result(before.fence, Ok(after.fence))
            && *after == (Authority { fence: after.fence, state: SourceState::Settled, lease: None, ..*before }),
        Err(e) => *after == *before && ((!permitted && e == DocumentError::Conflict) || (permitted && e == DocumentError::Capacity && before.fence >= 9007199254740991)),
    }
}

#[verifier::prophetic]
pub open spec fn recreate_authority_result<F: FnOnce() -> String>(before: &Authority, after: &Authority, now: i64, fresh: F, result: Result<(), DocumentError>) -> bool {
    let generation = recreation_result(before.state, before.delete_generation, Ok(after.generation));
    match result {
        Ok(()) => generation && advance_result(before.fence, Ok(after.fence))
            && fresh.ensures((), after.reservation)
            && *after == (Authority { generation: after.generation, fence: after.fence, state: SourceState::Reserved, delete_generation: None, reservation: after.reservation, updated_at: now, ..*before }),
        Err(e) => ((*after == *before) && recreation_result(before.state, before.delete_generation, Err(e)))
            || (generation && advance_result(before.fence, Err(e)) && *after == (Authority { generation: after.generation, ..*before })),
    }
}

pub open spec fn cutoff_at(now: i64) -> int {
    if now as int - 3600000 < i64::MIN as int { i64::MIN as int } else { now as int - 3600000 }
}
pub open spec fn maturity_result(now: i64, result: i64) -> bool { result as int == cutoff_at(now) }
pub open spec fn candidate_due_result(state: SourceState, updated: i64, now: i64, result: bool) -> bool {
    result == (!(state is DeletePending || state is Settled) && updated as int <= cutoff_at(now))
}
pub open spec fn claim_eligible_result(state: SourceState, referenced: bool, updated: i64, now: i64, result: bool) -> bool {
    result == (!referenced && (state is DeletePending || updated as int <= cutoff_at(now)))
}
pub open spec fn acknowledge_delete_result(actual: (&str, u64, &str), claim: (&str, u64, &str), result: Result<(), DocumentError>) -> bool {
    result == if actual.0@ == claim.0@ && actual.1 == claim.1 && actual.2@ == claim.2@ { Ok(()) } else { Err(DocumentError::Conflict) }
}
pub open spec fn upload_receipt_result(error: bool, actual: (&str, u64, u64, &str), expected: (&str, u64, u64, &str), fenced: bool, version: u64, result: Result<[bool;5], DocumentError>) -> bool {
    match result {
        Err(e) => error && e == DocumentError::Corrupt,
        Ok(flags) => !error && flags[0] == (actual.0@ != expected.0@) && flags[1] == (actual.1 != expected.1)
            && flags[2] == (actual.2 != expected.2) && flags[3] == (actual.3@ != expected.3@)
            && !flags[4] == (version == 2 || (!fenced && version == 1)),
    }
}
pub open spec fn releasable_slot_result(published: Option<bool>, result: bool) -> bool {
    result == (published == Some(false))
}
pub open spec fn baseline_imported_result(baseline: Option<i64>, next: Option<i64>, result: bool) -> bool {
    result == (baseline is Some && 0 <= baseline->Some_0 && baseline == next)
}
pub open spec fn quota_retryable_result(transient: bool, code: Option<i32>, result: bool) -> bool {
    result == (transient || code == Some(11000))
}
pub open spec fn retry_jitter_result(millis: u64, random: u64, result: u64) -> bool {
    let spread = millis as int / 4;
    &&& millis as int - spread <= result as int <= millis as int
    &&& result as int == millis as int - spread + random as int % (spread + 1)
}
pub open spec fn valid_custody_result(state: SourceState, generation: u64, deleted: Option<u64>, fence: u64, leased: bool, result: bool) -> bool {
    let deleting = state is DeletePending || state is Settled;
    result == (fence > 0 && 1 <= generation <= 9007199254740991 && leased == (state is DeletePending)
        && deleted.is_some() == deleting && (deleting ==> deleted->Some_0 as int == generation as int + 1 && deleted->Some_0 <= 9007199254740991))
}
pub open spec fn exact_recipient_result<T>(hit: T, erasing: bool, result: Option<T>) -> bool {
    (result == None) == erasing && (result == Some(hit)) == !erasing
}
pub open spec fn printable(bytes: Seq<u8>, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> 33 <= #[trigger] bytes[i] <= 126
}
pub open spec fn operation_bytes_result(bytes: Seq<u8>, result: Result<(), DocumentError>) -> bool {
    result == if 1 <= bytes.len() <= 255 && printable(bytes, bytes.len() as int) { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn hex_region(bytes: Seq<u8>, start: int, end: int) -> bool {
    forall|i:int| start <= i < end ==> 48 <= #[trigger] bytes[i] <= 57 || 97 <= bytes[i] <= 102
}
pub open spec fn is_prefix_to(bytes: Seq<u8>, prefix: Seq<u8>, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> #[trigger] bytes[i] == prefix[i]
}
pub open spec fn is_prefix(bytes: Seq<u8>, prefix: Seq<u8>) -> bool {
    bytes.len() >= prefix.len() && is_prefix_to(bytes, prefix, prefix.len() as int)
}
pub open spec fn id_bytes_result(value: Seq<u8>, prefix: Seq<u8>, result: bool) -> bool {
    result == (value.len() == prefix.len() + 32 && is_prefix(value, prefix) && hex_prefix(value.subrange(prefix.len() as int, value.len() as int), 32))
}
pub open spec fn document_path_result(path: Seq<u8>, prefix: bool, result: bool) -> bool {
    let owner = is_prefix(path, b"documents/"@) && hex_prefix(path.subrange(10,74),64) && path[74] == 47;
    let doc = id_bytes_result(path.subrange(75,111), b"doc_"@, true) && path[111] == 47;
    let file = hex_prefix(path.subrange(112,176),64) && is_prefix(path.subrange(176,179), b".md"@);
    result == (owner && (prefix && (path.len() == 75 || (doc && path.len() == 112)) || !prefix && doc && file && path.len() == 179))
}
pub open spec fn validate_query_result(limit: u16, cursor: Option<&[u8]>, query: Option<(usize,bool)>, scope: Option<&str>, result: Result<(), DocumentError>) -> bool {
    let cursor_ok = cursor is None || id_bytes_result(cursor->Some_0@, b"doc_"@, true);
    let text_ok = query is None || (query->Some_0.0 <= 160 && !query->Some_0.1);
    let scope_ok = scope is None || scope->Some_0@ == "all"@ || scope->Some_0@ == "owned"@ || scope->Some_0@ == "shared"@;
    result == if 1 <= limit <= 50 && cursor_ok && text_ok && scope_ok { Ok(()) } else { Err(DocumentError::Invalid) }
}
pub open spec fn page_cursor_result(rows: usize, limit: usize, result: Result<Option<usize>, DocumentError>) -> bool {
    match result {
        Err(e) => e == DocumentError::Corrupt && (limit == 0 || rows as int > limit as int + 1),
        Ok(None) => 0 < limit && rows <= limit,
        Ok(Some(i)) => 0 < limit && rows as int == limit as int + 1 && i as int + 1 == limit,
    }
}
pub open spec fn no_revision(revisions: Seq<StoredRevision>, revision: u64, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> #[trigger] revisions[i].metadata.revision != revision
}
pub open spec fn select_revision_result(revisions: Seq<StoredRevision>, requested: Option<u64>, latest: u64, result: Result<usize, DocumentError>) -> bool {
    let target = requested.unwrap_or(latest);
    match result {
        Err(e) => e == DocumentError::NotFound && no_revision(revisions, target, revisions.len() as int),
        Ok(i) => i < revisions.len() && revisions[i as int].metadata.revision == target && no_revision(revisions, target, i as int),
    }
}
pub open spec fn delete_admission_result<T>(existing: Option<T>, enabled: bool, result: Result<Option<T>, DocumentError>) -> bool {
    (result == Ok(existing)) == (enabled || existing is Some)
        && (result == Err(DocumentError::Unavailable)) == (!enabled && existing is None)
}
pub open spec fn evict_token_result(cached: Option<u64>, rejected: Option<u64>, result: bool) -> bool {
    result == (cached is Some && rejected is Some && cached->Some_0 == rejected->Some_0)
}
pub open spec fn commit_evidence_result(compatible: bool, state: SourceState, terminal: bool, source: bool, result: Result<(), DocumentError>) -> bool {
    let valid = compatible && source && !(state is Reserved) && (terminal || state is Published);
    result == if valid { Ok(()) } else { Err(DocumentError::Unavailable) }
}
pub open spec fn reservation_action_result(state: SourceState, source: bool, charged: bool, result: Result<bool, DocumentError>) -> bool {
    (result == Ok(true)) == (source && !charged && state is Settled)
        && (result == Ok(false)) == (source && charged && !(state is Settled))
        && (result == Err(DocumentError::Corrupt)) == (!source || charged == (state is Settled))
}
pub open spec fn generation_flag_result(present: bool, value: Option<bool>, result: Result<bool, DocumentError>) -> bool {
    (result == Ok(false)) == (!present || value == Some(false))
        && (result == Ok(true)) == (present && value == Some(true))
        && (result == Err(DocumentError::Corrupt)) == (present && value is None)
}
pub open spec fn counter_result(value: Option<i64>, result: Result<u64, DocumentError>) -> bool {
    match result {
        Ok(n) => value is Some && value->Some_0 as int == n as int,
        Err(e) => e == DocumentError::Corrupt && (value is None || value->Some_0 < 0),
    }
}
pub open spec fn activation_id_result(id: Seq<u8>, result: bool) -> bool {
    result == (id.len() == 36 && id[8] == 45 && id[13] == 45 && id[18] == 45 && id[23] == 45
        && hex_prefix(id.subrange(0,8),8) && hex_prefix(id.subrange(9,13),4) && hex_prefix(id.subrange(14,18),4)
        && hex_prefix(id.subrange(19,23),4) && hex_prefix(id.subrange(24,36),12))
}
pub open spec fn valid_keys(keys: Seq<String>, prefix: Seq<u8>, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> {
        let key = vstd::utf8::encode_utf8((#[trigger] keys[i])@);
        document_path_result(key, false, true) && is_prefix(key, prefix)
    }
}
pub open spec fn blob_page_result(error: bool, keys: Seq<String>, cursor: Option<usize>, prefix: Seq<u8>, result: Result<(), DocumentError>) -> bool {
    result == if !error && keys.len() <= 256 && cursor.unwrap_or(0) <= 4096 && valid_keys(keys, prefix, keys.len() as int) { Ok(()) } else { Err(DocumentError::Corrupt) }
}

pub open spec fn prefix_result(bytes: Seq<u8>, prefix: Seq<u8>, result: bool) -> bool {
    result == is_prefix(bytes, prefix)
}

pub open spec fn retain_share_result(share: &DocumentShare, subject: &str, result: bool) -> bool {
    result == (share.subject@ != subject@)
}

pub open spec fn project_view_result(metadata: DocumentView, permission: Result<DocumentAccess, DocumentError>, result: Result<DocumentView, DocumentError>) -> bool {
    result == match permission {
        Err(error) => Err(error),
        Ok(right) => Ok(DocumentView { access: right, ..metadata }),
    }
}
pub open spec fn listing_result(metadata: DocumentView, shares: Seq<DocumentShare>, subject: &str, valid: bool, result: Result<DocumentView, DocumentError>) -> bool {
    if !valid || shares.len() > 128 {
        result == Err(DocumentError::Corrupt)
    } else {
        exists|direct:Option<DocumentPermission>,right:Result<DocumentAccess,DocumentError>| direct_result(shares, subject, direct)
            && access_result(metadata.owner_subject@ == subject@, direct, None, right)
            && project_view_result(metadata, right, result)
    }
}
pub open spec fn authorize_access_result(access: Result<DocumentAccess, DocumentError>, comment: bool, result: Result<(), DocumentError>) -> bool {
    result == match access {
        Err(error) => Err(error),
        Ok(right) => if comment && right is Read { Err(DocumentError::NotFound) } else { Ok(()) },
    }
}
pub open spec fn require_owner_result(owner: &str, subject: &str, result: Result<(), DocumentError>) -> bool {
    result == if owner@ == subject@ { Ok(()) } else { Err(DocumentError::NotFound) }
}
pub open spec fn release_result<T>(output: T, confirmed: Result<(), DocumentError>, result: Result<T, DocumentError>) -> bool {
    result == match confirmed { Ok(()) => Ok(output), Err(error) => Err(error) }
}
pub open spec fn validate_tombstone_result(id: Seq<u8>, owner: Seq<u8>, request: Seq<u8>, previous: u64, deleted: u64, time: bool, result: Result<(), DocumentError>) -> bool {
    let valid = id_bytes_result(id,b"doc_"@,true) && hex_result(owner,64,true) && hex_result(request,64,true)
        && previous > 0 && deleted as int == previous as int + 1 && time;
    result == if valid { Ok(()) } else { Err(DocumentError::Corrupt) }
}
pub open spec fn refund_result(release: bool, bytes: u64, result: [i64;3]) -> bool {
    result[0] == (if release { 1i64 } else { 0i64 }) && result[1] == bytes as i64 && result[2] == 1
}
pub open spec fn replay_evidence_result(current: &str, owner: &str, exact: bool, reference: bool, result: Result<(), DocumentError>) -> bool {
    result == if current@ == owner@ && exact && reference { Ok(()) } else { Err(DocumentError::Unavailable) }
}
pub open spec fn owner_counters_result(documents: Option<i64>, bytes: Option<i64>, objects: Option<i64>, result: Result<[u64;3],DocumentError>) -> bool {
    match result {
        Err(e) => e == DocumentError::Corrupt && (documents is None || documents->Some_0 < 0 || bytes is None || bytes->Some_0 < 0 || objects is None || objects->Some_0 < 0),
        Ok(row) => counter_result(documents,Ok(row[0])) && counter_result(bytes,Ok(row[1])) && counter_result(objects,Ok(row[2])),
    }
}

pub open spec fn published_reclaim_result(state: SourceState, active: bool, terminal: bool, result: bool) -> bool {
    result == !(state is Published && (active || !terminal))
}
pub open spec fn required_charge_result(exact: bool, result: Result<(),DocumentError>) -> bool {
    (result == Ok(())) == exact && (result == Err(DocumentError::Corrupt)) == !exact
}
pub open spec fn option_text_result(left: Option<&str>, right: Option<&str>, result: bool) -> bool {
    result == (left is None && right is None || left is Some && right is Some && left->Some_0@ == right->Some_0@)
}
pub open spec fn terminal_evidence_result(ready: bool, obligation: TerminalIdentity<'_>, binding: TerminalIdentity<'_>, request: bool, time: bool, revision: Option<i64>, result: Result<bool,DocumentError>) -> bool {
    let exact = option_text_result(obligation.owner,binding.owner,true)
        && option_text_result(obligation.document,binding.document,true)
        && option_text_result(obligation.activation,binding.activation,true)
        && option_text_result(obligation.inventory,binding.inventory,true);
    let valid = ready && exact && request && time && revision is Some && revision->Some_0 >= 2;
    (result == Ok(true)) == valid && (result == Err(DocumentError::Corrupt)) == !valid
}
pub open spec fn slot_release_result(terminal: bool, published: Option<bool>, result: bool) -> bool {
    result == (terminal || published == Some(false))
}
pub open spec fn binding_policy_result(configured: bool, stored: bool, bound: bool, result: (bool, bool)) -> bool {
    result.0 == (configured || stored) && result.1 == (configured || stored || bound)
}
pub open spec fn permit_charge_result(deleted: bool, result: Result<(), DocumentError>) -> bool {
    (result == Ok(())) == !deleted && (result == Err(DocumentError::NotFound)) == deleted
}
pub open spec fn existing_charge_result(existing: Option<bool>, result: Result<bool, DocumentError>) -> bool {
    (result == Ok(false)) == (existing is None)
        && (result == Ok(true)) == (existing == Some(true))
        && (result == Err(DocumentError::Corrupt)) == (existing == Some(false))
}
pub open spec fn retry_commit_result(retryable: bool, unknown: bool, result: bool) -> bool {
    !result == (!retryable && !unknown)
}
pub open spec fn row_kind_result(version: Option<i64>, kind: Option<&str>, expected: &str, result: Result<(),DocumentError>) -> bool {
    result == if version == Some(1) && kind is Some && kind->Some_0@ == expected@ { Ok(()) } else { Err(DocumentError::Corrupt) }
}
pub open spec fn source_fence_result(generation: u64, reservation: String, result: Result<(u64,String),DocumentError>) -> bool {
    let valid = 1 <= generation <= 9007199254740991 && hex_result(vstd::utf8::encode_utf8(reservation@),64,true);
    (result == Ok((generation,reservation))) == valid && (result == Err(DocumentError::Corrupt)) == !valid
}
pub open spec fn replay_fingerprint_result(recorded: &str, supplied: &str, result: Result<(),DocumentError>) -> bool {
    (result == Ok(())) == (recorded@ == supplied@) && (result == Err(DocumentError::IdempotencyConflict)) == (recorded@ != supplied@)
}
pub open spec fn deletion_replay_result<T>(owner: &str, caller: &str, request: &str, key: &str, stored: u64, expected: u64, receipt: T, result: Result<T, DocumentError>) -> bool {
    let same = owner@ == caller@ && request@ == key@;
    (result == Ok(receipt)) == (same && stored == expected)
        && (result == Err(DocumentError::NotFound)) == !same
        && (result == Err(DocumentError::IdempotencyConflict)) == (same && stored != expected)
}
pub open spec fn creation_response_result(view: DocumentView, caller: &str, recorded: &str, supplied: &str, result: Result<DocumentView,DocumentError>) -> bool {
    let owner = view.owner_subject@ == caller@;
    (result == Ok(view)) == (owner && recorded@ == supplied@)
        && (result == Err(DocumentError::NotFound)) == !owner
        && (result == Err(DocumentError::IdempotencyConflict)) == (owner && recorded@ != supplied@)
}
pub open spec fn retry_delay_result(status: u16, requested: Option<u128>, result: Option<u64>) -> bool {
    match result {
        None => status != 429 || requested is None,
        Some(delay) => status == 429 && requested is Some && delay <= 3600000000000
            && delay as int <= requested->Some_0 as int && (delay == 3600000000000 || delay as int == requested->Some_0 as int),
    }
}
pub open spec fn refresh_action_result(usable: bool, early: bool, flight: bool, ready: bool, result: Result<bool,DocumentError>) -> bool {
    (result == Ok(true)) == (!flight && ready && (!usable || early))
        && (result == Err(DocumentError::Unavailable)) == (!flight && !ready && !usable)
        && (result == Ok(false)) == (flight || usable && (!early || !ready))
}

pub open spec fn recipient_printable(bytes: Seq<u8>, end: int) -> bool {
    !(exists|i:int| 0 <= i < end && (#[trigger] bytes[i] < 32 || bytes[i] > 126))
}
pub open spec fn recipient_text_result(subject: &str, caller: &str, result: bool) -> bool {
    let bytes = vstd::utf8::encode_utf8(subject@);
    result == (1 <= bytes.len() <= 255 && subject@ != caller@
        && bytes[0] != 32 && bytes[bytes.len() - 1] != 32 && recipient_printable(bytes, bytes.len() as int))
}
pub open spec fn digest_bytes_result(value: Seq<u8>, result: bool) -> bool {
    hex_result(value, 64, result)
}
pub open spec fn no_nul(value: Seq<u8>, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> #[trigger] value[i] != 0
}
pub open spec fn markdown_bytes_result(value: Seq<u8>, result: bool) -> bool {
    result == (1 <= value.len() <= 1048576 && no_nul(value, value.len() as int))
}
pub open spec fn control(scalar: char) -> bool {
    let code = scalar as u32;
    code < 32 || 127 <= code < 160
}
pub open spec fn has_control(value: Seq<char>, end: int) -> bool {
    exists|i:int| 0 <= i < end && control(#[trigger] value[i])
}
pub open spec fn has_nonblank(value: Seq<char>, end: int) -> bool {
    exists|i:int| 0 <= i < end && !(#[trigger] value[i]).is_whitespace()
}
pub open spec fn text_controls(value: Seq<char>, rest: Seq<char>, controls: bool) -> bool {
    let consumed = value.len() - rest.len();
    &&& 0 <= consumed <= value.len()
    &&& rest =~= value.skip(consumed)
    &&& controls == has_control(value, consumed)
}
pub open spec fn title_facts(value: Seq<char>, rest: Seq<char>, nonblank: bool, controls: bool) -> bool {
    text_controls(value, rest, controls) && nonblank == has_nonblank(value, value.len() - rest.len())
}
pub open spec fn subject_text_result(value: &str, result: bool) -> bool {
    result == (1 <= vstd::utf8::encode_utf8(value@).len() <= 255 && !has_control(value@, value@.len() as int))
}
pub open spec fn title_text_result(value: &str, result: bool) -> bool {
    result == (vstd::utf8::encode_utf8(value@).len() <= 240 && has_nonblank(value@, value@.len() as int) && !has_control(value@, value@.len() as int))
}
#[verifier::prophetic]
pub open spec fn document_principal_result<F: FnOnce(DocumentCapability) -> bool>(subject: &str, authorized: F, result: Result<(), DocumentError>) -> bool {
    exists|allowed:bool| authorized.ensures((DocumentCapability::UseOwnSandboxes,), allowed)
        && result == if allowed && subject_text_result(subject, true) { Ok(()) } else { Err(DocumentError::NotFound) }
}

pub open spec fn document_refund_result(active: bool, other: bool, slot: bool, result: bool) -> bool {
    result == (slot && !active && !other)
}
pub open spec fn accept_upload_result(errors: [bool;5], result: Result<(),DocumentError>) -> bool {
    result == if errors@.contains(true) { Err(DocumentError::Corrupt) } else { Ok(()) }
}
pub open spec fn remove_share_result(before: Seq<DocumentShare>, after: Seq<DocumentShare>, subject: &str, result: bool) -> bool {
    if result {
        exists|i:int| 0 <= i < before.len() && #[trigger] before[i].subject@ == subject@ && no_share(before, subject, i)
            && after == before.remove(i)
    } else {
        after == before && no_share(before, subject, before.len() as int)
    }
}

pub open spec fn no_object_key(rows: Seq<StoredRevision>, key: &str, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> #[trigger] rows[i].object_key@ != key@
}
pub open spec fn references_key_result(rows: Seq<StoredRevision>, key: &str, result: bool) -> bool {
    result == !no_object_key(rows, key, rows.len() as int)
}
pub open spec fn comment_members(rows: Seq<StoredRevision>, comments: Seq<u64>, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> !no_revision(rows, #[trigger] comments[i], rows.len() as int)
}
pub open spec fn comment_history_result(rows: Seq<StoredRevision>, comments: Seq<u64>, result: bool) -> bool {
    result == comment_members(rows, comments, comments.len() as int)
}

pub open spec fn edit_metadata_result(receipt: &DocumentView, proposed: &DocumentView, result: Result<(), DocumentError>) -> bool {
    let origin = receipt.origin_agent_id is None && proposed.origin_agent_id is None ||
        receipt.origin_agent_id is Some && proposed.origin_agent_id is Some
        && receipt.origin_agent_id->Some_0@ == proposed.origin_agent_id->Some_0@;
    let exact = receipt.id@ == proposed.id@ && receipt.owner_subject@ == proposed.owner_subject@
        && receipt.title@ == proposed.title@ && receipt.revision == proposed.revision
        && receipt.source_revision == proposed.source_revision && receipt.sha256@ == proposed.sha256@
        && receipt.size_bytes == proposed.size_bytes && receipt.created_at@ == proposed.created_at@
        && receipt.updated_at@ == proposed.updated_at@ && origin && receipt.access == proposed.access;
    (result == Ok(())) == exact && (result == Err(DocumentError::Corrupt)) == !exact
}
pub open spec fn operation_evidence_result(creation: (&str, &str), edit: Option<(&str, Option<(&str, u64)>)>, revision: u64, result: bool) -> bool {
    result == (edit is None && creation.0@ == creation.1@ || edit is Some && edit->Some_0.1 is Some
        && edit->Some_0.1->Some_0.0@ == edit->Some_0.0@ && edit->Some_0.1->Some_0.1 == revision)
}
pub open spec fn legacy_marker_result(matches: bool, fenced: bool, result: bool) -> bool {
    result == (!fenced && matches)
}
pub open spec fn reconciled_result(evidence: Result<(), DocumentError>, result: Result<bool, DocumentError>) -> bool {
    result == match evidence { Ok(()) => Ok(false), Err(error) => Err(error) }
}

pub open spec fn same_authority_result(current: &Authority, selected: &Authority, result: bool) -> bool {
    let leases = match (&current.lease, &selected.lease) {
        (Some(l), Some(r)) => l.holder@ == r.holder@ && l.until == r.until,
        (None, None) => true,
        _ => false,
    };
    result == (current.state == selected.state && current.generation == selected.generation
        && current.fence == selected.fence && current.reservation@ == selected.reservation@
        && current.updated_at == selected.updated_at && current.delete_generation == selected.delete_generation
        && current.source.owner_hash@ == selected.source.owner_hash@ && current.source.document_id@ == selected.source.document_id@
        && current.source.sha256@ == selected.source.sha256@ && current.source.bytes == selected.source.bytes && leases)
}
pub open spec fn legacy_candidate_result(marker: Option<bool>, mature: bool, result: Result<bool, DocumentError>) -> bool {
    (result == Err(DocumentError::Corrupt)) == (marker == Some(false))
        && (result == Ok(true)) == (mature && marker != Some(false))
        && (result == Ok(false)) == (!mature && marker != Some(false))
}

pub open spec fn scan_fields_result(lane: ScanLane, result: (&str,&str,&str)) -> bool {
    &&& (lane is Discovery) == (result.0@ == "reclamation_scan_after"@)
    &&& (lane is Discovery) == (result.1@ == "reclamation_scan_serial"@)
    &&& (lane is Discovery) == (result.2@ == "object:"@)
    &&& (lane is Effect) == (result.0@ == "reclamation_effect_after"@)
    &&& (lane is Effect) == (result.1@ == "reclamation_effect_serial"@)
    &&& (lane is Effect) == (result.2@ == "source_commit:"@)
}
pub open spec fn scan_label_result(lane: ScanLane, result: &str) -> bool {
    (lane is Discovery) == (result@ == "discovery"@) && (lane is Effect) == (result@ == "effect"@)
}

pub open spec fn retained_grants(before: Seq<DocumentShare>, after: Seq<DocumentShare>, subject: &str) -> bool {
    after.filter(|s: DocumentShare| s.subject@ != subject@) == before.filter(|s: DocumentShare| s.subject@ != subject@)
}
pub open spec fn revoke_grants_result(before: Seq<DocumentShare>, after: Seq<DocumentShare>, subject: &str, result: Result<(),DocumentError>) -> bool {
    after == before.filter(|s: DocumentShare| s.subject@ != subject@)
        && result == if after.len() < before.len() { Ok(()) } else { Err(DocumentError::NotFound) }
}

pub mod grant_proofs {
use super::*;
pub broadcast proof fn unchanged_filter(before: Seq<DocumentShare>, after: Seq<DocumentShare>, subject: &str, removed: bool)
    requires #[trigger] remove_share_result(before, after, subject, removed)
    ensures retained_grants(before, after, subject),
        !removed ==> after == before.filter(|s: DocumentShare| s.subject@ != subject@),
{
    reveal_with_fuel(Seq::filter, 2);
    let keep = |s: DocumentShare| s.subject@ != subject@;
    if removed {
        let i = choose|i:int| 0 <= i < before.len() && #[trigger] before[i].subject@ == subject@ && no_share(before, subject, i)
            && after == before.remove(i);
        let head = before.take(i);
        let rest = before.skip(i+1);
        let item = seq![before[i]];
        assert(before =~= (head + item) + rest);
        assert(after =~= head + rest);
        Seq::filter_distributes_over_add(head, item, keep);
        Seq::filter_distributes_over_add(head + item, rest, keep);
        Seq::filter_distributes_over_add(head, rest, keep);
        assert(item.last() == before[i]);
        assert(item.drop_last() =~= Seq::empty());
        assert(!keep(item.last()));
        assert(item.filter(keep) =~= Seq::empty());
        assert((head + item).filter(keep) =~= head.filter(keep));
    } else {
        assert(before == after);
        assert(before.filter(keep) =~= before) by {
            assert(forall|j:int| 0 <= j < before.len() ==> keep(#[trigger] before[j]));
            all_retained(before, subject);
        }
    }
}
pub proof fn all_retained(rows: Seq<DocumentShare>, subject: &str)
    requires no_share(rows, subject, rows.len() as int)
    ensures rows.filter(|s:DocumentShare| s.subject@ != subject@) == rows
    decreases rows.len()
{
    reveal(Seq::filter);
    if rows.len() > 0 {
        let prefix = rows.drop_last();
        assert(no_share(prefix,subject,prefix.len() as int));
        all_retained(prefix,subject);
        assert(prefix.push(rows.last()) =~= rows);
    }
}
}

pub open spec fn replay_outcome_result(outcome: DocumentMutation, current: Result<DocumentAccess,DocumentError>, result: Result<DocumentMutation,DocumentError>) -> bool {
    result == match current {
        Err(error) => Err(error),
        Ok(right) => Ok(DocumentMutation { document: DocumentView { access: right, ..outcome.document }, ..outcome }),
    }
}

pub open spec fn current_access_result(owner: &str, caller: &str, shares: Seq<DocumentShare>, links: Seq<StoredLink>, token: Option<&str>, result: Result<DocumentAccess,DocumentError>) -> bool {
    if owner@ == caller@ { result == Ok(DocumentAccess::Owner) }
    else {
        exists|direct:Option<DocumentPermission>, linked:Option<DocumentPermission>| direct_result(shares, caller, direct)
            && (token is None && linked is None || token is Some && linked_result(links, token->Some_0, linked))
            && access_result(false, direct, linked, result)
    }
}
pub open spec fn listing_view_result(metadata: DocumentView, shares: Seq<DocumentShare>, subject: &str, result: Result<DocumentView,DocumentError>) -> bool {
    let valid = id_bytes_result(vstd::utf8::encode_utf8(metadata.id@), b"doc_"@, true)
        && 1 <= vstd::utf8::encode_utf8(metadata.owner_subject@).len() <= 255 && !has_control(metadata.owner_subject@, metadata.owner_subject@.len() as int) && vstd::utf8::encode_utf8(metadata.title@).len() <= 240 && has_nonblank(metadata.title@,metadata.title@.len() as int) && !has_control(metadata.title@, metadata.title@.len() as int);
    listing_result(metadata, shares, subject, valid, result)
}
pub open spec fn runtime_authority_result(unchanged: bool, owner: &str, agent: &str, attribution: Option<(&str, Option<&str>)>, result: Result<(),DocumentError>) -> bool {
    let match_record = attribution is None || (attribution->Some_0.0@ == owner@ && attribution->Some_0.1 is Some && attribution->Some_0.1->Some_0@ == agent@);
    result == if unchanged && match_record { Ok(()) } else { Err(DocumentError::NotFound) }
}
pub open spec fn grant_admission_result(caller: &str, subject: &str, erasing: bool, registered: bool, result: Result<(),DocumentError>) -> bool {
    let canonical = recipient_text_result(subject, caller, true);
    (result == Ok(())) == (canonical && registered && !erasing)
        && (result == Err(DocumentError::InvalidShareRecipient)) == !canonical
        && (result == Err(DocumentError::ShareRecipientUnavailable)) == (canonical && (!registered || erasing))
}
pub open spec fn recipient_selection_result<T>(hit: Option<T>, erasing: bool, result: Option<Option<T>>) -> bool {
    (result is None) == (hit is None)
        && (result == Some(None)) == (hit is Some && erasing)
        && (hit is Some ==> (result == Some(hit)) == !erasing)
}
pub open spec fn valid_grant_prefix(shares: Seq<DocumentShare>, owner: &str, end:int) -> bool {
    forall|i:int| 0 <= i < end ==> {
        let subject = (#[trigger] shares[i]).subject@;
        1 <= vstd::utf8::encode_utf8(subject).len() <= 255 && !has_control(subject, subject.len() as int) && subject != owner@ && (forall|j:int| 0 <= j < i ==> #[trigger] shares[j].subject@ != subject)
    }
}
pub open spec fn grant_set_result(shares: Seq<DocumentShare>, owner: &str, result: bool) -> bool {
    result == valid_grant_prefix(shares, owner, shares.len() as int)
}
pub open spec fn raw_page_result(ids: Seq<&str>, limit: usize, result: Result<Option<&str>,DocumentError>) -> bool {
    match result {
        Err(e) => e == DocumentError::Corrupt && (limit == 0 || ids.len() > limit as int + 1),
        Ok(None) => 0 < limit && ids.len() <= limit,
        Ok(Some(cursor)) => 0 < limit && ids.len() == limit as int + 1 && cursor@ == ids[limit as int - 1]@,
    }
}

pub open spec fn new_grant_result(shares: Seq<DocumentShare>, at: usize, result: bool) -> bool {
    result == (forall|j:int| 0 <= j < at ==> #[trigger] shares[j].subject@ != shares[at as int].subject@)
}

pub open spec fn checked_source_result(source: DocumentSourceReservation, result: Result<(), DocumentError>) -> bool {
    let valid = hex_result(vstd::utf8::encode_utf8(source.owner_hash@), 64, true)
        && id_bytes_result(vstd::utf8::encode_utf8(source.document_id@), b"doc_"@, true)
        && hex_result(vstd::utf8::encode_utf8(source.sha256@), 64, true)
        && 1 <= source.bytes <= 1048576;
    result == if valid { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn write_budget_result(enabled: bool, revocation: bool, receipts: usize, result: Result<bool, DocumentError>) -> bool {
    let reserved = enabled && revocation;
    &&& (result == Ok(false)) == reserved
    &&& (result == Err(DocumentError::Capacity)) == (!reserved && receipts > 1024)
    &&& (result == Ok(true)) == (!reserved && receipts <= 1024)
}

pub open spec fn checked_comment_result(value: &str, result: bool) -> bool {
    result == (vstd::utf8::encode_utf8(value@).len() <= 8192 && has_nonblank(value@,value@.len() as int) && !value@.contains('\0'))
}

pub open spec fn comment_facts(value: Seq<char>, rest: Seq<char>, nonblank: bool, nul: bool) -> bool {
    let consumed = value.len() - rest.len();
    &&& 0 <= consumed <= value.len()
    &&& rest =~= value.skip(consumed)
    &&& nonblank == has_nonblank(value, consumed)
    &&& nul == (exists|i:int| 0 <= i < consumed && #[trigger] value[i] == '\0')
}

pub open spec fn checked_query_result(limit: Option<u16>, cursor: Option<&str>, text: Option<&str>, scope: Option<&str>, result: Result<(), DocumentError>) -> bool {
    let cursor_ok = cursor is None || id_bytes_result(vstd::utf8::encode_utf8(cursor->Some_0@), b"doc_"@, true);
    let text_ok = text is None || (vstd::utf8::encode_utf8(text->Some_0@).len() <= 160 && !has_control(text->Some_0@,text->Some_0@.len() as int));
    let scope_ok = scope is None || scope->Some_0@ == "all"@ || scope->Some_0@ == "owned"@ || scope->Some_0@ == "shared"@;
    result == if 1 <= limit.unwrap_or(25) <= 50 && cursor_ok && text_ok && scope_ok { Ok(()) } else { Err(DocumentError::Invalid) }
}

pub open spec fn checked_activation_result(version: Option<i64>, kind: Option<&str>, phase: Option<&str>, inventory: Option<&str>, activation: Option<&str>, baseline: Option<i64>, next: Option<i64>, result: bool) -> bool {
    result == (version == Some(1) && kind is Some && kind->Some_0@ == "activation"@
        && phase is Some && phase->Some_0@ == "ready"@
        && inventory is Some && hex_result(vstd::utf8::encode_utf8(inventory->Some_0@), 64, true)
        && activation is Some && activation_id_result(vstd::utf8::encode_utf8(activation->Some_0@), true)
        && baseline is Some && 0 <= baseline->Some_0 && baseline == next)
}

pub open spec fn checked_usage_result(version: Option<i64>, kind: Option<&str>, documents: Option<i64>, bytes: Option<i64>, objects: Option<i64>, result: Result<[u64; 3], DocumentError>) -> bool {
    let valid = version == Some(1) && kind is Some && kind->Some_0@ == "owner"@
        && documents is Some && documents->Some_0 >= 0 && bytes is Some && bytes->Some_0 >= 0 && objects is Some && objects->Some_0 >= 0;
    match result {
        Ok(row) => valid && row[0] == documents->Some_0 && row[1] == bytes->Some_0 && row[2] == objects->Some_0,
        Err(error) => !valid && error == DocumentError::Corrupt,
    }
}

pub open spec fn fuzzy_recipient_result(caller: &str, subject: &str, erasing: bool, result: bool) -> bool {
    result == (recipient_text_result(subject, caller, true) && !erasing)
}

pub open spec fn grant_view_result(grant: DocumentShare, display_name: Option<String>, result: DocumentShareView) -> bool {
    result.subject == grant.subject && result.permission == grant.permission && result.display_name == display_name
}

pub open spec fn bucket_cursor_result(keys: Seq<String>, result: Option<&str>) -> bool {
    (result is None) == (keys.len() <= 256) && (result is Some ==> result->Some_0@ == keys[255]@)
}

pub open spec fn bucket_key_result(key: Seq<u8>, prefix: Seq<u8>, result: Result<bool, DocumentError>) -> bool {
    let inside = is_prefix(key, prefix);
    let valid = document_path_result(key, false, true);
    &&& (result == Ok(false)) == !inside
    &&& (result == Err(DocumentError::Corrupt)) == (inside && !valid)
    &&& (result == Ok(true)) == (inside && valid)
}

pub open spec fn no_grant(shares: Seq<DocumentShare>, subject: Seq<char>, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> #[trigger] shares[i].subject@ != subject
}
pub open spec fn store_grant_result(before: Seq<DocumentShare>, after: Seq<DocumentShare>, subject: String, permission: DocumentPermission, result: Result<(),DocumentError>) -> bool {
    let existing = !no_grant(before, subject@, before.len() as int);
    let new_share = DocumentShare { subject, permission };
    if existing {
        result == Ok(()) && exists|i:int| 0 <= i < before.len() && #[trigger] before[i].subject@ == subject@ && no_grant(before,subject@,i)
            && after == before.update(i, DocumentShare { permission, ..before[i] })
    } else if before.len() < 128 {
        result == Ok(()) && after == before.push(new_share)
    } else {
        result == Err(DocumentError::Capacity) && after == before
    }
}

pub open spec fn unique_ids_result(ids: Seq<&str>, result: bool) -> bool {
    result == distinct_ids(ids, ids.len() as int)
}
pub open spec fn no_id(ids: Seq<&str>, id: &str, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> #[trigger] ids[i]@ != id@
}
pub open spec fn distinct_ids(ids: Seq<&str>, end: int) -> bool {
    forall|i:int| 0 <= i < end ==> no_id(ids, #[trigger] ids[i], i)
}

pub open spec fn latest_source_result(live: &DocumentView, last: &DocumentRevision, result: bool) -> bool {
    result == (live.source_revision == last.revision && live.title@ == last.title@ && live.sha256@ == last.sha256@ && live.size_bytes == last.size_bytes)
}

pub open spec fn stored_origin_result(runtime: Option<&str>, origin: Option<&str>, result: bool) -> bool {
    result == (runtime is None || (origin is Some && runtime->Some_0@ == origin->Some_0@ && id_bytes_result(vstd::utf8::encode_utf8(runtime->Some_0@), b"agt_"@, true)))
}

pub open spec fn stored_entry_result(entry: &StoredRevision, previous: u64, current: u64, expected_key: &str, result: bool) -> bool {
    let meta = entry.metadata;
    result == (previous < meta.revision <= current && hex_result(vstd::utf8::encode_utf8(meta.sha256@), 64, true)
        && 1 <= meta.size_bytes <= 1048576 && vstd::utf8::encode_utf8(meta.title@).len() <= 240 && has_nonblank(meta.title@,meta.title@.len() as int) && !has_control(meta.title@,meta.title@.len() as int)
        && 1 <= vstd::utf8::encode_utf8(meta.author_subject@).len() <= 255 && !has_control(meta.author_subject@,meta.author_subject@.len() as int) && entry.object_key@ == expected_key@)
}

pub open spec fn claim_veto_result(authority: &Authority, active: bool, terminal: bool, referenced: bool, now: i64, result: bool) -> bool {
    result == (published_reclaim_result(authority.state, active, terminal, true)
        && claim_eligible_result(authority.state, referenced, authority.updated_at, now, true))
}

pub open spec fn state_from_tag_result(tag: &str, result: Result<SourceState, DocumentError>) -> bool {
    &&& (result == Ok(SourceState::Reserved)) == (tag@ == "reserved"@)
    &&& (result == Ok(SourceState::Published)) == (tag@ == "published"@)
    &&& (result == Ok(SourceState::DeletePending)) == (tag@ == "delete_pending"@)
    &&& (result == Ok(SourceState::Settled)) == (tag@ == "settled"@)
    &&& (result == Err(DocumentError::Corrupt)) == (tag@ != "reserved"@ && tag@ != "published"@ && tag@ != "delete_pending"@ && tag@ != "settled"@)
}

pub open spec fn state_tag_result(state: SourceState, result: &str) -> bool {
    &&& state is Reserved ==> result@ == "reserved"@
    &&& state is Published ==> result@ == "published"@
    &&& state is DeletePending ==> result@ == "delete_pending"@
    &&& state is Settled ==> result@ == "settled"@
}

pub open spec fn initial_authority_result(source: DocumentSourceReservation, published: bool, reservation: String, now: i64, result: Authority) -> bool {
    &&& result.source == source
    &&& (result.state is Published) == published
    &&& (result.state is Reserved) == !published
    &&& result.generation == 1 && result.fence == 1
    &&& result.reservation == reservation && result.updated_at == now
    &&& result.delete_generation is None && result.lease is None
}

pub open spec fn current_candidate_result(authority: &Authority, source: &DocumentSourceReservation, now: i64, result: Result<bool, DocumentError>) -> bool {
    let actual = authority.source;
    let same = actual.owner_hash@ == source.owner_hash@ && actual.document_id@ == source.document_id@ && actual.sha256@ == source.sha256@ && actual.bytes == source.bytes;
    result == if !same { Err(DocumentError::Corrupt) }
        else { Ok((authority.state is Published || authority.state is Reserved) && authority.updated_at as int <= cutoff_at(now)) }
}

pub open spec fn after_cursor_result(key: Seq<u8>, cursor: Seq<u8>, result: bool) -> bool {
    let longer = key.len() > cursor.len() && is_prefix(key, cursor);
    let greater = exists|i:int| 0 <= i < key.len() && i < cursor.len() && is_prefix_to(key, cursor, i) && #[trigger] key[i] > cursor[i];
    result == (longer || greater)
}

pub open spec fn error_text_result(error: DocumentError, result: &str) -> bool {
    &&& error is AccountDeletionInProgress ==> result@ == "account deletion is in progress"@
    &&& error is ShareRecipientUnavailable ==> result@ == "share recipient is unavailable"@
    &&& error is InvalidShareRecipient ==> result@ == "Choose a CMA user with a valid recipient identifier"@
    &&& error is RecipientDirectoryUnavailable ==> result@ == "Recipient lookup is temporarily unavailable. Try again."@
    &&& error is Invalid ==> result@ == "Document request is invalid"@
    &&& error is SourceTooLarge ==> result@ == "Document request is invalid"@
    &&& error is NotFound ==> result@ == "Document is unavailable to this caller"@
    &&& error is Conflict ==> result@ == "Document revision changed"@
    &&& error is IdempotencyConflict ==> result@ == "Idempotency key identifies another request"@
    &&& error is Capacity ==> result@ == "Document capacity reached"@
    &&& error is QuotaExceeded ==> result@ == "Document capacity reached"@
    &&& error is Unavailable ==> result@ == "Document storage is unavailable"@
    &&& error is Corrupt ==> result@ == "Document integrity verification failed"@
}

pub open spec fn inventory_rows_result(objects: usize, documents: usize, owners: usize, result: usize) -> bool {
    result as int == objects as int + documents as int + owners as int
}

pub open spec fn accounting_evidence_result<T>(key: String, input: Result<Option<T>,DocumentError>, result: (String,Option<T>,Option<DocumentError>)) -> bool {
    result.0 == key && match input {
        Ok(value) => result.1 == value && result.2 is None,
        Err(error) => result.1 is None && result.2 == Some(error),
    }
}

pub open spec fn directory_port_result<T>(port: Option<T>, result: Result<T, DocumentError>) -> bool {
    (port is None ==> result == Err(DocumentError::RecipientDirectoryUnavailable))
        && (port is Some ==> result == Ok(port->Some_0))
}
}
