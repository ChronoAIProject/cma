import { act, fireEvent, screen, waitFor } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { teamChannel } from '../../../build/fixtures/eventGateway';
import { needsNavigationConfirmation, requestNavigation } from '../../routing/navigationGuard';
import { ChannelStudio } from '../studio/ChannelStudio';
import { renderInRouter as render } from '../../test/router';

const destination = { url: '/agents', state: null };
function reloadBlocked() {
  const event = new Event('beforeunload', { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
}
afterEach(() => vi.unstubAllGlobals());

it('protects existing edits, retains hidden drafts and lets the user confirm navigation', async () => {
  const done = vi.fn();
  const view = (active: boolean) => (
    <ChannelStudio channel={teamChannel} active={active} onDone={done} denied={vi.fn()} />
  );
  const { rerender } = render(view(true));
  const name = screen.getByLabelText('Channel name');
  expect(needsNavigationConfirmation(destination)).toBe(false);
  expect(reloadBlocked()).toBe(false);
  fireEvent.change(name, { target: { value: 'Unsubmitted channel name' } });
  expect(needsNavigationConfirmation(destination)).toBe(true);
  expect(reloadBlocked()).toBe(true);
  const proceed = vi.fn();
  act(() => requestNavigation(destination, proceed));
  expect(screen.getByRole('dialog', { name: 'Leave without saving?' })).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Stay' }));
  expect(proceed).not.toHaveBeenCalled();
  expect(name).toHaveValue('Unsubmitted channel name');
  rerender(view(false));
  expect(needsNavigationConfirmation(destination)).toBe(true);
  expect(reloadBlocked()).toBe(true);
  expect(name).toHaveValue('Unsubmitted channel name');
  act(() => requestNavigation(destination, proceed));
  fireEvent.click(screen.getByRole('button', { name: 'Leave without saving' }));
  expect(proceed).toHaveBeenCalledOnce();
  expect(needsNavigationConfirmation(destination)).toBe(false);
  expect(reloadBlocked()).toBe(false);
  rerender(view(true));
  expect(needsNavigationConfirmation(destination)).toBe(true);
  expect(sessionStorage.length).toBe(0);
});

it('protects an uncertain request until its original save is confirmed', async () => {
  const saved = {
    ...teamChannel,
    version: teamChannel.version + 1,
    definition: { ...teamChannel.definition, name: 'Changed name' },
  };
  const fetcher = vi
    .fn<typeof fetch>()
    .mockRejectedValueOnce(new Error('Response lost'))
    .mockResolvedValueOnce(Response.json(saved));
  vi.stubGlobal('fetch', fetcher);
  render(<ChannelStudio channel={teamChannel} onDone={vi.fn()} denied={vi.fn()} />);
  fireEvent.change(screen.getByLabelText('Channel name'), { target: { value: 'Changed name' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save configuration' }));
  await screen.findByText('Response lost');
  const proceed = vi.fn();
  act(() => requestNavigation(destination, proceed));
  expect(screen.getByRole('dialog', { name: 'Leave before confirming the save?' })).toBeVisible();
  fireEvent.click(screen.getByRole('button', { name: 'Stay' }));
  expect(proceed).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole('button', { name: 'Retry same request' }));
  await waitFor(() => expect(needsNavigationConfirmation(destination)).toBe(false));
  expect(reloadBlocked()).toBe(false);
  expect(fetcher.mock.calls[0]?.[1]?.body).toBe(fetcher.mock.calls[1]?.[1]?.body);
  expect(fetcher.mock.calls[0]?.[1]?.headers).toEqual(fetcher.mock.calls[1]?.[1]?.headers);
});

it('retains dirty channel fields when only the routing request is confirmed', async () => {
  const saved = { ...teamChannel, version: teamChannel.version + 1 };
  const fetcher = vi.fn<typeof fetch>().mockResolvedValue(Response.json(saved));
  vi.stubGlobal('fetch', fetcher);
  const done = vi.fn();
  render(<ChannelStudio channel={teamChannel} onDone={done} denied={vi.fn()} />);
  fireEvent.change(screen.getByLabelText('Channel name'), { target: { value: 'Still unsaved' } });
  fireEvent.click(screen.getByRole('button', { name: 'Save routing' }));
  await waitFor(() => expect(done).toHaveBeenCalledOnce());
  expect(screen.getByLabelText('Channel name')).toHaveValue('Still unsaved');
  expect(needsNavigationConfirmation(destination)).toBe(true);
  expect(reloadBlocked()).toBe(true);
});
