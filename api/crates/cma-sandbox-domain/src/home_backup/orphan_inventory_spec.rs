verus! {

pub open spec fn orphan_inventory_restart_rule(error: &HomeBackupError) -> bool {
    match *error {
        HomeBackupError::Conflict => true,
        HomeBackupError::Invalid(_) => true,
        HomeBackupError::Exhausted => false,
        HomeBackupError::Unavailable => false,
        HomeBackupError::CommitUnknown => false,
    }
}

}
