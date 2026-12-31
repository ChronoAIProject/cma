import {
  Agents,
  raceWithAbortSignal,
  resolveConfig,
  ResourceAccess,
  Sandboxes,
  SandboxStandings,
} from '@cma/client';
import { createQueryClient } from './queryClient';
import { canObservePage } from './readRuntime';
import { startTransientRead } from './transientRead';

interface ReadValues {
  readonly agent: Awaited<ReturnType<Agents['readAccessible']>>;
  readonly access: Awaited<ReturnType<ResourceAccess['effective']>>;
  readonly organizations: Awaited<ReturnType<ResourceAccess['organizations']>>;
  readonly sandboxes: Awaited<ReturnType<Sandboxes['list']>>;
  readonly standing: Awaited<ReturnType<SandboxStandings['read']>>;
}

type Reads = { [Key in keyof ReadValues]?: ReturnType<typeof startTransientRead<ReadValues[Key]>> };

interface Startup {
  readonly owner: string;
  readonly agentId: string;
  readonly pathname: string;
  readonly expires: AbortSignal;
  readonly reads: Reads;
}

const openings = new WeakMap<AbortSignal, Startup>();

/** Retain these replies only for the initial route and the exact verified session lifetime. */
export function startAgentReads(agentId: string, owner: string, session: AbortSignal) {
  if (session.aborted || openings.has(session) || !canObservePage()) return;
  const pathname = window.location.pathname;
  const expires = AbortSignal.any([session, AbortSignal.timeout(2000)]);
  // The shell clears its query cache when it first installs the account epoch.
  // Keep these private requests under the already verified session instead.
  const queryClient = createQueryClient();
  const config = resolveConfig();
  const access = new ResourceAccess(config);
  const start = <Key extends keyof ReadValues>(
    key: Key,
    read: (signal: AbortSignal) => Promise<ReadValues[Key]>,
  ) => startTransientRead(queryClient, ['initial-agent', owner, agentId, key], read, session);
  const reads: Reads = {
    agent: start('agent', (signal) => new Agents(config).readAccessible(agentId, { signal })),
    access: start('access', (signal) => access.effective('agent', agentId, { signal })),
    organizations: start('organizations', (signal) => access.organizations({ signal })),
    sandboxes: start('sandboxes', (signal) =>
      new Sandboxes(config).list({ excludeRetired: true, signal }),
    ),
    standing: start('standing', (signal) =>
      new SandboxStandings(config).read({ timeoutMs: 2000, signal }),
    ),
  };
  for (const read of Object.values(reads)) void read.result.catch(() => undefined);
  openings.set(session, { owner, agentId, pathname, expires, reads });
  expires.addEventListener(
    'abort',
    () => {
      for (const read of Object.values(reads)) read.cancel();
      openings.delete(session);
    },
    { once: true },
  );
}

export function takeAgentStartupRead<Key extends keyof ReadValues>(
  session: AbortSignal | undefined,
  owner: string | undefined,
  signal: AbortSignal,
  key: Key,
  agentId?: string,
): Promise<ReadValues[Key]> | undefined {
  if (session === undefined || session.aborted || signal.aborted) return undefined;
  const startup = openings.get(session);
  if (
    startup === undefined ||
    startup.expires.aborted ||
    startup.owner !== owner ||
    startup.pathname !== window.location.pathname ||
    (agentId !== undefined && agentId !== startup.agentId)
  )
    return undefined;
  const read = startup.reads[key];
  delete startup.reads[key];
  if (!read) return undefined;
  const lifetime = AbortSignal.any([session, signal]);
  lifetime.addEventListener('abort', read.cancel, { once: true });
  return raceWithAbortSignal<ReadValues[Key]>(lifetime, () => read.result).finally(() =>
    lifetime.removeEventListener('abort', read.cancel),
  );
}
