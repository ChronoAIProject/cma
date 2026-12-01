use super::super::spare_inventory::POOL_LABEL;
use super::*;

const PODS: &str = "/api/v1/namespaces/cma-test/pods";
const PVCS: &str = "/api/v1/namespaces/cma-test/persistentvolumeclaims";

#[tokio::test]
async fn missing_allocation_requires_complete_read_only_absence() {
    let fixture = Fixture::new().await;
    let claim = assigned_spec(&fixture, &spec()).await;
    let home = adopted(&fixture, &claim).await;
    let store = homes(&fixture);
    let claim_path = format!(
        "{}/sandboxclaims/{}",
        super::super::fixture::prefix(),
        claim.name
    );
    let before = fixture.state.lock().unwrap().calls.len();
    assert!(store.confirm_allocation_absent(&home).await.is_err());

    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.remove(&claim_path).unwrap();
        state.rows.remove(MEMBER).unwrap();
        state.rows.remove(VOLUME).unwrap();
        state
            .rows
            .retain(|key, _| !key.starts_with(&format!("{PODS}/")));
        state.rows.insert(
            format!("{PODS}/renamed-pod"),
            json!({"apiVersion":"v1","kind":"Pod","metadata":{
                "namespace":"cma-test","name":"renamed-pod","uid":"pod-uid",
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                    "name":"warm-member","uid":home.receipt.native_authority.as_ref().unwrap().sandbox_uid}]
            }}),
        );
    }
    assert!(store.confirm_allocation_absent(&home).await.is_err());

    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.remove(&format!("{PODS}/renamed-pod")).unwrap();
        state.rows.insert(
            format!("{PVCS}/home-warm-member"),
            json!({"apiVersion":"v1","kind":"PersistentVolumeClaim","metadata":{
                "namespace":"cma-test","name":"home-warm-member","uid":"replacement-uid"}}),
        );
    }
    assert!(store.confirm_allocation_absent(&home).await.is_err());

    let claim_pod = format!("{PODS}/claim-pod");
    let foreign_config = "a".repeat(52);
    let foreign_pool = super::super::model::pool_name(&foreign_config);
    let foreign_member = format!("{foreign_pool}-spare");
    let foreign_pod = format!("{PODS}/{foreign_member}");
    {
        let mut state = fixture.state.lock().unwrap();
        state
            .rows
            .remove(&format!("{PVCS}/home-warm-member"))
            .unwrap();
        state.rows.insert(
            claim_pod.clone(),
            json!({"apiVersion":"v1","kind":"Pod","metadata":{
                "namespace":"cma-test","name":"claim-pod","uid":"claim-pod-uid",
                "ownerReferences":[{"apiVersion":API_VERSION,"kind":"SandboxClaim",
                    "name":claim.name,"uid":claim.uid,"controller":true}]
            }}),
        );
    }
    assert!(store.confirm_allocation_absent(&home).await.is_err());
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.remove(&claim_pod).unwrap();
        state.rows.insert(
            foreign_pod.clone(),
            json!({"apiVersion":"v1","kind":"Pod","metadata":{
                "namespace":"cma-test","name":foreign_member,"uid":"foreign-pod-uid",
                "labels":{"cma/control-plane":"other-control-plane","cma/pool-config":foreign_config},
                "annotations":{"fixture/pool-uid":claim.request.pool.uid},
                "ownerReferences":[{"apiVersion":"agents.x-k8s.io/v1beta1","kind":"Sandbox",
                    "name":foreign_member,"uid":"foreign-member-uid","controller":true}]
            }}),
        );
    }
    assert!(store.confirm_allocation_absent(&home).await.is_err());
    {
        let mut state = fixture.state.lock().unwrap();
        let pod = state.rows.get_mut(&foreign_pod).unwrap();
        pod["metadata"]["annotations"] = json!({});
        pod["metadata"]["labels"][POOL_LABEL] = json!(claim.request.pool.name);
    }
    assert!(store.confirm_allocation_absent(&home).await.is_err());
    {
        let mut state = fixture.state.lock().unwrap();
        state.rows.get_mut(&foreign_pod).unwrap()["metadata"]["labels"][POOL_LABEL] =
            json!(foreign_pool);
        state.list_replies.push_back((
            403,
            json!({
                "apiVersion":"v1","kind":"Status","status":"Failure",
                "reason":"Forbidden","message":"fixture read refused","code":403
            }),
        ));
    }
    assert!(store.confirm_allocation_absent(&home).await.is_err());
    store.confirm_allocation_absent(&home).await.unwrap();
    assert!(fixture.state.lock().unwrap().calls[before..]
        .iter()
        .all(|(call, _)| call.starts_with("GET ")));
}
