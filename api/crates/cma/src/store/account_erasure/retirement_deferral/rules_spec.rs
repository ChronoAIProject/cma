verus! {

/// A runtime, a suspended runtime or an unreleased home is left.
pub open spec fn anything_remains(remains: Remains) -> bool {
    remains.runtime || remains.suspended_runtime || remains.home || remains.superseded_home
}

/// The archive is asked only for a retired Sandbox without remains. Then it has exactly one answer.
#[verifier::prophetic]
pub open spec fn archive_is_readable<A: FnOnce() -> bool>(remains: Remains, archive: A) -> bool {
    remains.retired && !anything_remains(remains) ==> {
        &&& archive.requires(())
        &&& forall|one: bool, two: bool| #[trigger] archive.ensures((), one)
            && #[trigger] archive.ensures((), two) ==> one == two
    }
}

#[verifier::prophetic]
pub open spec fn erasure_removal_rule<A: FnOnce() -> bool>(
    remains: Remains, archive: A, hold: Option<RemovalHold>,
) -> bool {
    match hold {
        Some(RemovalHold::Open) => !remains.retired,
        Some(RemovalHold::Remains) => remains.retired && anything_remains(remains),
        Some(RemovalHold::Archive) => remains.retired && !anything_remains(remains)
            && archive.ensures((), true),
        None => remains.retired && !anything_remains(remains) && archive.ensures((), false),
    }
}


pub open spec fn erasure_home_release_rule(releases: Seq<bool>, unreleased: bool) -> bool {
    unreleased == (exists |i: int| 0 <= i < releases.len() && !#[trigger] releases[i])
}

}
