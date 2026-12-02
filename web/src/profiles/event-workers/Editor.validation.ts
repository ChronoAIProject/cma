import type { EventWorkerProfileInput } from '@cma/client';
import { object, positiveInteger, text } from '../../api-client/schema';
import type { CreationProfile } from '../../create/client';
import { structuredResolver } from '../../ui/forms/structuredResolver';
import type { FormIssue } from '../../ui/forms/structuredValidation';

export const kinds = ['sandbox', 'workspace', 'agent'] as const;
export const policyLabels = {
  sandbox: 'Sandbox environment',
  workspace: 'Workspace',
  agent: 'Agent configuration',
} as const;

export interface WorkerDraft {
  readonly name: string;
  readonly description: string;
  readonly policy: Record<(typeof kinds)[number], CreationProfile | null>;
}

export function workerDraft(source?: EventWorkerProfileInput): WorkerDraft {
  return {
    name: source?.name ?? '',
    description: source?.description ?? '',
    policy: { sandbox: null, workspace: null, agent: null },
  };
}

const reference = object({ id: text, revision: positiveInteger });
const draftReference = object({
  kind: text,
  revision: object({ profileId: text, revision: positiveInteger }),
});
const encoder = new TextEncoder();

function parseWorkerDraft(value: unknown): EventWorkerProfileInput {
  const draft = object({
    name: text,
    description: text,
    policy: object({ sandbox: draftReference, workspace: draftReference, agent: draftReference }),
  })(value);
  const toReference = (profile: ReturnType<typeof draftReference>) =>
    reference({ id: profile.revision.profileId, revision: profile.revision.revision });

  return {
    name: draft.name,
    description: draft.description,
    sandbox_profile: toReference(draft.policy.sandbox),
    workspace_profile: toReference(draft.policy.workspace),
    agent_profile: toReference(draft.policy.agent),
  };
}

function workerIssues(draft: WorkerDraft): FormIssue[] {
  const issues: FormIssue[] = [];
  if (!draft.name.trim() || /\p{Cc}/u.test(draft.name) || encoder.encode(draft.name).length > 80)
    issues.push({
      path: ['name'],
      code: 'name',
      message: 'Enter a name of up to 80 bytes with no control characters.',
    });
  if (encoder.encode(draft.description).length > 2000)
    issues.push({
      path: ['description'],
      code: 'length',
      message: 'Enter a description of up to 2,000 bytes.',
    });
  for (const kind of kinds) {
    const profile = draft.policy[kind];
    if (
      profile?.kind !== kind ||
      !profile.revision.profileId.trim() ||
      !Number.isSafeInteger(profile.revision.revision) ||
      profile.revision.revision < 1
    ) {
      issues.push({
        path: ['policy', kind],
        code: 'reference',
        message: 'Select a published profile revision.',
      });
    }
  }
  return issues;
}

export const workerResolver = structuredResolver<WorkerDraft, EventWorkerProfileInput>(
  parseWorkerDraft,
  workerIssues,
);
