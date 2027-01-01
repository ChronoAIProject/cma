use cma_runtime_wire::agent_sandbox::model::dns_label_rule;
use vstd::string::StringSliceAdditionalSpecFns;

verus! {

pub open spec fn pool_claim_valid_label_prefix(labels: Seq<String>, count: int) -> bool {
    forall |i: int| 0 <= i < count ==> dns_label_rule((#[trigger] labels[i]).spec_bytes())
}

pub open spec fn pool_claim_pull_secrets_rule(labels: Seq<String>, result: bool) -> bool {
    result <==> pool_claim_valid_label_prefix(labels, labels.len() as int)
}

pub open spec fn pool_claim_authority_rule(fields: PoolClaimAuthority<'_>, result: bool) -> bool {
    result <==> fields.runtime_generation != 0
        && fields.home_matches
        && fields.digest_valid
        && dns_label_rule(fields.service_account.spec_bytes())
        && (fields.runtime_class is None
            || dns_label_rule(fields.runtime_class.unwrap().spec_bytes()))
        && pool_claim_pull_secrets_rule(fields.pull_secrets@, true)
        && dns_label_rule(fields.pool_name.spec_bytes())
        && dns_label_rule(fields.pool_uid.spec_bytes())
        && dns_label_rule(fields.template_name.spec_bytes())
        && dns_label_rule(fields.template_uid.spec_bytes())
}

}
