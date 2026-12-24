import { act, render, screen, waitFor } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { AuthContextProvider } from '../auth/context';
import { tabCleanup } from '../tabCleanup';
import { focusFromPreviewFrame } from '../ui/focus';
import { subscribeToPageFocus } from './pageFocus';

it('revalidates on window return after an in-page preview focus handoff', async () => {
  const current = vi.fn(async () => ({ status: 'anonymous' }) as const);
  render(
    <AuthContextProvider
      tabCleanup={tabCleanup}
      provider={{ current, signIn: async () => {}, signOut: async () => {} }}
    >
      <iframe title="Report" />
      <button type="button">Return to preview</button>
    </AuthContextProvider>,
  );
  await waitFor(() => expect(current).toHaveBeenCalledTimes(1));
  const frame = screen.getByTitle<HTMLIFrameElement>('Report');
  const opener = screen.getByRole('button', { name: 'Return to preview' });
  const refresh = vi.fn();
  const unsubscribe = subscribeToPageFocus((focused) => {
    if (focused) refresh();
  });
  const notifyWindow = () => window.dispatchEvent(new Event('focus'));
  opener.addEventListener('focus', notifyWindow);
  try {
    frame.focus();
    await act(async () => focusFromPreviewFrame(frame, opener));
    expect(opener).toHaveFocus();
    expect(refresh).not.toHaveBeenCalled();
    expect(current).toHaveBeenCalledTimes(1);
    await act(async () => notifyWindow());
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(current).toHaveBeenCalledTimes(2);
  } finally {
    opener.removeEventListener('focus', notifyWindow);
    unsubscribe();
  }
});
