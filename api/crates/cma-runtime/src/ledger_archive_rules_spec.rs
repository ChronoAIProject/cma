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
}
