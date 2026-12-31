use crate::enforcement::{lowercase_hex, matches_at, same_bytes};

verus! {

pub open spec fn inventory_record_limit_rule(
    kind: InventoryKind, authority: u64, journal: u64, workspace: u64, maximum: u64,
) -> bool {
    &&& (kind is Authority ==> maximum == authority)
    &&& (kind is Journal ==> maximum == journal)
    &&& (kind is Workspace ==> maximum == workspace)
    &&& (kind is Installation ==> maximum == 2_097_152)
    &&& (kind is Ownership ==> maximum == 4096)
}

pub open spec fn inventory_metadata_row_rule(
    count: usize, metadata_limit: usize, allowed: bool,
) -> bool {
    allowed <==> 512 * (count as int + 1) <= metadata_limit
}

pub open spec fn inventory_name_byte(byte: u8) -> bool {
    b'A' <= byte <= b'Z' || b'a' <= byte <= b'z' || b'0' <= byte <= b'9'
        || byte == b'.' || byte == b'-'
}

pub open spec fn inventory_temporary_rule(
    name: Seq<u8>, prefix: Seq<u8>, bound: usize, allowed: bool,
) -> bool {
    allowed <==> {
        &&& name.len() <= bound
        &&& matches_at(name, prefix, 0)
        &&& matches_at(name, b".tmp"@, name.len() - 4)
        &&& forall|i: int| 0 <= i < name.len() ==> inventory_name_byte(#[trigger] name[i])
    }
}

pub open spec fn inventory_journal_name_rule(name: Seq<u8>, canonical: bool) -> bool {
    canonical <==> name.len() == 69
        && lowercase_hex(name.subrange(0, 64), 64)
        && matches_at(name, b".json"@, 64)
}

pub open spec fn inventory_record_name_rule(
    kind: InventoryKind, name: Seq<u8>, class: InventoryName,
) -> bool {
    let canonical = match kind {
        InventoryKind::Installation => same_bytes(name, b"install-v2.json"@),
        InventoryKind::Ownership => same_bytes(name, b"binding.json"@),
        _ => inventory_journal_name_rule(name, true),
    };
    let temporary = match kind {
        InventoryKind::Authority => inventory_temporary_rule(name, b".authority-"@, 128, true),
        InventoryKind::Journal => inventory_temporary_rule(name, b".mutation-journal-"@, 240, true),
        InventoryKind::Workspace => inventory_temporary_rule(name, b".workspace-journal-"@, 240, true),
        InventoryKind::Installation => inventory_temporary_rule(name, b".install-"@, 128, true),
        InventoryKind::Ownership => inventory_temporary_rule(name, b".home-"@, 42, true),
    };
    &&& (class is Canonical <==> canonical)
    &&& (class is Temporary <==> !canonical && temporary)
    &&& (class is Invalid <==> !canonical && !temporary)
}

pub open spec fn decimal_digit(byte: u8) -> bool {
    b'0' <= byte <= b'9'
}

pub open spec fn canonical_generation_digits(digits: Seq<u8>) -> bool {
    &&& 0 < digits.len()
    &&& b'1' <= digits[0] <= b'9'
    &&& forall|i: int| 0 <= i < digits.len() ==> decimal_digit(#[trigger] digits[i])
}

pub open spec fn decimal_prefix(digits: Seq<u8>, count: int) -> int
    decreases count,
{
    if count <= 0 {
        0
    } else {
        10 * decimal_prefix(digits, count - 1) + (digits[count - 1] as int - b'0' as int)
    }
}

pub open spec fn inventory_generation_rule(
    name: Seq<u8>, current: u64, directory: GenerationDirectory,
) -> bool {
    let prefix = matches_at(name, b"process-generation-"@, 0);
    let digits = name.subrange(19, name.len() as int);
    let value = decimal_prefix(digits, digits.len() as int);
    let admitted = canonical_generation_digits(digits) && value <= current;
    &&& (directory is Other <==> !prefix)
    &&& (directory is Invalid <==> prefix && !admitted)
    &&& (directory is Generation <==> prefix && admitted)
    &&& (directory is Generation ==> directory == GenerationDirectory::Generation(value as u64))
}

}
