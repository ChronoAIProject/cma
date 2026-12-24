import { clearShareToken, refresh } from '../routing/history';
import { routePath } from '../routing/routes';
import { agentShareHandoffPrefix } from '../state/persisted';
import { heldShareToken, releaseShareToken } from '../state/shareLink';
import {
  clearVerifiedHandoff,
  handoffGeneration,
  hasPendingVerifiedHandoff,
  isVerifiedHandoffOwner,
  readVerifiedHandoff,
  stageVerifiedHandoff,
  validShareToken,
} from '../state/verifiedHandoff';

export function newAgentShareToken(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(32)), (byte) =>
    byte.toString(16).padStart(2, '0'),
  ).join('');
}

export function agentShareUrl(id: string, token: string): string {
  if (!validShareToken(token)) throw new Error('The share link could not be prepared.');
  return `${window.location.origin}${routePath({ kind: 'agent_share', shareId: id })}#${token}`;
}

function linkToken(id: string): string | undefined {
  refresh();
  return heldShareToken(agentShareHandoffPrefix + id);
}

export function readAgentShareToken(id: string, owner: string): string | undefined {
  if (!isVerifiedHandoffOwner(owner)) return undefined;
  try {
    return linkToken(id) ?? readVerifiedHandoff(agentShareHandoffPrefix + id, owner);
  } catch {
    console.warn('Could not verify a saved Agent share handoff.');
    return undefined;
  }
}

function retainFragment(id: string, generation: number): string | undefined {
  const key = agentShareHandoffPrefix + id;
  const token = linkToken(id);
  if (!token) return undefined;
  stageVerifiedHandoff(key, token, generation);
  if (!clearShareToken()) throw new Error('The browser kept the share token in the address.');
  releaseShareToken(key);
  return token;
}

export function retainAgentShareToken(
  id: string,
  owner: string,
  generation: number,
): string | undefined {
  if (generation !== handoffGeneration() || !isVerifiedHandoffOwner(owner)) return undefined;
  return retainFragment(id, generation) ?? readVerifiedHandoff(agentShareHandoffPrefix + id, owner);
}

export function clearAgentShareToken(id: string, generation: number): void {
  const key = agentShareHandoffPrefix + id;
  releaseShareToken(key);
  try {
    clearVerifiedHandoff(key, generation);
  } catch {
    console.warn('Could not clear a saved Agent share handoff.');
  }
}

/** Keep the bearer fragment out of the sign-in return target. */
export function retainAgentShareForSignIn(id: string, generation = handoffGeneration()): void {
  if (generation !== handoffGeneration())
    throw new Error('Open the original share link to sign in.');
  try {
    if (retainFragment(id, generation) || hasPendingVerifiedHandoff(agentShareHandoffPrefix + id))
      return;
  } catch {
    throw new Error('Allow session storage, then reopen the share link to sign in.');
  }
  throw new Error('Open the original share link before signing in.');
}
