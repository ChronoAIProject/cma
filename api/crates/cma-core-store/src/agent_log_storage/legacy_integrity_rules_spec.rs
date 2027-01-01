verus! {

pub open spec fn legacy_integrity_byte_count(input: u64, output: Option<usize>) -> bool {
    if input as int <= usize::MAX as int {
        output matches Some(bytes) && bytes as int == input as int
    } else {
        output.is_none()
    }
}

pub open spec fn legacy_integrity_after_head(agent_id: &str, head: Option<i64>, plan: AfterHead) -> bool {
    plan.identity.0@ == "agent_id"@ && plan.identity.1@ == agent_id@
        && (match head {
            Some(value) => plan.sequence matches Some((field, comparison, cutoff))
                && field@ == "seq"@ && comparison@ == "$gt"@ && cutoff == value,
            None => plan.sequence.is_none(),
        })
}

pub open spec fn legacy_integrity_quarantine(
    observation: LegacyQuarantine, plan: QuarantineWrite,
) -> bool {
    plan.identity.0@ == "_id"@ && plan.identity.1@ == observation.agent_id@
        && plan.creation_key.0@ == "record.creation_key"@
        && plan.creation_key.1@ == observation.creation_key@
        && plan.creation_fingerprint.0@ == "record.creation_fingerprint"@
        && plan.creation_fingerprint.1@ == observation.creation_fingerprint@
        && plan.created_at.0@ == "record.created_at"@ && plan.created_at.1@ == observation.created_at@
        && plan.workspace.0@ == "record.workspace_id"@ && plan.workspace.1@ == observation.workspace_id@
        && plan.minimum_head.0@ == "last_seq"@ && plan.minimum_head.1@ == "$gte"@
        && plan.minimum_head.2 == observation.observed_head
        && plan.update@ == "$set"@ && plan.quarantine@ == "agent_log_integrity_quarantine_v1"@
        && plan.format.0@ == "format"@ && plan.format.1 == 1
        && plan.reason.0@ == "reason"@ && plan.reason.1@ == "integrity_validation_failed"@
        && plan.observed.0@ == "observed_head"@ && plan.observed.1 == observation.observed_head
}

pub open spec fn legacy_integrity_hash(stored: StoredHash<'_>, result: Result<&[u8], HashRefusal>) -> bool {
    match result {
        Ok(hash) => stored matches StoredHash::Binary { generic, bytes }
            && generic && bytes@.len() == 32 && hash@ == bytes@,
        Err(HashRefusal::Missing) => stored is Missing,
        Err(HashRefusal::NotBinary) => stored is Other,
        Err(HashRefusal::Shape) => stored matches StoredHash::Binary { generic, bytes }
            && !(generic && bytes@.len() == 32),
    }
}

}
