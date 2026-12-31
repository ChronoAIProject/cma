import { act, fireEvent, screen, within } from '@testing-library/react';
import { renderServicePageWithQueryClient as render } from '../data/services/test-support';
import { afterEach, expect, it, vi } from 'vitest';
import { channelDraftStorageKey } from '../state/channels';
import { EventGateway } from './EventGateway';
import type { Channel } from './channelTypes';
import { readNewChannelDraft, writeNewChannelDraft } from './channelForm/newChannelDraft';
import { chooseStudioSource } from './channelForm/fields.test-support';
import { newChannelDraft } from './channelForm/model';

// Keep the selected channel's real page and focus target, without mounting its
// unrelated editor and Activity panel behind the draft.
vi.mock('./AddressedChannel', () => ({ AddressedChannel: () => null }));
vi.mock('./DeliveryFlow', () => ({ DeliveryFlow: () => null }));

const session = {
  authenticated: true as const,
  subject: 'owner',
  permissions: ['cma-eg:admin'],
  expires_at: 9999999999,
};

function unload() {
  const event = new Event('beforeunload', { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
}

afterEach(() => vi.unstubAllGlobals());

it('discards a dirty New channel draft and removes beforeunload on explicit Cancel', async () => {
  const existing: Channel = {
    record_id: 'existing-record',
    channel_id: 'existing-channel',
    version: 1,
    provider: { slug: 'cma_codex', level: 'l2' },
    definition: { name: 'Existing', sources: [], schema_version: 1 },
    endpoints: {
      custom_event_url: 'https://example.test/events',
      nyxid_callback_url: 'https://example.test/callback',
    },
  };
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async () => Response.json({ items: [existing] })),
  );
  vi.stubGlobal('EventSource', undefined);
  await act(async () => {
    render(<EventGateway session={session} denied={vi.fn()} />);
  });

  const sidebar = screen.getByRole('region', { name: 'Channels' });
  fireEvent.click(within(sidebar).getByRole('button', { name: /^Existing/ }));
  const existingDetails = screen.getByRole('region', { name: 'Existing details' });
  const existingHeading = within(existingDetails).getByRole('heading', { name: 'Existing' });
  expect(existingHeading).toBeVisible();
  const newButton = within(sidebar.parentElement!).getByRole('button', { name: 'New channel' });
  const content = within(existingDetails.parentElement!);
  newButton.focus();
  fireEvent.click(newButton);
  const heading = content.getByText('New channel', { selector: 'h1' });
  const panel = within(heading.closest('section')!);
  expect(unload()).toBe(false);
  chooseStudioSource('Telegram', 'Relay');
  fireEvent.change(panel.getByLabelText('Channel name'), { target: { value: 'Temp draft' } });
  fireEvent.change(panel.getByLabelText('NyxID channel key'), {
    target: { value: 'synthetic-channel-key' },
  });
  expect(unload()).toBe(true);
  expect(readNewChannelDraft(session.subject)?.fields.name).toBe('Temp draft');

  fireEvent.click(panel.getByRole('button', { name: 'Cancel' }));
  expect(existingHeading).toBeVisible();
  expect(heading).not.toBeInTheDocument();
  expect(newButton).toHaveFocus();
  expect(unload()).toBe(false);
  expect(readNewChannelDraft(session.subject)).toBeUndefined();
  expect(sessionStorage.length).toBe(1);
  const cleared = sessionStorage.getItem(channelDraftStorageKey(session.subject));
  expect(JSON.parse(cleared!)).toMatchObject({ state: { draft: null } });
});

it('opens an empty, editable draft after cancelling a draft with private fields', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async () => Response.json({ items: [] })),
  );
  vi.stubGlobal('EventSource', undefined);
  writeNewChannelDraft(
    session.subject,
    { ...newChannelDraft(session.subject), name: 'Discard this draft' },
    true,
  );
  const { container } = await act(async () =>
    render(<EventGateway session={session} denied={vi.fn()} />),
  );
  const draft = () => within(container.querySelector('.gateway-detail--create')!);
  chooseStudioSource('Telegram', 'Relay');
  fireEvent.change(draft().getByLabelText('NyxID channel key'), {
    target: { value: 'synthetic-channel-key' },
  });
  expect(unload()).toBe(true);
  fireEvent.click(draft().getByRole('button', { name: 'Cancel' }));

  const welcome = screen.getByRole('region', { name: 'Channel workspace' });
  fireEvent.click(within(welcome).getByRole('button', { name: 'New channel' }));
  const fresh = draft();
  const name = fresh.getByLabelText('Channel name');
  expect(name).toHaveValue('');
  expect(unload()).toBe(false);
  chooseStudioSource('Telegram', 'Relay');
  expect(fresh.getByLabelText('NyxID channel key')).toHaveValue('');
  fireEvent.change(name, { target: { value: 'Fresh draft' } });
  expect(unload()).toBe(true);
});
