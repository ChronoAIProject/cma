use cma_runtime::retirement_stage_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_private_directory(mode: u32, owner: u32, effective: u32) {
        let observed = retirement_private_directory(mode, owner, effective);
        assert(observed <==> owner == effective && mode & 0o077 == 0); // checks retirement_private_directory_rule as retirement-stage-private with retirement_stage_rules_client::check_private_directory in retirement_stage_rules::retirement_artifact_contract
        assert(0o40700u32 & 0o077u32 == 0u32) by (bit_vector);
        let private = retirement_private_directory(0o40700, 43, 43);
        let foreign = retirement_private_directory(0o40700, 44, 43);
        assert(private && !foreign);
    }

    pub fn check_size_allowance() {
        let exact = stage_remaining_bytes(65_536, 65_536);
        assert(exact == Some(0u64)); // checks stage_remaining_bytes_rule as retirement-stage-byte-cap with retirement_stage_rules_client::check_size_allowance in retirement_stage_rules::retirement_stage_contract
        let too_large = stage_remaining_bytes(65_536, 65_537);
        assert(too_large is None);
    }

    pub fn check_manifest_capacity() {
        let minimum = manifest_capacity_error(ManifestWriteError::FileTooLarge, u64::MAX);
        let other = manifest_capacity_error(ManifestWriteError::Other, 1024);
        assert(minimum == Some(18_446_744_073_709_551_616u128) && other is None); // checks manifest_capacity_rule as retirement-stage-manifest-capacity with retirement_stage_rules_client::check_manifest_capacity in retirement_stage_rules::retirement_stage_contract
    }

    pub fn check_artifact_created(status: i32) {
        let created = artifact_directory_created(status);
        assert(created <==> status == 0); // checks artifact_created_rule as retirement-stage-created with retirement_stage_rules_client::check_artifact_created in retirement_stage_rules::retirement_artifact_contract
        let success = artifact_directory_created(0);
        let refusal = artifact_directory_created(-1);
        assert(success && !refusal);
    }
}
