use crate::store::schema::index_contract_v1;
use cma_trigger::pending_home_readiness::index_definition;
use mongodb::bson::doc;
#[test]
fn exact_index_contract_rejects_every_unreviewed_definition() {
    let desired = index_definition();
    assert!(
        index_contract_v1::missing(std::slice::from_ref(&desired), &desired)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        index_contract_v1::missing(&[], &desired).unwrap(),
        vec![desired.clone()]
    );
    for (key, value) in [
        ("name", mongodb::bson::bson!("another-name")),
        ("key", mongodb::bson::bson!({"_id":1,"state":1})),
        (
            "partialFilterExpression",
            mongodb::bson::bson!({"state":"reserved"}),
        ),
        ("hidden", mongodb::bson::bson!(true)),
        ("unique", mongodb::bson::bson!(true)),
        ("expireAfterSeconds", mongodb::bson::bson!(60)),
        ("collation", mongodb::bson::bson!({"locale":"en"})),
    ] {
        let mut drifted = desired.clone();
        drifted.insert(key, value);
        assert!(
            index_contract_v1::missing(&[drifted], &desired).is_err(),
            "{key}"
        );
    }
}
