#[cfg(verus_keep_ghost)]
use vstd::prelude::*;
#[cfg(verus_keep_ghost)]
include!("frame_spec.rs");

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub const ACTIVE_CERTIFICATE_DOMAIN: [u8; 30] = [
    b'c', b'm', b'a', b'.', b'a', b'g', b'e', b'n', b't', b'-', b'l', b'o', b'g', b'.', b'a', b'c',
    b't', b'i', b'v', b'e', b'-', b'p', b'r', b'o', b'o', b'f', b'.', b'v', b'1', 0,
];

#[cfg_attr(verus_keep_ghost, verus_verify)]
pub struct ChecksumFrame<'a> {
    pub domain: [u8; 30],
    pub encoded_head: &'a [u8],
    pub signed_revision: [u8; 8],
    pub leaves: &'a [u8],
}

/// The original encoded head and leaves are counted by the storage digest encoder.
#[cfg_attr(verus_keep_ghost, verus_spec(result => ensures
    active_certificate_frame_rule(head@, revision, leaves@, result),
))]
pub fn checksum_frame<'a>(head: &'a [u8], revision: i64, leaves: &'a [u8]) -> ChecksumFrame<'a> {
    let bits = if revision >= 0 {
        revision as u64
    } else {
        (revision as i128 + 18_446_744_073_709_551_616i128) as u64
    };
    let q1 = bits / 256;
    let q2 = q1 / 256;
    let q3 = q2 / 256;
    let q4 = q3 / 256;
    let q5 = q4 / 256;
    let q6 = q5 / 256;
    let q7 = q6 / 256;
    let signed_revision = [
        q7 as u8,
        (q6 % 256) as u8,
        (q5 % 256) as u8,
        (q4 % 256) as u8,
        (q3 % 256) as u8,
        (q2 % 256) as u8,
        (q1 % 256) as u8,
        (bits % 256) as u8,
    ];
    #[cfg(verus_keep_ghost)]
    ::vstd::prelude::proof! {
        proof fn place(value: u64, quotient: u64, digit: u8)
            requires quotient == value / 256, digit == (value % 256) as u8,
            ensures value as int == 256 * (quotient as int) + digit as int,
        {
            vstd::arithmetic::div_mod::lemma_fundamental_div_mod(value as int, 256);
        }
        assert(q1 <= 72_057_594_037_927_935);
        assert(q2 <= 281_474_976_710_655);
        assert(q3 <= 1_099_511_627_775);
        assert(q4 <= 4_294_967_295);
        assert(q5 <= 16_777_215);
        assert(q6 <= 65_535);
        assert(q7 <= 255);
        place(bits, q1, signed_revision[7]);
        place(q1, q2, signed_revision[6]);
        place(q2, q3, signed_revision[5]);
        place(q3, q4, signed_revision[4]);
        place(q4, q5, signed_revision[3]);
        place(q5, q6, signed_revision[2]);
        place(q6, q7, signed_revision[1]);
        assert(signed_revision[0] as int == q7 as int);
        assert(bits as int == unsigned_frame_value(revision));
        assert(frame_integer(signed_revision@) == bits as int);
        assert(ACTIVE_CERTIFICATE_DOMAIN@ =~= certificate_domain());
    }
    ChecksumFrame {
        domain: ACTIVE_CERTIFICATE_DOMAIN,
        encoded_head: head,
        signed_revision,
        leaves,
    }
}
