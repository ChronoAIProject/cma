import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { publishSignOutNotice, SIGN_OUT_NOTICE_KEY } from './authRecovery';
import { currentSignIn, endSignIn } from './signIn';

const KEY = 'cma.auth.sign-in';
const UUID = '[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}';

beforeEach(() => localStorage.clear());
afterEach(() => {
  vi.restoreAllMocks();
  endSignIn();
  localStorage.clear();
});

/** Another tab shares the storage, but none of this tab's memory. */
async function anotherTab() {
  vi.resetModules();
  return import('./signIn');
}

it('stays the same while the person stays signed in, in every tab and after a reload', async () => {
  const signIn = currentSignIn();
  expect(currentSignIn()).toBe(signIn);
  expect((await anotherTab()).currentSignIn()).toBe(signIn);
});

it('holds only a random value', () => {
  sessionStorage.setItem('cma:task-viewer', 'person-1');
  currentSignIn();
  expect(localStorage.getItem(KEY)).toMatch(new RegExp(`^${UUID}$`));
  publishSignOutNotice();
  expect(currentSignIn()).toMatch(new RegExp(`^${UUID}/${UUID}$`));
  const keys = Array.from({ length: localStorage.length }, (_, index) => localStorage.key(index));
  expect(keys.sort()).toEqual([KEY, SIGN_OUT_NOTICE_KEY].sort());
  sessionStorage.removeItem('cma:task-viewer');
});

it('changes when the sign-in ends here', () => {
  const signIn = currentSignIn();
  endSignIn();
  expect(currentSignIn()).not.toBe(signIn);
});

it('changes when another tab ends the sign-in', async () => {
  const signIn = currentSignIn();
  (await anotherTab()).endSignIn();
  expect(currentSignIn()).not.toBe(signIn);
});

it('changes when a tab with an older version signs out', () => {
  const signIn = currentSignIn();
  // An older version writes the notice and does not know the marker.
  publishSignOutNotice();
  expect(currentSignIn()).not.toBe(signIn);
});

it('counts a reload as another sign-in while the browser refuses storage', async () => {
  vi.spyOn(localStorage, 'getItem').mockImplementation(() => {
    throw new DOMException('Storage is not available', 'SecurityError');
  });
  const signIn = currentSignIn();
  expect(currentSignIn()).toBe(signIn);
  expect((await anotherTab()).currentSignIn()).not.toBe(signIn);
});

it('counts a reload as another sign-in while the storage is full', async () => {
  vi.spyOn(localStorage, 'setItem').mockImplementation(() => {
    throw new DOMException('Full', 'QuotaExceededError');
  });
  const signIn = currentSignIn();
  expect(currentSignIn()).toBe(signIn);
  expect((await anotherTab()).currentSignIn()).not.toBe(signIn);
  endSignIn();
  expect(currentSignIn()).not.toBe(signIn);
});
