use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn base256_place(position: int) -> int {
    if position == 0 { 1 }
    else if position == 1 { 256 }
    else if position == 2 { 65_536 }
    else if position == 3 { 16_777_216 }
    else if position == 4 { 4_294_967_296 }
    else if position == 5 { 1_099_511_627_776 }
    else if position == 6 { 281_474_976_710_656 }
    else { 72_057_594_037_927_936 }
}

pub open spec fn be_u64(value: u64) -> Seq<u8> {
    Seq::new(8, |index: int| ((value as int / base256_place(7 - index)) % 256) as u8)
}

pub open spec fn be_u32(value: u32) -> Seq<u8> {
    Seq::new(4, |index: int| ((value as int / base256_place(3 - index)) % 256) as u8)
}

pub open spec fn append_u64_rule(before: Seq<u8>, after: Seq<u8>, value: u64) -> bool {
    after =~= before + be_u64(value)
}

pub open spec fn append_u32_rule(before: Seq<u8>, after: Seq<u8>, value: u32) -> bool {
    after =~= before + be_u32(value)
}

pub open spec fn framed_u64(value: Seq<u8>) -> Seq<u8> {
    be_u64(value.len() as u64) + value
}

pub open spec fn framed_u32(value: Seq<u8>) -> Seq<u8> {
    be_u32(if value.len() > u32::MAX { u32::MAX } else { value.len() as u32 }) + value
}

pub open spec fn bytes_field_u64_rule(before: Seq<u8>, after: Seq<u8>, value: Seq<u8>) -> bool {
    after =~= before + framed_u64(value)
}

pub open spec fn field_u64_rule(before: Seq<u8>, after: Seq<u8>, value: Seq<u8>) -> bool {
    after =~= before + framed_u64(value)
}

pub open spec fn field_u32_rule(before: Seq<u8>, after: Seq<u8>, value: Seq<u8>) -> bool {
    after =~= before + framed_u32(value)
}

pub open spec fn optional_bytes(value: Option<&str>) -> Option<Seq<u8>> {
    match value {
        Some(text) => Some(text.spec_bytes()),
        None => None,
    }
}

pub open spec fn tagged_u64(value: Option<Seq<u8>>) -> Seq<u8> {
    match value {
        Some(text) => seq![1u8] + framed_u64(text),
        None => seq![0u8],
    }
}

pub open spec fn tagged_u32(value: Option<Seq<u8>>) -> Seq<u8> {
    match value {
        Some(text) => seq![1u8] + framed_u32(text),
        None => seq![0u8],
    }
}

pub open spec fn optional_field_u64_rule(before: Seq<u8>, after: Seq<u8>, value: Option<Seq<u8>>) -> bool {
    after =~= before + tagged_u64(value)
}

pub open spec fn optional_field_u32_rule(before: Seq<u8>, after: Seq<u8>, value: Option<Seq<u8>>) -> bool {
    after =~= before + tagged_u32(value)
}

pub open spec fn lower_hex_digit(value: int) -> char { if value < 10 { (48 + value) as char } else { (87 + value) as char } }
pub open spec fn hex_pair(bytes: Seq<u8>, text: Seq<char>, index: int) -> bool {
    text[2 * index] == lower_hex_digit(bytes[index] as int / 16) && text[2 * index + 1] == lower_hex_digit(bytes[index] as int % 16)
}
pub open spec fn hex_digest_rule(bytes: Seq<u8>, text: Seq<char>) -> bool {
    text == hex_render_prefix(bytes, bytes.len())
}
pub open spec fn hex_render_prefix(bytes: Seq<u8>, count: nat) -> Seq<char>
    decreases count
{
    if count == 0 { Seq::empty() } else {
        let value = bytes[count - 1] as int;
        hex_render_prefix(bytes, (count - 1) as nat) + seq![lower_hex_digit(value / 16), lower_hex_digit(value % 16)]
    }
}
}
