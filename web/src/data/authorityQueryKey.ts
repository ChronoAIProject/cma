import { resourceScopeId } from './sourceIdentity';

/** A source-free context also serves as a TanStack partial match across API sources. */
export function authorityQueryKey(
  userId: string | undefined,
  epoch: number,
  signal: AbortSignal | undefined,
  source: object | undefined,
  ...suffix: readonly unknown[]
) {
  const lifetime = resourceScopeId(signal);
  const context =
    source === undefined ? { lifetime } : { lifetime, source: resourceScopeId(source) };
  return [userId ?? null, epoch, context, ...suffix] as const;
}
