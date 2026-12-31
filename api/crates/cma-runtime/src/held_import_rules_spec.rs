verus! {
    use crate::enforcement::same_bytes;

    pub proof fn complete_byte_equality(left: Seq<u8>, right: Seq<u8>)
        ensures same_bytes(left, right) <==> left == right
    {
        if same_bytes(left, right) {
            assert forall|i: int| 0 <= i < right.len()
                implies #[trigger] left[i] == right[i] by {
                assert(left[0 + i] == right[i]);
            }
            assert(left =~= right);
        }
    }

    pub open spec fn vfs_component_rule(
        path: Option<&[u8]>, component: Option<LedgerComponent>,
    ) -> bool {
        match path {
            None => component is None,
            Some(path) => {
                let bytes = path@;
                &&& (component == Some(LedgerComponent::Database) <==> bytes == b"/ledger.sqlite3"@)
                &&& (component == Some(LedgerComponent::Journal) <==> bytes == b"/ledger.sqlite3-journal"@)
                &&& (component == Some(LedgerComponent::Wal) <==> bytes == b"/ledger.sqlite3-wal"@)
                &&& (component == Some(LedgerComponent::SharedMemory) <==> bytes == b"/ledger.sqlite3-shm"@)
                &&& (component is None <==> bytes != b"/ledger.sqlite3"@
                    && bytes != b"/ledger.sqlite3-journal"@ && bytes != b"/ledger.sqlite3-wal"@
                    && bytes != b"/ledger.sqlite3-shm"@)
            },
        }
    }

    pub open spec fn vfs_name_rule(component: LedgerComponent, name: Seq<u8>) -> bool {
        name == match component {
            LedgerComponent::Database => b"ledger.sqlite3\0"@,
            LedgerComponent::Journal => b"ledger.sqlite3-journal\0"@,
            LedgerComponent::Wal => b"ledger.sqlite3-wal\0"@,
            LedgerComponent::SharedMemory => b"ledger.sqlite3-shm\0"@,
        }
    }

    pub open spec fn vfs_full_path_rule(
        path: Option<&[u8]>, capacity: i32, full: Option<&[u8]>,
    ) -> bool {
        &&& (full is Some <==> path is Some && path.unwrap()@ == b"ledger.sqlite3"@
            && capacity >= 16)
        &&& (full is Some ==> full.unwrap()@ == b"/ledger.sqlite3\0"@)
    }

    pub open spec fn vfs_open_rule(
        component: LedgerComponent, flags: i32, read_modes: (i32, i32),
        create_bit: i32, exclusive_bit: i32, mode: Option<i32>,
    ) -> bool {
        let read = if flags & SQLITE_OPEN_READWRITE == 0 { read_modes.0 } else { read_modes.1 };
        let create = if flags & SQLITE_OPEN_CREATE == 0 { 0 } else { create_bit };
        let exclusive = if flags & SQLITE_OPEN_EXCLUSIVE == 0 { 0 } else { exclusive_bit };
        &&& (mode is Some <==> (component is Database || component is Journal)
            && flags & SQLITE_OPEN_DELETEONCLOSE == 0)
        &&& (mode is Some ==> mode.unwrap() == (read | create | exclusive))
    }

    pub open spec fn vfs_access_observation_rule(
        status: i32, errno: Option<i32>, no_entry: i32, observed: AccessObservation,
    ) -> bool {
        &&& (observed is Entry <==> status == 0)
        &&& (observed is Missing <==> status != 0 && errno == Some(no_entry))
        &&& (observed is Refuse <==> status != 0 && errno != Some(no_entry))
    }

    pub open spec fn vfs_access_shape_rule(mode: u32, links: u64, allowed: bool) -> bool {
        allowed <==> links == 1 && mode & (FILE_TYPE_MASK | 0o077) == REGULAR_FILE
    }

    pub open spec fn vfs_owned_entry_rule(owner: u32, effective: u32, size: i64, exists: Option<i32>) -> bool {
        &&& (exists is Some <==> owner == effective)
        &&& (exists == Some(0) <==> owner == effective && size == 0)
        &&& (exists == Some(1) <==> owner == effective && size != 0)
    }

    pub open spec fn vfs_delete_rule(
        component: Option<LedgerComponent>, sync: i32, plan: Option<(LedgerComponent, bool)>,
    ) -> bool {
        &&& (plan is Some <==> component == Some(LedgerComponent::Journal))
        &&& (plan is Some ==> plan.unwrap().0 is Journal && (plan.unwrap().1 <==> sync != 0))
    }
    pub open spec fn vfs_unlink_result_rule(status: i32, sync: bool, step: JournalUnlink) -> bool {
        &&& (step is Refuse <==> status != 0)
        &&& (step is SyncDirectory <==> status == 0 && sync)
        &&& (step is Done <==> status == 0 && !sync)
    }

    pub open spec fn vfs_registry_status_rule(status: i32, ok: bool) -> bool {
        ok <==> status == SQLITE_OK
    }

    pub open spec fn vfs_registry_lookup_rule(lookup: RegistryLookup, found: bool, allowed: bool) -> bool {
        allowed <==> (lookup is Default) == found
    }
}
