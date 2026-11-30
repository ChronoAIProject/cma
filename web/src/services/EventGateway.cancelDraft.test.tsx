import { act, fireEvent, render, screen, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { EventGateway } from './EventGateway';
import type { Channel } from './ChannelEditor';
import { readNewChannelDraft, writeNewChannelDraft } from './channelForm/newChannelDraft';
import { newChannelDraft } from './channelForm/model';

// Render the real graph without React's deferred Suspense reveal in jsdom.
vi.mock('./DeliveryFlow', async () => ({
  DeliveryFlow: (await import('./DeliveryFlowCanvas')).DeliveryFlowCanvas,
}));

const session = {
  authenticated: true as const,
  subject: 'owner',
  permissions: ['cma-eg:admin'],
  expires_at: 9999999999,
};
const json = (value: unknown) => new Response(JSON.stringify(value));
const unload = () => {
  const event = new Event('beforeunload', { cancelable: true });
  window.dispatchEvent(event);
  return event.defaultPrevented;
};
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
function fillValidNewChannel(form: HTMLFormElement, name: string) {
  for (const [label, value] of [
    ['Channel name', name],
    ['Model', 'gpt-fixture'],
    ['Provider agent key', 'synthetic-provider-key'],
    ['NyxID issuer', 'https://nyx.example'],
    ['Signing key ID', 'fixture-kid'],
    ['Route IDs 1', 'fixture-route'],
  ]) {
    fireEvent.change(within(form).getByLabelText(label!), { target: { value } });
  }
}

afterEach(() => {
  vi.unstubAllGlobals();
  sessionStorage.clear();
});

it('discards a dirty New channel draft and removes beforeunload on explicit Cancel', async () => {
  const existing = channel('Existing');
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async () => json({ items: [existing] })),
  );
  vi.stubGlobal('EventSource', undefined);
  await act(async () => {
    render(<EventGateway session={session} denied={vi.fn()} />);
  });
  const sidebar = within(screen.getByRole('region', { name: 'Channels' }));
  fireEvent.click(sidebar.getByRole('button', { name: /^Existing/ }));
  expect(screen.getByRole('heading', { name: 'Existing' })).toBeVisible();

  const newButton = screen.getByRole('button', { name: 'New channel' });
  const createForm = () =>
    within(screen.getByRole('button', { name: 'Create channel' }).closest('form')!);
  newButton.focus();
  fireEvent.click(newButton);
  expect(unload()).toBe(false);

  fireEvent.change(createForm().getByLabelText('Channel name'), {
    target: { value: 'Temp draft' },
  });
  fireEvent.change(createForm().getByLabelText('NyxID channel key'), {
    target: { value: 'synthetic-channel-key' },
  });
  expect(unload()).toBe(true);
  expect(readNewChannelDraft(session.subject)?.fields.name).toBe('Temp draft');

  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.getByRole('heading', { name: 'Existing' })).toBeVisible();
  expect(screen.queryByRole('heading', { name: 'New channel' })).not.toBeInTheDocument();
  expect(newButton).toHaveFocus();
  expect(unload()).toBe(false);
  expect(readNewChannelDraft(session.subject)).toBeUndefined();
  expect(sessionStorage.length).toBe(0);

  fireEvent.click(newButton);
  expect(createForm().getByLabelText('Channel name')).toHaveValue('');
  expect(createForm().getByLabelText('NyxID channel key')).toHaveValue('');
  expect(unload()).toBe(false);

  fireEvent.change(createForm().getByLabelText('Channel name'), {
    target: { value: 'Fresh draft' },
  });
  expect(unload()).toBe(true);
});

it('discards a sessionStorage-restored draft without a pending record on explicit Cancel', async () => {
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async () => json({ items: [] })),
  );
  vi.stubGlobal('EventSource', undefined);
  writeNewChannelDraft(
    session.subject,
    { ...newChannelDraft(session.subject), name: 'Restored draft' },
    true,
  );
  const first = await act(async () => render(<EventGateway session={session} denied={vi.fn()} />));
  expect(screen.getByLabelText('Channel name')).toHaveValue('Restored draft');
  fireEvent.change(screen.getByLabelText('Channel name'), {
    target: { value: 'Restored draft edited' },
  });
  expect(unload()).toBe(true);

  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(unload()).toBe(false);
  expect(readNewChannelDraft(session.subject)).toBeUndefined();
  expect(sessionStorage.length).toBe(0);
  first.unmount();

  writeNewChannelDraft(
    session.subject,
    { ...newChannelDraft(session.subject), name: 'Untouched restored draft' },
    false,
  );
  await act(async () => {
    render(<EventGateway session={session} denied={vi.fn()} />);
  });
  expect(screen.getByLabelText('Channel name')).toHaveValue('Untouched restored draft');
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(unload()).toBe(false);
  expect(readNewChannelDraft(session.subject)).toBeUndefined();
  expect(sessionStorage.length).toBe(0);

  fireEvent.click(screen.getAllByRole('button', { name: 'New channel' })[0]!);
  expect(screen.getByLabelText('Channel name')).toHaveValue('');
  expect(unload()).toBe(false);
});

it('removes beforeunload during in-app navigation away and re-installs it on return to the retained draft', async () => {
  const existing = channel('Existing');
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async () => json({ items: [existing] })),
  );
  vi.stubGlobal('EventSource', undefined);
  const view = (active: boolean) => (
    <EventGateway active={active} session={session} denied={vi.fn()} />
  );
  const rendered = await act(async () => render(view(true)));
  fireEvent.click(screen.getAllByRole('button', { name: 'New channel' })[0]!);
  fireEvent.change(screen.getByLabelText('Channel name'), { target: { value: 'Retained draft' } });
  expect(unload()).toBe(true);

  // Simulate Service Switcher navigating to Agent Manager / Artifacts / Consumers.
  rendered.rerender(view(false));
  expect(unload()).toBe(false);
  rendered.rerender(view(true));
  expect(screen.getByLabelText('Channel name')).toHaveValue('Retained draft');
  expect(unload()).toBe(true);

  // Navigate via Event Gateway breadcrumb to Welcome.
  fireEvent.click(
    within(screen.getByRole('navigation', { name: 'Breadcrumb' })).getByRole('link', {
      name: 'Event Gateway',
    }),
  );
  expect(screen.getByRole('region', { name: 'Channel workspace' })).toBeVisible();
  expect(unload()).toBe(false);
  fireEvent.click(screen.getAllByRole('button', { name: 'New channel' })[0]!);
  expect(screen.getByLabelText('Channel name')).toHaveValue('Retained draft');
  expect(unload()).toBe(true);

  // Select an existing channel from the sidebar.
  fireEvent.click(
    within(screen.getByRole('region', { name: 'Channels' })).getByRole('button', {
      name: /^Existing/,
    }),
  );
  expect(screen.getByRole('heading', { name: 'Existing' })).toBeVisible();
  expect(unload()).toBe(false);
  fireEvent.click(screen.getByRole('button', { name: 'New channel' }));
  const createForm = within(
    screen.getByRole('button', { name: 'Create channel' }).closest('form')!,
  );
  expect(createForm.getByLabelText('Channel name')).toHaveValue('Retained draft');
  expect(unload()).toBe(true);
});

it('removes beforeunload on Cancel while preserving pending create recovery and clears both after retry', async () => {
  const created = channel('Created', 2);
  let attempts = 0;
  const fetcher = vi.fn<typeof fetch>(async (url, init) => {
    if (init?.method === 'POST') {
      expect(url).toBe('/api/event-gateway/v1/channels');
      if (++attempts === 1) throw new TypeError('Connection interrupted');
      return json(created);
    }
    return json({ items: [] });
  });
  vi.stubGlobal('fetch', fetcher);
  vi.stubGlobal('EventSource', undefined);
  await act(async () => {
    render(<EventGateway session={session} denied={vi.fn()} />);
  });
  fireEvent.click(screen.getAllByRole('button', { name: 'New channel' })[0]!);
  const form = screen.getByRole('button', { name: 'Create channel' }).closest('form')!;
  const editor = within(form.parentElement!);
  fillValidNewChannel(form, 'Created');

  await act(async () => {
    fireEvent.submit(form);
  });
  expect(editor.getByRole('button', { name: 'Retry same request' })).toBeVisible();
  expect(unload()).toBe(true);
  const storedRecord = readNewChannelDraft(session.subject)?.record;
  expect(storedRecord).toBeTruthy();

  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(form).not.toBeVisible();
  expect(unload()).toBe(false);
  expect(readNewChannelDraft(session.subject)).toMatchObject({
    open: false,
    record: storedRecord,
  });

  fireEvent.click(screen.getAllByRole('button', { name: 'New channel' })[0]!);
  expect(editor.getByRole('button', { name: 'Retry same request' })).toBeVisible();
  expect(within(form).getByLabelText('Channel name')).toBeDisabled();
  expect(unload()).toBe(true);

  await act(async () => {
    fireEvent.click(editor.getByRole('button', { name: 'Retry same request' }));
  });
  expect(screen.getByRole('heading', { name: 'Created' })).toBeVisible();
  expect(unload()).toBe(false);
  expect(sessionStorage.length).toBe(0);
});

it('preserves a reload-recovered submitted record when Cancel is clicked', async () => {
  const record = '11111111-2222-4333-8444-555555555555';
  writeNewChannelDraft(
    session.subject,
    { ...newChannelDraft(session.subject), name: 'Submitted before reload' },
    false,
    record,
  );
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async () => json({ items: [] })),
  );
  vi.stubGlobal('EventSource', undefined);
  await act(async () => {
    render(<EventGateway session={session} denied={vi.fn()} />);
  });
  expect(screen.getByRole('button', { name: 'Check original channel' })).toBeVisible();

  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(screen.queryByRole('button', { name: 'Check original channel' })).not.toBeInTheDocument();
  expect(unload()).toBe(false);
  expect(readNewChannelDraft(session.subject)).toMatchObject({ open: false, record });

  fireEvent.click(screen.getAllByRole('button', { name: 'New channel' })[0]!);
  expect(screen.getByRole('button', { name: 'Check original channel' })).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Create channel' })).not.toBeInTheDocument();
});

it('gates beforeunload on NodeInspector open and EventGateway active for existing channel edits', async () => {
  const alpha = channel('Alpha', 7);
  const updated = {
    ...alpha,
    version: 8,
    definition: { ...alpha.definition, name: 'Renamed Alpha' },
  };
  let saves = 0;
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>(async (_url, init) => {
      if (init?.method === 'PUT') {
        if (++saves === 1) throw new TypeError('Connection interrupted');
        return json(updated);
      }
      return json({ items: [saves > 1 ? updated : alpha] });
    }),
  );
  vi.stubGlobal('EventSource', undefined);
  const view = (active: boolean) => (
    <EventGateway active={active} session={session} denied={vi.fn()} />
  );
  const rendered = await act(async () => render(view(true)));
  fireEvent.click(
    within(screen.getByRole('region', { name: 'Channels' })).getByRole('button', {
      name: /^Alpha/,
    }),
  );
  const map = within(
    within(screen.getByRole('region', { name: 'Alpha details' })).getByRole('region', {
      name: 'Delivery map',
    }),
  );
  fireEvent.click(await map.findByRole('button', { name: /^Channel: Alpha/ }));
  const settings = within(screen.getByRole('dialog', { name: 'Channel settings' }));
  fireEvent.change(settings.getByLabelText('Channel name'), { target: { value: 'Renamed Alpha' } });
  await act(async () => {
    fireEvent.click(settings.getByRole('button', { name: 'Save channel' }));
  });
  expect(settings.getByRole('button', { name: 'Retry same request' })).toBeEnabled();
  expect(unload()).toBe(true);

  fireEvent.click(settings.getByRole('button', { name: 'Close' }));
  expect(unload()).toBe(false);

  fireEvent.click(await map.findByRole('button', { name: /^Channel: Alpha/ }));
  expect(unload()).toBe(true);

  rendered.rerender(view(false));
  expect(unload()).toBe(false);

  rendered.rerender(view(true));
  expect(unload()).toBe(true);

  const reopened = within(screen.getByRole('dialog', { name: 'Channel settings' }));
  await act(async () => {
    fireEvent.click(reopened.getByRole('button', { name: 'Retry same request' }));
  });
  expect(unload()).toBe(false);
});

it('aborts an outstanding managed Telegram connection read and discards the draft on Cancel', async () => {
  let finish!: (response: Response) => void;
  const lists = vi.fn<typeof fetch>(() => new Promise<Response>((resolve) => (finish = resolve)));
  vi.stubGlobal(
    'fetch',
    vi.fn<typeof fetch>((url, init) =>
      typeof url === 'string' && url.startsWith('/api/event-gateway/v1/channel-connections')
        ? lists(url, init)
        : Promise.resolve(
            json({
              platforms: [{ id: 'telegram', connection_methods: ['managed_create'] }],
              items: [],
            }),
          ),
    ),
  );
  vi.stubGlobal('EventSource', undefined);
  const denied = vi.fn();
  await act(async () => {
    render(<EventGateway session={session} denied={denied} />);
  });
  const openCreate = () =>
    fireEvent.click(
      within(screen.getByRole('region', { name: 'Channel workspace' })).getByRole('button', {
        name: 'New channel',
      }),
    );
  openCreate();
  fireEvent.change(screen.getByLabelText('Channel name'), { target: { value: 'Discarded draft' } });
  fireEvent.click(screen.getByLabelText('Use an existing CMA-managed Telegram connection'));
  const signal = lists.mock.calls[0]?.[1]?.signal;
  expect(signal?.aborted).toBe(false);
  expect(unload()).toBe(true);
  fireEvent.click(screen.getByRole('button', { name: 'Cancel' }));
  expect(signal?.aborted).toBe(true);
  expect(unload()).toBe(false);
  await act(async () => finish(new Response(JSON.stringify({ items: [] }), { status: 403 })));
  expect(denied).not.toHaveBeenCalled();
  openCreate();
  expect(screen.getByLabelText('Channel name')).toHaveValue('');
  expect(unload()).toBe(false);
});
