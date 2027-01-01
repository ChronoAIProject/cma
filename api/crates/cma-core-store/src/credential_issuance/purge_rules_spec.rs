verus! {

pub open spec fn credential_purge_keys_rule(current: bool, pending: bool, revocations: usize, owed: bool) -> bool {
    !owed == (!current && !pending && revocations == 0)
}

pub open spec fn credential_purge_marker_rule(marker: IssuanceMarker, marked: Option<bool>) -> bool {
    marked == match marker {
        IssuanceMarker::Missing => Some(false),
        IssuanceMarker::Int64(count) => if 0 < count { Some(true) } else { None },
        IssuanceMarker::Other => None,
    }
}

pub open spec fn credential_purge_issuance_rule(marked: bool, issuance: PurgeIssuance, owed: bool) -> bool {
    !owed == match issuance {
        PurgeIssuance::Missing => !marked,
        PurgeIssuance::Unreadable => false,
        PurgeIssuance::Stored { own, managed, state, receipt } =>
            marked && own && managed && (state == IssuanceState::Accepted || receipt),
    }
}

pub open spec fn credential_purge_rows_rule(credential: bool, revocation: bool, owed: bool) -> bool {
    !owed == (!credential && !revocation)
}

}
