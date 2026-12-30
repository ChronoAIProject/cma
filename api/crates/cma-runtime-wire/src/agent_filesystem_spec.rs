pub use file_values::file_identity_rule;
use vstd::string::StringSliceAdditionalSpecFns;

pub mod file_value_proofs {
    pub use super::file_values::{
        control_free, file_control_free_rule, file_leaf_content, file_leaf_content_rule,
        file_leaf_length, file_leaf_length_rule, file_parent_end, file_path_value_rule,
        file_rename_value_rule, file_same_parent_rule, file_slash_spelling_rule, last_file_slash,
        last_file_slash_rule, path_value, rename_value, same_parent, strict_slash_spelling,
        PlatformPath,
    };
}
