verus! {

pub open spec fn physical_binding_key_rule(
    cluster: &str, namespace: &str, compute: bool, pod_uid: Option<&str>,
    volume_uid: &str, volume_tag: &str, key: Seq<char>,
) -> bool {
    let scope = cluster@ + seq![':'] + namespace@ + seq![':'];
    if compute {
        let uid = match pod_uid {
            Some(value) => value@,
            None => Seq::<char>::empty(),
        };
        key =~= scope + "pod:"@ + uid
    } else {
        key =~= scope + volume_tag@ + seq![':'] + volume_uid@
    }
}

pub open spec fn diagnostic_key_rule(physical: &str, key: Seq<char>) -> bool {
    key =~= "diagnostic:"@ + physical@
}

}
