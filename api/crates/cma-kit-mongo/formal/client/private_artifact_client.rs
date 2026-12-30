use cma_kit_mongo::private_artifact::{
    input_admitted, parent_admitted, path_admitted, private_create_options, read_ceiling, read_size_admitted, same_file,
};

verus! {

pub fn check_path_admitted() {
    let (accepted, refused, other) = (path_admitted(true, true), path_admitted(false, true), path_admitted(true, false));
    assert(accepted && !refused && !other); // checks path_admitted_rule as private-artifact-path with check_path_admitted in private_artifact::census_private_artifacts_never_overwrite_or_follow_file_aliases
}

pub fn check_parent_admitted() {
    let accepted = parent_admitted(true, 0o40700);
    let refused = parent_admitted(true, 0o40755);
    let other = parent_admitted(false, 0o700);
    proof {
        assert(0o40700u32 & 0o777 == 0o700) by(bit_vector);
        assert(0o40755u32 & 0o777 == 0o755) by(bit_vector);
    }
    assert(accepted && !refused && !other); // checks parent_admitted_rule as private-artifact-parent with check_parent_admitted in private_artifact::census_private_artifacts_never_overwrite_or_follow_file_aliases
}

pub fn check_input_admitted() {
    let accepted = input_admitted(true, 0o100600, 1, 8, 8);
    let refused = input_admitted(true, 0o100600, 2, 8, 8);
    let other = input_admitted(true, 0o100600, 1, 9, 8);
    proof {
        assert(0o100600u32 & 0o777 == 0o600) by(bit_vector);
    }
    assert(accepted && !refused && !other); // checks input_admitted_rule as private-artifact-input with check_input_admitted in private_artifact::census_private_artifacts_never_overwrite_or_follow_file_aliases
}

pub fn check_same_file() {
    let (accepted, refused, other) = (same_file((1, 2), (1, 2)), same_file((1, 2), (2, 2)), same_file((1, 2), (1, 3)));
    assert(accepted && !refused && !other); // checks same_file_rule as private-artifact-identity with check_same_file in private_artifact::census_private_artifacts_never_overwrite_or_follow_file_aliases
}

pub fn check_read_ceiling() {
    let (accepted, refused, other) = (read_ceiling(0), read_ceiling(8), read_ceiling(u64::MAX));
    assert(accepted == 1 && refused == 9 && other == u64::MAX); // checks read_ceiling_rule as private-artifact-ceiling with check_read_ceiling in private_artifact::census_private_artifacts_never_overwrite_or_follow_file_aliases
}

pub fn check_read_size_admitted() {
    let (accepted, refused, other) = (read_size_admitted(8, 8), read_size_admitted(9, 8), read_size_admitted(0, 0));
    assert(accepted && !refused && other); // checks read_size_admitted_rule as private-artifact-length with check_read_size_admitted in private_artifact::census_private_artifacts_never_overwrite_or_follow_file_aliases
}

pub fn check_private_create_options() {
    let (write, create_only, mode) = private_create_options();
    assert(write && create_only && mode == 0o600); // checks private_create_options_rule as private-artifact-publication with check_private_create_options in private_artifact::census_private_artifacts_never_overwrite_or_follow_file_aliases
}

} // verus!
