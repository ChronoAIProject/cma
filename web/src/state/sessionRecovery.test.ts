import { afterEach, expect, it, vi } from 'vitest';
import {
  clearSilentSignInAttempt,
  consumeConfirmedSignOut,
  matchesRecoveredConsent,
  recordSilentSignInAttempt,
  rememberRecoveredConsent,
} from './authRecovery';
import {
  clearAgentShareHandoff,
  readAgentShareHandoff,
  writeAgentShareHandoff,
} from './resourceRecovery';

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
