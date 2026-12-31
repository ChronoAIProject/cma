use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn tracking_name_hash(bytes: Seq<u8>) -> u32
    decreases bytes.len(),
{
    if bytes.len() == 0 {
        2_166_136_261u32
    } else {
        let mixed = tracking_name_hash(bytes.drop_last()) ^ (bytes.last() as u32);
        (((mixed as int) * 16_777_619) % 4_294_967_296) as u32
    }
}

pub open spec fn tracking_hex_places() -> Seq<u32> {
    seq![268_435_456u32, 16_777_216, 1_048_576, 65_536, 4_096, 256, 16, 1]
}

pub open spec fn tracking_hex_digit(digit: int) -> char {
    (if digit < 10 { 48 + digit } else { 87 + digit }) as char
}

pub open spec fn tracking_hash_text(hash: u32) -> Seq<char> {
    Seq::new(8, |index: int| {
        let place = tracking_hex_places()[index] as int;
        tracking_hex_digit((hash as int / place) % 16)
    })
}

pub open spec fn tracking_name_hash_rule(name: Seq<u8>, result: Seq<char>) -> bool {
    result =~= tracking_hash_text(tracking_name_hash(name))
}

}
