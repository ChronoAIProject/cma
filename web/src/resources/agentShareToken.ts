import { routePath } from '../routing/routes';
import {
  clearAgentShareHandoff,
  claimAgentShareHandoff,
  isAgentShareToken,
  readAgentShareHandoff,
  writeAgentShareHandoff,
} from '../state/resourceRecovery';

export function newAgentShareToken(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(32)), (byte) =>
    byte.toString(16).padStart(2, '0'),
  ).join('');
}

export function agentShareUrl(id: string, token: string): string {
  if (!isAgentShareToken(token)) throw new Error('The share link could not be prepared.');
  return `${window.location.origin}${routePath({ kind: 'agent_share', shareId: id })}#${token}`;
}

/** Reading does not change the URL, including React's repeated initial render. */
export function readAgentShareToken(id: string, owner?: string): string | undefined {
  const fragment = window.location.hash.slice(1);
  if (isAgentShareToken(fragment)) return fragment;
  return readAgentShareHandoff(id, owner);
}

/** Keep the bearer fragment out of OAuth URLs, HTTP requests and browser history. */
export function retainAgentShareToken(
  id: string,
  requireStorage = false,
  owner?: string,
): string | undefined {
  const token = window.location.hash.slice(1);
  if (isAgentShareToken(token)) {
    try {
      writeAgentShareHandoff(id, token, owner);
    } catch {
      if (requireStorage) {
        throw new Error('Allow session storage, then reopen the share link to sign in.');
      }
    }
    window.history.replaceState(
      window.history.state,
      '',
      window.location.pathname + window.location.search,
    );
    return token;
  }
  return owner === undefined ? readAgentShareHandoff(id) : claimAgentShareHandoff(id, owner);
}

export function clearAgentShareToken(id: string): void {
  clearAgentShareHandoff(id);
}

export function retainAgentShareForSignIn(id: string): void {
  if (!retainAgentShareToken(id, true)) {
    throw new Error('Open the original share link before signing in.');
  }
}
