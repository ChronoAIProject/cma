import { afterEach, expect, it, vi } from 'vitest';
import {
  clearSilentSignInAttempt,
  consumeConfirmedSignOut,
  matchesRecoveredConsent,
  recordSilentSignInAttempt,
  rememberRecoveredConsent,
} from './authRecovery';
import { agentShareHandoffPrefix, clearPersistedOnSignOut } from './persisted';
import {
  clearVerifiedHandoff,
  handoffGeneration,
  hasPendingVerifiedHandoff,
  readVerifiedHandoff,
  resetVerifiedHandoffOwner,
  retainVerifiedHandoffOwner,
  stageVerifiedHandoff,
} from './verifiedHandoff';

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

it('keeps an Agent share handoff scoped to its link and expires it at the session boundary', () => {
  vi.useFakeTimers();
  vi.setSystemTime(0);
  resetVerifiedHandoffOwner();
  const key = agentShareHandoffPrefix + 'share-a';
  stageVerifiedHandoff(key, 'a'.repeat(64), handoffGeneration());
  expect(hasPendingVerifiedHandoff(key)).toBe(true);
  expect(hasPendingVerifiedHandoff(agentShareHandoffPrefix + 'share-b')).toBe(false);
  vi.setSystemTime(30 * 60 * 1000);
  expect(hasPendingVerifiedHandoff(key)).toBe(false);
  clearVerifiedHandoff(key, handoffGeneration());
  expect(sessionStorage.getItem(key)).toBeNull();
});

it('claims a pending Agent share at first verification without extending its expiry', () => {
  const key = agentShareHandoffPrefix + 'share-claim';
  const token = 'd'.repeat(64);
  resetVerifiedHandoffOwner();
  stageVerifiedHandoff(key, token, handoffGeneration());
  const pending = JSON.parse(sessionStorage.getItem(key)!);
  expect(pending.owner).toBeNull();
  expect(readVerifiedHandoff(key, 'fixture-owner')).toBeUndefined();

  retainVerifiedHandoffOwner('fixture-owner');
  const claimed = JSON.parse(sessionStorage.getItem(key)!);
  expect(claimed.owner).toBe('fixture-owner');
  expect(claimed.expiresAt).toBe(pending.expiresAt);
  expect(readVerifiedHandoff(key, 'fixture-owner')).toBe(token);
  expect(hasPendingVerifiedHandoff(key)).toBe(false);
  clearPersistedOnSignOut();
  expect(sessionStorage.getItem(key)).toBeNull();
});

it.each(['account switch', 'sign-out'] as const)(
  'invalidates the Agent share after %s even when deletion fails',
  (transition) => {
    const key = agentShareHandoffPrefix + 'share-cleanup';
    const oldOwner = 'fixture-owner';
    retainVerifiedHandoffOwner(oldOwner);
    const generation = handoffGeneration();
    stageVerifiedHandoff(key, 'e'.repeat(64), generation);
    const removal = vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
      throw new DOMException('Storage unavailable', 'SecurityError');
    });
    try {
      if (transition === 'account switch') {
        retainVerifiedHandoffOwner('other-owner');
      } else {
        resetVerifiedHandoffOwner();
        clearPersistedOnSignOut();
        retainVerifiedHandoffOwner('other-owner');
      }
      expect(removal).toHaveBeenCalled();
      expect(sessionStorage.getItem(key) ?? '').toBe('');
      expect(readVerifiedHandoff(key, oldOwner)).toBeUndefined();
      expect(readVerifiedHandoff(key, 'other-owner')).toBeUndefined();

      stageVerifiedHandoff(key, 'f'.repeat(64), handoffGeneration());
      clearVerifiedHandoff(key, generation);
      expect(readVerifiedHandoff(key, 'other-owner')).toBe('f'.repeat(64));
    } finally {
      removal.mockRestore();
      clearPersistedOnSignOut();
      resetVerifiedHandoffOwner();
    }
  },
);

it('discards legacy Agent share records whose account continuity cannot be verified', () => {
  resetVerifiedHandoffOwner();
  const key = agentShareHandoffPrefix + 'legacy-share';
  sessionStorage.setItem(
    key,
    JSON.stringify({
      token: 'f'.repeat(64),
      expiresAt: Date.now() + 60_000,
      owner: null,
      signOutNotice: null,
    }),
  );
  expect(hasPendingVerifiedHandoff(key)).toBe(false);
  retainVerifiedHandoffOwner('fixture-owner');
  expect(readVerifiedHandoff(key, 'fixture-owner')).toBeUndefined();
  expect(sessionStorage.getItem(key)).toBeNull();
});
