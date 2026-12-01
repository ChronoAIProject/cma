import { act, renderHook } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { useEditableList } from './useEditableList';

it('tracks the surviving identity when the owner accepts a duplicate removal', () => {
  const onChange = vi.fn();
  const { result, rerender } = renderHook(({ values }) => useEditableList(values, onChange), {
    initialProps: { values: ['duplicate', 'duplicate', 'last'] },
  });
  const [first, second, last] = result.current.keys;
  act(() => result.current.remove(0));
  expect(onChange).toHaveBeenCalledWith(['duplicate', 'last']);
  expect(result.current.keys).toEqual([first, second, last]);
  rerender({ values: ['duplicate', 'last'] });
  expect(result.current.keys).toEqual([second, last]);
});

it('preserves edited identity and allocates a new key when an item is added', () => {
  const onChange = vi.fn();
  const { result, rerender } = renderHook(({ values }) => useEditableList(values, onChange), {
    initialProps: { values: ['initial'] },
  });
  const [first] = result.current.keys;
  act(() => result.current.update(0, 'edited'));
  rerender({ values: ['edited'] });
  expect(result.current.keys).toEqual([first]);
  act(() => result.current.add('added'));
  rerender({ values: ['edited', 'added'] });
  expect(new Set(result.current.keys).size).toBe(2);
  expect(result.current.keys[0]).toBe(first);
});

it('uses retained identities and distinct new keys on an external replacement', () => {
  const onChange = vi.fn();
  const { result, rerender } = renderHook(({ values }) => useEditableList(values, onChange), {
    initialProps: { values: ['alpha', 'beta', 'alpha'] },
  });
  const [first, second, third] = result.current.keys;
  act(() => result.current.remove(1));
  rerender({ values: ['beta', 'alpha', 'alpha', 'new'] });
  expect(result.current.keys.slice(0, 3)).toEqual([second, first, third]);
  expect(new Set(result.current.keys).size).toBe(4);
  expect(result.current.keys[3]).toBeDefined();
});
