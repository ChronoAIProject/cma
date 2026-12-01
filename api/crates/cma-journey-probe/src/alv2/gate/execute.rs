use super::{coverage, Scope};
use crate::alv2::{
    client::LifecycleClient,
    config::FiniteConfig,
    create,
    evidence::{Error, Result},
    idempotency, multireplica, sandbox,
    types::{CaseClass, CaseContext, CaseSpec, Row},
    workspace_agent,
};
use std::{path::Path, sync::Arc};

pub(in crate::alv2) async fn execute(lane: &Path, scope: Scope, evidence: &Path) -> Result<()> {
    let config = Arc::new(FiniteConfig::read(lane)?);
    if std::path::absolute(evidence)? != config.evidence_directory {
        return Err(Error::Invalid("evidence directory differs from the lane"));
    }
    let mut registered = create::cases();
    registered.extend(sandbox::cases());
    registered.extend(workspace_agent::cases());
    registered.extend(idempotency::cases());
    registered.extend(multireplica::cases());
    coverage::validate(&config.manifest, &scope, &registered)
        .map_err(|issue| Error::Invalid(issue.reason()))?;
    let client = LifecycleClient::new(Arc::clone(&config))?;
    let sink = config.create_sink()?;
    let mut result = Ok(());

    for case in &config.manifest.cases {
        let context = CaseContext {
            manifest: &config.manifest,
            case,
            client: &client,
            evidence: &sink,
        };
        let observed = match case.row_id {
            _ if case.class == CaseClass::Warmup => context.observe(),
            Row::Row811A | Row::Row811B => create::run(case, &context).await,
            Row::Row812 | Row::Row813 | Row::Row814 | Row::Row815 => {
                workspace_agent::run(case, &context).await
            }
            Row::Row816
            | Row::Row817
            | Row::Row818
            | Row::Row819
            | Row::Row821
            | Row::Row822
            | Row::Row823
            | Row::Row824
            | Row::Row831
            | Row::Row832
            | Row::Row833
            | Row::Row834
            | Row::Row835 => {
                let spec = registered
                    .iter()
                    .find(|spec| matches_case(spec, &context))
                    .ok_or(Error::Invalid("planned case has no runner"))?;
                match case.row_id {
                    Row::Row816 | Row::Row817 | Row::Row818 | Row::Row819 => {
                        sandbox::run(spec, &context)
                    }
                    Row::Row821 | Row::Row822 | Row::Row823 | Row::Row824 => {
                        multireplica::run(spec, &context)
                    }
                    _ => idempotency::run(spec, &context),
                }
            }
            _ => Err(Error::Invalid("planned case has no runner")),
        };
        if let Err(error) = observed.and_then(|observed| sink.append(&observed)) {
            tracing::error!(case = %case.case_id.as_str(), reason = %error, "qualification case evidence is incomplete");
            if result.is_ok() {
                result = Err(error);
            }
        }
    }
    let index = super::checksums::write(evidence)
        .map_err(|_| Error::Invalid("qualification checksum index"));
    result?;
    sink.finish()?;
    index
}

fn matches_case(spec: &CaseSpec, context: &CaseContext<'_>) -> bool {
    let case = context.case;
    spec.row == case.row_id && spec.class == case.class && spec.variant == case.variant.as_str()
}
