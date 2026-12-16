import type { LaunchStepKey } from '@cma/client';

export const stepNames = {
  signing_in: 'Signing you in',
  checking_requirements: 'Account connections',
  sandbox: 'Preparing your sandbox',
  workspace: 'Setting up the workspace',
  agent: 'Starting your agent',
  first_message: 'First message',
  ready: 'Ready',
} satisfies Record<LaunchStepKey, string>;

export const provisioningNames = {
  sandbox: 'Sandbox',
  workspace: 'Workspace & agent',
  key_scope: 'Agent permissions',
} as const;

// The row already names the resource and reports its status.
const redundantDetails = new Set([
  'Preparing sandbox',
  'Creating sandbox',
  'Sandbox is ready',
  'Preparing workspace',
  'Creating workspace',
  'Workspace is ready',
  'Creating agent',
  'Starting agent',
  'Agent is ready',
]);

export function progressDetail(detail: string | undefined): string | undefined {
  const known: Readonly<Record<string, string>> = {
    'Launch work will be retried': 'CMA will try this step again.',
    'Launch orchestration is paused': 'CMA has paused preparation.',
    'Launch recovery is required': 'Your sandbox needs attention.',
    'Finishing launch': 'Finishing preparation.',
  };
  if (detail === undefined || detail === '' || redundantDetails.has(detail)) return undefined;
  if (known[detail] !== undefined) return known[detail];
  return /\b(launch|revision|digest|idempotency|reconcile|retained|capability|ceiling|checkpoint|reach|fence|userservice|mib|millis)\b|\b[a-z]+_[a-z_]+\b/i.test(
    detail,
  )
    ? undefined
    : detail;
}
