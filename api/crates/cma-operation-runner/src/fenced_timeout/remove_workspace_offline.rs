//! Plan retained Workspace removal from the actual home and directory observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("remove_workspace_offline_spec.rs");

/// Rule — Retain one nonempty directory component with no separator, dot
/// traversal or Unicode control character.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_directory_segment_result(value, result)))]
pub fn removal_directory_segment(value: &str) -> bool {
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        reveal_strlit("");
        reveal_strlit(".");
        reveal_strlit("..");
        assert(""@ =~= Seq::<char>::empty());
    }
    if value == "" || value == "." || value == ".." {
        return false;
    }
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(value@ != ""@ && value@ != "."@ && value@ != ".."@);
        assert(value@.len() != 0) by {
            if value@.len() == 0 {
                assert(value@ =~= ""@);
            }
        }
    }
    #[cfg_attr(verus_keep_ghost, verus_spec(scalars =>
        invariant
            value@.len() != 0 && value@ != "."@ && value@ != ".."@,
            removal_segment_prefix(value@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter)),
        ensures removal_segment_prefix(value@, Seq::empty()),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars.iter).len(),
    ))]
    for scalar in value.chars() {
        if matches!(scalar, '/' | '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
    }
    true
}

/// Rule — Retain the root only for the admitted name and its exact Home path.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_directory_root_result(home, name, name_valid, observed, result)))]
pub fn removal_directory_root(home: &str, name: &str, name_valid: bool, observed: &str) -> bool {
    let mut expected = home.to_owned();
    expected.push_str(name);
    name_valid && observed == expected.as_str()
}

/// Rule — A Worktree is covered by the root only when its actual path matches
/// the original name with a positive decoded ordinal.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_directory_worktree_result(root, name, ordinal, observed, result)))]
pub fn removal_directory_worktree(
    root: &str,
    name: &str,
    ordinal: Option<u64>,
    observed: &str,
) -> bool {
    let mut expected = root.to_owned();
    expected.push_str("/.worktrees/");
    expected.push_str(name);
    matches!(ordinal, Some(number) if number > 0) && observed == expected.as_str()
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Debug, PartialEq, Eq)]
pub enum RemovalHomeError<E> {
    NotReady,
    Corrupt(E),
}

/// Rule — Absence of an attachment waits. A present attachment supplies the
/// exact identity or its original decode error.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures removal_home_identity_result(observed, result)))]
pub fn removal_home_identity<I, E>(
    observed: Option<Result<I, E>>,
) -> Result<I, RemovalHomeError<E>> {
    match observed {
        None => Err(RemovalHomeError::NotReady),
        Some(Ok(identity)) => Ok(identity),
        Some(Err(error)) => Err(RemovalHomeError::Corrupt(error)),
    }
}
