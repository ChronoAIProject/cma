import { act, renderHook } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { setTextSize, startTextSize, useSystemTextSize } from './textSize';

const key = 'cma:system-text-size';

it('applies the existing browser preference on start and synchronizes subscribed controls', () => {
  localStorage.setItem(key, 'large');
  const stop = startTextSize();
  const { result } = renderHook(useSystemTextSize);
  try {
    expect(document.documentElement.dataset.systemTextSize).toBe('large');
    expect(result.current).toBe('large');
    act(() => setTextSize('medium'));
    expect(localStorage.getItem(key)).toBe('medium');
    expect(result.current).toBe('medium');
    act(() => {
      localStorage.setItem(key, 'small');
      window.dispatchEvent(new StorageEvent('storage', { key }));
    });
    expect(document.documentElement.style.getPropertyValue('--cma-system-font-scale')).toBe('0.9');
    expect(result.current).toBe('small');
  } finally {
    stop();
  }
});

it('keeps a refused write visible in the current tab', () => {
  localStorage.setItem(key, 'small');
  const stop = startTextSize();
  const write = vi.spyOn(window.localStorage, 'setItem').mockImplementation(() => {
    throw new DOMException('Fixture quota refusal', 'QuotaExceededError');
  });
  const warn = vi.spyOn(console, 'warn').mockImplementation(() => {});
  try {
    setTextSize('large');
    expect(document.documentElement.dataset.systemTextSize).toBe('large');
    expect(localStorage.getItem(key)).toBe('small');
    expect(warn).toHaveBeenCalledOnce();
  } finally {
    write.mockRestore();
    warn.mockRestore();
    setTextSize('medium');
    stop();
  }
});
