use cma_conversation_domain::queued_promotion::{
    input_is_promotable, valid_queued_promotion, QueuedPromotion,
};

#[test]
fn only_an_ordinary_editable_message_is_promoted() {
    for bits in 0..16u8 {
        let [editable, ordinary, startup, task] = [1, 2, 4, 8].map(|bit| bits & bit != 0);
        assert_eq!(
            input_is_promotable(editable, ordinary, startup, task),
            bits == 3
        );
    }
}

#[test]
fn a_promotion_cancels_the_next_revision() {
    let promotion = QueuedPromotion {
        version: 1,
        named: true,
        distinct: true,
        same_actor: true,
        cancelled_unstarted: true,
        expected: 4,
        revision: 5,
        edited: Some(4),
    };
    assert!(valid_queued_promotion(promotion));
    assert!(valid_queued_promotion(QueuedPromotion {
        edited: None,
        ..promotion
    }));
    for other in [
        QueuedPromotion {
            version: 2,
            ..promotion
        },
        QueuedPromotion {
            named: false,
            ..promotion
        },
        QueuedPromotion {
            distinct: false,
            ..promotion
        },
        QueuedPromotion {
            same_actor: false,
            ..promotion
        },
        QueuedPromotion {
            cancelled_unstarted: false,
            ..promotion
        },
        QueuedPromotion {
            revision: 6,
            ..promotion
        },
        QueuedPromotion {
            expected: u64::MAX,
            revision: 0,
            ..promotion
        },
        QueuedPromotion {
            edited: Some(5),
            ..promotion
        },
    ] {
        assert!(!valid_queued_promotion(other));
    }
}
