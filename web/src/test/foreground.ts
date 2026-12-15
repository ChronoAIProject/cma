import { act, fireEvent } from '@testing-library/react';
import { vi } from 'vitest';

export async function returnToVisiblePage(): Promise<void> {
  const visibility = vi.spyOn(document, 'visibilityState', 'get');
  const dispatch = () => fireEvent(document, new Event('visibilitychange', { bubbles: true }));
  try {
    visibility.mockReturnValue('hidden');
    await act(async () => dispatch());
    visibility.mockReturnValue('visible');
    await act(async () => dispatch());
  } finally {
    visibility.mockRestore();
  }
}
