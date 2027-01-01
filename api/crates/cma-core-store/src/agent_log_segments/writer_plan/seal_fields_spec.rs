verus! {
    pub open spec fn writer_seal_fields_rule(
        head: SealHead<'_>,
        source: SourceFormat,
        operation: &str,
        result: SealFields<'_>,
    ) -> bool {
        let legacy = source is Legacy;
        &&& result.agent@ == head.binding.agent@
        &&& result.incarnation@ == head.binding.incarnation@
        &&& result.operation@ == operation@
        &&& result.format_version == 1
        &&& (if legacy { result.source_format@ == "legacy_v1"@ }
             else { result.source_format@ == "segmented_v1"@ })
        &&& result.storage_kind@ == "mongo"@
        &&& result.ordinal == head.ordinal
        &&& result.start_seq == head.first
        &&& result.end_seq == head.binding.last_seq
        &&& result.entry_count == head.entries
        &&& result.encoded_bytes == head.bytes
        &&& result.prefix_count == head.lifetime_entries
        &&& result.prefix_bytes == head.lifetime_bytes
    }

    pub open spec fn writer_seal_size_rule(encoded: usize, fits: bool) -> bool {
        fits == (encoded <= 1_048_576)
    }
}
