use crate::lifecycle_metadata::rules::lifecycle_record_check_defined;

verus! {

#[verifier::prophetic]
pub open spec fn checkpoint_epoch_defined<
    'a, Record, Epoch: Fn(&'a Record) -> u64,
>(record: &'a Record, epoch: Epoch) -> bool {
    &&& epoch.requires((record,))
    &&& exists |value: u64| #[trigger] epoch.ensures((record,), value)
    &&& forall |first: u64, second: u64|
        #[trigger] epoch.ensures((record,), first) && #[trigger] epoch.ensures((record,), second)
            ==> first == second
}

#[verifier::prophetic]
pub open spec fn checkpoint_history_defined<
    'a, Record,
    Validate: Fn(&'a Record) -> Result<(), SandboxModelError>,
    Epoch: Fn(&'a Record) -> u64,
>(
    latest: Option<&'a Record>, previous: Option<&'a Record>,
    validate: Validate, epoch: Epoch,
) -> bool {
    &&& (latest is Some ==> lifecycle_record_check_defined(latest->0, validate))
    &&& (latest is Some && previous is Some && validate.ensures((latest->0,), Ok(()))
        ==> lifecycle_record_check_defined(previous->0, validate))
    &&& (latest is Some && previous is Some
        && validate.ensures((latest->0,), Ok(())) && validate.ensures((previous->0,), Ok(()))
        ==> checkpoint_epoch_defined(latest->0, epoch) && checkpoint_epoch_defined(previous->0, epoch))
}

#[verifier::prophetic]
pub open spec fn checkpoint_history_rule<
    'a, Record,
    Validate: Fn(&'a Record) -> Result<(), SandboxModelError>,
    Epoch: Fn(&'a Record) -> u64,
>(
    latest: Option<&'a Record>, previous: Option<&'a Record>, validate: Validate, epoch: Epoch,
    result: Result<(), SandboxModelError>,
) -> bool {
    let invalid = Err(SandboxModelError::InvalidValue { field: "sandbox.checkpoint" });
    if latest is None {
        result == if previous is Some { invalid } else { Ok(()) }
    } else if !validate.ensures((latest->0,), Ok(())) {
        result is Err && validate.ensures((latest->0,), result)
    } else if previous is None {
        result == Ok(())
    } else if !validate.ensures((previous->0,), Ok(())) {
        result is Err && validate.ensures((previous->0,), result)
    } else {
        exists |old: u64, new: u64|
            #[trigger] epoch.ensures((previous->0,), old) && #[trigger] epoch.ensures((latest->0,), new)
                && result == if old < new { Ok(()) } else { invalid }
    }
}

#[verifier::prophetic]
pub open spec fn checkpoint_publication_observations_defined<
    'a, Record, Equal: FnOnce(&'a Record, &'a Record) -> bool, Epoch: Fn(&'a Record) -> u64,
>(
    latest: Option<&'a Record>, incoming: &'a Record, equal: Equal, epoch: Epoch,
) -> bool {
    if latest is Some {
        let pair = (latest->0, incoming);
        &&& equal.requires(pair)
        &&& (equal.ensures(pair, false) != equal.ensures(pair, true))
        &&& (equal.ensures(pair, false)
            ==> checkpoint_epoch_defined(latest->0, epoch) && checkpoint_epoch_defined(incoming, epoch))
    } else {
        true
    }
}

#[verifier::prophetic]
pub open spec fn checkpoint_publication_permission_rule<
    'a, Record, Equal: FnOnce(&'a Record, &'a Record) -> bool, Epoch: Fn(&'a Record) -> u64,
>(
    latest: Option<&'a Record>, incoming: &'a Record, equal: Equal, epoch: Epoch,
    result: Result<bool, SandboxModelError>,
) -> bool {
    if latest is None {
        result == Ok(false)
    } else if equal.ensures((latest->0, incoming), true) {
        result == Ok(true)
    } else {
        exists |old: u64, replacement: u64|
            #[trigger] epoch.ensures((latest->0,), old)
                && #[trigger] epoch.ensures((incoming,), replacement)
                && result == if old < replacement { Ok(false) } else {
                    Err(SandboxModelError::InvalidValue { field: "sandbox.checkpoint" })
                }
    }
}

pub open spec fn checkpoint_evictions_rule<Record>(
    previous: Option<Record>, latest: Option<Record>, evicted: Seq<Record>,
) -> bool {
    let first = match previous {
        Some(record) => seq![record],
        None => seq![],
    };
    let second = match latest {
        Some(record) => seq![record],
        None => seq![],
    };
    evicted =~= first + second
}

}
