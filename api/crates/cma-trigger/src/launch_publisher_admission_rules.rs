//! Exact retained publisher authority for a new Agent effect.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("launch_publisher_admission_rules_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum PublisherRevisionField<'a> {
    Absent,
    Text(&'a str),
    Number(u64),
    Flag(bool),
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct PublisherRevisionView<'a> {
    pub trigger: &'a str,
    pub public: &'a str,
    pub owner: &'a str,
    pub revision: u32,
    pub digest: &'a str,
    pub published_at: &'a str,
    pub publisher_deleted: bool,
    pub content: Vec<PublisherRevisionField<'a>>,
}

// Rule — The definition must have the Launch's exact Trigger and public ID.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_admission_definition_result(trigger, public, stored_trigger, stored_public, result)))]
pub fn publisher_admission_definition(
    trigger: &str,
    public: &str,
    stored_trigger: &str,
    stored_public: Option<&str>,
) -> bool {
    trigger == stored_trigger && stored_public == Some(public)
}

// Rule — An admitted digest selects the last matching retained revision.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_admission_revision_index_result(digests, requested, result)))]
pub fn publisher_admission_revision_index(digests: &[&str], requested: &str) -> Option<usize> {
    let mut end = digests.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant end <= digests.len(), forall|i: int| end <= i < digests.len() ==> (#[trigger] digests@[i])@ != requested@,
        decreases end,
    ))]
    while end > 0 {
        end -= 1;
        if digests[end] == requested {
            return Some(end);
        }
    }
    None
}

// Rule — A new Agent requires an un-erased immutable revision matching every
// field of the definition's selected revision, in its original field order.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures publisher_admission_authority_result(expected, observed, result)))]
pub fn publisher_admission_authority(
    expected: &PublisherRevisionView<'_>,
    observed: &PublisherRevisionView<'_>,
) -> bool {
    if observed.publisher_deleted
        || expected.publisher_deleted != observed.publisher_deleted
        || expected.trigger != observed.trigger
        || expected.public != observed.public
        || expected.owner != observed.owner
        || expected.revision != observed.revision
        || expected.digest != observed.digest
        || expected.published_at != observed.published_at
        || expected.content.len() != observed.content.len()
    {
        return false;
    }
    use PublisherRevisionField::{Absent, Flag, Number, Text};
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant index <= expected.content.len(), expected.content.len() == observed.content.len(),
            forall|i: int| 0 <= i < index ==>
                publisher_revision_field_value(#[trigger] expected.content@[i]) == publisher_revision_field_value(observed.content@[i]),
        decreases expected.content.len() - index,
    ))]
    while index < expected.content.len() {
        let equal = match (expected.content[index], observed.content[index]) {
            (Absent, Absent) => true,
            (Flag(left), Flag(right)) => left == right,
            (Number(left), Number(right)) => left == right,
            (Text(left), Text(right)) => left == right,
            _ => false,
        };
        if !equal {
            return false;
        }
        index += 1;
    }
    true
}
