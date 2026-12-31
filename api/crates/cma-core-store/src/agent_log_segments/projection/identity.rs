#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("identity_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ProjectionHead<'a> {
    pub agent: &'a str,
    pub incarnation: &'a str,
    pub evidence_generation: &'a str,
    pub last: i64,
    pub revision: i64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct StoredProjection<'a> {
    pub head: ProjectionHead<'a>,
    pub format: i64,
    pub record_through: u64,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub enum ProjectionRead {
    Foreign,
    Inconsistent { through: i64, expected: i64 },
    Current { through: i64, expected: i64 },
}

/// Select the lag observation and acceptance from the original stored coordinates.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures projection_read_identity_rule(head, stored, result),
))]
pub fn plan_projection_read(
    head: ProjectionHead<'_>,
    stored: StoredProjection<'_>,
) -> ProjectionRead {
    let observed = stored.head;
    if observed.agent != head.agent || observed.incarnation != head.incarnation {
        return ProjectionRead::Foreign;
    }
    if stored.format == 1
        && observed.evidence_generation == head.evidence_generation
        && observed.last == head.last
        && observed.revision == head.revision
        && head.last >= 0
        && stored.record_through == head.last as u64
    {
        ProjectionRead::Current {
            through: observed.last,
            expected: head.last,
        }
    } else {
        ProjectionRead::Inconsistent {
            through: observed.last,
            expected: head.last,
        }
    }
}
