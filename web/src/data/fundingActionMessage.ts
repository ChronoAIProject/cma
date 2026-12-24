/** The text for an account that may not start paid work, with the status that the server uses. */
export function fundingSentence(status: number): string {
  return status === 402
    ? 'Your account is restricted. Recheck billing status before trying again.'
    : 'Billing status is temporarily unavailable. Try again shortly.';
}

export type FundingActionMessage = {
  readonly kind: 'sandbox-funding-refusal';
  readonly status: number;
  readonly action: 'create' | 'start' | 'resume';
  readonly scope: object | undefined;
};

const generic = {
  create: 'Creation was refused. Your draft is saved.',
  start: 'The task could not be started. Your draft is saved.',
  resume: 'The Sandbox could not be resumed. Try again.',
};

export function fundingActionMessage(
  message: string | FundingActionMessage | undefined,
  enabledScope: object | undefined,
) {
  if (typeof message !== 'object') return message;
  if (!enabledScope || message.scope !== enabledScope) return generic[message.action];
  return fundingSentence(message.status);
}
