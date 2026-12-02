import { renderServiceWithQueryClient as render } from '../data/services/test-support';
import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { webcrypto } from 'node:crypto';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import {
  configurationView,
  oldDigest,
  publicationReceipt,
  revisionChannel,
  revisionRequest,
} from '../../build/fixtures/channelProfileRevision';
import { ProfileRevisionPanel } from './ProfileRevisionPanel';
import { RelayCapabilitiesProvider } from './RelayCapabilities';
import type { Channel } from './channelTypes';

beforeEach(() => vi.stubGlobal('crypto', webcrypto));
afterEach(() => vi.unstubAllGlobals());

const button = (name: string) => screen.getByRole('button', { name });
const problem = (status: number) =>
  Response.json({ status, code: 'conflict', detail: 'Fixture refusal' }, { status });

function setup({
  view = () => Response.json(configurationView()),
  write = () => Response.json(publicationReceipt),
  channelRead = () => Response.json(revisionChannel),
  capabilities = () => Response.json({ source_features: [] }),
}: {
  view?: () => Response | Promise<Response>;
  write?: () => Response | Promise<Response>;
  channelRead?: () => Response;
  capabilities?: () => Response | Promise<Response>;
} = {}) {
  const fetch = vi.fn<typeof globalThis.fetch>((input, init) => {
    const path = String(input);
    if (init?.method === 'PUT' || init?.method === 'POST') return Promise.resolve(write());
    if (path.endsWith('/configuration-view')) return Promise.resolve(view());
    if (path.endsWith('/channel-capabilities')) return Promise.resolve(capabilities());
    return Promise.resolve(channelRead());
  });
  vi.stubGlobal('fetch', fetch);
  const denied = vi.fn();
  const changed = vi.fn();
  const panel = (channel: Channel = revisionChannel, subject = 'local-owner', writable = true) => (
    <RelayCapabilitiesProvider
      key={subject}
      session={{
        authenticated: true,
        subject: subject,
        permissions: [],
        expires_at: 9_999_999_999,
      }}
      denied={denied}
    >
      <ProfileRevisionPanel
        channel={channel}
        subject={subject}
        writable={writable}
        denied={denied}
        onChanged={changed}
      />
    </RelayCapabilitiesProvider>
  );
  const rendered = render(panel());
  fireEvent.click(button('Show configuration and partition check'));
  const writes = () =>
    fetch.mock.calls.filter(([, init]) => init?.method === 'PUT' || init?.method === 'POST');
  return { ...rendered, writes, denied, changed, panel };
}

async function prepare() {
  fireEvent.click(
    await screen.findByRole('button', { name: 'Prepare future partition configuration' }),
  );
  fireEvent.change(screen.getByLabelText('System prompt'), {
    target: { value: 'Revised instructions' },
  });
  fireEvent.change(screen.getByLabelText('New scoped Agent key'), {
    target: { value: 'synthetic-fixture' },
  });
}

it.each([
  ['disabled', 'profile_revision_writes_disabled', 'disabled by the service'],
  ['restricted', 'profile_revision_capacity_reached', 'retained revision limit'],
  ['unsupported', 'profile_revision_unsupported', 'conversation affinity'],
  ['unknown', 'profile_revision_custody_unavailable', 'could not verify'],
  ['future_value', 'future_reason', 'could not be verified'],
])('keeps %s configurations read-only', async (availability, reason, message) => {
  const { writes } = setup({
    view: () => Response.json(configurationView(revisionChannel, availability, reason)),
  });
  expect((await screen.findAllByText(new RegExp(message))).length).toBeGreaterThan(0);
  expect(screen.queryByRole('button', { name: /prepare future partition/i })).toBeNull();
  expect(writes()).toHaveLength(0);
});

it('distinguishes legacy support from access loss and transport failure', async () => {
  const legacy = setup({ view: () => problem(404) });
  expect(await screen.findByText(/only provides saved configuration/)).toBeVisible();
  legacy.unmount();
  const lost = setup({ view: () => problem(404), channelRead: () => problem(403) });
  expect(await screen.findByText(/configuration is unavailable/)).toBeVisible();
  expect(lost.denied).toHaveBeenCalledWith(403);
  lost.unmount();
  setup({ view: () => problem(503) });
  expect(await screen.findByText(/availability could not be verified/)).toBeVisible();
});

it.each([
  ['advertised', () => Response.json({ source_features: ['channel_configuration_view_v1'] })],
  ['unspecified', () => Response.json({})],
  ['malformed', () => Response.json({ source_features: [null] })],
  ['invalid', () => Response.json(null)],
  ['missing', () => problem(404)],
  ['failed', () => problem(503)],
])(
  'keeps a missing view unverified when capability discovery is %s',
  async (_name, capabilities) => {
    const { writes } = setup({ view: () => problem(404), capabilities });
    expect(await screen.findByText('Publishing availability could not be verified.')).toBeVisible();
    expect(screen.queryByText(/only provides saved configuration/)).toBeNull();
    expect(writes()).toHaveLength(0);
  },
);

it.each([
  ['a missing channel', () => problem(404)],
  ['a changed version', () => Response.json({ ...revisionChannel, version: 4 })],
  ['a different record', () => Response.json({ ...revisionChannel, record_id: 'other-record' })],
])(
  'does not diagnose legacy support when address verification returns %s',
  async (_name, channelRead) => {
    const { writes } = setup({ view: () => problem(404), channelRead });
    expect(await screen.findByText('The channel configuration is unavailable.')).toBeVisible();
    expect(writes()).toHaveLength(0);
  },
);

it('refreshes capability discovery together with a missing view', async () => {
  let advertised = true;
  const capabilities = vi.fn(() =>
    Response.json({ source_features: advertised ? ['channel_configuration_view_v1'] : [] }),
  );
  setup({ view: () => problem(404), capabilities });
  expect(await screen.findByText('Publishing availability could not be verified.')).toBeVisible();
  advertised = false;
  fireEvent.click(button('Refresh configuration evidence'));
  expect(await screen.findByText(/only provides saved configuration/)).toBeVisible();
  expect(capabilities).toHaveBeenCalledTimes(2);
});

it('confirms the baseline explicitly and waits for the advanced channel version', async () => {
  const next = { ...revisionChannel, version: 5 };
  let current = revisionChannel;
  const { writes, rerender, panel } = setup({
    view: () =>
      Response.json(
        current.version === 3
          ? configurationView(current, 'baseline_required', 'profile_revision_baseline_required')
          : configurationView(current),
      ),
    write: () => {
      current = next;
      return Response.json({
        ...publicationReceipt,
        version: 5,
        profile_revision: 1,
        profile_digest: oldDigest,
      });
    },
  });
  const confirm = await screen.findByRole('button', { name: 'Confirm partition baseline' });
  fireEvent.click(confirm);
  expect(writes()).toHaveLength(0);
  fireEvent.click(screen.getByRole('checkbox'));
  confirm.focus();
  fireEvent.click(confirm);
  expect(await screen.findByText(/Baseline confirmed at channel version 5/)).toBeVisible();
  expect(confirm).toHaveFocus();
  expect(
    screen.queryByRole('button', { name: 'Prepare future partition configuration' }),
  ).toBeNull();
  rerender(panel(next));
  expect(
    await screen.findByRole('button', { name: 'Prepare future partition configuration' }),
  ).toBeVisible();
  expect(JSON.parse(String(writes()[0]?.[1]?.body))).toEqual({ expected_version: 3 });
});

it('freezes the request after an invalid receipt and keeps the valid retry receipt across refreshes', async () => {
  let attempt = 0;
  const { writes, rerender, panel } = setup({
    write: () =>
      Response.json(
        ++attempt === 1
          ? { ...publicationReceipt, profile_digest: 'sha256:' + 'd'.repeat(64) }
          : publicationReceipt,
      ),
  });
  await prepare();
  const publish = button('Publish for future partitions');
  publish.focus();
  fireEvent.click(publish);
  fireEvent.click(publish);
  const retry = await screen.findByRole('button', { name: 'Retry original publication' });
  expect(retry).toHaveFocus();
  expect(screen.queryByRole('heading', { name: 'Publication receipt' })).toBeNull();
  expect(writes()).toHaveLength(1);
  expect(screen.getByLabelText('System prompt')).toHaveAttribute('readonly');
  expect(screen.getByLabelText('New scoped Agent key')).toHaveValue('');
  fireEvent.click(retry);
  const receipt = await screen.findByRole('heading', { name: 'Publication receipt' });
  expect(
    within(receipt.parentElement!).getByText(/Channel version 8 · Profile revision 2/),
  ).toBeVisible();
  expect(writes().map(([, init]) => JSON.parse(String(init?.body)))).toEqual([
    revisionRequest,
    revisionRequest,
  ]);
  rerender(panel({ ...revisionChannel, version: 21 }));
  expect(screen.getByRole('heading', { name: 'Publication receipt' })).toBeVisible();
  expect(publish).toHaveFocus();
});

it('preserves the draft after a version conflict and requires explicit resubmission', async () => {
  const { writes } = setup({ write: () => problem(409) });
  await prepare();
  fireEvent.click(button('Publish for future partitions'));
  expect(
    await screen.findByText(/version changed. Review the refreshed configuration/),
  ).toBeVisible();
  expect(screen.getByLabelText('System prompt')).toHaveValue('Revised instructions');
  expect(button('Publish for future partitions')).toHaveAttribute('aria-disabled', 'true');
  expect(writes()).toHaveLength(1);
});

it('uses the observed baseline after a lost response without showing an operation receipt', async () => {
  const next = { ...revisionChannel, version: 5 };
  let current = revisionChannel;
  const { writes, rerender, panel } = setup({
    view: () =>
      Response.json(
        current === revisionChannel
          ? configurationView(current, 'baseline_required', 'profile_revision_baseline_required')
          : configurationView(current),
      ),
    write: () => {
      current = next;
      return problem(503);
    },
  });
  const confirm = await screen.findByRole('button', { name: 'Confirm partition baseline' });
  fireEvent.click(screen.getByRole('checkbox'));
  fireEvent.click(confirm);
  expect(await screen.findByRole('button', { name: 'Retry original baseline' })).toBeVisible();
  rerender(panel(next));
  fireEvent.click(
    await screen.findByRole('button', { name: 'Continue with the observed baseline' }),
  );
  expect(
    await screen.findByRole('button', { name: 'Prepare future partition configuration' }),
  ).toBeVisible();
  expect(screen.queryByText(/Baseline confirmed at channel version/)).toBeNull();
  expect(writes()).toHaveLength(1);
});

const incomplete = (channel: Channel) =>
  configurationView(channel, 'baseline_required', 'profile_revision_baseline_required');

it('asks for fresh consent at the advanced version of an incomplete baseline', async () => {
  let current = revisionChannel;
  let attempt = 0;
  const next = { ...revisionChannel, version: 4 };
  const { writes, rerender, panel } = setup({
    view: () =>
      Response.json(current.version < 5 ? incomplete(current) : configurationView(current)),
    write: () => {
      if (++attempt === 1) {
        current = next;
        return problem(503);
      }
      if (attempt === 2) return problem(409);
      current = { ...next, version: 5 };
      return Response.json({
        ...publicationReceipt,
        version: 5,
        profile_revision: 1,
        profile_digest: oldDigest,
      });
    },
  });
  const confirm = await screen.findByRole('button', { name: 'Confirm partition baseline' });
  const consent = screen.getByRole('checkbox');
  fireEvent.click(consent);
  confirm.focus();
  fireEvent.click(confirm);
  await screen.findByRole('button', { name: 'Retry original baseline' });
  rerender(panel(next));
  await screen.findByText(/Continue recording the baseline at channel version 4/);
  fireEvent.click(button('Retry original baseline'));
  await screen.findByText(/service reported a conflict for the original request/);
  await screen.findByText(/Continue recording the baseline at channel version 4/);
  expect(confirm).toHaveFocus();
  expect(consent).not.toBeChecked();
  expect(screen.queryByText(/Baseline confirmed at channel version/)).toBeNull();
  expect(screen.queryByRole('button', { name: /prepare future partition/i })).toBeNull();
  expect(writes()).toHaveLength(2);
  fireEvent.click(consent);
  fireEvent.click(button('Confirm continuing the baseline'));
  expect(await screen.findByText(/Baseline confirmed at channel version 5/)).toBeVisible();
  expect(confirm).toHaveFocus();
  expect(screen.queryByRole('button', { name: /prepare future partition/i })).toBeNull();
  rerender(panel(current));
  expect(await screen.findByRole('button', { name: /prepare future partition/i })).toBeVisible();
  expect(writes().map(([, init]) => JSON.parse(String(init?.body)))).toEqual([
    { expected_version: 3 },
    { expected_version: 3 },
    { expected_version: 4 },
  ]);
});

it.each(['version', 'revision', 'digest', 'permission', 'authorization'] as const)(
  'invalidates baseline recovery consent when %s changes',
  async (change) => {
    let current = revisionChannel;
    const next = { ...revisionChannel, version: 4 };
    let access = true;
    let revision = 1;
    const { writes, rerender, panel, denied } = setup({
      view: () => {
        if (!access) return problem(403);
        const view = incomplete(current);
        view.profile_revision.current_revision = revision;
        return Response.json(view);
      },
      write: () => {
        current = next;
        return problem(503);
      },
    });
    const confirm = await screen.findByRole('button', { name: 'Confirm partition baseline' });
    fireEvent.click(screen.getByRole('checkbox'));
    fireEvent.click(confirm);
    await screen.findByRole('button', { name: 'Retry original baseline' });
    rerender(panel(next));
    await screen.findByText(/Continue recording the baseline at channel version 4/);
    fireEvent.click(screen.getByRole('checkbox'));
    expect(button('Confirm continuing the baseline')).toBeEnabled();

    access = change !== 'authorization';
    revision = change === 'revision' ? 2 : 1;
    current = {
      ...next,
      version: change === 'permission' ? 4 : 5,
      definition: {
        ...next.definition,
        profile_digest: change === 'digest' ? publicationReceipt.profile_digest : oldDigest,
      },
    };
    rerender(panel(current, 'local-owner', change !== 'permission'));
    await waitFor(() => {
      expect(screen.queryByText('Checking publishing availability…')).toBeNull();
      expect(screen.queryByRole('button', { name: 'Confirm continuing the baseline' })).toBeNull();
    });
    if (change === 'version') expect(screen.getByRole('checkbox')).not.toBeChecked();
    else expect(screen.getByRole('checkbox')).toHaveAttribute('aria-disabled', 'true');
    if (!access) expect(denied).toHaveBeenCalledWith(403);
    expect(writes()).toHaveLength(1);
  },
);

it('drops a pending receipt after changing channel identity', async () => {
  let resolve!: (response: Response) => void;
  const promise = new Promise<Response>((done) => {
    resolve = done;
  });
  const { writes, rerender, panel, changed } = setup({ write: () => promise });
  await prepare();
  fireEvent.click(button('Publish for future partitions'));
  await waitFor(() => expect(writes()).toHaveLength(1));
  rerender(panel({ ...revisionChannel, channel_id: 'other-channel' }, 'other'));
  await act(async () => resolve(Response.json(publicationReceipt)));
  expect(screen.queryByRole('heading', { name: 'Publication receipt' })).toBeNull();
  expect(changed).not.toHaveBeenCalled();
});
