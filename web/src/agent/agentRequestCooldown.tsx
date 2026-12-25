import { ApiError } from '@cma/client';
import { useProvisioningClock } from '../create/useProvisioningClock';
import { useRetryCooldown } from '../ui/useRetryCooldown';
import { retryDeadline } from '../vocabulary/limits';

export function agentRequestRetryAt(error: unknown): number | null | undefined {
  if (error instanceof ApiError && error.status === 429)
    return retryDeadline(error.retryAfterMs) ?? null;
}

export function useAgentRequestCooldown(retryAt: number | null | undefined) {
  const waiting = useRetryCooldown(retryAt ?? undefined);
  const now = useProvisioningClock(waiting);
  if (retryAt === undefined) return;
  const refused = 'Too many requests. Try again.';
  // The service stated no wait, so no later moment will announce the refusal.
  if (retryAt === null) return { waiting, message: refused, announcement: refused };
  const seconds = Math.max(1, Math.ceil((retryAt - now) / 1000));
  return {
    waiting,
    message: waiting ? `Too many requests. Retry in ${seconds}s.` : refused,
    announcement: waiting
      ? 'Too many requests. Retry is temporarily unavailable.'
      : 'You can try again now.',
  };
}

export function AgentRequestCooldownNotice({
  message,
  announcement,
}: {
  readonly message: string;
  readonly announcement: string;
}) {
  if (message === announcement) return <p role="alert">{message}</p>;
  return (
    <p>
      <span aria-hidden="true">{message}</span>
      <span className="sr-only" role="alert">
        {announcement}
      </span>
    </p>
  );
}
