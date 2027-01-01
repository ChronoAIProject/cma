//! Selection from the provider rows matching one requested ID or slug.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("service_connection_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub enum ConnectionSource {
    Personal,
    Organization { allowed: bool },
    Unspecified,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct ConnectionCandidate {
    pub exact_id: bool,
    pub source: ConnectionSource,
    pub active: bool,
}

/// The selected index is relative to the matching rows in provider order.
/// An inactive personal row blocks fallback only when present. NyxID omits
/// disabled personal rows, so the first organization row can still win.
/// Key issuance delegates organization authority to the provider scope plan.
// Rule — Prefer exact ID, personal, organization, then unspecified. Keep the first tie and refuse an inactive winner without fallback.
#[cfg_attr(verus_keep_ghost, verus_spec(result =>
    ensures service_connection_rule(rows@, for_key, result)
))]
pub fn select_service_connection(rows: &[ConnectionCandidate], for_key: bool) -> Option<usize> {
    // Scan backwards so each assignment leaves the first row of its kind.
    let mut exact = None;
    let mut personal = None;
    let mut organization = None;
    let mut i = rows.len();
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            i <= rows.len(),
            first_connection(rows@, i as int, 0, exact),
            first_connection(rows@, i as int, 1, personal),
            first_connection(rows@, i as int, 2, organization),
        decreases i,
    ))]
    while i > 0 {
        i -= 1;
        let row = rows[i];
        if row.exact_id {
            exact = Some(i);
        } else {
            match row.source {
                ConnectionSource::Personal => personal = Some(i),
                ConnectionSource::Organization { .. } => organization = Some(i),
                ConnectionSource::Unspecified => {}
            }
        }
    }
    let best = match (exact, personal, organization) {
        (Some(index), _, _) => index,
        (_, Some(index), _) => index,
        (_, _, Some(index)) => index,
        _ if rows.is_empty() => return None,
        _ => 0,
    };
    if !rows[best].active {
        return None;
    }
    match rows[best].source {
        ConnectionSource::Personal => Some(best),
        ConnectionSource::Organization { allowed: true } => Some(best),
        _ if for_key => Some(best),
        _ => None,
    }
}
