use vstd::prelude::proof;

verus! {

pub open spec fn nyxid_handoff_url_result(id_valid: bool,same_origin: bool,username: &str,
    has_password: bool,has_query: bool,has_fragment: bool,valid_path: bool,result: bool) -> bool {
    result == (id_valid && same_origin && username@.len() == 0 && !has_password
        && !has_query && !has_fragment && valid_path)
}

pub open spec fn nyxid_handoff_binding_result(requested: (&str,&str),observed: (&str,&str),result: bool) -> bool {
    result == (requested.0@ == observed.0@ && requested.1@ == observed.1@)
}

pub open spec fn nyxid_handoff_unique(id: &str,rows: Seq<(&str,&str,bool)>,limit: int,index: int) -> bool {
    &&& 0 <= index < limit <= rows.len()
    &&& rows[index].0@ == id@
    &&& forall|i:int| 0 <= i < limit && i != index ==> (#[trigger] rows[i]).0@ != id@
}

pub open spec fn nyxid_handoff_completion_result(id: &str,slug: &str,rows: &[(&str,&str,bool)],result: bool) -> bool {
    result == (exists|i:int| (#[trigger] nyxid_handoff_unique(id,rows@,rows@.len() as int,i))
        && rows@[i].1@ == slug@ && rows@[i].2)
}

pub open spec fn nyxid_handoff_readiness_result(slug: &str,result: bool) -> bool {
    result == (slug@ == "api-github"@)
}
}
