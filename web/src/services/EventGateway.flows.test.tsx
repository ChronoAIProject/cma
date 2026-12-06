import { act, fireEvent, isInaccessible, screen, waitFor, within } from '@testing-library/react';
import { renderServiceWithQueryClient as render } from '../data/services/test-support';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { EventGateway } from './EventGateway';
import type { Channel, ChannelListItem } from './ChannelEditor';
import { needsNavigationConfirmation, requestNavigation } from '../routing/navigationGuard';
import { resetAnnouncements } from '../ui/announcementTestSupport';
import { enterChannelField } from './channelForm/fields.test-support';

// Exercise the real graph without the lazy reveal in the lifecycle fixtures.
vi.mock('./DeliveryFlow', async () => ({
  DeliveryFlow: (await import('./DeliveryFlowCanvas')).DeliveryFlowCanvas,
}));

afterEach(() => {
  resetAnnouncements();
  vi.unstubAllGlobals();
});
const session = {
  authenticated: true as const,
  subject: 'owner',
  permissions: ['cma-eg:admin'],
  expires_at: 9999999999,
};
const json = (value: unknown) => new Response(JSON.stringify(value));

it('keeps the channel refresh focused when a read fails and can be retried', async () => {
  const actor = userEvent.setup();
  let rejectRead!: (error: Error) => void;
  const pending = new Promise<Response>((_resolve, reject) => {
    rejectRead = reject;
  });
  const read = vi
    .fn<() => Promise<Response>>()
    .mockResolvedValueOnce(json({ items: [channel('Existing')] }))
    .mockReturnValueOnce(pending)
    .mockResolvedValueOnce(json({ items: [] }));
  vi.stubGlobal(
    'fetch',
    vi.fn((path: string) => (path.endsWith('/v1/channels') ? read() : Promise.resolve(json({})))),
  );
  render(<EventGateway session={session} denied={vi.fn()} />);
  const sidebar = within(screen.getByRole('region', { name: 'Channels' }));
  await sidebar.findByRole('button', { name: /^Existing/ });
  const refresh = sidebar.getByRole('button', { name: 'Refresh channels' });
  refresh.focus();
  await actor.keyboard('{Enter}');
  expect(refresh).toHaveAttribute('aria-disabled', 'true');
  expect(refresh).toHaveFocus();
  await actor.keyboard('{Enter} ');
  expect(read).toHaveBeenCalledTimes(2);
  await act(async () => rejectRead(new Error('Channel read failed')));
  expect(sidebar.getByText('Channel read failed')).toBeVisible();
  expect(sidebar.getByRole('alert')).toHaveTextContent('Channel read failed');
  expect(refresh).toHaveFocus();
  await actor.keyboard('{Enter}');
  expect(await sidebar.findByText('No channels yet.')).toBeVisible();
  // The visible result can render before its queued announcement.
  await waitFor(() => {
    const polite = document.querySelector('[data-live-announcer] [aria-live="polite"]');
    expect(polite).toHaveTextContent('No channels yet.');
  });
  expect(sidebar.queryByText('Channel read failed')).not.toBeInTheDocument();
  expect(sidebar.queryByRole('alert')).not.toBeInTheDocument();
  expect(
    document.querySelector('[data-live-announcer] [aria-live="assertive"]')?.textContent ?? '',
  ).not.toContain('Channel read failed');
  expect(refresh).toHaveFocus();
  expect(read).toHaveBeenCalledTimes(3);
});

it.each([
  {
    mode: 'polite',
    result: 'No channels yet.',
    response: () => json({ items: [], next_cursor: null }),
  },
  {
    mode: 'assertive',
    result: 'Channel read failed',
    response: () =>
      new Response(JSON.stringify({ detail: 'Channel read failed' }), { status: 503 }),
  },
])(
  'announces a repeated channel result after the refresh settles ($mode)',
  async ({ mode, result, response }) => {
    let settleRefresh!: (value: Response) => void;
    const pending = new Promise<Response>((resolve) => {
      settleRefresh = resolve;
    });
    const read = vi
      .fn<() => Promise<Response>>()
      .mockResolvedValueOnce(response())
      .mockReturnValueOnce(pending);
    vi.stubGlobal(
      'fetch',
      vi.fn((path: string) => (path.endsWith('/v1/channels') ? read() : Promise.resolve(json({})))),
    );
    const announcement = () => {
      const region =
        mode === 'assertive'
          ? screen.queryByRole('alert')
          : document.querySelector<HTMLElement>('[data-live-announcer] [aria-live="polite"]');
      return region ? within(region).queryAllByText(result, { exact: true }) : [];
    };
    expect(announcement()).toHaveLength(0);
    render(<EventGateway session={session} denied={vi.fn()} />);
    await waitFor(() => expect(announcement()).toHaveLength(1));
    const first = announcement()[0];
    const refresh = screen.getByRole('button', { name: 'Refresh channels' });
    await act(async () => fireEvent.click(refresh));
    expect(refresh).toHaveAttribute('aria-disabled', 'true');
    expect(announcement()).toEqual([first]);
    expect(read).toHaveBeenCalledTimes(2);
    await act(async () => settleRefresh(response()));
    await waitFor(() => {
      const current = announcement();
      if (mode === 'assertive') {
        expect(current).toHaveLength(1);
        expect(current[0]).not.toBe(first);
      } else {
        expect(current).toHaveLength(2);
        expect(current[0]).toBe(first);
      }
    });
  },
);

it.each(['keyboard', 'pointer'])(
  'returns from a channel draft to the landing page by %s',
  async (input) => {
    const actor = userEvent.setup();
    vi.stubGlobal(
      'fetch',
      vi.fn().mockImplementation(async () => json({ items: [channel('Existing')] })),
    );
    await act(async () => render(<EventGateway session={session} denied={vi.fn()} />));
    const sidebar = within(screen.getByRole('region', { name: 'Channels' }));
    fireEvent.click(sidebar.getByRole('button', { name: /^Existing/ }));
    fireEvent.click(screen.getByRole('button', { name: 'New channel' }));
    fireEvent.change(screen.getByRole('textbox', { name: 'Channel name' }), {
      target: { value: 'Retained draft' },
    });
    const crumb = within(screen.getByRole('navigation', { name: 'Breadcrumb' })).getByRole('link', {
      name: 'Event Gateway',
    });
    expect(crumb).toHaveAttribute('href', '/event-gateway');
    if (input === 'keyboard') {
      crumb.focus();
      expect(crumb).toHaveFocus();
      await actor.keyboard('{Enter}');
    } else {
      await actor.click(crumb);
    }
    expect(screen.getByRole('region', { name: 'Channel workspace' })).toBeVisible();
    expect(screen.queryByRole('heading', { name: 'Existing' })).not.toBeInTheDocument();
    fireEvent.click(
      within(screen.getByRole('region', { name: 'Channel workspace' })).getByRole('button', {
        name: 'New channel',
      }),
    );
    expect(screen.getByRole('textbox', { name: 'Channel name' })).toHaveValue('Retained draft');
  },
);

function channel(id: string, version = 1): Channel {
  return {
    record_id: `${id}-record`,
    channel_id: `${id}-channel`,
    version,
    provider: { slug: 'cma_codex', level: 'l2' },
    definition: { name: id, sources: [], schema_version: 1 },
    endpoints: {
      custom_event_url: `https://example.test/${id}/events`,
      nyxid_callback_url: `https://example.test/${id}/callback`,
    },
  };
}
const select = async (name: string, openSettings = true) => {
  const dialog = screen.queryByRole('dialog');
  if (dialog) await userEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
  await userEvent.click(
    await within(screen.getByRole('region', { name: 'Channels' })).findByRole('button', {
      name: new RegExp(name),
    }),
  );
  if (openSettings && screen.queryByRole('region', { name: 'Delivery map' }))
    await userEvent.click(
      await screen.findByRole('button', { name: new RegExp(`Channel: .*${name}`) }),
    );
};

// The fixture owns the responses. Settle them before querying the committed UI.
async function clickAndSettle(button: HTMLElement) {
  expect(button).toBeEnabled();
  await act(async () => {
    fireEvent.click(button);
  });
}

it('allows leaving the Gateway after viewing activity on a channel with a previously acknowledged draft', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn(async () => json({ items: [channel('Existing')] })),
  );
  vi.stubGlobal('EventSource', undefined);
  render(<EventGateway session={session} denied={vi.fn()} />);
  await select('Existing', false);
  const map = within(await screen.findByRole('region', { name: 'Delivery map' }));
  const closeSettings = () =>
    fireEvent.click(
      within(screen.getByRole('dialog', { name: 'Channel settings' })).getByRole('button', {
        name: 'Close',
      }),
    );
  const target = { url: '/agent-manager', state: null };
  const warning = () => screen.queryByRole('dialog', { name: 'Leave without saving?' });
  fireEvent.click(map.getByRole('button', { name: /^Channel: Existing/ }));
  enterChannelField('Channel name', 'Retained draft');
  closeSettings();
  const proceed = vi.fn();
  act(() => requestNavigation(target, proceed));
  fireEvent.click(within(warning()!).getByRole('button', { name: 'Leave without saving' }));
  expect(proceed).toHaveBeenCalledTimes(1);

  fireEvent.click(map.getByRole('button', { name: 'Activity' }));
  closeSettings();
  act(() => requestNavigation(target, proceed));
  expect(warning()).toBeNull();
  expect(proceed).toHaveBeenCalledTimes(2);
});

it('retains an uncertain edit while switching channels and retries the original version and request', async () => {
  const alpha = channel('Alpha', 7),
    beta = channel('Beta');
  const updated = {
    ...alpha,
    version: 8,
    definition: { ...alpha.definition, name: 'Renamed Alpha' },
  };
  let saves = 0;
  const fetcher = vi.fn<typeof fetch>().mockImplementation(async (url, init) => {
    if (init?.method === 'PUT') {
      expect(url).toBe('/api/event-gateway/v1/channels/Alpha-channel');
      if (++saves === 1) throw new TypeError('Connection interrupted');
      return json(updated);
    }
    return json({ items: [saves > 0 ? updated : alpha, beta] });
  });
  vi.stubGlobal('fetch', fetcher);
  vi.stubGlobal('EventSource', undefined);
  const view = await act(async () => render(<EventGateway session={session} denied={vi.fn()} />));
  const channels = within(screen.getByRole('region', { name: 'Channels' }));
  // Label queries scan all form controls, including the retained editors.
  const details = (name: string) => within(screen.getByRole('region', { name: `${name} details` }));
  // Resolve the one intended native control before computing its accessibility.
  // Named role queries compute names for every button in a retained inspector.
  function editorAction(dialog: HTMLElement, name: string) {
    const button = within(dialog).getByText(name, { exact: true, selector: 'button' });
    expect(button).toBeVisible();
    expect(button).toHaveAccessibleName(name);
    expect(isInaccessible(button)).toBe(false);
    expect(button.closest('[inert]')).toBeNull();
    return button;
  }
  function openSettings(name: string) {
    fireEvent.click(channels.getByRole('button', { name: new RegExp(`^${name}`) }));
    const map = within(details(name).getByRole('region', { name: 'Delivery map' }));
    const node = map.getByLabelText(new RegExp(`^Channel: ${name},`), { selector: 'button' });
    expect(node).toBeVisible();
    fireEvent.click(node);
    return screen.getByRole('dialog', { name: 'Channel settings' });
  }
  const alphaDialog = openSettings('Alpha');
  const alphaSettings = within(alphaDialog);
  const closeAlpha = alphaSettings.getByRole('button', { name: 'Close' });
  enterChannelField('Channel name', 'Renamed Alpha', alphaDialog);
  const destination = { url: '/agents', state: null };
  const proceed = vi.fn();
  const reloadBlocked = () => !fireEvent(window, new Event('beforeunload', { cancelable: true }));
  fireEvent.click(closeAlpha);
  expect(reloadBlocked()).toBe(true);
  act(() => requestNavigation(destination, proceed));
  const unsaved = screen.getByRole('dialog', { name: 'Leave without saving?' });
  expect(unsaved.closest('[inert], [hidden]')).toBeNull();
  fireEvent.click(within(unsaved).getByRole('button', { name: 'Stay' }));
  expect(proceed).not.toHaveBeenCalled();
  const reopenedAlpha = openSettings('Alpha');
  const saveAlpha = editorAction(reopenedAlpha, 'Save channel');
  await clickAndSettle(saveAlpha);
  const alphaRetry = editorAction(reopenedAlpha, 'Retry same request');
  expect(alphaRetry).toBeEnabled();
  // The first request may have committed before its response was lost.
  // Refreshing its new version must preserve the original idempotent retry.
  fireEvent.click(closeAlpha);
  await clickAndSettle(channels.getByRole('button', { name: 'Refresh channels' }));
  // Keep the refreshed heading available after the settings dialog hides its background.
  const renamedHeading = details('Renamed Alpha').getByRole('heading', { name: 'Renamed Alpha' });
  expect(renamedHeading).toBeVisible();
  const betaSettings = within(openSettings('Beta'));
  expect(betaSettings.queryByText('Retry same request', { selector: 'button' })).toBeNull();
  expect(isInaccessible(alphaRetry)).toBe(true);
  fireEvent.click(alphaRetry);
  expect(saves).toBe(1);
  fireEvent.click(betaSettings.getByRole('button', { name: 'Close' }));
  expect(reloadBlocked()).toBe(true);
  act(() => requestNavigation(destination, proceed));
  const uncertain = screen.getByRole('dialog', { name: 'Leave before confirming the save?' });
  expect(uncertain.closest('[inert], [hidden]')).toBeNull();
  fireEvent.click(within(uncertain).getByRole('button', { name: 'Stay' }));
  expect(proceed).not.toHaveBeenCalled();
  const resumedDialog = openSettings('Renamed Alpha');
  const resumedSettings = within(resumedDialog);
  const resumedRetry = editorAction(resumedDialog, 'Retry same request');
  expect(resumedRetry).toBe(alphaRetry);
  await clickAndSettle(resumedRetry);
  expect(renamedHeading).toBeVisible();
  expect(renamedHeading).toHaveTextContent(/^Renamed Alpha$/);
  const requests = fetcher.mock.calls.filter(([, init]) => init?.method === 'PUT');
  expect(requests).toHaveLength(2);
  expect(requests[1]?.[1]?.body).toBe(requests[0]?.[1]?.body);
  expect(requests[1]?.[1]?.headers).toEqual(requests[0]?.[1]?.headers);
  expect(JSON.parse(String(requests[0]?.[1]?.body))).toMatchObject({
    expected_version: 7,
    name: 'Renamed Alpha',
  });
  const restoredSave = editorAction(resumedDialog, 'Save channel');
  expect(restoredSave).toBeEnabled();
  expect(resumedSettings.getByText('Changes saved.')).toBeVisible();
  expect(reloadBlocked()).toBe(false);
  expect(needsNavigationConfirmation(destination)).toBe(false);
  enterChannelField('Channel name', 'Older owner draft', resumedDialog);
  expect(reloadBlocked()).toBe(true);
  await act(async () =>
    view.rerender(<EventGateway session={{ ...session, subject: 'other' }} denied={vi.fn()} />),
  );
  expect(needsNavigationConfirmation(destination)).toBe(false);
  expect(reloadBlocked()).toBe(false);
});

it('retains an uncertain create across navigation and removes a freshly created channel after deletion', async () => {
  const existing = channel('Existing'),
    created = channel('Created', 2);
  let creates = 0;
  const fetcher = vi.fn<typeof fetch>().mockImplementation(async (url, init) => {
    if (init?.method === 'POST') {
      expect(url).toBe('/api/event-gateway/v1/channels');
      if (++creates === 1) throw new TypeError('Connection interrupted');
      return json(created);
    }
    if (init?.method === 'DELETE') return new Response(null, { status: 204 });
    // A lagging list response must not hide the successful create or resurrect its deletion.
    return json({ items: [existing] });
  });
  vi.stubGlobal('fetch', fetcher);
  vi.stubGlobal('EventSource', undefined);
  await act(async () => {
    render(<EventGateway session={session} denied={vi.fn()} />);
  });
  const channels = within(screen.getByRole('region', { name: 'Channels' }));
  const existingChannel = channels.getByRole('button', { name: /^Existing/ });
  const openExisting = () => fireEvent.click(existingChannel);
  openExisting();
  expect(screen.getByRole('heading', { name: 'Existing' })).toBeVisible();
  const newChannel = screen.getByRole('button', { name: 'New channel' });
  fireEvent.click(newChannel);
  const form = screen.getByRole('button', { name: 'Create channel' }).closest('form')!;
  const editor = within(form.parentElement!);
  fireEvent.change(within(form).getByLabelText('Channel name'), {
    target: { value: 'Created' },
  });
  fireEvent.change(within(form).getByLabelText('Provider agent key'), {
    target: { value: 'fixture-key' },
  });
  fireEvent.change(within(form).getByLabelText('NyxID issuer'), {
    target: { value: 'https://nyx.example' },
  });
  fireEvent.change(within(form).getByLabelText('Signing key ID'), {
    target: { value: 'fixture-kid' },
  });
  fireEvent.change(within(form).getByLabelText('Route IDs 1'), {
    target: { value: 'fixture-route' },
  });
  fireEvent.change(within(form).getByLabelText('Model'), { target: { value: 'gpt-fixture' } });
  await clickAndSettle(within(form).getByRole('button', { name: 'Create channel' }));
  expect(editor.getByRole('button', { name: 'Retry same request' })).toBeVisible();
  openExisting();
  expect(form).not.toBeVisible();
  expect(screen.getByRole('heading', { name: 'Existing' })).toBeVisible();
  fireEvent.click(newChannel);
  expect(form).toBeVisible();
  expect(within(form).getByLabelText('Channel name')).toBeDisabled();
  await clickAndSettle(editor.getByRole('button', { name: 'Retry same request' }));
  const details = within(screen.getByRole('region', { name: 'Created details' }));
  expect(details.getByRole('heading', { name: 'Created' })).toBeVisible();
  const requests = fetcher.mock.calls.filter(([, init]) => init?.method === 'POST');
  expect(requests).toHaveLength(2);
  expect(requests[1]?.[1]?.body).toBe(requests[0]?.[1]?.body);
  expect(requests[1]?.[1]?.headers).toEqual(requests[0]?.[1]?.headers);
  // The delivery graph is lazy-loaded. Wait for its control in the new map.
  const map = within(details.getByRole('region', { name: 'Delivery map' }));
  fireEvent.click(await map.findByRole('button', { name: /Channel: Created/ }));
  const settings = within(screen.getByRole('dialog', { name: 'Channel settings' }));
  fireEvent.click(settings.getByRole('button', { name: 'Delete channel' }));
  await clickAndSettle(settings.getByRole('button', { name: 'Confirm delete' }));
  expect(screen.queryByRole('heading', { name: 'Created' })).not.toBeInTheDocument();
  expect(screen.getByRole('region', { name: 'Channel workspace' })).toBeVisible();
  expect(channels.queryByRole('button', { name: /^Created/ })).not.toBeInTheDocument();
  expect(fetcher.mock.calls.filter(([, init]) => init?.method === 'DELETE')).toEqual([
    [
      '/api/event-gateway/v1/channels/Created-channel?expected_version=2',
      expect.objectContaining({ method: 'DELETE' }),
    ],
  ]);
}, 15_000);

it('reopens a legacy record only with its original channel ID and rejects an unrelated record', async () => {
  const original = channel('Legacy', 4);
  const legacy: ChannelListItem = {
    record_id: original.record_id,
    version: original.version,
    provider: original.provider,
    definition: original.definition,
  };
  const fetcher = vi.fn<typeof fetch>().mockImplementation(async (url) => {
    if (url === '/api/event-gateway/v1/channels') return json({ items: [legacy] });
    if (url === '/api/event-gateway/v1/channels/Legacy-channel') return json(original);
    if (url === '/api/event-gateway/v1/channels/Wrong-channel') return json(channel('Wrong'));
    return new Response('{}', { status: 404 });
  });
  vi.stubGlobal('fetch', fetcher);
  render(<EventGateway session={session} denied={vi.fn()} />);
  await select('Legacy');
  const input = await screen.findByLabelText('Original channel ID');
  fireEvent.change(input, { target: { value: 'Wrong-channel' } });
  await userEvent.click(screen.getByRole('button', { name: 'Open existing channel' }));
  expect(await screen.findByRole('alert')).toHaveTextContent('belongs to another channel');
  expect(screen.queryByRole('button', { name: 'Send test event' })).not.toBeInTheDocument();
  fireEvent.change(screen.getByLabelText('Original channel ID'), {
    target: { value: 'Legacy-channel' },
  });
  await userEvent.click(screen.getByRole('button', { name: 'Open existing channel' }));
  await userEvent.click(await screen.findByRole('button', { name: /Channel: Legacy/ }));
  expect(await screen.findByRole('button', { name: 'Send test event' })).toBeEnabled();
  expect(screen.getByText(original.endpoints.custom_event_url)).toBeVisible();
  expect(fetcher.mock.calls.every(([, init]) => init?.method === undefined)).toBe(true);
  expect(fetcher.mock.calls.map(([url]) => url)).toEqual([
    '/api/event-gateway/v1/channels',
    '/api/event-gateway/v1/channel-capabilities',
    '/api/event-gateway/v1/channel-records/Legacy-record',
    '/api/event-gateway/v1/channels/Wrong-channel',
    '/api/event-gateway/v1/channels/Legacy-channel',
  ]);
});

it('recovers legacy endpoints automatically when the original creation record is available', async () => {
  const original = channel('Recovered');
  const legacy: ChannelListItem = {
    record_id: original.record_id,
    version: original.version,
    provider: original.provider,
    definition: original.definition,
  };
  const fetcher = vi
    .fn<typeof fetch>()
    .mockImplementation(async (url) =>
      json(url === '/api/event-gateway/v1/channels' ? { items: [legacy] } : original),
    );
  vi.stubGlobal('fetch', fetcher);
  render(<EventGateway session={session} denied={vi.fn()} />);
  await select('Recovered', false);
  await userEvent.click(await screen.findByRole('button', { name: /Channel: Recovered/ }));
  expect(await screen.findByLabelText('Channel name')).toBeEnabled();
  expect(screen.queryByLabelText('Original channel ID')).not.toBeInTheDocument();
  expect(fetcher).toHaveBeenCalledTimes(3);
});

it('moves keyboard focus to the create heading and back to the landing action on cancellation', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn().mockImplementation(async () => json({ items: [] })),
  );
  const user = userEvent.setup();
  render(<EventGateway session={session} denied={vi.fn()} />);
  const action = () =>
    within(screen.getByRole('region', { name: 'Channel workspace' })).getByRole('button', {
      name: 'New channel',
    });
  for (let count = 0; count < 2; count++) {
    action().focus();
    await user.keyboard('{Enter}');
    expect(screen.getByRole('heading', { name: 'New channel' })).toHaveFocus();
    const cancel = screen.getByRole('button', { name: 'Cancel' });
    cancel.focus();
    await user.keyboard('{Enter}');
    expect(action()).toHaveFocus();
  }
});
