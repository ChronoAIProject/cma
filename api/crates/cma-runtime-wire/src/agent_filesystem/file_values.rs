#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("file_values_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PlatformPath {
    Absolute,
    NonNormalComponent,
    RelativeNormal { unchanged: bool },
}

// Rule — Accept text containing no Unicode control scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == file_control_free_rule(text@)))]
pub fn control_free(text: &str) -> bool {
    let mut scalars = text.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant file_control_free_prefix(
            text@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars),
        ),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return true;
        };
        // Unicode General Category Cc consists of these two ranges.
        if matches!(scalar, '\0'..='\u{1f}' | '\u{7f}'..='\u{9f}') {
            return false;
        }
    }
}

// Rule — Accept empty root or bounded bytes without NUL or backslash when the platform reports a normal relative path with unchanged text.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires file_path_probe_ready(bytes@, platform_path),
    ensures file_path_value_rule(bytes@, platform_path, result),
))]
pub fn path_value(bytes: &[u8], platform_path: impl FnOnce() -> PlatformPath) -> bool {
    if bytes.len() > 1_024
        || !bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(clean: bool => ensures clean == (*byte != 0)))]
            |byte| *byte != 0,
        )
        || !bytes.iter().all(
            #[cfg_attr(verus_keep_ghost, verus_spec(clean: bool => ensures clean == (*byte != b'\\')))]
            |byte| *byte != b'\\',
        )
    {
        return false;
    }
    bytes.is_empty()
        || matches!(
            platform_path(),
            PlatformPath::RelativeNormal { unchanged: true }
        )
}

// Rule — Reject empty slash-delimited components and components consisting of a single dot.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == file_slash_spelling_rule(bytes@)))]
pub fn strict_slash_spelling(bytes: &[u8]) -> bool {
    let len = bytes.len();
    if len == 0 {
        return false;
    }
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            len == bytes@.len(),
            0 < len,
            index <= len,
            forall |i: int| 0 <= i < index && (i == 0 || bytes@[i - 1] == b'/') ==> {
                let byte = #[trigger] bytes@[i];
                byte != b'/' && (byte != b'.' || (i + 1 < len && bytes@[i + 1] != b'/'))
            },
        decreases len - index
    ))]
    while index < len {
        // Slash and dot are single-byte ASCII and cannot occur inside a UTF-8 scalar.
        if (index == 0 || bytes[index - 1] == b'/')
            && (bytes[index] == b'/'
                || (bytes[index] == b'.' && (index + 1 == len || bytes[index + 1] == b'/')))
        {
            return false;
        }
        index += 1;
    }
    bytes[len - 1] != b'/'
}

// Rule — Return the index of the last slash, or no index when the path has no slash.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures last_file_slash_rule(bytes@, result)))]
pub fn last_file_slash(bytes: &[u8]) -> Option<usize> {
    let mut end = bytes.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            end <= bytes@.len(),
            forall |index: int| end <= index < bytes@.len() ==> #[trigger] bytes@[index] != b'/',
        decreases end
    ))]
    while end > 0 {
        end -= 1;
        if bytes[end] == b'/' {
            return Some(end);
        }
    }
    None
}

// Rule — A nonblank leaf has at least one non-whitespace Unicode scalar.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures result == file_leaf_nonblank_rule(name@)))]
pub fn file_leaf_nonblank(name: &str) -> bool {
    let mut scalars = name.chars();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant file_leaf_blank_prefix(name@, vstd::std_specs::iter::IteratorSpec::remaining(&scalars)),
        decreases vstd::std_specs::iter::IteratorSpec::remaining(&scalars).len()
    ))]
    loop {
        let Some(scalar) = scalars.next() else {
            return false;
        };
        if !scalar.is_whitespace() {
            return true;
        }
    }
}

// Rule — Require a nonempty source, admitted paths and slash spelling, equal parents, distinct paths, and a nonblank destination leaf of at most 255 bytes without control scalars.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    requires file_rename_probes_ready(
        source, admissible_paths,
    ),
    ensures file_rename_value_rule(
        source, destination, parents, name, admissible_paths, result,
    ),
))]
pub fn rename_value(
    source: &str,
    destination: &str,
    parents: (&str, &str),
    name: &str,
    admissible_paths: impl FnOnce() -> bool,
) -> bool {
    let source_bytes = source.as_bytes();
    !source_bytes.is_empty()
        && admissible_paths()
        && strict_slash_spelling(source_bytes)
        && strict_slash_spelling(destination.as_bytes())
        && parents.0 == parents.1
        && source != destination
        && file_leaf_nonblank(name)
        && {
            let name_bytes = name.as_bytes();
            name_bytes.len() <= 255 && control_free(name)
        }
}
