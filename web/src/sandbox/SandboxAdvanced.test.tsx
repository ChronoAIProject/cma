import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import type { SandboxEvent } from '../api/types';
import { agentClient } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { SandboxAdvanced } from './SandboxAdvanced';

it('announces loading, suppresses duplicate errors, and returns focus to Close on retry', async () => {
  let fail!: (error: Error) => void;
  let finish!: (events: SandboxEvent[]) => void;
  const initial = new Promise<SandboxEvent[]>((_, reject) => {
    fail = reject;
  });
  const retry = new Promise<SandboxEvent[]>((resolve) => {
    finish = resolve;
  });
  const readSandboxEvents = vi.fn().mockReturnValueOnce(initial).mockReturnValueOnce(retry);
  render(
    <SandboxAdvanced
      client={agentClient({ readSandboxEvents })}
      sandbox={{ ...sandboxFixture(), workspaces: [] }}
      onClose={vi.fn()}
    />,
  );
  const dialog = screen.getByRole('dialog', { name: 'Technical details' });
  const close = within(dialog).getByRole('button', { name: 'Close' });
  const events = within(dialog).getByRole('region', { name: 'Events' });
  const status = within(events).getByRole('status');
  const alert = within(events).getByRole('alert');
  expect(close).toHaveFocus();
  expect(await within(status).findByText('Loading events')).toBeInTheDocument();

  await act(async () => fail(new Error('Events unavailable.')));
  await waitFor(() => expect(alert).toHaveTextContent('Events unavailable.'));
  expect(status).toBeEmptyDOMElement();
  expect(close).toHaveFocus();

  const retryButton = within(events).getByRole('button', { name: 'Try again' });
  retryButton.focus();
  fireEvent.click(retryButton);
  await waitFor(() => expect(close).toHaveFocus());
  await waitFor(() => expect(status).toHaveTextContent('Loading events'));
  await act(async () => finish([]));
  await waitFor(() => expect(status).toHaveTextContent('No events'));
  expect(within(events).getByRole('status')).toBe(status);
  expect(within(events).getByRole('alert')).toBe(alert);
  expect(alert).toBeEmptyDOMElement();
  expect(close).toHaveFocus();
});
