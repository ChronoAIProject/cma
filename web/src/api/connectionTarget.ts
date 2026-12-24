/** What a check of service connections is about. */
export type ConnectionTarget =
  | {
      readonly type: 'sandbox_profile';
      readonly profile: { readonly id: string; readonly revision: number };
    }
  | { readonly type: 'sandbox' | 'workspace' | 'agent' | 'launch'; readonly id: string }
  | { readonly type: 'agent_access_request'; readonly id: string }
  | {
      readonly type: 'agent_service_access';
      readonly id: string;
      readonly services: readonly string[];
    };

/** Accepts only the targets that a public refusal can name. */
export function isConnectionTarget(value: unknown): value is ConnectionTarget {
  if (typeof value !== 'object' || value === null) return false;
  const candidate = value as { type?: unknown; id?: unknown; profile?: unknown };
  if (
    (candidate.type === 'sandbox' ||
      candidate.type === 'workspace' ||
      candidate.type === 'agent' ||
      candidate.type === 'launch') &&
    typeof candidate.id === 'string' &&
    candidate.id.length > 0
  )
    return true;
  if (
    candidate.type !== 'sandbox_profile' ||
    typeof candidate.profile !== 'object' ||
    candidate.profile === null
  )
    return false;
  const profile = candidate.profile as { id?: unknown; revision?: unknown };
  return (
    typeof profile.id === 'string' &&
    profile.id.length > 0 &&
    typeof profile.revision === 'number' &&
    Number.isSafeInteger(profile.revision) &&
    profile.revision > 0
  );
}
