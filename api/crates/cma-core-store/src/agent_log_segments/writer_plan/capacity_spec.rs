verus! {
    pub open spec fn publication_ceiling(class: AppendCapacity) -> (int, int) {
        let mib: int = 1_048_576;
        let half_mib: int = 524_288;
        let stop_entries: int = if class is Normal { 0 } else { 64 };
        let stop_bytes: int = if class is Normal { 0 } else { half_mib + mib };
        let delete_entries: int = if class is Delete { 64 } else { 0 };
        let delete_bytes: int = if class is Delete { half_mib } else { 0 };
        (10_000 + stop_entries + delete_entries, 64 * mib + stop_bytes + delete_bytes)
    }

    pub open spec fn publication_capacity(class: AppendCapacity, limits: (u64, usize)) -> bool {
        let (entries, bytes) = publication_ceiling(class);
        &&& limits.0 as int == entries
        &&& limits.1 as int == bytes
    }

    pub open spec fn publication_segment_fits(
        class: AppendCapacity,
        existing: (i64, i64),
        pending: (i64, i64),
        fits: bool,
    ) -> bool {
        let entries = existing.0 as int + pending.0 as int;
        let bytes = existing.1 as int + pending.1 as int;
        let (entry_ceiling, byte_ceiling) = publication_ceiling(class);
        let within_limits = i64::MIN as int <= entries <= entry_ceiling
                         && i64::MIN as int <= bytes <= byte_ceiling;
        fits == within_limits
    }
}
