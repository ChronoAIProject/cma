//! Select exact retained migration authority witnesses from decoded observations.

#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("ledger_import_authority_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityPresence {
    Present,
    Absent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthorityRole {
    LatestPresent,
    FirstAbsent,
    LatestAbsent,
}

#[cfg_attr(verus_keep_ghost, verus_verify)]
#[derive(Clone, Copy)]
pub struct AuthorityObservation {
    pub source: usize,
    pub fence: u64,
    pub presence: AuthorityPresence,
}

// Rule — Return the source index with the fence and tie order required by its role.
#[cfg_attr(verus_keep_ghost, verus_spec(source =>
    ensures authority_witness_rule(observations@, role, source),
))]
pub fn authority_witness(
    observations: &[AuthorityObservation],
    role: AuthorityRole,
) -> Option<usize> {
    let mut winner = None::<usize>;
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= observations@.len(),
            authority_selection(observations@, index, role, winner),
        decreases observations@.len() - index,
    ))]
    while index < observations.len() {
        let row = observations[index];
        let eligible = matches!(
            (role, row.presence),
            (AuthorityRole::LatestPresent, AuthorityPresence::Present)
                | (
                    AuthorityRole::FirstAbsent | AuthorityRole::LatestAbsent,
                    AuthorityPresence::Absent
                )
        );
        if eligible {
            let replace = match winner {
                Some(prior) if matches!(role, AuthorityRole::FirstAbsent) => {
                    row.fence < observations[prior].fence
                }
                Some(prior) => row.fence >= observations[prior].fence,
                None => true,
            };
            if replace {
                winner = Some(index);
            }
        }
        index += 1;
    }
    let source = match winner {
        Some(index) => Some(observations[index].source),
        None => None,
    };
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        assert(observations@.len() == index);
        assert(authority_selection(observations@, observations@.len() as usize, role, winner));
        assert(authority_witness_rule(observations@, role, source));
    }
    source
}

// Rule — Read each prior inventory source at most once during a fold.
#[cfg_attr(verus_keep_ghost, verus_spec(first =>
    ensures authority_source_rule(prior@, source, first),
))]
pub fn authority_new_source<T>(prior: &[(usize, T)], source: usize) -> bool {
    let mut index = 0;
    #[cfg_attr(verus_keep_ghost, verus_spec(
        invariant
            index <= prior@.len(),
            forall|i: int| 0 <= i < index ==> (#[trigger] prior@[i]).0 != source,
        decreases prior@.len() - index,
    ))]
    while index < prior.len() {
        if prior[index].0 == source {
            return false;
        }
        index += 1;
    }
    true
}
