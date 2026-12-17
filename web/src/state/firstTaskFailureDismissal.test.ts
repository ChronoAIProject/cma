import { beforeEach, expect, it } from 'vitest';
import { clearSignedOutTab } from '../auth/tabRecovery';
import { SIGN_OUT_NOTICE_KEY } from './authRecovery';
import {
  firstTaskFailureDismissed,
  rememberFirstTaskFailureDismissal,
} from './firstTaskFailureDismissal';

beforeEach(() => localStorage.clear());

it('remembers only the original owner, Agent and attempt until sign-out', () => {
  rememberFirstTaskFailureDismissal('owner', 'agent', 'attempt');
  expect(firstTaskFailureDismissed('owner', 'agent', 'attempt')).toBe(true);
  expect(firstTaskFailureDismissed('other owner', 'agent', 'attempt')).toBe(false);
  expect(firstTaskFailureDismissed('owner', 'another agent', 'attempt')).toBe(false);
  expect(firstTaskFailureDismissed('owner', 'agent', 'new attempt')).toBe(false);
  clearSignedOutTab();
  expect(firstTaskFailureDismissed('owner', 'agent', 'attempt')).toBe(false);
});

it('invalidates a dismissal after a sign-out in another tab', () => {
  rememberFirstTaskFailureDismissal('owner', 'agent', 'attempt');
  localStorage.setItem(SIGN_OUT_NOTICE_KEY, crypto.randomUUID());
  expect(firstTaskFailureDismissed('owner', 'agent', 'attempt')).toBe(false);
});
