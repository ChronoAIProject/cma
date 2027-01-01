use cma_core_store::checkpoint_objects::model_rules::*;
use vstd::prelude::*;

verus! {

fn check_manifest_admission(reference: &[u8], digest: &[u8], size: i64, stage: bool) {
    let actual = checkpoint_archive_manifest_admitted(stage, 1, true, 9, reference, digest, size, 16);
    let displaced = checkpoint_archive_manifest_admitted(false, 1, true, 9, reference, digest, 16, 16);
    let incomplete = checkpoint_archive_manifest_admitted(true, 1, false, 9, reference, digest, 16, 16);
    let negative = checkpoint_archive_manifest_admitted(true, 1, true, 9, reference, digest, -1, u64::MAX);
    assert(!displaced && !incomplete && !negative); // checks checkpoint_archive_manifest_admission_rule with check_manifest_admission in checkpoint_archive_manifest::decoding_requires_the_whole_manifest
    assert(actual ==> stage && 0 < size <= 16 && reference@.subrange(5, 69) =~= digest@);
}

fn check_checkpoint_archive_sandbox_id(proper_id: &[u8], foreign_id: &[u8])
    requires
        proper_id.len() == 5, proper_id@[0] == b's', proper_id@[1] == b'b',
        proper_id@[2] == b'x', proper_id@[3] == b'_', proper_id@[4] == b'A',
        foreign_id.len() == 5, foreign_id@[4] == b'/',
{
    let proper = checkpoint_archive_sandbox_id_valid(proper_id);
    let empty = checkpoint_archive_sandbox_id_valid(b"sbx_");
    let foreign = checkpoint_archive_sandbox_id_valid(foreign_id);
    assert(proper && !empty && !foreign); // checks checkpoint_archive_sandbox_id_rule with check_checkpoint_archive_sandbox_id in checkpoint_archive_manifest::historical_sandbox_uses_a_128_byte_limit
}

fn check_checkpoint_archive_capture() {
    let live = checkpoint_archive_capture_valid(1, 1);
    let zero_epoch = checkpoint_archive_capture_valid(0, 1);
    let zero_fence = checkpoint_archive_capture_valid(1, 0);
    assert(live && !zero_epoch && !zero_fence); // checks checkpoint_archive_capture_rule with check_checkpoint_archive_capture in checkpoint_archive_manifest::capture_coordinates_must_both_be_positive
}

fn check_checkpoint_archive_reference(reference: &[u8])
    requires
        reference.len() == 73,
        reference@[0] == b'h', reference@[1] == b'o', reference@[2] == b'm',
        reference@[3] == b'e', reference@[4] == b'-',
        reference@[69] == b'.', reference@[70] == b'c', reference@[71] == b'm', reference@[72] == b'a',
        forall |i: int| 5 <= i < 69 ==> #[trigger] reference@[i] == b'0',
{
    proof {
        assert forall |i: int| 0 <= i < 64 implies
            cma_core_store::rules::lower_hex_digit(#[trigger] reference@.subrange(5, 69)[i]) by {
            assert(reference@.subrange(5, 69)[i] == reference@[i + 5]);
        }
        assert(cma_core_store::rules::lower_hex_rule(reference@.subrange(5, 69), true));
    }

    let proper = checkpoint_archive_reference_digest(reference);
    let missing = checkpoint_archive_reference_digest(b"home-0000000000000000000000000000000000000000000000000000000000000000");
    assert(proper is Some && proper->Some_0@.len() == 64 && proper->Some_0@[0] == b'0' && missing is None); // checks checkpoint_archive_reference_rule with check_checkpoint_archive_reference in checkpoint_archive_manifest::reference_has_one_exact_digest
}

fn check_checkpoint_archive_digest(reference: &[u8], digest: &[u8])
    requires
        reference.len() == 73,
        reference@[0] == b'h', reference@[1] == b'o', reference@[2] == b'm',
        reference@[3] == b'e', reference@[4] == b'-',
        reference@[69] == b'.', reference@[70] == b'c', reference@[71] == b'm', reference@[72] == b'a',
        forall |i: int| 5 <= i < 69 ==> #[trigger] reference@[i] == b'0',
        digest.len() == 64, forall |i: int| 0 <= i < 64 ==> #[trigger] digest@[i] == b'0',
{
    proof {
        assert forall |i: int| 0 <= i < 64 implies
            cma_core_store::rules::lower_hex_digit(#[trigger] reference@.subrange(5, 69)[i]) by {
            assert(reference@.subrange(5, 69)[i] == reference@[i + 5]);
        }
        assert(cma_core_store::rules::lower_hex_rule(reference@.subrange(5, 69), true));
    }
    proof {
        assert(reference@.subrange(5, 69) =~= digest@);
    }
    let match_at_limit = checkpoint_archive_digest_and_size_valid(reference, digest, 16, 16);
    let bad_at_limit = checkpoint_archive_digest_and_size_valid(reference, b"bad", 16, 16);
    let too_large = checkpoint_archive_digest_and_size_valid(reference, digest, 17, 16);
    assert(match_at_limit && !bad_at_limit && !too_large); // checks checkpoint_archive_digest_size_rule with check_checkpoint_archive_digest in checkpoint_archive_manifest::archive_size_and_digest_match
}

fn check_checkpoint_archive_manifest_identity(id: &[u8], sandbox: &[u8])
    requires
        id.len() == 36, id@[0] == b'c', id@[1] == b'p', id@[2] == b'a', id@[3] == b'_',
        forall |i: int| 4 <= i < 36 ==> #[trigger] id@[i] == b'0',
        sandbox.len() == 5, sandbox@[0] == b's', sandbox@[1] == b'b',
        sandbox@[2] == b'x', sandbox@[3] == b'_', sandbox@[4] == b'a',
{
    let current = checkpoint_archive_manifest_identity_valid(1, sandbox, id);
    let obsolete = checkpoint_archive_manifest_identity_valid(0, sandbox, id);
    let wrong = checkpoint_archive_manifest_identity_valid(1, sandbox, b"cpa_short");
    assert(current && !obsolete && !wrong); // checks checkpoint_archive_manifest_identity_rule with check_checkpoint_archive_manifest_identity in checkpoint_archive_manifest::manifest_requires_exact_schema_and_archive_id
}

fn check_checkpoint_archive_storage_key() {
    proof {
        reveal_strlit("legacy");
        reveal_strlit("current");
        reveal_strlit("original");
        reveal_strlit("foreign");
    }
    let old = checkpoint_archive_storage_key_matches("legacy", "original", "legacy", "current", None);
    let matched = checkpoint_archive_storage_key_matches("current", "original", "legacy", "current", Some(Some("original")));
    let wrong = checkpoint_archive_storage_key_matches("current", "original", "legacy", "current", Some(Some("foreign")));
    let bad = checkpoint_archive_storage_key_matches("legacy", "original", "legacy", "current", Some(None));
    assert(old && matched && !wrong && !bad); // checks checkpoint_archive_storage_key_rule with check_checkpoint_archive_storage_key in checkpoint_archive_manifest::snapshot_exports_cannot_use_the_legacy_key
}

fn check_checkpoint_archive_lifecycle() {
    let staged = checkpoint_archive_lifecycle_valid(0, false, 1);
    let published = checkpoint_archive_lifecycle_valid(1, true, 1);
    let uncertain = checkpoint_archive_lifecycle_valid(1, false, 1);
    let expired_shape = checkpoint_archive_lifecycle_valid(2, false, 0);
    assert(staged && published && !uncertain && !expired_shape); // checks checkpoint_archive_lifecycle_rule with check_checkpoint_archive_lifecycle in checkpoint_archive_manifest::manifest_state_binds_the_upload_fence
}

fn check_checkpoint_archive_object_key() {
    proof {
        reveal_strlit("cma/checkpoints/");
        reveal_strlit("owner");
        reveal_strlit("/");
        reveal_strlit("stage");
        reveal_strlit(".cma");
        reveal_strlit("cma/checkpoints/owner/stage.cma");
    }
    let key = checkpoint_archive_object_key("owner", "stage");
    assert(key@ == "cma/checkpoints/owner/stage.cma"@); // checks checkpoint_archive_object_key_rule with check_checkpoint_archive_object_key in checkpoint_archive_manifest::object_key_keeps_the_namespace_and_coordinates
}

fn check_checkpoint_archive_lookup(sandbox: &str, reference: &str) {
    let filter = checkpoint_archive_published_lookup(sandbox, reference);
    assert(filter.sandbox_id@ == sandbox@ && filter.object_reference@ == reference@ && filter.state@ == "published"@); // checks checkpoint_archive_lookup_rule with check_checkpoint_archive_lookup in checkpoint_archive_manifest::lookup_is_published_and_sandbox_scoped
}

}
