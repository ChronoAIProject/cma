import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { publishSignOutNotice } from '../state/authRecovery';
import { retainAgentShareForSignIn } from '../resources/agentShareToken';
import { subscribe } from '../routing/navigation';
import { claimDocumentShareToken, retainDocumentShareForSignIn } from '../state/documentShare';
import { resetVerifiedHandoffOwner, retainVerifiedHandoffOwner } from '../state/verifiedHandoff';
import { documentShareUrl } from './shareToken';

const id = `doc_${'a'.repeat(32)}`;
const token = 'b'.repeat(64);
const owner = 'reader';
const route = `/artifacts/${id}`;
const key = `cma:document-share:${id}`;

beforeEach(() => {
  window.history.replaceState({}, '', '/');
  sessionStorage.clear();
  localStorage.clear();
  resetVerifiedHandoffOwner();
});
afterEach(() => vi.restoreAllMocks());

it('keeps the fragment out of the sign-in return URL and binds the handoff to its first owner', () => {
  window.history.replaceState({}, '', `${route}#token=${token}`);
  retainDocumentShareForSignIn(id);
  expect(window.location.hash).toBe('');
  expect(window.location.search).toBe('');
  retainVerifiedHandoffOwner(owner);
  expect(claimDocumentShareToken(id, owner)).toBe(token);
  expect(claimDocumentShareToken(`doc_${'c'.repeat(32)}`, owner)).toBeUndefined();
  expect(claimDocumentShareToken(id, 'other')).toBeUndefined();
});

it('expires retained authority and rejects invalid link identities and tokens', () => {
  expect(() => documentShareUrl('../unsafe', token)).toThrow();
  expect(() => documentShareUrl(id, 'invalid')).toThrow();
  retainVerifiedHandoffOwner(owner);
  sessionStorage.setItem(
    key,
    JSON.stringify({ token, owner, signOutNotice: null, expiresAt: Date.now() - 1 }),
  );
  expect(claimDocumentShareToken(id, owner)).toBeUndefined();
  window.history.replaceState({}, '', `${route}#token=invalid`);
  expect(claimDocumentShareToken(id, owner)).toBeUndefined();
});

it('refuses unbound legacy records and handoffs predating the latest sign-out notice', () => {
  retainVerifiedHandoffOwner(owner);
  sessionStorage.setItem(key, JSON.stringify({ token, expiresAt: Date.now() + 1_000 }));
  expect(claimDocumentShareToken(id, owner)).toBeUndefined();
  window.history.replaceState({}, '', `${route}#token=${token}`);
  expect(claimDocumentShareToken(id, owner)).toBe(token);
  publishSignOutNotice();
  expect(claimDocumentShareToken(id, owner)).toBeUndefined();
});

it('refuses sign-in when fragment authority cannot be safely retained', () => {
  window.history.replaceState({}, '', `${route}#token=${token}`);
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('Blocked');
  });
  expect(() => retainDocumentShareForSignIn(id)).toThrow('Allow session storage');
  expect(window.location.hash).toContain(token);
});

it('does not capture a fresh link on behalf of a stale owner', () => {
  retainVerifiedHandoffOwner(owner);
  retainVerifiedHandoffOwner('other');
  window.history.replaceState({}, '', `${route}#token=${token}`);
  expect(claimDocumentShareToken(id, owner)).toBeUndefined();
  expect(sessionStorage.getItem(key)).toBeNull();
  expect(claimDocumentShareToken(id, 'other')).toBe(token);
});

it.each([
  ['an Agent', `/agent-manager/share/share_1#${token}`, () => retainAgentShareForSignIn('share_1')],
  ['a document', `${route}#token=${token}`, () => retainDocumentShareForSignIn(id)],
])('does not leave with the token of %s in the address', (_name, link, retain) => {
  window.history.replaceState({}, '', link);
  const refused = vi.spyOn(window.history, 'replaceState').mockImplementation(() => {
    throw new DOMException('Too many calls', 'SecurityError');
  });
  const stop = subscribe(() => {});
  // Neither try may pass while the token is still there.
  expect(retain).toThrow('then reopen');
  expect(retain).toThrow('then reopen');
  refused.mockRestore();
  retain();
  expect(window.location.hash).toBe('');
  stop();
});
