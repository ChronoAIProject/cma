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

}
