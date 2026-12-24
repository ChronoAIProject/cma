//! Definitions that move to `cma-operation-runner`.

use super::*;

pub(super) struct AdmittedScope {
    pub(super) session_id: Document,
    pub(super) first_permit_id: Option<u64>,
    pub(super) members: BTreeMap<String, Option<u64>>,
}

impl AdmittedScope {
    pub(super) fn from_permits(session_id: Document, permits: &[MemberPermit]) -> Self {
        Self {
            session_id,
            first_permit_id: permits.first().and_then(MemberPermit::diagnostic_id),
            members: permits
                .iter()
                .map(|permit| (permit.member().to_owned(), permit.diagnostic_id()))
                .collect(),
        }
    }
}

pub(in super::super) fn session_is_admitted_for(session: &Document, member: &str) -> bool {
    ADMITTED_SESSION
        .try_with(|scope| scope.session_id == *session && scope.members.contains_key(member))
        .unwrap_or(false)
}
