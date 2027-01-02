use cma_auth::access_publication::{
    binding_type_is_bearer, publication, Action, MarkFence, MarkRead, Observation, SignInSubject,
};

#[test]
fn bearer_is_exactly_six_ascii_letters() {
    for bits in 0..64 {
        let mut value = *b"bearer";
        for (index, byte) in value.iter_mut().enumerate() {
            if bits & (1 << index) != 0 {
                byte.make_ascii_uppercase();
            }
        }
        assert!(binding_type_is_bearer(&value));
    }
    for id in [
        b"".as_slice(),
        b"Beare",
        b"Bearer ",
        b" Bearer",
        b"Basic",
        b"BEAR\xffR",
    ] {
        assert!(!binding_type_is_bearer(id));
    }
    for index in 0..6 {
        for byte in 0..=255 {
            let mut value = *b"Bearer";
            value[index] = byte;
            assert_eq!(
                binding_type_is_bearer(&value),
                value.eq_ignore_ascii_case(b"Bearer")
            );
        }
    }
}

#[test]
fn the_database_must_fence_one_row_for_the_owner() {
    use Action::*;
    for count in [0, 1, 2, u64::MAX] {
        let fence = |closed| {
            publication(Observation::Fence {
                before: "issued",
                fence: MarkFence::Matched(count),
                closed,
                expected: SignInSubject::Absent,
            })
        };
        assert_eq!(fence(None), if count == 1 { CheckStanding } else { Refuse });
        assert_eq!(fence(Some(true)), Refuse);
        assert_eq!(
            fence(Some(false)),
            if count == 1 {
                Write(SignInSubject::Absent)
            } else {
                Refuse
            }
        );
    }
    let winner = |stored| {
        publication(Observation::Mark {
            owner: "owner",
            stored,
            text: Some("issued"),
            present: true,
            stage: MarkRead::Winner,
        })
    };
    let erasure = |stored| {
        publication(Observation::Selection {
            rows: Some(1),
            owner: "owner",
            stored,
            id: true,
            key: true,
        })
    };
    assert_eq!(winner(None), Unavailable);
    assert_eq!(erasure(None), Unavailable);
    for stored in [Some(None), Some(Some("other")), Some(Some("owner "))] {
        assert_eq!(winner(stored), InvalidOwner);
        assert_eq!(erasure(stored), InvalidOwner);
    }
    assert_eq!(winner(Some(Some("owner"))), UseMark);
    assert_eq!(erasure(Some(Some("owner"))), Open);
}
