import { clearSignedOutTab } from '../auth/tabRecovery';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { SIGN_OUT_NOTICE_KEY } from '../state/authRecovery';
import { handoffGeneration, retainVerifiedHandoffOwner } from '../state/verifiedHandoff';
import {
  clearFatherDraft,
  parseFatherDraft,
  readFatherDraft,
  retainFatherDraftForSignIn,
  validateFatherDraft,
} from './fatherDraft';

const draft = { v: 1, name: '研究助手', instructions: 'Explain papers.\n请用中文回答。' };
const search = (value: unknown) => `?setup=${encodeURIComponent(JSON.stringify(value))}`;
const owner = 'fixture-owner';
beforeEach(clearSignedOutTab);
afterEach(() => {
  vi.restoreAllMocks();
  window.history.replaceState(null, '', '/');
});

it('accepts only a bounded plain-text suggestion and never interprets markup', () => {
  expect(parseFatherDraft(search(draft))).toEqual(draft);
  const markup = { ...draft, instructions: '<img src=x onerror=alert(1)> is quoted text.' };
  expect(parseFatherDraft(search(markup))).toEqual(markup);
  expect(parseFatherDraft('?unrelated=one')).toBeUndefined();
  expect(() => validateFatherDraft({ ...draft, name: '字'.repeat(27) })).toThrow();
  expect(() => validateFatherDraft({ ...draft, instructions: '字'.repeat(1366) })).toThrow();
  expect(() => validateFatherDraft({ ...draft, name: 'two\nlines' })).toThrow();
});

it.each([
  { ...draft, owner: 'other-person' },
  { ...draft, services: ['admin'] },
  { ...draft, callback_url: 'https://example.test' },
  { ...draft, token: 'not-a-credential' },
  { ...draft, v: 2 },
  { ...draft, name: '' },
  { ...draft, instructions: ' ' },
  null,
  [],
])('rejects unauthorized fields or malformed setup data: %j', (value) => {
  expect(() => parseFatherDraft(search(value))).toThrow();
});

it('rejects ambiguous and oversized links', () => {
  expect(() => parseFatherDraft(`${search(draft)}&setup=null`)).toThrow();
  expect(() => parseFatherDraft('?setup=%7B')).toThrow();
  expect(() => parseFatherDraft(`?setup=${'x'.repeat(25000)}`)).toThrow();
});

it('preserves only the reviewed suggestion through a clean sign-in return path', () => {
  window.history.replaceState(null, '', `/bots/new${search(draft)}`);
  expect(sessionStorage.length).toBe(0);
  retainFatherDraftForSignIn(handoffGeneration());
  window.history.replaceState(null, '', '/bots/new');
  expect(readFatherDraft(owner)).toBeUndefined();
  retainVerifiedHandoffOwner(owner);
  expect(readFatherDraft(owner)).toEqual(draft);
  expect(readFatherDraft('another-owner')).toBeUndefined();
  clearFatherDraft(handoffGeneration());
  expect(readFatherDraft(owner)).toBeUndefined();
  expect(sessionStorage.length).toBe(0);
});

it('does not capture setup data on unrelated routes or erase unrelated URL parameters', () => {
  window.history.replaceState(null, '', `/profiles${search(draft)}`);
  retainFatherDraftForSignIn(handoffGeneration());
  expect(sessionStorage.length).toBe(0);
  const state = {
    cmaNavigation: { session: 'prepared-document', index: 2, documentBoundary: true },
    usageBackground: '/artifacts',
    unrelated: { retained: true },
  };
  window.history.replaceState(state, '', `/bots/new${search(draft)}&from=telegram#review`);
  clearFatherDraft(handoffGeneration());
  expect(window.location.search).toBe('?from=telegram');
  expect(window.location.hash).toBe('#review');
  expect(window.history.state).toMatchObject({ unrelated: state.unrelated });
  // The router has replaced the fields of the release before.
  expect(window.history.state).toMatchObject({ cmaNavigation: { session: 'router' } });
  expect(window.history.state).not.toHaveProperty('usageBackground');
});

it.each(['expired', 'signed out elsewhere'] as const)(
  'discards an anonymous handoff that has %s',
  (boundary) => {
    const now = Date.now();
    const clock = vi.spyOn(Date, 'now').mockReturnValue(now);
    window.history.replaceState(null, '', `/bots/new${search(draft)}`);
    retainFatherDraftForSignIn(handoffGeneration());
    window.history.replaceState(null, '', '/bots/new');
    if (boundary === 'expired') clock.mockReturnValue(now + 30 * 60 * 1000);
    else window.localStorage.setItem(SIGN_OUT_NOTICE_KEY, crypto.randomUUID());
    retainVerifiedHandoffOwner(owner);
    expect(readFatherDraft(owner)).toBeUndefined();
  },
);

it('fences a stale sign-in writer after a verified owner replaces the previous owner', () => {
  retainVerifiedHandoffOwner(owner);
  const previous = handoffGeneration();
  retainVerifiedHandoffOwner('another-owner');
  window.history.replaceState(null, '', `/bots/new${search(draft)}`);
  retainFatherDraftForSignIn(previous);
  window.history.replaceState(null, '', '/bots/new');
  expect(readFatherDraft('another-owner')).toBeUndefined();
  expect(sessionStorage.length).toBe(0);
});

it('requires a durable claim before allowing recovery and ignores legacy drafts', () => {
  const legacyKey = 'cma:bot-father-draft:v1';
  sessionStorage.setItem(legacyKey, JSON.stringify(draft));
  retainVerifiedHandoffOwner(owner);
  expect(readFatherDraft(owner)).toBeUndefined();
  expect(sessionStorage.getItem(legacyKey)).toBeNull();

  clearSignedOutTab();
  window.history.replaceState(null, '', `/bots/new${search(draft)}`);
  retainFatherDraftForSignIn(handoffGeneration());
  window.history.replaceState(null, '', '/bots/new');
  vi.spyOn(Object.getPrototypeOf(sessionStorage), 'setItem').mockImplementation(() => {
    throw new DOMException('Storage write refused', 'SecurityError');
  });
  retainVerifiedHandoffOwner(owner);
  expect(readFatherDraft(owner)).toBeUndefined();
  expect(sessionStorage.getItem('cma:bot-father-draft:v2')).toBeNull();
});

it('keeps a signed-out handoff revoked when both removal and replacement are refused', () => {
  window.history.replaceState(null, '', `/bots/new${search(draft)}`);
  retainFatherDraftForSignIn(handoffGeneration());
  window.history.replaceState(null, '', '/bots/new');
  retainVerifiedHandoffOwner(owner);
  expect(readFatherDraft(owner)).toEqual(draft);
  const storage = Object.getPrototypeOf(sessionStorage);
  for (const method of ['removeItem', 'setItem'] as const) {
    vi.spyOn(storage, method).mockImplementation(() => {
      throw new DOMException('Storage mutation refused', 'SecurityError');
    });
  }
  const warning = vi.spyOn(console, 'warn').mockImplementation(() => {});
  clearSignedOutTab();
  vi.mocked(storage.removeItem).mockRestore();
  vi.mocked(storage.setItem).mockRestore();

  retainVerifiedHandoffOwner(owner);
  expect(readFatherDraft(owner)).toBeUndefined();
  expect(warning).toHaveBeenCalledWith(
    'Could not clear persisted tab state. Cleanup will be retried.',
  );
});
