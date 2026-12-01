import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import {
  configurationView,
  oldDigest,
  publicationReceipt,
  revisionChannel,
  revisionRequest,
} from '../../build/fixtures/channelProfileRevision';
import { ProfileRevisionPanel } from './ProfileRevisionPanel';
import type { Channel } from './channelTypes';

afterEach(() => vi.unstubAllGlobals());

const button = (name: string) => screen.getByRole('button', { name });
const problem = (status: number) =>
  Response.json({ status, code: 'conflict', detail: 'Fixture refusal' }, { status });

function setup({
  view = () => Response.json(configurationView()),
  write = () => Response.json(publicationReceipt),
  channelRead = () => Response.json(revisionChannel),
}: {
  view?: () => Response | Promise<Response>;
  write?: () => Response | Promise<Response>;
  channelRead?: () => Response;
} = {}) {
  const fetch = vi.fn<typeof globalThis.fetch>((input, init) => {
    const path = String(input);
    if (init?.method === 'PUT' || init?.method === 'POST') return Promise.resolve(write());
    if (path.endsWith('/configuration-view')) return Promise.resolve(view());
    return Promise.resolve(channelRead());
  });
  vi.stubGlobal('fetch', fetch);
  const denied = vi.fn();
  const changed = vi.fn();
  const panel = (channel: Channel = revisionChannel, key = 'original') => (
    <ProfileRevisionPanel
      key={key}
      channel={channel}
      subject="local-owner"
      writable
      denied={denied}
      onChanged={changed}
    />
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
        ++attempt === 1 ? { ...publicationReceipt, profile_revision: 3 } : publicationReceipt,
      ),
  });
  await prepare();
  const publish = button('Publish for future partitions');
  publish.focus();
  fireEvent.click(publish);
  fireEvent.click(publish);
  const retry = await screen.findByRole('button', { name: 'Retry original publication' });
  expect(retry).toHaveFocus();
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
