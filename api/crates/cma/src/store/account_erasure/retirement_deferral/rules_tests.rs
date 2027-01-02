use super::rules::*;

const ENDED: Remains = Remains {
    retired: true,
    runtime: false,
    suspended_runtime: false,
    home: false,
    superseded_home: false,
};

#[test]
fn each_remain_alone_blocks_the_removal() {
    for (remains, archive, expected, reads) in [
        (ENDED, false, None, 1),
        (ENDED, true, Some(RemovalHold::Archive), 1),
        (
            Remains {
                retired: false,
                ..ENDED
            },
            false,
            Some(RemovalHold::Open),
            0,
        ),
        (
            Remains {
                runtime: true,
                ..ENDED
            },
            false,
            Some(RemovalHold::Remains),
            0,
        ),
        (
            Remains {
                suspended_runtime: true,
                ..ENDED
            },
            false,
            Some(RemovalHold::Remains),
            0,
        ),
        (
            Remains {
                home: true,
                ..ENDED
            },
            false,
            Some(RemovalHold::Remains),
            0,
        ),
        (
            Remains {
                superseded_home: true,
                ..ENDED
            },
            false,
            Some(RemovalHold::Remains),
            0,
        ),
    ] {
        let mut read = 0;
        let hold = removal_hold(remains, || {
            read += 1;
            archive
        });
        assert_eq!((hold, read), (expected, reads));
    }
}

#[test]
fn one_unreleased_home_is_enough_to_hold() {
    use super::rules::unreleased_home;
    assert!(!unreleased_home(&[]));
    assert!(!unreleased_home(&[true, true]));
    assert!(unreleased_home(&[false, true]));
    assert!(unreleased_home(&[true, false]));
}
