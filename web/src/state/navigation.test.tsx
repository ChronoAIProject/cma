import { act, renderHook } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { useTreeCollapse } from './navigation';

afterEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
});

it('restores legacy collapse preferences for each viewer and writes the original format', () => {
  localStorage.setItem('cma:tree:viewer-one:collapsed', JSON.stringify(['workspace:one', 1]));
  const hook = renderHook(({ viewer }) => useTreeCollapse(viewer), {
    initialProps: { viewer: 'viewer-one' },
  });
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:one']));
  hook.rerender({ viewer: 'viewer-two' });
  expect(hook.result.current.collapsed).toEqual(new Set());
  act(() => hook.result.current.toggle('workspace:two'));
  hook.rerender({ viewer: 'viewer-one' });
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:one']));
  act(() => hook.result.current.toggle('workspace:one'));
  expect(localStorage.getItem('cma:tree:viewer-one:collapsed')).toBe('[]');
  expect(localStorage.getItem('cma:tree:viewer-two:collapsed')).toBe('["workspace:two"]');
});

it('keeps the in-memory collapse choice if persistence fails', () => {
  localStorage.setItem('cma:tree:viewer-one:collapsed', 'malformed');
  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('Storage quota exceeded');
  });
  const hook = renderHook(() => useTreeCollapse('viewer-one'));
  expect(hook.result.current.collapsed).toEqual(new Set());
  act(() => hook.result.current.toggle('workspace:one'));
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:one']));
  act(() => hook.result.current.toggle('workspace:one'));
  expect(hook.result.current.collapsed).toEqual(new Set());
});
