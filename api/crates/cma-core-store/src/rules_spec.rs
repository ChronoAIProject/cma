use vstd::arithmetic::power::pow;
use vstd::prelude::proof;

verus! {
    pub open spec fn finalization_presence_rule(
        has_receipt: bool, has_history_seal: bool, result: Result<bool, ()>,
    ) -> bool {
        &&& (result == Err(()) <==> has_history_seal && !has_receipt)
        &&& (result == Ok(true) <==> has_receipt)
        &&& (result == Ok(false) <==> !has_receipt && !has_history_seal)
    }

    pub open spec fn finalization_identity_rule(
        schema: u16, expected: FinalizationIdentity<'_>, sealed: FinalizationIdentity<'_>,
        result: Result<(), ()>,
    ) -> bool {
        result == checked(schema == 1 && (expected.allocation@, expected.sandbox@, expected.created_at@)
            == (sealed.allocation@, sealed.sandbox@, sealed.created_at@))
    }

    pub open spec fn retained_text_rule(
        stored: Option<&str>, computed: &str, result: Result<(), ()>,
    ) -> bool {
        result == checked(match stored {
            Some(value) => value@ == computed@,
            None => false,
        })
    }

    pub open spec fn finalization_retired_rule(facts: RetiredFinalization<'_>, result: Result<(), ()>) -> bool {
        let retired = exists |status: &str| facts.status == Some(status) && status@ == "retired"@;
        let no_work = exists |step: &str| facts.work_step == Some(step) && step@ == "none"@;
        let same_retirement = exists |at: &str| facts.retired_at == Some(at)
            && at@ == facts.receipt_at@ && at@ == facts.sealed_at@;
        let no_live_state = (facts.purge_pending, facts.has_runtime, facts.has_home,
            facts.has_work_lease, facts.has_credential, facts.has_pending_credential, facts.has_revoke_debt)
            == (false, false, false, false, false, false, false);
        let authority = lower_hex_rule(facts.provider_finality@, true)
            && lower_hex_rule(facts.retirement_state@, true) && lower_hex_rule(facts.storage_audit@, true);
        result == checked(retired && same_retirement && no_live_state && no_work && authority)
    }

    pub open spec fn checked(accepted: bool) -> Result<(), ()> {
        if accepted { Ok(()) } else { Err(()) }
    }

    pub open spec fn page_limit_rule(limit: u32, valid: bool) -> bool {
        valid == (1 <= limit <= 256)
    }

    pub open spec fn transaction_page_limit_rule(limit: u32, result: Result<(), ()>) -> bool {
        result == checked(1 <= limit <= 256)
    }

    pub open spec fn page_addition_rule(
        bytes: usize, size: usize, rows: usize, limit: u32, result: Result<usize, PageRefusal>,
    ) -> bool {
        let total = bytes as int + size as int;
        &&& (result == Err(PageRefusal::Bytes) <==> total > 4_194_304)
        &&& (result == Err(PageRefusal::Rows) <==> total <= 4_194_304 && rows >= limit)
        &&& ((exists |sum: usize| result == Ok(sum) && sum as int == total)
            <==> total <= 4_194_304 && rows < limit)
    }

    pub open spec fn consecutive_rule(before: i64, after: i64, valid: bool) -> bool {
        valid == (after as int == before as int + 1)
    }

    pub open spec fn exact_total_rule(previous: i64, added: i64, total: i64, valid: bool) -> bool {
        valid == (total as int == previous as int + added as int)
    }

    pub open spec fn range_count_rule(first: i64, last: i64, count: i64, valid: bool) -> bool {
        let span = last as int - first as int;
        valid <==> i64::MIN as int <= span && count as int == 1 + span
    }

    pub open spec fn lower_hex_digit(byte: u8) -> bool {
        (48 <= byte && byte <= 57) || (97 <= byte && byte <= 102)
    }

    pub open spec fn lower_hex_rule(bytes: Seq<u8>, valid: bool) -> bool {
        valid == (bytes.len() == 64 && forall |i: int| 0 <= i < bytes.len() ==> lower_hex_digit(bytes[i]))
    }

    pub open spec fn archive_control_at(bytes: Seq<u8>, i: int) -> bool {
        let ascii_control = bytes[i] < 32 || bytes[i] == 127;
        let c1_control = i + 1 < bytes.len() && bytes[i] == 194 && 128 <= bytes[i + 1] <= 159;
        ascii_control || c1_control
    }

    pub open spec fn archive_identity_rule(bytes: Seq<u8>, valid: bool) -> bool {
        valid <==> 1 <= bytes.len() <= 512 && !(exists |i: int|
            0 <= i < bytes.len() && #[trigger] archive_control_at(bytes, i))
    }

    pub open spec fn archive_request_rule(facts: ArchiveRequestFacts<'_>, result: Result<(), ()>) -> bool {
        let bound_request = facts.format == 1 && facts.operation@ == facts.canonical_operation@ && !facts.nil_operation
            && facts.expected_revision > 0 && facts.epoch > 0;
        let identities = archive_identity_rule(facts.sandbox@, true) && archive_identity_rule(facts.home@, true);
        let authority = lower_hex_rule(facts.source@, true) && lower_hex_rule(facts.intent@, true)
            && lower_hex_rule(facts.cohort@, true) && lower_hex_rule(facts.exclusion@, true);
        let root_scope = 3 <= facts.roots <= 16 && facts.absolute_exclusion;
        result == checked(bound_request && identities && authority && root_scope)
    }

    pub open spec fn archive_request_roots_rule(
        roles: ArchiveRoots, parent_components: Seq<bool>, result: Result<(), ()>,
    ) -> bool {
        let has_parent_path = exists |i: int| 0 <= i < parent_components.len() && #[trigger] parent_components[i];
        result == checked((roles.home, roles.state, roles.transfer, has_parent_path)
            == (true, true, true, false))
    }

    pub open spec fn archive_root_registration(
        before: ArchiveRoots, role: &str, absolute: bool, inode: u64, after: Option<ArchiveRoots>,
    ) -> bool {
        let known = role@ == "home"@ || role@ == "state"@ || role@ == "transfer"@ || role@ == "attachments"@;
        let duplicate = role@ == "home"@ && before.home || role@ == "state"@ && before.state
            || role@ == "transfer"@ && before.transfer || role@ == "attachments"@ && before.attachments;
        &&& (after.is_some() == (known && !duplicate && absolute && inode > 0))
        &&& match after {
            Some(registered) => {
                &&& registered.home == (before.home || role@ == "home"@)
                &&& registered.state == (before.state || role@ == "state"@)
                &&& registered.transfer == (before.transfer || role@ == "transfer"@)
                &&& registered.attachments == (before.attachments || role@ == "attachments"@)
            },
            None => true,
        }
    }

    pub open spec fn archive_registered_role(
        current: Option<ArchiveRoots>, row: (&str, bool, u64),
    ) -> Option<ArchiveRoots> {
        match current {
            None => None,
            Some(before) => {
                let role = row.0;
                let after = Some(ArchiveRoots {
                    home: before.home || role@ == "home"@,
                    state: before.state || role@ == "state"@,
                    transfer: before.transfer || role@ == "transfer"@,
                    attachments: before.attachments || role@ == "attachments"@,
                });
                if archive_root_registration(before, role, row.1, row.2, after) { after } else { None }
            },
        }
    }

    pub open spec fn archive_role_prefix(
        roots: Seq<(&str, bool, u64)>, count: nat,
    ) -> Option<ArchiveRoots>
        decreases count,
    {
        if count == 0 {
            Some(EMPTY_ARCHIVE_ROOTS)
        } else {
            archive_registered_role(archive_role_prefix(roots, (count - 1) as nat), roots[count - 1])
        }
    }

    pub open spec fn archive_role_list_rule(
        roots: Seq<(&str, bool, u64)>, result: Option<ArchiveRoots>,
    ) -> bool {
        result == archive_role_prefix(roots, roots.len())
    }

    pub open spec fn archive_roots_complete_rule(roles: ArchiveRoots, complete: bool) -> bool {
        complete == ((roles.home, roles.state, roles.transfer) == (true, true, true))
    }

    pub open spec fn exclusion_names_request(
        expected: ExclusionBinding<'_>, observed: ExclusionBinding<'_>, format: u32,
    ) -> bool {
        let request = (expected.operation@, expected.sandbox@, expected.source@,
            expected.cohort@, expected.home@);
        format == 1 && request == (observed.operation@, observed.sandbox@, observed.source@,
            observed.cohort@, observed.home@)
    }

    pub open spec fn exclusion_window_rule(qualified: u64, expires: u64, now: u64, accepted: bool) -> bool {
        accepted == (qualified <= now < expires && expires as int - qualified as int <= 86_400)
    }

    #[verifier::prophetic]
    pub open spec fn exclusion_receipt_rule<E, F: FnOnce() -> Result<bool, E>>(
        expected: ExclusionBinding<'_>, observed: ExclusionBinding<'_>,
        evidence: ExclusionEvidence<'_>, roots_match: F, result: Result<bool, E>,
    ) -> bool {
        let names_request = exclusion_names_request(expected, observed, evidence.format);
        let same_intent = (expected.intent@, expected.epoch) == (observed.intent@, observed.epoch);
        let valid_window = evidence.qualified <= evidence.now < evidence.expires
            && evidence.expires as int - evidence.qualified as int <= 86_400;
        let has_physical_evidence = lower_hex_rule(evidence.writer_matrix@, true)
            && lower_hex_rule(evidence.provider_finality@, true)
            && lower_hex_rule(evidence.physical_fence@, true);
        &&& (!names_request ==> result == Ok(false))
        &&& (names_request ==> exists |roots: Result<bool, E>| #[trigger] roots_match.ensures((), roots)
            && match roots {
                Err(error) => result == Err(error),
                Ok(same_roots) => result == Ok(same_roots && same_intent && valid_window && has_physical_evidence),
            })
    }

    pub open spec fn archive_verification_rule(
        operation: &str, manifest: ArchiveObjectIdentity<'_>, payload: &str,
        observed: ArchiveVerification<'_>, accepted: bool,
    ) -> bool {
        let descriptor = (manifest.key@, manifest.generation@, manifest.digest@, manifest.bytes);
        let recorded = (observed.manifest.key@, observed.manifest.generation@,
            observed.manifest.digest@, observed.manifest.bytes);
        let binding = (1u32, operation@, payload@, descriptor);
        accepted == (binding == (observed.format, observed.operation@, observed.payload_digest@, recorded)
            && lower_hex_rule(observed.custody_digest@, true)
            && lower_hex_rule(observed.restore_digest@, true))
    }

    pub open spec fn leaf_window_rule(offset: i64, length: usize, window: Option<(usize, usize)>) -> bool {
        let start = offset as int * 32;
        let end = start + 32;
        &&& (window.is_some() <==> offset >= 0 && end <= length)
        &&& match window {
            Some((first, past_last)) => first as int == start && past_last as int == end,
            None => true,
        }
    }

    pub open spec fn leaf_bytes_rule(
        leaves: Seq<u8>, offset: i64, actual: Seq<u8>, result: Result<(), ()>,
    ) -> bool {
        let start = offset as int * 32;
        let addressed = 0 <= start && start + 32 <= leaves.len();
        let agrees = actual.len() == 32 && (forall |i: int| 0 <= i < 32
            ==> #[trigger] actual[i] == leaves[start + i]);
        result == checked(addressed && agrees)
    }

    pub open spec fn envelope_mode_rule(
        version: Option<i64>, has_segment_fields: bool, result: Result<EnvelopeMode, EnvelopeRefusal>,
    ) -> bool {
        &&& (result == Ok(EnvelopeMode::Legacy) <==> version == Some(1) && !has_segment_fields)
        &&& (result == Ok(EnvelopeMode::Segmented) <==> version == Some(2))
        &&& (result == Err(EnvelopeRefusal::MixedLegacy) <==> version == Some(1) && has_segment_fields)
        &&& (result == Err(EnvelopeRefusal::Unsupported) <==> version != Some(1) && version != Some(2))
    }

    pub open spec fn segment_record_rule(
        record: SegmentRecord<'_>, max_bytes: i64, result: Result<(), ()>,
    ) -> bool {
        let identity = record.format == 1 && 1 <= record.agent_bytes <= 512
            && lower_hex_rule(record.incarnation@, true);
        let position = 0 <= record.ordinal < record.first && record.last <= 9_007_199_254_740_991;
        let quantity = range_count_rule(record.first, record.last, record.entries, true)
            && 0 <= record.entries <= 10_128 && 0 <= record.bytes <= max_bytes;
        let totals = record.total_entries == record.last && record.total_bytes >= record.bytes;
        let chain = segment_predecessor_rule(record.ordinal, record.predecessor, true)
            && (record.ordinal == 0 ==> (record.first, record.total_bytes) == (1, record.bytes));
        result == checked(identity && position && quantity && totals && chain)
    }

    pub open spec fn head_record_rule(head: HeadRecord<'_>, max_bytes: i64, result: Result<(), ()>) -> bool {
        let active = head.revision > 0 && head.segment.last >= 0
            && ((head.segment.entries > 0) <==> (head.segment.bytes > 0));
        let projection = head.projection_format == 1 && 1 <= head.evidence_generation_bytes <= 160
            && head.projection_through == head.segment.last
            && (head.migration@, head.reader@) == ("2026-11-05-am-log-segment-readers-v1"@, "agent_log_segments_v1"@);
        result == checked(segment_record_rule(head.segment, max_bytes, Ok(())) && active && projection)
    }

    pub open spec fn seal_record_rule(seal: SealRecord<'_>, max_bytes: i64, result: Result<(), ()>) -> bool {
        let populated = seal.segment.entries > 0 && seal.segment.bytes > 0;
        let leaves = seal.generic_leaves && seal.leaf_bytes as int == seal.segment.entries as int * 32;
        let mongo = (seal.digest_version@, seal.storage_kind@) == ("sha256_raw_bson_v1"@, "mongo"@);
        let source = seal.source_format@ == "legacy_v1"@ || seal.source_format@ == "segmented_v1"@;
        result == checked(segment_record_rule(seal.segment, max_bytes, Ok(())) && populated
            && leaves && mongo && source && 1 <= seal.operation_bytes <= 512)
    }

    pub open spec fn seal_identity_parts_rule(
        agent: &str, incarnation: &str, ordinal: i64, parts: (&str, &str, i64),
    ) -> bool {
        (parts.0@, parts.1@, parts.2) == (agent@, incarnation@, ordinal)
    }

    pub open spec fn segmented_fields_rule(
        format: Option<&str>, incarnation: Seq<u8>, revision: i64, result: Result<(), ()>,
    ) -> bool {
        let known = exists |tag: &str| format == Some(tag) && tag@ == "segmented_v1"@;
        result == checked(known && revision > 0 && lower_hex_rule(incarnation, true))
    }

    pub open spec fn binding_version_rule(value: Option<i64>, result: Result<i64, &str>) -> bool {
        match value {
            Some(v) => result == Ok(v),
            None => match result {
                Err(reason) => reason@ == "binding version exceeds the BSON integer range"@,
                Ok(_) => false,
            },
        }
    }

    pub open spec fn agent_version_rule(version: Option<i64>, known: bool) -> bool {
        known == (exists |tag: i64| version == Some(tag) && 1 <= tag <= 2)
    }

    pub open spec fn segment_digest_shape_rule(generic: bool, bytes: usize, valid: bool) -> bool {
        valid == (generic && bytes as int * 8 == 256)
    }

    pub open spec fn segment_predecessor_rule(ordinal: i64, predecessor: Option<bool>, valid: bool) -> bool {
        let first = ordinal == 0 && predecessor.is_none();
        let linked = ordinal > 0 && predecessor == Some(true);
        valid == (first || linked)
    }

    pub open spec fn adjacent_segments(previous: SegmentEnd<'_>, next: SegmentStart<'_>) -> bool {
        &&& next.agent@ == previous.agent@
        &&& next.incarnation@ == previous.incarnation@
        &&& next.ordinal as int == previous.ordinal as int + 1
        &&& next.first_sequence as int == previous.last_sequence as int + 1
    }

    #[verifier::prophetic]
    pub open spec fn segment_link_rule<F: FnOnce() -> bool>(
        previous: SegmentEnd<'_>, next: SegmentStart<'_>, predecessor: F, linked: bool,
    ) -> bool {
        if adjacent_segments(previous, next) {
            exists |matches: bool| #[trigger] predecessor.ensures((), matches)
                && (linked == (matches
                    && next.prefix_bytes as int == previous.prefix_bytes as int + next.segment_bytes as int))
        } else {
            !linked
        }
    }

    pub open spec fn title_eligibility_rule(settled: bool, next_at: Option<i64>, now: i64, valid: bool) -> bool {
        let waiting = exists |at: i64| next_at == Some(at) && now < at;
        valid == !(settled || waiting)
    }

    pub open spec fn title_count_rule(raw: i64, max: u32, result: Option<u32>) -> bool {
        &&& (result == None <==> raw < 0 || raw > max)
        &&& ((exists |count: u32| result == Some(count) && count as int == raw)
            <==> 0 <= raw && raw <= max)
    }

    pub open spec fn increment_attempt_rule(attempt: u32, result: u32) -> bool {
        &&& attempt <= result
        &&& result as int <= attempt as int + 1
        &&& (result == attempt <==> attempt == u32::MAX)
    }

    pub open spec fn bit_at(value: u64, bit: u64) -> u64 {
        (value >> bit) & 1
    }

    pub open spec fn rotated_source(attempt: u32, bit: u64) -> u64 {
        ((64 + bit - attempt as int % 64) % 64) as u64
    }

    pub open spec fn five_rotated_bits(attempt: u32, seed: u64, result: u64) -> bool {
        &&& result < 32
        &&& forall |i: u64| i < 5 ==> #[trigger] bit_at(result, i) == bit_at(seed, rotated_source(attempt, i))
    }

    pub open spec fn admission_delay_rule(attempt: u32, seed: u64, millis: u64) -> bool {
        let doubles = if attempt >= 5 { 4nat } else { (attempt - 1) as nat };
        let base = (5 * pow(2, doubles)) as u64;
        &&& 5 <= millis && millis <= 111
        &&& base <= millis
        &&& five_rotated_bits(attempt, seed, (millis - base) as u64)
    }

    pub open spec fn commit_plan_rule<T>(observation: CommitObservation<T>, plan: CommitPlan<T>) -> bool {
        &&& (plan == CommitPlan::Committed <==> observation == CommitObservation::Acknowledged)
        &&& (plan == CommitPlan::NotCommitted <==> observation == CommitObservation::Rejected)
        &&& (plan == CommitPlan::Unknown <==> observation == CommitObservation::Ambiguous(None))
        &&& match observation {
            CommitObservation::Ambiguous(Some(at)) => plan == CommitPlan::ReadSnapshotAt(at),
            _ => true,
        }
    }

    pub open spec fn complete_census_rule(
        rows: usize, distinct: usize, expected: usize, all_expected: bool, valid: bool,
    ) -> bool {
        let duplicate_rows = rows as int - distinct as int;
        let missing_namespaces = expected as int - distinct as int;
        valid == (all_expected && (duplicate_rows, missing_namespaces) == (0, 0))
    }

    pub open spec fn failed_epoch_rule(active: Option<u64>, failed: u64, current: bool) -> bool {
        current == (active == Some(failed))
    }

    pub open spec fn commit_evidence_rule(
        expected: Option<CommitReceipt<'_>>, observed: Option<CommitReceipt<'_>>, confirmed: bool,
    ) -> bool {
        confirmed == match (expected, observed) {
            (None, _) => true,
            (Some(requested), Some(stored)) =>
                requested.manifest@ == stored.manifest@
                && requested.custody@ == stored.custody@
                && requested.verification@ == stored.verification@,
            (Some(_), None) => false,
        }
    }

    pub open spec fn same_receipt_fields(expected: ReceiptFields<'_>, observed: ReceiptFields<'_>) -> bool {
        &&& expected.manifest@ == observed.manifest@
        &&& expected.custody@ == observed.custody@
    }

    pub open spec fn archive_without_gate_rule(markers: Seq<bool>, pending: Option<bool>) -> bool {
        let has_markers = exists |i: int| 0 <= i < markers.len() && #[trigger] markers[i];
        &&& pending.is_none() == has_markers
        &&& pending != Some(true)
    }

    #[verifier::prophetic]
    pub open spec fn archive_receipt_rule<F: FnOnce() -> bool>(
        expected: ReceiptFields<'_>, observed: ReceiptFields<'_>, read: F, accepted: bool,
    ) -> bool {
        if same_receipt_fields(expected, observed) {
            read.ensures((), accepted)
        } else {
            !accepted
        }
    }

    #[verifier::prophetic]
    pub open spec fn archive_release_rule<E, F: FnOnce() -> Result<(), E>>(
        source: Result<(), E>, receipt: F, result: Result<bool, E>,
    ) -> bool {
        match source {
            Err(reason) => result == Err(reason),
            Ok(()) => exists |read: Result<(), E>| #[trigger] receipt.ensures((), read) && match read {
                Ok(()) => result == Ok(false),
                Err(reason) => result == Err(reason),
            },
        }
    }

    pub open spec fn cleanup_gate_rule(executing: bool, admission_closed: bool, has_command_claim: bool, result: CleanupGate) -> bool {
        &&& (result == CleanupGate::Refused) == executing
        &&& (result == CleanupGate::CheckLegacyMutation) == (!executing && admission_closed && !has_command_claim)
    }

    pub open spec fn cleanup_check_rule(
        executing: bool, admission_closed: bool, has_command_claim: bool, result: Result<bool, ()>,
    ) -> bool {
        &&& (result == Err(())) == executing
        &&& (result == Ok(true)) == (!executing && admission_closed && !has_command_claim)
        &&& (result == Ok(false)) == (!executing && (!admission_closed || has_command_claim))
    }

    pub open spec fn new_operation_rule(previous: Option<u64>, next: u64, result: bool) -> bool {
        result == (previous != Some(next))
    }

    pub open spec fn queued_sequence(previous: Seq<u64>, sequence: u64) -> bool {
        exists |i: int| 0 <= i < previous.len() && previous[i] == sequence
    }

    pub open spec fn queue_membership_rule(previous: Seq<u64>, sequence: u64, result: bool) -> bool {
        result == queued_sequence(previous, sequence)
    }

    pub open spec fn queued_input_already_admitted(previous: Seq<u64>, next: Seq<u64>, result: bool) -> bool {
        result == (forall |i: int| 0 <= i < next.len() ==> queued_sequence(previous, next[i]))
    }

    pub open spec fn legacy_cleanup_compatible(operation: Option<NewOperation>, active_turn: Option<u64>, keeps_queue: bool, adds_first_message: bool, logs_turn_start: bool, logs_owner_message: bool, result: bool) -> bool {
        let new_input = match operation { Some(op) => op.sends_message, None => false };
        let active_control = exists |op: NewOperation|
            operation == Some(op) && !op.sends_message && active_turn == Some(op.turn_sequence);
        let introduces_work = new_input || !keeps_queue || adds_first_message || logs_turn_start;
        result == (!introduces_work && (logs_owner_message ==> active_control))
    }

    pub open spec fn cleanup_log_presence(logs: Seq<CleanupLog>, out: (bool, bool)) -> bool {
        &&& out.0 == (exists |i: int| 0 <= i < logs.len() && #[trigger] logs[i] is TurnStarted)
        &&& out.1 == (exists |i: int| 0 <= i < logs.len() && #[trigger] logs[i] is OwnerMessage)
    }

    pub open spec fn legacy_cleanup_result_rule(
        mutation: LegacyCleanupMutation<'_>, result: Result<(), ()>,
    ) -> bool {
        let new_input = match mutation.next_operation {
            Some(next) => mutation.prior_operation != Some(next.sequence) && next.operation.sends_message,
            None => false,
        };
        let control_for_current_turn = match mutation.next_operation {
            Some(next) => mutation.prior_operation != Some(next.sequence)
                && !next.operation.sends_message && mutation.active_turn == Some(next.operation.turn_sequence),
            None => false,
        };
        let already_queued = forall |i: int| 0 <= i < mutation.next_queue@.len()
            ==> queued_sequence(mutation.previous_queue@, mutation.next_queue@[i]);
        let logs = mutation.logs@;
        let turn_started = exists |i: int| 0 <= i < logs.len() && #[trigger] logs[i] is TurnStarted;
        let owner_message = exists |i: int| 0 <= i < logs.len() && #[trigger] logs[i] is OwnerMessage;
        result == checked(already_queued && !new_input
            && (mutation.next_first_message ==> mutation.prior_first_message)
            && !turn_started && (owner_message ==> control_for_current_turn))
    }

    pub open spec fn marker_presence_rule(markers: Seq<bool>, result: bool) -> bool {
        result == (exists |i: int| 0 <= i < markers.len() && markers[i])
    }

    pub open spec fn census_has_namespace(previous: Seq<&str>, name: &str) -> bool {
        exists |i: int| 0 <= i < previous.len() && previous[i]@ == name@
    }

    pub open spec fn census_membership_rule(previous: Seq<&str>, name: &str, found: bool) -> bool {
        found == census_has_namespace(previous, name)
    }

    #[verifier::prophetic]
    pub open spec fn historical_namespace_rule<F: FnOnce() -> bool>(
        formerly_owned: bool, documents: u64, bytes: u64, no_objects: bool,
        empty_digest: F, compatible: bool,
    ) -> bool {
        &&& (formerly_owned ==> compatible)
        &&& (!formerly_owned && (documents > 0 || bytes > 0) ==> !compatible)
        &&& (!formerly_owned && documents == 0 && bytes == 0 ==>
            exists |canonical: bool| #[trigger] empty_digest.ensures((), canonical)
                && (compatible == (no_objects && canonical)))
    }

    /// The comparison has one answer for this pair.
    #[verifier::prophetic]
    pub open spec fn single_answer<'a, T, F: Fn(&'a T, &'a T) -> bool>(equal: F, pair: (&'a T, &'a T)) -> bool {
        forall |one: bool, other: bool| #[trigger] equal.ensures(pair, one) && #[trigger] equal.ensures(pair, other)
            ==> one == other
    }

    /// A question has one answer.
    #[verifier::prophetic]
    pub open spec fn answers_once<F: FnOnce() -> bool>(answer: F) -> bool {
        !(answer.ensures((), true) && answer.ensures((), false))
    }

    /// A question about this value has one answer.
    #[verifier::prophetic]
    pub open spec fn answers_once_to<A, F: FnOnce(A) -> bool>(answer: F, value: A) -> bool {
        !(answer.ensures((value,), true) && answer.ensures((value,), false))
    }

    /// A comparison of these two values has one answer.
    #[verifier::prophetic]
    pub open spec fn answers_once_for<A, B, F: FnOnce(A, B) -> bool>(answer: F, left: A, right: B) -> bool {
        !(answer.ensures((left, right), true) && answer.ensures((left, right), false))
    }

    /// A question about any value has one answer.
    #[verifier::prophetic]
    pub open spec fn answers_once_always<A, F: FnOnce(A) -> bool>(answer: F) -> bool {
        forall |value: A| !(#[trigger] answer.ensures((value,), true) && answer.ensures((value,), false))
    }

    /// A comparison of any value with this one has one answer.
    #[verifier::prophetic]
    pub open spec fn answers_once_against<A, B, F: FnOnce(A, B) -> bool>(answer: F, right: B) -> bool {
        forall |left: A| !(#[trigger] answer.ensures((left, right), true) && answer.ensures((left, right), false))
    }

    /// A comparison of any two values has one answer.
    #[verifier::prophetic]
    pub open spec fn answers_once_each<A, B, F: FnOnce(A, B) -> bool>(answer: F) -> bool {
        forall |left: A, right: B| !(#[trigger] answer.ensures((left, right), true) && answer.ensures((left, right), false))
    }

    /// A comparison of any two values in one field has one answer.
    #[verifier::prophetic]
    pub open spec fn answers_once_by_name<A, B, C, F: FnOnce(A, B, C) -> bool>(answer: F) -> bool {
        forall |left: A, right: B, field: C|
            !(#[trigger] answer.ensures((left, right, field), true) && answer.ensures((left, right, field), false))
    }

    /// A comparison may find these two values equal.
    #[verifier::prophetic]
    pub open spec fn answers_yes<A, B, F: FnOnce(A, B) -> bool>(answer: F, left: A, right: B) -> bool {
        answer.ensures((left, right), true)
    }

    pub open spec fn same_cleanup_obligation(left: (u8, &str, &str), right: (u8, &str, &str)) -> bool {
        left.0 == right.0 && left.1@ == right.1@ && left.2@ == right.2@
    }

    pub open spec fn retained_cleanup_obligation(previous: Seq<(u8, &str, &str)>, debt: (u8, &str, &str)) -> bool {
        exists |i: int| 0 <= i < previous.len() && same_cleanup_obligation(#[trigger] previous[i], debt)
    }

    pub open spec fn cleanup_obligation_added(previous: Seq<(u8, &str, &str)>, next: Seq<(u8, &str, &str)>, added: bool) -> bool {
        added == (exists |i: int| 0 <= i < next.len() && !retained_cleanup_obligation(previous, #[trigger] next[i]))
    }

    pub open spec fn empty_effect_journal_evidence(markers: Seq<bool>, arrays: Seq<Option<usize>>, empty: bool) -> bool {
        empty == ((forall |i: int| 0 <= i < markers.len() ==> !#[trigger] markers[i])
            && (forall |i: int| 0 <= i < arrays.len() ==> #[trigger] arrays[i] == Some(0usize)))
    }

    pub open spec fn manual_startup_delete_rule(
        evidence: &ManualStartupEvidence<'_>,
        stored: Option<&ActiveOpLease>,
        expected: Option<&ActiveOpLease>,
        allowed: bool,
    ) -> bool {
        let exact_lease = match (stored, expected) {
            (Some(stored), Some(expected)) => {
                let stored_until_ms = cma_sandbox_domain::lease::lease_facts(stored).5;
                &&& stored_until_ms > 0
                &&& stored_until_ms == cma_sandbox_domain::lease::lease_facts(expected).5
                &&& cma_sandbox_domain::lease::lease_renews_rule(expected, stored, true)
            },
            _ => false,
        };
        allowed == {
            &&& evidence.origin is Manual
            &&& evidence.agent_status is Starting
            &&& evidence.workspace_status is Removing
            &&& evidence.worktree_status is Creating
            &&& (evidence.worktree_agent matches Some(link) && link@ == evidence.agent@)
            &&& exact_lease
            &&& evidence.receipt_count == 0 && evidence.cleanup_debt_count == 0
            &&& !evidence.resolved_skills && !evidence.warm_conversation && evidence.live_skill_count == 0
            &&& !evidence.conversation && !evidence.runtime_generation && !evidence.active_turn && !evidence.operation
            &&& evidence.queued_messages == 0 && !evidence.ready
            &&& empty_effect_journal_evidence(evidence.startup_markers@, Seq::empty(), true)
            &&& empty_effect_journal_evidence(evidence.retained_markers@, evidence.work_arrays@, true)
        }
    }
}

verus! {
    /// A call may be made and has one complete result, an error included.
    #[verifier::prophetic]
    pub open spec fn answers_one_result<T, F: FnOnce() -> T>(call: F) -> bool {
        &&& call.requires(())
        &&& forall |one: T, other: T| #[trigger] call.ensures((), one) && #[trigger] call.ensures((), other)
            ==> one == other
    }

    /// A call with this value may be made and has one complete result.
    #[verifier::prophetic]
    pub open spec fn answers_one_result_to<A, T, F: FnOnce(A) -> T>(call: F, value: A) -> bool {
        &&& call.requires((value,))
        &&& forall |one: T, other: T| #[trigger] call.ensures((value,), one) && #[trigger] call.ensures((value,), other)
            ==> one == other
    }

    /// A call with these two values may be made and has one complete result.
    #[verifier::prophetic]
    pub open spec fn answers_one_result_for<A, B, T, F: FnOnce(A, B) -> T>(call: F, left: A, right: B) -> bool {
        &&& call.requires((left, right))
        &&& forall |one: T, other: T| #[trigger] call.ensures((left, right), one) && #[trigger] call.ensures((left, right), other)
            ==> one == other
    }
}

verus! {
    /// A call may be made, and its text is the same one in every answer. An error is the same as well.
    #[verifier::prophetic]
    pub open spec fn answers_one_result_text<T: View<V = Seq<char>>, E, F: FnOnce() -> Result<T, E>>(call: F) -> bool {
        &&& call.requires(())
        &&& forall |one: Result<T, E>, other: Result<T, E>| #[trigger] call.ensures((), one) && #[trigger] call.ensures((), other)
            ==> match (one, other) {
                (Ok(one), Ok(other)) => one@ == other@,
                (Err(one), Err(other)) => one == other,
                _ => false,
            }
    }

    /// A call with this value may be made, and every answer has the same text or none.
    #[verifier::prophetic]
    pub open spec fn answers_one_result_text_to<A, F: FnOnce(A) -> Option<String>>(call: F, value: A) -> bool {
        &&& call.requires((value,))
        &&& forall |one: Option<String>, other: Option<String>| #[trigger] call.ensures((value,), one) && #[trigger] call.ensures((value,), other)
            ==> match (one, other) {
                (Some(one), Some(other)) => one@ == other@,
                (None, None) => true,
                _ => false,
            }
    }
}
