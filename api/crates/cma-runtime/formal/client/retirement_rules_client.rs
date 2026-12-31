use cma_runtime::retirement_rules::*;
use vstd::prelude::*;

verus! {
    pub fn check_version() {
        let old = transfer_version_allowed(Version::Legacy);
        assert(old); // checks transfer_version_rule as transfer-version with retirement_rules_client::check_version in retirement_rules::archive_transfer_contract
        let indexed = transfer_version_allowed(Version::Indexed);
        let collection = transfer_version_allowed(Version::Collection);
        let bounded = transfer_version_allowed(Version::Bounded);
        assert(indexed && !collection && !bounded);
    }

    pub fn check_proof(records: u32) {
        let good = &[b'a'; 64];
        assert forall|i: int| 0 <= i < 64 implies #[trigger] good@[i] == b'a' by {}
        let allowed = valid_transfer_proof(good, good, good, records);
        assert(allowed <==> 1 <= records <= 65_536); // checks transfer_proof_rule as transfer-proof with retirement_rules_client::check_proof in retirement_rules::archive_transfer_contract
        let last = valid_transfer_proof(good, good, good, 65_536);
        assert(last);
        let malformed = valid_transfer_proof(good, b"a", good, 1);
        assert(!malformed);
    }

    pub fn check_transfer_steps() {
        let restore = transfer_steps(Direction::RestoreHeld);
        assert(restore@ == seq![Some(TransferStep::WriteCompletion(false)), Some(TransferStep::VisitSources), None]); // checks transfer_step_rule as transfer-steps with retirement_rules_client::check_transfer_steps in retirement_rules::archive_transfer_contract
        let deactivate = transfer_steps(Direction::Deactivate);
        assert(deactivate@ == seq![Some(TransferStep::WriteCompletion(false)), Some(TransferStep::VisitSources), Some(TransferStep::WriteCompletion(true))]);
    }

    pub fn check_single_write(changed: usize) {
        let result = single_write(changed);
        assert(result <==> changed == 1); // checks single_write_rule as retirement-single-write with retirement_rules_client::check_single_write in retirement_rules::archive_transfer_contract
        let one = single_write(1);
        let none = single_write(0);
        let duplicate = single_write(2);
        assert(one && !none && !duplicate);
    }

    pub fn check_scope_column(table: InventoryTable) {
        let column = scope_column(table);
        assert(column == Some(ScopeColumn::Pending) <==> table is Operations); // checks scope_column_rule as scope-column with retirement_rules_client::check_scope_column in retirement_rules::inventory_scope_contract
        let processes = scope_column(InventoryTable::Processes);
        let cleanup = scope_column(InventoryTable::Cleanup);
        assert(processes == Some(ScopeColumn::Processes) && cleanup is None);
    }

    pub fn check_operation_counts(status: i64, normal: bool) {
        let counts = operation_counts(status, normal);
        assert(counts.0 == if status < 2 { 0i64 } else { 1i64 }); // checks operation_counts_rule as operation-counts with retirement_rules_client::check_operation_counts in retirement_rules::inventory_scope_contract
        assert(counts.0 + counts.1 == 1 && (!normal ==> counts.2 == 0));
        let pending = operation_counts(1, true);
        let terminal = operation_counts(2, true);
        assert(pending == (0, 1, 1) && terminal == (1, 0, 0));
    }

    pub fn check_scope_change(next: &[u8]) {
        let first = scope_changed(None, next);
        assert(!first);
        let seen: &[u8] = &[7u8];
        let new_key: &[u8] = &[8u8];
        assert(seen@[0] == 7 && new_key@[0] == 8);
        proof {
            use cma_runtime::enforcement::same_bytes;
            if same_bytes(seen@, new_key@) {
                assert forall|i: int| 0 <= i < new_key@.len()
                    implies #[trigger] new_key@[i] == seen@[i] by {
                        assert(seen@[0 + i] == new_key@[i]);
                    }
                assert(new_key@[0] == seen@[0]);
            }
        }
        let different = scope_changed(Some(seen), new_key);
        assert(different); // checks scope_change_rule as scope-change with retirement_rules_client::check_scope_change in retirement_rules::inventory_scope_contract
        let retained = scope_changed(Some(next), next);
        assert(!retained);
        let same = scope_changed(Some(&[7u8]), &[7u8]);
        assert(!same);
    }

    pub fn check_scope_total(total: i64) {
        let missing = scope_total_matches(None, total);
        assert(missing <==> total == 0); // checks scope_total_rule as scope-total with retirement_rules_client::check_scope_total in retirement_rules::inventory_scope_contract
        let equal = scope_total_matches(Some(5), 5);
        let mismatch = scope_total_matches(Some(0), 1);
        assert(equal && !mismatch);
    }

    pub fn check_add_units(total: i64, value: i64) {
        let sum = add_units(total, value);
        assert(sum is Some <==> value >= 0 && total as int + value as int <= i64::MAX); // checks add_units_rule as add-accounting-units with retirement_rules_client::check_add_units in retirement_rules::inventory_scope_contract
        let last = add_units(i64::MAX - 1, 1);
        let overflow = add_units(i64::MAX, 1);
        let negative = add_units(8, -1);
        assert(last == Some(i64::MAX) && overflow is None && negative is None);
    }

    pub fn check_accounting() {
        let totals = [3, 8, 4, 7];
        let context = [29, 14_155_776, 8, 4, 7];
        let valid = accounting_matches(totals, context, [1, 2], [1, 2], false);
        assert(valid);
        let swapped = accounting_matches(totals, context, [1, 2], [2, 1], false);
        assert(!swapped); // checks accounting_rule as inventory-accounting with retirement_rules_client::check_accounting in retirement_rules::inventory_scope_contract
        let pending = accounting_matches(totals, context, [1, 2], [1, 2], true);
        assert(!pending);
    }

    pub fn check_reservation(skill: bool, present: bool, existing: Option<bool>) {
        let plan = historical_reservation(skill, present, existing);
        assert(plan.pending <==> present || existing != Some(true)); // checks historical_reservation_rule as historical-reservation with retirement_rules_client::check_reservation in retirement_rules::historical_sample_contract
        let covered = historical_reservation(false, false, Some(true));
        let fresh = historical_reservation(false, true, None);
        assert(covered.steps@ == seq![Some(ReservationStep::Cleanup(CleanupChange::Consume)), Some(ReservationStep::Record(CleanupChange::Consume)), None] && !covered.pending);
        assert(fresh.steps@ == seq![Some(ReservationStep::Cleanup(CleanupChange::Insert(true))), Some(ReservationStep::Record(CleanupChange::Insert(true))), Some(ReservationStep::IncrementPending)] && fresh.pending);
    }

    pub fn check_reservation_bytes() {
        let inserted = historical_reservation_bytes(CleanupChange::InsertParent, 1);
        assert(inserted == 9_437_184); // checks historical_bytes_rule as historical-reservation-bytes with retirement_rules_client::check_reservation_bytes in retirement_rules::historical_sample_contract
        let unchanged = historical_reservation_bytes(CleanupChange::InsertParent, 0);
        let covered = historical_reservation_bytes(CleanupChange::Consume, 0);
        assert(unchanged == 4_718_592 && covered == 0);
    }

    pub fn check_historical_finish() {
        let normal = historical_finish_steps(true);
        assert(normal@ == seq![Some(HistoricalFinish::RecordTerminal), Some(HistoricalFinish::ReleasePending), Some(HistoricalFinish::RemoveEmptyScope)]); // checks historical_finish_rule as historical-finish with retirement_rules_client::check_historical_finish in retirement_rules::historical_sample_contract
        let covered = historical_finish_steps(false);
        assert(covered@ == seq![Some(HistoricalFinish::RecordTerminal), None, Some(HistoricalFinish::RemoveEmptyScope)]);
    }
}

verus! {
    pub fn check_accounting_row(scope: &[u8]) {
        use AccountingStep::*;
        let steps = accounting_steps(AccountingRow::Operation { scope, status: 1, normal: true });
        assert(steps@ == seq![Some(Operation), Some(Terminal(0)), Some(Reserve(1)), Some(Pending(1)), Some(Scope { key: scope, value: 1, table: InventoryTable::Operations })]); // checks accounting_row_rule as accounting-row with retirement_rules_client::check_accounting_row in retirement_rules::inventory_scope_contract
        let closed = accounting_steps(AccountingRow::Operation { scope, status: 2, normal: true });
        assert(closed@[2] == Some(Reserve(0)) && closed@[3] == Some(Pending(0)));
        let process = accounting_steps(AccountingRow::Process { scope });
        assert(process@[1] == Some(Scope { key: scope, value: 1, table: InventoryTable::Processes }));
    }
}
