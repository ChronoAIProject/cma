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
  const key = 'cma:tree:viewer-one:collapsed';
  window.localStorage.setItem(key, '["workspace:saved"]');
  const write = vi.spyOn(window.localStorage, 'setItem').mockImplementation(() => {
    throw new Error('Storage quota exceeded');
  });
  const hook = renderHook(() => useTreeCollapse('viewer-one'));
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:saved']));
  act(() => hook.result.current.toggle('workspace:one'));
  expect(write).toHaveBeenCalledWith(key, '["workspace:saved","workspace:one"]');
  expect(window.localStorage.getItem(key)).toBe('["workspace:saved"]');
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:saved', 'workspace:one']));
  act(() => hook.result.current.toggle('workspace:one'));
  expect(write).toHaveBeenCalledTimes(2);
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:saved']));
});

it('updates only the active viewer when a collapse preference changes in another tab', () => {
  const key = 'cma:tree:viewer-one:collapsed';
  const other = 'cma:tree:viewer-two:collapsed';
  const hook = renderHook(({ viewer }) => useTreeCollapse(viewer), {
    initialProps: { viewer: 'viewer-one' },
  });
  const receive = (name: string, value: string) => {
    localStorage.setItem(name, value);
    window.dispatchEvent(new StorageEvent('storage', { key: name }));
  };
  act(() => receive(other, '["workspace:two"]'));
  expect(hook.result.current.collapsed).toEqual(new Set());
  act(() => receive(key, '["workspace:one"]'));
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:one']));
  hook.rerender({ viewer: 'viewer-two' });
  act(() => receive(key, '[]'));
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:two']));
});

it('applies the rendered collapse action when storage changes before its notification', () => {
  const key = 'cma:tree:viewer-one:collapsed';
  const hook = renderHook(() => useTreeCollapse('viewer-one'));
  expect(hook.result.current.collapsed.has('workspace:one')).toBe(false);
  localStorage.setItem(key, '["workspace:one","workspace:remote"]');
  act(() => hook.result.current.toggle('workspace:one'));
  expect(hook.result.current.collapsed).toEqual(new Set(['workspace:one', 'workspace:remote']));
  expect(JSON.parse(localStorage.getItem(key)!)).toEqual(['workspace:one', 'workspace:remote']);
});
