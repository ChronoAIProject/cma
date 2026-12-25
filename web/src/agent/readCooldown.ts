import type { CmaWebClient } from '../api/client';
import { detailReadSource } from '../api/detailReads';
import { createRetryDeadlines } from '../data/retryDeadlines';
import { isIdentityChanged } from './transport/identity';

interface Cooldown {
  readonly retryAt: number;
  readonly check?: () => void;
}
interface Scope {
  readonly viewer?: string;
}
const scopes = new WeakMap<CmaWebClient, Scope>();
// A full scope delays unknown Agents conservatively instead of evicting a live
// deadline and allowing a remount to bypass server pacing.
const cooldowns = createRetryDeadlines<Cooldown>({ limit: 64 });

function scopeFor(client: CmaWebClient, viewer?: string) {
  const source = detailReadSource(client);
  let scope = scopes.get(source);
  if (!scope || scope.viewer !== viewer) {
    scope = { viewer };
    scopes.set(source, scope);
  }
  return scope;
}

const live = (value?: Cooldown) => (value && value.retryAt > Date.now() ? value : undefined);

/** Retry timing only: resource values and authority never survive through this map. */
export function readCooldown(client: CmaWebClient, viewer: string | undefined, agent?: string) {
  if (!agent) return 0;
  const scope = scopeFor(client, viewer);
  const value = live(cooldowns.get(scope, agent)) ?? live(cooldowns.overflow(scope));
  if (!value) return 0;
  try {
    value.check?.();
  } catch (error) {
    cooldowns.reset(scope);
    if (!isIdentityChanged(error)) console.warn('Agent read retry identity could not be checked');
    return 0;
  }
  return value.retryAt;
}

export function rememberReadCooldown(
  client: CmaWebClient,
  viewer: string | undefined,
  agent: string,
  at: number,
) {
  const scope = scopeFor(client, viewer);
  // The Agent's latest state replaces its cooldown, even with an earlier one.
  cooldowns.clear(scope, agent, cooldowns.get(scope, agent));
  if (at <= Date.now()) return;
  let check: (() => void) | undefined;
  try {
    check = client.agentTransport?.identityFence();
  } catch {
    console.warn('Agent read retry identity could not be captured');
    return;
  }
  cooldowns.extend(scope, agent, { retryAt: at, check });
}
