verus! {
    use crate::enforcement::{lowercase_hex, matches_at, same_bytes};

    pub open spec fn retirement_summary_rule(
        summary: Summary<'_>, entry_limit: u64, byte_limit: u64, allowed: bool,
    ) -> bool {
        let grouped = summary.journal_files as int + summary.authority_files as int;
        let recorded = summary.archived_records as int;
        allowed <==> same_bytes(summary.format@, b"runtime-ledger-retirement-archive-v1"@)
            && same_bytes(summary.admission@, b"retirement_held"@)
            && same_bytes(summary.writer_exclusion@, b"unproved"@)
            && (!summary.source_mutated && !summary.source_deactivated && !summary.apply_authority)
            && lowercase_hex(summary.plan_sha256@, 64) && lowercase_hex(summary.database_sha256@, 64)
            && summary.candidate_groups <= recorded && recorded == grouped <= entry_limit
            && summary.archived_bytes <= byte_limit
    }

    pub open spec fn retirement_ready_headers_rule(
        observed: Seq<u8>, expected: Seq<u8>, format: Seq<u8>, allowed: bool,
    ) -> bool {
        allowed <==> same_bytes(observed, expected)
            && same_bytes(format, b"runtime-ledger-retirement-archive-ready-v1"@)
    }

    pub open spec fn retirement_private_directory_rule(mode: u32, owner: u32, effective: u32, allowed: bool) -> bool {
        allowed <==> effective == owner && mode & 0o077 == 0
    }

    pub open spec fn retirement_receipt_total_rule(
        records: u64, bytes: u64, complete: bool, new_records: u64, new_bytes: u64,
        total: Option<(u64, u64)>,
    ) -> bool {
        let all_records = records as int + new_records;
        let all_bytes = bytes as int + new_bytes;
        &&& (total is Some <==> !complete && all_records <= u64::MAX && all_bytes <= u64::MAX)
        &&& (total is Some ==> total.unwrap().0 as int == all_records
            && total.unwrap().1 as int == all_bytes)
    }

    pub open spec fn retirement_source_kind_rule(source: SourceKind, kind: u8) -> bool {
        &&& (kind == 1 <==> source is Journal)
        &&& (kind == 2 <==> source is Authority)
        &&& (kind == 0 <==> !(source is Journal || source is Authority))
    }

    pub open spec fn retirement_source_rule(source: SourceKind, temporary: bool, kind: Option<u8>) -> bool {
        &&& (kind == Some(1u8) <==> !temporary && source is Journal)
        &&& (kind == Some(2u8) <==> !temporary && source is Authority)
        &&& (kind is None <==> temporary || !(source is Journal || source is Authority))
    }

    pub open spec fn stage_generation_rule(default_generation: u64, scope: u64, generation: u64) -> bool {
        &&& (scope != 0 ==> generation == scope)
        &&& (scope == 0 ==> generation == default_generation)
    }

    pub open spec fn stage_database_pair_rule(
        original: [(u64, u64); 2], current: [(u64, u64); 2], unchanged: bool,
    ) -> bool {
        unchanged <==> original@[0] == current@[0] && original@[1] == current@[1]
    }

    pub open spec fn stage_remaining_bytes_rule(limit: u64, length: u64, remaining: Option<u64>) -> bool {
        &&& (remaining is Some <==> length <= limit)
        &&& (remaining is Some ==> length as int + remaining.unwrap() as int == limit)
    }

    pub open spec fn artifact_directory_rule(
        layout: ArtifactDirectory, count: usize, names: [Option<&[u8]>; 3], allowed: bool,
    ) -> bool {
        let expected = match layout {
            ArtifactDirectory::Envelope => seq![b"database"@, b"observation.json"@, b"ready.json"@],
            ArtifactDirectory::Database => seq![b"emergency.reserve"@, b"ledger.sqlite3"@, b"writer.lock"@],
        };
        allowed <==> count == 3
            && names@[0] is Some && same_bytes(names@[0].unwrap()@, expected[0])
            && names@[1] is Some && same_bytes(names@[1].unwrap()@, expected[1])
            && names@[2] is Some && same_bytes(names@[2].unwrap()@, expected[2])
    }

    pub open spec fn retirement_close_result_rule<T, E>(operation: Result<T, E>, close: Result<(), E>, ready: Result<T, E>) -> bool {
        ready == match (operation, close) {
            (Err(primary), _) => Err(primary),
            (Ok(_), Err(closing)) => Err(closing),
            (Ok(value), Ok(())) => Ok(value),
        }
    }

    pub open spec fn retirement_identity_fields_rule(plan: Seq<u8>, observation: Seq<u8>, parts: [&[u8]; 3]) -> bool {
        &&& parts@[0]@ == b"chrono.runtime.ledger.retirement.archive.v1\0"@
        &&& parts@[1]@ == plan
        &&& parts@[2]@ == observation
    }
    pub open spec fn artifact_file_identity_rule(
        original: ArtifactFileIdentity, current: ArtifactFileIdentity, unchanged: bool,
    ) -> bool {
        unchanged <==> original == current
    }

    pub open spec fn artifact_path_overlap_rule(left: Seq<&[u8]>, right: Seq<&[u8]>, overlap: bool) -> bool {
        overlap <==> forall|i: int| 0 <= i < left.len() && i < right.len()
            ==> same_bytes(#[trigger] left[i]@, right[i]@)
    }

    pub open spec fn staged_process_record_rule(subject: MutationSubject<'_>, operation: Seq<u8>, selected: bool) -> bool {
        let legacy = b":close:v1"@;
        let legacy_close = matches_at(operation, legacy, operation.len() - legacy.len());
        selected <==> subject is OpenAgent || (subject is CloseAgent && !legacy_close)
    }

    pub open spec fn artifact_canonical_id_rule(raw: Seq<u8>, canonical: Option<&[u8]>, allowed: bool) -> bool {
        allowed <==> canonical is Some && same_bytes(raw, canonical.unwrap()@)
    }

    pub open spec fn artifact_sealed_file_rule(mode: u32, links: u64, allowed: bool) -> bool {
        allowed <==> links == 1 && mode & 0o777 == 0o400
    }

    pub open spec fn artifact_file_length_rule(
        file: ArtifactSizedFile, actual: u64, reserve_bytes: u64, allowed: bool,
    ) -> bool {
        &&& (file is WriterLock ==> (allowed <==> actual == 0))
        &&& (file is EmergencyReserve ==> (allowed <==> actual == reserve_bytes))
    }

    pub open spec fn manifest_capacity_rule(error: ManifestWriteError, maximum: u64, minimum: Option<u128>) -> bool {
        &&& (minimum is Some <==> error is FileTooLarge)
        &&& (minimum is Some ==> minimum.unwrap() as int == maximum as int + 1)
    }

    pub open spec fn stage_after_fill_rule<T, E>(filled: Result<(T, T, u64), E>, next: StageFill<(T, T, u64), E>) -> bool {
        match filled {
            Ok(value) => next == StageFill::Finish(value),
            Err(error) => next == StageFill::Abort(error),
        }
    }

    pub open spec fn stage_process_total_rule(count: u64, verified: bool, total: Option<u64>) -> bool {
        let expected = count as int + if verified { 1int } else { 0int };
        &&& (total is Some <==> expected <= u64::MAX)
        &&& (total is Some ==> total.unwrap() as int == expected)
    }

    pub open spec fn artifact_created_rule(status: i32, created: bool) -> bool {
        created <==> status == 0
    }
}
