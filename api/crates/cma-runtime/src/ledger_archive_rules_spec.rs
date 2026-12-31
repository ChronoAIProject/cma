use crate::checkpoint_layout::checkpoint_name_order_rule;
use crate::enforcement::same_bytes;

verus! {
    pub open spec fn ledger_archive_entry_rule(name: Seq<u8>, entry: ArchiveEntry) -> bool {
        let invalid = name.len() == 0 || same_bytes(name, b"."@) || same_bytes(name, b".."@)
            || (exists|i: int| 0 <= i < name.len() && #[trigger] name[i] == b'/');
        let completion = same_bytes(name, b"ready.json"@) || same_bytes(name, b"sealed.json"@);
        &&& (entry is Invalid <==> invalid)
        &&& (entry is Completion <==> !invalid && completion)
        &&& (entry is Ordinary <==> !invalid && !completion)
    }

    pub open spec fn ledger_archive_open_rule(fd: i32, opened: Option<i32>) -> bool {
        &&& (opened is Some <==> fd >= 0)
        &&& (opened is Some ==> opened == Some(fd))
    }

    pub open spec fn ledger_archive_temporary_rule(
        index: u16, fd: i32, errno: Option<i32>, already_exists: i32, action: ArchiveTemporary,
    ) -> bool {
        let collision = fd < 0 && errno == Some(already_exists);
        &&& (action is Opened <==> fd >= 0)
        &&& (action is Opened ==> action == ArchiveTemporary::Opened(fd))
        &&& (action is Retry <==> collision && index < 255)
        &&& (action is Hold <==> fd < 0 && (!collision || index >= 255))
    }

    pub open spec fn ledger_archive_barriers_rule(steps: [ArchiveBarrier; 4]) -> bool {
        &&& steps@[0] is FileSync
        &&& steps@[1] is Rename
        &&& steps@[2] is FinalSync
        &&& steps@[3] is DirectorySync
    }

    pub open spec fn ledger_archive_withdrawal_rule<E>(
        publication: Result<(), E>, withdrawal: Option<(E, [ArchiveWithdrawal; 3])>,
    ) -> bool {
        match publication {
            Ok(()) => withdrawal is None,
            Err(original) => withdrawal is Some && withdrawal.unwrap().0 == original
                && withdrawal.unwrap().1@[0] is Neutralize
                && withdrawal.unwrap().1@[1] is FileSync
                && withdrawal.unwrap().1@[2] is DirectorySync,
        }
    }

    pub open spec fn ledger_archive_rename_rule(status: i64, renamed: bool) -> bool {
        renamed <==> status == 0
    }

    pub open spec fn stored_archive_receipt_rule(
        expected: ArchiveReceiptBinding<'_>,
        stored: StoredArchiveReceipt<'_>,
        result: Option<(u64, u64, bool)>,
    ) -> bool {
        let valid = same_bytes(stored.source@, expected.source@)
            && same_bytes(stored.observation@, expected.observation@)
            && stored.records as int == expected.records as int
            && stored.bytes > 0;
        &&& (result is Some <==> valid)
        &&& (result is Some ==> result == Some((stored.records as u64, stored.bytes as u64, stored.complete)))
    }

    pub open spec fn archive_record_order_rule(
        previous: Option<ArchiveRecordOrder<'_>>,
        current: ArchiveRecordOrder<'_>,
        ordered: bool,
    ) -> bool {
        match previous {
            None => ordered,
            Some(previous) => {
                if previous.scope != current.scope {
                    ordered <==> previous.scope < current.scope
                } else if previous.kind != current.kind {
                    ordered <==> previous.kind < current.kind
                } else if same_bytes(previous.name@, current.name@) {
                    !ordered
                } else {
                    checkpoint_name_order_rule(previous.name@, current.name@, ordered)
                }
            },
        }
    }

    pub open spec fn archive_payload_bytes_rule(previous: u64, additional: u64, total: Option<u64>) -> bool {
        let sum = previous as int + additional as int;
        &&& (total is Some <==> sum <= u64::MAX)
        &&& (total is Some ==> total.unwrap() as int == sum)
    }

    pub open spec fn archive_signed_bytes_rule(bytes: u64, signed: Option<i64>) -> bool {
        &&& (signed is Some <==> bytes <= i64::MAX as u64)
        &&& (signed is Some ==> signed.unwrap() as int == bytes as int)
    }

    pub open spec fn archive_schema_layers_rule(version: Version, layers: ArchiveSchemaLayers) -> bool {
        &&& (layers.indexed <==> version is Indexed || version is Collection)
        &&& (layers.collection <==> version is Collection)
        &&& (layers.bounded <==> version is Bounded)
    }

    pub open spec fn archive_schema_pragma_rule(observed: i64, expected: i64, matched: bool) -> bool {
        matched <==> observed == expected
    }

    pub open spec fn archive_schema_fields_rule(
        observed: Seq<&[u8]>,
        expected: Seq<&[u8]>,
        matched: bool,
    ) -> bool {
        matched <==> observed.len() == expected.len()
            && (forall|i: int| 0 <= i < observed.len() ==> same_bytes((#[trigger] observed[i])@, expected[i]@))
    }

    pub open spec fn archive_next_row_rule(records: u64, limit: u64, next: Option<u64>) -> bool {
        &&& (next is Some <==> records < limit)
        &&& (next is Some ==> next.unwrap() as int == records as int + 1)
    }

    pub open spec fn archive_row_owner_rule(
        observed: Option<&[u8]>, expected: Seq<u8>, accepted: bool,
    ) -> bool {
        accepted <==> observed is Some && same_bytes(observed.unwrap()@, expected)
    }

    pub open spec fn archive_group_totals_rule(
        observed: (u64, u64), expected: (u64, u64), matched: bool,
    ) -> bool {
        matched <==> observed == expected
    }
}
