use cma_runtime::filesystem_rules::PathPart;
use cma_runtime::workspace_trash_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_trash_entry(legacy: bool) {
        let recover = trash_entry(b".publish-", false);
        let held = trash_entry(b".", false);
        assert(recover == TrashEntry::RecoverSharedMove && held == TrashEntry::Hold); // checks trash_entry_rule with workspace_trash_rules_client::check_trash_entry in workspace_trash_rules::trash_name_contract
        let ready = trash_entry(b"", legacy);
        assert(ready == TrashEntry::Ready);
    }

    pub fn check_entry_name_offset() {
        let isolated = trash_entry_name_offset(TrashEntry::Isolated);
        let held = trash_entry_name_offset(TrashEntry::Hold);
        assert(isolated == Some(9) && held.is_none()); // checks trash_entry_name_offset_rule with workspace_trash_rules_client::check_entry_name_offset in workspace_trash_rules::trash_name_contract
    }

    pub fn check_reclaim_permit() {
        let retained = reclaim_permit(TrashEntry::Isolated, Some(b"name"), b"name");
        let refused = reclaim_permit(TrashEntry::Ready, Some(b"name"), b"name");
        assert(retained == ReclaimPermit::Retain && refused == ReclaimPermit::Refuse); // checks reclaim_permit_rule with workspace_trash_rules_client::check_reclaim_permit in workspace_trash_rules::reclaim_permit_contract
        let renamed = reclaim_permit(TrashEntry::Ready, None, b"name");
        assert(renamed == ReclaimPermit::AuthorizeThenIsolate);
    }

    pub fn check_saved_trash_name(saved: Option<&[u8]>, name: &[u8]) {
        let exact = saved_trash_name_matches(Some(b"x"), b"x");
        let absent = saved_trash_name_matches(None, b"x");
        assert(exact && !absent); // checks saved_trash_name_rule with workspace_trash_rules_client::check_saved_trash_name in workspace_trash_rules::reclaim_permit_contract
        let result = saved_trash_name_matches(saved, name);
        assert(result ==> saved.is_some());
    }

    pub fn check_isolated_trash_name() {
        let empty = isolated_trash_name(b"");
        let short = isolated_trash_name(b"~");
        assert(!empty && !short); // checks isolated_trash_name_rule with workspace_trash_rules_client::check_isolated_trash_name in workspace_trash_rules::trash_name_contract
    }

    pub fn check_trash_permit_path(observed: &[PathPart], expected: &[PathPart]) {
        let root = [PathPart::Root];
        let child = [PathPart::Root, PathPart::Normal(b"a")];
        let exact = trash_permit_path_matches(&root, &root);
        let different = trash_permit_path_matches(&root, &child);
        assert(exact && !different); // checks trash_permit_path_rule with workspace_trash_rules_client::check_trash_permit_path in workspace_trash_rules::reclaim_permit_contract
        let result = trash_permit_path_matches(observed, expected);
        assert(result ==> observed@.len() == expected@.len());
    }

    pub fn check_trash_directory_identity(directory: bool, inode: u64, device: u64) {
        let exact = trash_directory_identity(true, (1, 2), (1, 2));
        let foreign = trash_directory_identity(true, (2, 2), (1, 2));
        assert(exact && !foreign); // checks trash_directory_identity_rule with workspace_trash_rules_client::check_trash_directory_identity in workspace_trash_rules::trash_identity_contract
        let result = trash_directory_identity(directory, (device, inode), (1, 2));
        assert(result ==> directory && device == 1 && inode == 2);
    }

    pub fn check_trash_mount_identity(mount: u64) {
        let exact = trash_mount_identity(8, 8);
        let foreign = trash_mount_identity(8, 9);
        assert(exact && !foreign); // checks trash_mount_identity_rule with workspace_trash_rules_client::check_trash_mount_identity in workspace_trash_rules::trash_identity_contract
        let result = trash_mount_identity(mount, 8);
        assert(result ==> mount == 8);
    }

    pub fn check_trash_digest(digest: &[u8]) {
        let zeros = [b'0'; 64];
        let at_limit = trash_digest_valid(&zeros);
        let too_short = trash_digest_valid(b"0123456789abcdef");
        assert(at_limit && !too_short); // checks trash_digest_rule with workspace_trash_rules_client::check_trash_digest in workspace_trash_rules::trash_name_contract
        let result = trash_digest_valid(digest);
        assert(result ==> digest@.len() == 64);
    }

    pub fn check_trash_authority(legacy: bool) {
        let qualified = trash_authority(true, legacy);
        let refused = trash_authority(false, false);
        assert(qualified == TrashAuthority::Qualified && refused == TrashAuthority::Refuse); // checks trash_authority_rule with workspace_trash_rules_client::check_trash_authority in workspace_trash_rules::reclaim_permit_contract
        let historical = trash_authority(false, true);
        assert(historical == TrashAuthority::ObserveHistorical);
    }

    pub fn check_workspace_trash_inventory_owner() {
        let owner = workspace_trash_inventory_owner(TrashInventoryLocation::Temporary, b"owner", b"owner");
        let foreign = workspace_trash_inventory_owner(TrashInventoryLocation::Temporary, b"owner", b"");
        assert(owner && !foreign); // checks workspace_trash_inventory_owner_rule with workspace_trash_rules_client::check_workspace_trash_inventory_owner in workspace_trash_rules::reclaim_permit_contract
    }

    pub fn check_trash_permit_inspection() {
        proof! { reveal_strlit(""); }
        let missing = trash_permit_inspection(None);
        let malformed = trash_permit_inspection(Some(""));
        assert(missing is Keep && malformed is Refuse); // checks trash_permit_inspection_rule with workspace_trash_rules_client::check_trash_permit_inspection in workspace_trash_rules::reclaim_permit_contract
    }

    pub fn check_trash_permit_cleanup() {
        let retained = trash_permit_cleanup(IsolatedPathObservation::Present);
        let removed = trash_permit_cleanup(IsolatedPathObservation::Absent);
        assert(retained == TrashPermitCleanup::Retain && removed == TrashPermitCleanup::Remove); // checks trash_permit_cleanup_rule with workspace_trash_rules_client::check_trash_permit_cleanup in workspace_trash_rules::reclaim_permit_contract
    }

    pub fn check_trash_isolation_target() {
        let isolated = trash_isolation_target(TrashEntry::Isolated);
        let held = trash_isolation_target(TrashEntry::Hold);
        assert(isolated == TrashIsolationTarget::Existing && held == TrashIsolationTarget::Refuse); // checks trash_isolation_target_rule with workspace_trash_rules_client::check_trash_isolation_target in workspace_trash_rules::trash_name_contract
    }

    pub fn check_trash_historical_source() {
        let found = trash_historical_source(Some(7u64));
        let missing = trash_historical_source::<u64>(None);
        assert(found == TrashHistoricalSource::SyncParent(7u64) && missing is Keep); // checks trash_historical_source_rule with workspace_trash_rules_client::check_trash_historical_source in workspace_trash_rules::reclaim_permit_contract
    }

    pub fn check_historical_parent_observed() {
        let found = historical_parent_observed(Some(7u64));
        let missing = historical_parent_observed::<u64>(None);
        assert(found && !missing); // checks historical_parent_observed_rule with workspace_trash_rules_client::check_historical_parent_observed in workspace_trash_rules::reclaim_plan_contract
    }

    pub fn check_reclaim_preparation() {
        use ReclaimPreparation::*;
        let ready = reclaim_preparation(ReclaimPermit::AuthorizeThenIsolate);
        let retained = reclaim_preparation(ReclaimPermit::Retain);
        let refused = reclaim_preparation(ReclaimPermit::Refuse);
        assert(ready.is_ok() && ready.unwrap()@[0] == AuthorizeOriginal && ready.unwrap()@[1] == IsolateAndAuthorize && ready.unwrap()@[2] == SavePermit && retained.is_ok() && retained.unwrap()@[2] == Skip && refused.is_err()); // checks reclaim_preparation_rule with workspace_trash_rules_client::check_reclaim_preparation in workspace_trash_rules::reclaim_plan_contract
    }
    pub fn check_trash_last_separator(name: &[u8]) {
        let actual = trash_last_separator(name);
        assert(actual.is_some() ==> actual.unwrap() < name@.len()
            && name@[actual.unwrap() as int] == b'-');
        let example = [b'x', b'-', b'y'];
        let absent_example: [u8; 0] = [];
        let last = trash_last_separator(&example);
        let absent = trash_last_separator(&absent_example);
        assert(last == Some(1) && absent.is_none()); // checks trash_last_separator_rule with workspace_trash_rules_client::check_trash_last_separator in workspace_trash_rules::trash_name_contract
    }

    pub fn check_trash_log_operation(name: &[u8]) {
        let malformed = [b'x'];
        let result = trash_log_operation(name);
        let unchanged = trash_log_operation(&malformed);
        assert(unchanged == 0 && (cma_runtime::enforcement::matches_at(name@, b"~artifact-"@, 0) ==> result == 10)); // checks trash_log_operation_rule with workspace_trash_rules_client::check_trash_log_operation in workspace_trash_rules::trash_name_contract
    }
    pub fn check_trash_sweep_budget() {
        let ready = trash_sweep_has_budget(7, 8);
        let at_limit = trash_sweep_has_budget(8, 8);
        let zero = trash_sweep_has_budget(0, 0);
        assert(ready && !at_limit && !zero); // checks trash_sweep_budget_rule with workspace_trash_rules_client::check_trash_sweep_budget in workspace_trash_rules::trash_sweep_contract
    }

    pub fn check_trash_sweep_count() {
        let removed = trash_sweep_count(1, 3, true);
        let retained = trash_sweep_count(1, 3, false);
        assert(removed == 2 && retained == 1); // checks trash_sweep_count_rule with workspace_trash_rules_client::check_trash_sweep_count in workspace_trash_rules::trash_sweep_contract
    }

    pub fn check_trash_sweeper_shutdown() {
        let open = trash_sweeper_stops(Ok::<(), u8>(()), false);
        let signalled = trash_sweeper_stops(Ok::<(), u8>(()), true);
        let closed = trash_sweeper_stops(Err(7u8), false);
        assert(!open && signalled && closed); // checks trash_sweeper_shutdown_rule with workspace_trash_rules_client::check_trash_sweeper_shutdown in workspace_trash_rules::trash_sweep_contract
    }
    pub fn check_trash_reclaim_effects() {
        use TrashReclaimEffect::*;
        let effects = trash_reclaim_effects(1u8, 2u8, 3u8, (7, 9), 5);
        assert(effects@[0] == SyncPermitParent(1) && effects@[1] == ValidateTree(2, 7, 5) && effects@[2] == RecheckEntry(2, 7, 9, 5) && effects@[3] == RemoveTree(2) && effects@[4] == RemovePermit(3)); // checks trash_reclaim_effects_rule with workspace_trash_rules_client::check_trash_reclaim_effects in workspace_trash_rules::trash_reclaim_effect_contract
    }

    pub fn check_trash_cleanup_component(name: &str) {
        let permit = trash_cleanup_component(Some(name));
        let absent = trash_cleanup_component(None);
        assert(permit.is_ok() && permit.unwrap()@ == name@ && absent.is_err()); // checks trash_cleanup_component_rule with workspace_trash_rules_client::check_trash_cleanup_component in workspace_trash_rules::trash_reclaim_effect_contract
    }
}
