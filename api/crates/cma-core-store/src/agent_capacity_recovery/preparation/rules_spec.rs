verus! {

pub open spec fn recovery_fresh_admission_rule<T>(commit: RecoveryCommit<Option<T>>, fresh: RecoveryCommit<T>) -> bool {
    match fresh {
        RecoveryCommit::Recorded(admitted) => commit == RecoveryCommit::Recorded(Some(admitted)),
        RecoveryCommit::KnownAbort => commit is KnownAbort,
        RecoveryCommit::Unknown => commit is Unknown || commit == RecoveryCommit::Recorded(None::<T>),
    }
}

pub open spec fn recovery_staging_permit_rule<P>(legacy: bool, permit: Option<P>, staged: Result<Option<P>, NoSlot>) -> bool {
    match staged {
        Ok(Some(granted)) => legacy && permit == Some(granted),
        Ok(None) => !legacy,
        Err(_) => legacy && permit is None,
    }
}

} // verus!
