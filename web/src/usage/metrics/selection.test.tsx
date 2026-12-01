import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { retainUsageSelectionForSignIn, useUsageSelection } from './selection';

afterEach(() => {
  sessionStorage.clear();
  window.history.replaceState(null, '', '/');
  vi.restoreAllMocks();
});

it.each([
  { principal: 'local-original', delay: 0, sandbox: 'sbx-1' },
  { principal: 'local-different', delay: 0, sandbox: '' },
  { principal: 'local-original', delay: 11 * 60 * 1000, sandbox: '' },
])(
  'restores the Usage selection only for the original account within the sign-in window',
  ({ principal, delay, sandbox }) => {
    const now = Date.now();
    vi.spyOn(Date, 'now').mockReturnValue(now);
    window.history.replaceState(null, '', '/usage?sandbox=sbx-1&unknown=discard');
    retainUsageSelectionForSignIn('local-original');
    window.history.replaceState(null, '', '/usage');
    vi.mocked(Date.now).mockReturnValue(now + delay);

    const { result, unmount } = renderHook(() => useUsageSelection(false, principal));
    expect(result.current[0].sandbox).toBe(sandbox);
    expect(window.location.search).toBe(sandbox ? '?sandbox=sbx-1' : '');
    unmount();

    window.history.replaceState(null, '', '/usage');
    const next = renderHook(() => useUsageSelection(false, 'local-original'));
    expect(next.result.current[0].sandbox).toBe('');
  },
);

it('keeps history and fragments intact and rejects a late write to a different route', () => {
  const state = { usageBackground: '/agents' };
  window.history.replaceState(state, '', '/usage?range=7d#section');
  const { result } = renderHook(() => useUsageSelection(false));
  const [selection, update] = result.current;
  act(() => update({ ...selection, range: '30d' }));
  expect(window.location.search).toBe('?range=30d');
  expect(window.location.hash).toBe('#section');
  expect(window.history.state).toEqual(state);

  act(() => {
    window.history.replaceState(null, '', '/agents?keep=1');
    update(selection);
  });
  expect(window.location.search).toBe('?keep=1');
});
