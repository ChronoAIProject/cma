# Contributor and agent instructions

Read `CLAUDE.md` before changing code. Preserve application behavior and run the
relevant local checks before submitting a pull request.

For any change under `api/`, follow the
[OpenChrono implement skill](.agents/skills/implement/SKILL.md). Start with
placement and the plan against the target commit. Finish through the
[verify skill](.agents/skills/verify/SKILL.md) before asking for review.
For verification alone, start directly with verify.

## Public repository boundary

Never commit infrastructure or deployment manifests, Kubernetes or Helm YAML,
cloud project, cluster, IAM or service-account identifiers, internal hostnames
or IPs, Terraform state, or environment-specific configuration. Infrastructure
lives outside GitHub. Internal documentation, runbooks, verification records,
notes, plans and investigations are not committed to this public repository.
Do not write into `docs/`, `infra/`, or `sdk/`, or move private material to another
tracked path. Keep private references outside the repository.

The three reviewed public Event Gateway guides remain application assets under
`api/crates/cmaeg/assets/docs/public/`. Build recipes live beside their owning
components at the five paths listed in `CLAUDE.md`. Keep tests synthetic and free
of credentials or real environment identifiers.

Finalized, approved frontend design assets are allowed only under `web/design/`,
limited to the exact whitelist in `web/design/SYSTEM.md`. Do not add design
references at the repository root or under `docs/`. Use 100% synthetic data with
no internal domains, private paths, real IDs, emails, credentials, captured
response bodies, or stack traces. Proposals and review evidence remain private.

## Frontend work

Follow the frontend rules in `CLAUDE.md` section 7. Reuse shared controls and
feedback in `web/src/ui/` with React Aria Components (version as in
`web/package.json`) as the only interaction library and Tailwind utilities with
no new global sheet or CSS Module. Preserve the safe-display,
layout, and palette boundaries. Route reads through the shared scheduling
boundary; bare fetch is forbidden (existing streaming-transport exemptions:
see SYSTEM.md). Update obsolete design tests in the same change while
preserving required behavior coverage.

Use `web/design/SYSTEM.md` for component contracts, the test-prune procedure, and
the whole-page visual check required before reporting every UI change.
