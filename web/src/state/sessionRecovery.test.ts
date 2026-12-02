import { afterEach, expect, it, vi } from 'vitest';
import {
  clearSilentSignInAttempt,
  consumeConfirmedSignOut,
  matchesRecoveredConsent,
  recordSilentSignInAttempt,
  rememberRecoveredConsent,
} from './authRecovery';
import {
  claimAgentShareHandoff,
  clearAgentShareHandoff,
  readAgentShareHandoff,
  writeAgentShareHandoff,
} from './resourceRecovery';
import { clearPersistedOnSignOut } from './persisted';

afterEach(() => vi.useRealTimers());

it('ties a consent recovery record to its owner and exact version pair', () => {
  rememberRecoveredConsent('owner-a', 'advertised-v2', 'accepted-v1');
  expect(matchesRecoveredConsent('owner-a', 'advertised-v2', 'accepted-v1')).toBe(true);
  expect(matchesRecoveredConsent('owner-b', 'advertised-v2', 'accepted-v1')).toBe(false);
  expect(matchesRecoveredConsent('owner-a', 'advertised-v3', 'accepted-v1')).toBe(false);
});

it('consumes the standalone sign-out marker once', () => {
  sessionStorage.setItem('cma.auth.confirmed-sign-out', '1');
  expect(consumeConfirmedSignOut()).toBe(true);
  expect(consumeConfirmedSignOut()).toBe(false);
});

it('honors an existing silent sign-in marker until identity is verified', () => {
  const key = 'cma.auth.silent-attempt';
  sessionStorage.setItem(key, '1');
  expect(recordSilentSignInAttempt(true)).toBe(false);
  clearSilentSignInAttempt();
  expect(recordSilentSignInAttempt(true)).toBe(true);
  expect(recordSilentSignInAttempt(true)).toBe(false);
  expect(sessionStorage.getItem(key)).toBe('1');
  clearSilentSignInAttempt();
  expect(recordSilentSignInAttempt(false)).toBe(true);
  clearSilentSignInAttempt();
});

it('refuses silent navigation when the tab cannot remember the attempt', () => {
  const warning = vi.spyOn(console, 'warn').mockImplementation(() => {});
  const blocked = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new DOMException('Storage unavailable', 'SecurityError');
  });
  try {
    expect(recordSilentSignInAttempt(true)).toBe(false);
    expect(warning).toHaveBeenCalledOnce();
  } finally {
    blocked.mockRestore();
    warning.mockRestore();
  }
});

it('keeps a share handoff scoped to its share and expires it at the session boundary', () => {
  vi.useFakeTimers();
  vi.setSystemTime(0);
  const fixtureToken = 'a'.repeat(64);
  writeAgentShareHandoff('share-a', fixtureToken);
  expect(readAgentShareHandoff('share-a')).toBe(fixtureToken);
  expect(readAgentShareHandoff('share-b')).toBeUndefined();
  vi.setSystemTime(30 * 60 * 1000);
  expect(readAgentShareHandoff('share-a')).toBeUndefined();
  clearAgentShareHandoff('share-a');
  expect(sessionStorage.getItem('cma:agent-share:share-a')).toBeNull();
});

it('stores the verified owner in the share handoff and clears it on confirmed sign-out', () => {
  const fixtureToken = 'c'.repeat(64);
  writeAgentShareHandoff('share-owned', fixtureToken, 'fixture-owner');
  const record = JSON.parse(sessionStorage.getItem('cma:agent-share:share-owned')!);
  expect(record.owner).toBe('fixture-owner');
  expect(readAgentShareHandoff('share-owned', 'fixture-owner')).toBe(fixtureToken);
  clearPersistedOnSignOut();
  expect(sessionStorage.getItem('cma:agent-share:share-owned')).toBeNull();
});

it('claims an anonymous handoff for its verified owner without extending its expiry', () => {
  const fixtureToken = 'd'.repeat(64);
  writeAgentShareHandoff('share-claim', fixtureToken);
  const key = 'cma:agent-share:share-claim';
  const before = JSON.parse(sessionStorage.getItem(key)!);
  expect(before.owner).toBeNull();
  expect(claimAgentShareHandoff('share-claim', 'fixture-owner')).toBe(fixtureToken);
  const claimed = JSON.parse(sessionStorage.getItem(key)!);
  expect(claimed.owner).toBe('fixture-owner');
  expect(claimed.expiresAt).toBe(before.expiresAt);
  expect(readAgentShareHandoff('share-claim', 'fixture-owner')).toBe(fixtureToken);
  clearAgentShareHandoff('share-claim');
});

it('keeps retained handoffs unavailable until failed session cleanup can be completed', () => {
  writeAgentShareHandoff('share-cleanup', 'e'.repeat(64), 'fixture-owner');
  const removal = vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
    throw new DOMException('Storage unavailable', 'SecurityError');
  });
  const warning = vi.spyOn(console, 'warn').mockImplementation(() => {});
  try {
    clearPersistedOnSignOut();
    expect(removal).toHaveBeenCalled();
    expect(readAgentShareHandoff('share-cleanup', 'fixture-owner')).toBeUndefined();
    expect(warning).toHaveBeenCalled();
  } finally {
    removal.mockRestore();
    warning.mockRestore();
    clearPersistedOnSignOut();
  }
  expect(sessionStorage.getItem('cma:agent-share:share-cleanup')).toBeNull();
});
