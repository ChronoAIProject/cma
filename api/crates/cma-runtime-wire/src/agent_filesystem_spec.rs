pub use file_values::file_identity_rule;
use vstd::string::StringSliceAdditionalSpecFns;

pub mod file_value_proofs {
    pub use super::file_values::{
        control_free, file_control_free_rule, file_path_value_rule, file_rename_value_rule,
        file_leaf_nonblank, file_leaf_nonblank_rule, file_slash_spelling_rule, last_file_slash,
        last_file_slash_rule, path_value, rename_value, strict_slash_spelling, PlatformPath,
    };
}
