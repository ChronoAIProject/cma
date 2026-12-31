use cma_runtime::enforcement::matches_at;
use cma_runtime::retirement_stage_rules::*;
use cma_runtime::mutation_subject::MutationSubject;
use vstd::prelude::*;

verus! {
    pub fn check_retirement_summary() {
        let digest: &[u8] = &[b'a'; 64];
        assert forall|i: int| 0 <= i < 64 implies #[trigger] digest@[i] == b'a' by {}
        let summary = Summary {
            format: b"runtime-ledger-retirement-archive-v1",
            admission: b"retirement_held",
            writer_exclusion: b"unproved",
            source_mutated: false,
            source_deactivated: false,
            apply_authority: false,
            plan_sha256: digest,
            database_sha256: digest,
            archived_records: 7,
            archived_bytes: 64,
            candidate_groups: 3,
            journal_files: 5,
            authority_files: 2,
        };
        let exact = retirement_summary_allowed(summary, 7, 64);
        assert(exact); // checks retirement_summary_rule as retirement-stage-summary with retirement_stage_rules_client::check_retirement_summary in retirement_stage_rules::retirement_artifact_contract
        let inconsistent = Summary { archived_records: 6, ..summary };
        let released = Summary { apply_authority: true, ..summary };
        let invalid_count = retirement_summary_allowed(inconsistent, 7, 64);
        let carries_release = retirement_summary_allowed(released, 7, 64);
        assert(!invalid_count && !carries_release);
    }

    pub fn check_retirement_headers(identity: &[u8]) {
        let matched = retirement_ready_headers(identity, identity, b"runtime-ledger-retirement-archive-ready-v1");
        assert(matched); // checks retirement_ready_headers_rule as retirement-stage-headers with retirement_stage_rules_client::check_retirement_headers in retirement_stage_rules::retirement_artifact_contract
        proof {
            reveal_byteslit(b"ready");
            reveal_byteslit(b"runtime-ledger-retirement-archive-ready-v1");
        }
        let stale_format = retirement_ready_headers(identity, identity, b"ready");
        assert(!stale_format);
    }

    pub fn check_private_directory(mode: u32, owner: u32, effective: u32) {
        let observed = retirement_private_directory(mode, owner, effective);
        assert(observed <==> owner == effective && mode & 0o077 == 0); // checks retirement_private_directory_rule as retirement-stage-private with retirement_stage_rules_client::check_private_directory in retirement_stage_rules::retirement_artifact_contract
        assert(0o40700u32 & 0o077u32 == 0u32) by (bit_vector);
        let private = retirement_private_directory(0o40700, 43, 43);
        let foreign = retirement_private_directory(0o40700, 44, 43);
        assert(private && !foreign);
    }

    pub fn check_receipt_total() {
        let total = retirement_receipt_total(3, 20, false, 2, 43);
        assert(total == Some((5u64, 63u64))); // checks retirement_receipt_total_rule as retirement-stage-receipt-total with retirement_stage_rules_client::check_receipt_total in retirement_stage_rules::retirement_stage_contract
        let complete = retirement_receipt_total(3, 20, true, 2, 43);
        let count_overflow = retirement_receipt_total(u64::MAX, 20, false, 1, 43);
        let bytes_overflow = retirement_receipt_total(3, u64::MAX, false, 2, 1);
        assert(complete is None && count_overflow is None && bytes_overflow is None);
    }

    pub fn check_source_kind() {
        let journal = retirement_source_kind(SourceKind::Journal);
        let authority = retirement_source_kind(SourceKind::Authority);
        let workspace = retirement_source_kind(SourceKind::Workspace);
        assert(journal == 1 && authority == 2 && workspace == 0); // checks retirement_source_kind_rule as retirement-stage-source-kind with retirement_stage_rules_client::check_source_kind in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_retained_source() {
        let journal = retirement_source(SourceKind::Journal, false);
        let temporary = retirement_source(SourceKind::Journal, true);
        let install = retirement_source(SourceKind::Installation, false);
        assert(journal == Some(1u8) && temporary is None && install is None); // checks retirement_source_rule as retirement-stage-retained-source with retirement_stage_rules_client::check_retained_source in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_stage_generation(default_generation: u64) {
        let global = stage_generation(default_generation, 0);
        assert(global == default_generation); // checks stage_generation_rule as retirement-stage-generation with retirement_stage_rules_client::check_stage_generation in retirement_stage_rules::retirement_stage_contract
        let local = stage_generation(17, 22);
        assert(local == 22);
    }

    pub fn check_database_identity_pair() {
        let original = [(2u64, 3u64), (2u64, 4u64)];
        let current = [(2u64, 3u64), (2u64, 4u64)];
        let swapped = [(2u64, 4u64), (2u64, 3u64)];
        let same = stage_database_pair_unchanged(original, current);
        let changed = stage_database_pair_unchanged(original, swapped);
        assert(same && !changed); // checks stage_database_pair_rule as retirement-stage-database-pair with retirement_stage_rules_client::check_database_identity_pair in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_size_allowance() {
        let exact = stage_remaining_bytes(65_536, 65_536);
        assert(exact == Some(0u64)); // checks stage_remaining_bytes_rule as retirement-stage-byte-cap with retirement_stage_rules_client::check_size_allowance in retirement_stage_rules::retirement_stage_contract
        let too_large = stage_remaining_bytes(65_536, 65_537);
        assert(too_large is None);
    }

    pub fn check_artifact_directory() {
        proof {
            reveal_byteslit(b"database");
            reveal_byteslit(b"observation.json");
            reveal_byteslit(b"ready.json");
        }
        let observed: [Option<&[u8]>; 3] = [Some(b"database"), Some(b"observation.json"), Some(b"ready.json")];
        let complete = artifact_directory_allowed(ArtifactDirectory::Envelope, 3, observed);
        let extra = artifact_directory_allowed(ArtifactDirectory::Envelope, 4, observed);
        assert(complete && !extra); // checks artifact_directory_rule as retirement-stage-directory with retirement_stage_rules_client::check_artifact_directory in retirement_stage_rules::retirement_artifact_contract
    }

    pub fn check_close_result() {
        let earlier = retirement_close_result::<u64, u64>(Err(11), Err(13));
        assert(earlier == Err(11u64)); // checks retirement_close_result_rule as retirement-stage-close-result with retirement_stage_rules_client::check_close_result in retirement_stage_rules::retirement_stage_contract
        let later = retirement_close_result::<u64, u64>(Ok(7), Err(13));
        let ready = retirement_close_result::<u64, u64>(Ok(7), Ok(()));
        assert(later == Err(13u64) && ready == Ok(7u64));
    }

    pub fn check_identity_parts(plan: &[u8], observation: &[u8]) {
        let parts = retirement_identity_fields(plan, observation);
        assert(parts@[0]@ == b"chrono.runtime.ledger.retirement.archive.v1\0"@ && parts@[1]@ == plan@ && parts@[2]@ == observation@); // checks retirement_identity_fields_rule as retirement-stage-identity-fields with retirement_stage_rules_client::check_identity_parts in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_artifact_file_identity() {
        let held = ArtifactFileIdentity {
            device: 2, inode: 3, bytes: 4096, mode: 0o100400, links: 1,
            modified: (17, 5), changed: (17, 7),
        };
        let exact = artifact_file_unchanged(held, held);
        let replaced = artifact_file_unchanged(held, ArtifactFileIdentity { inode: 4, ..held });
        let changed = artifact_file_unchanged(held, ArtifactFileIdentity { changed: (17, 8), ..held });
        assert(exact && !replaced && !changed); // checks artifact_file_identity_rule as retirement-stage-file-identity with retirement_stage_rules_client::check_artifact_file_identity in retirement_stage_rules::retirement_artifact_contract
    }

    pub fn check_artifact_path_overlap() {
        proof {
            reveal_byteslit(b"/");
            reveal_byteslit(b"backup");
            reveal_byteslit(b"backups");
        }
        let parent: &[&[u8]] = &[b"/", b"backup"];
        let inside: &[&[u8]] = &[b"/", b"backup", b"db"];
        let sibling: &[&[u8]] = &[b"/", b"backups"];
        let child = artifact_paths_overlap(parent, inside);
        let ancestor = artifact_paths_overlap(inside, parent);
        let unrelated = artifact_paths_overlap(parent, sibling);
        assert(child && ancestor && !unrelated); // checks artifact_path_overlap_rule as retirement-stage-path-overlap with retirement_stage_rules_client::check_artifact_path_overlap in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_staged_process_record() {
        proof {
            reveal_byteslit(b":close:v1");
            reveal_byteslit(b"agent:close:v1");
            assert(matches_at(b"agent:close:v1"@, b":close:v1"@, 5)) by {
                assert forall|i: int| 0 <= i < 9 implies
                    #[trigger] (b"agent:close:v1"@)[5 + i] == (b":close:v1"@)[i] by {}
            }
        }
        let close = MutationSubject::CloseAgent { agent: "a" };
        let open = MutationSubject::OpenAgent { agent: "a", cwd: "/w", home: "/a" };
        let opening = staged_process_record(open, b"agent:open:v1");
        let unversioned_close = staged_process_record(close, b"close");
        let legacy_close = staged_process_record(close, b"agent:close:v1");
        assert(opening && unversioned_close && !legacy_close); // checks staged_process_record_rule as retirement-stage-process-record with retirement_stage_rules_client::check_staged_process_record in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_artifact_canonical_id() {
        proof {
            reveal_byteslit(b"a");
            reveal_byteslit(b"AA");
        }
        let exact = artifact_canonical_id(b"a", Some(b"a"));
        let changed = artifact_canonical_id(b"AA", Some(b"a"));
        let unparsed = artifact_canonical_id(b"a", None);
        assert(exact && !changed && !unparsed); // checks artifact_canonical_id_rule as retirement-stage-canonical-id with retirement_stage_rules_client::check_artifact_canonical_id in retirement_stage_rules::retirement_artifact_contract
    }

    pub fn check_artifact_sealed_file() {
        assert(0o100400u32 & 0o777u32 == 0o400u32) by (bit_vector);
        assert(0o100600u32 & 0o777u32 == 0o600u32) by (bit_vector);
        let exact = artifact_sealed_file(0o100400, 1);
        let linked = artifact_sealed_file(0o100400, 2);
        let writable = artifact_sealed_file(0o100600, 1);
        assert(exact && !linked && !writable); // checks artifact_sealed_file_rule as retirement-stage-sealed-file with retirement_stage_rules_client::check_artifact_sealed_file in retirement_stage_rules::retirement_artifact_contract
    }

    pub fn check_artifact_file_length() {
        let writer_lock = artifact_file_length_allowed(ArtifactSizedFile::WriterLock, 0, 4096);
        let reserve = artifact_file_length_allowed(ArtifactSizedFile::EmergencyReserve, 4096, 4096);
        let swapped = artifact_file_length_allowed(ArtifactSizedFile::EmergencyReserve, 0, 4096);
        assert(writer_lock && reserve && !swapped); // checks artifact_file_length_rule as retirement-stage-file-length with retirement_stage_rules_client::check_artifact_file_length in retirement_stage_rules::retirement_artifact_contract
    }

    pub fn check_manifest_capacity() {
        let minimum = manifest_capacity_error(ManifestWriteError::FileTooLarge, u64::MAX);
        let other = manifest_capacity_error(ManifestWriteError::Other, 1024);
        assert(minimum == Some(18_446_744_073_709_551_616u128) && other is None); // checks manifest_capacity_rule as retirement-stage-manifest-capacity with retirement_stage_rules_client::check_manifest_capacity in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_stage_after_fill() {
        let verified = stage_after_fill::<u64, u64>(Ok((17, 18, 3)));
        let refused = stage_after_fill::<u64, u64>(Err(19));
        assert(verified == StageFill::Finish((17u64, 18u64, 3u64)) && refused == StageFill::Abort(19u64)); // checks stage_after_fill_rule as retirement-stage-after-fill with retirement_stage_rules_client::check_stage_after_fill in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_stage_process_total() {
        let increased = stage_process_total(4, true);
        let unchanged = stage_process_total(u64::MAX, false);
        let overflow = stage_process_total(u64::MAX, true);
        assert(increased == Some(5u64) && unchanged == Some(u64::MAX) && overflow is None); // checks stage_process_total_rule as retirement-stage-process-total with retirement_stage_rules_client::check_stage_process_total in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_artifact_created(status: i32) {
        let created = artifact_directory_created(status);
        assert(created <==> status == 0); // checks artifact_created_rule as retirement-stage-created with retirement_stage_rules_client::check_artifact_created in retirement_stage_rules::retirement_artifact_contract
        let success = artifact_directory_created(0);
        let refusal = artifact_directory_created(-1);
        assert(success && !refusal);
    }
}
