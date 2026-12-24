import { agentShareHandoffPrefix, documentShareHandoffPrefix } from './persisted';
import { handoffGeneration, stageVerifiedHandoff, validShareToken } from './verifiedHandoff';

/** The token of the last share link opened, until its page or sign-in claims it. */
let held: { readonly key: string; readonly token: string } | undefined;

function shareLink(pathname: string, hash: string) {
  const [, page, id] = /^\/(artifacts|agent-manager\/share)\/([^/]+)$/.exec(pathname) ?? [];
  if (!page || !id || hash.length < 2) return undefined;
  if (page !== 'artifacts') return { prefix: agentShareHandoffPrefix, id, token: hash.slice(1) };
  const token = new URLSearchParams(hash.slice(1)).get('token');
  return token === null ? undefined : { prefix: documentShareHandoffPrefix, id, token };
}

export const hasShareToken = (pathname: string, hash: string) =>
  shareLink(pathname, hash) !== undefined;

/**
 * Takes the token of a share link, so that nothing else reads it. `kept` says whether tab
 * storage has it too: without that, a reload finds it only in the address. Undefined when
 * the fragment is not that of a share link.
 */
export function takeShareToken(
  pathname: string,
  hash: string,
): { readonly kept: boolean } | undefined {
  const link = shareLink(pathname, hash);
  if (!link) return undefined;
  held = undefined;
  try {
    const key = link.prefix + decodeURIComponent(link.id);
    if (!validShareToken(link.token)) return { kept: false };
    held = { key, token: link.token };
    stageVerifiedHandoff(key, link.token, handoffGeneration());
    return { kept: true };
  } catch {
    return { kept: false };
  }
}

export function heldShareToken(key: string): string | undefined {
  return held?.key === key ? held.token : undefined;
}

export function releaseShareToken(key: string): void {
  if (held?.key === key) held = undefined;
}
