import { useState } from 'react';
import { screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, type TriggerDocument } from '@cma/client';
import type { AppRoute } from '../routing/routes';
import { draft, publisherFixture, renderPublisher as render } from './fixtures';
import { blankContent } from './model';
import { TriggerPublisherPage } from './TriggerPublisherPage';
import { PublisherCommandProvider } from './PublisherCommandScope';
import { QueryAuthorityEpoch } from '../data/queryIdentity';
import { TriggerWizard } from './TriggerWizard';
import { clearPersistedOnSignOut } from '../state/persisted';

afterEach(clearPersistedOnSignOut);

const initial = { ...draft, draft: { ...draft.draft, target: blankContent().target } };
const source = { label: 'Release  notes', source_url: 'https://example.org/release?view=1#intro' };

function SourceWizard({ fixture }: { readonly fixture: ReturnType<typeof publisherFixture> }) {
  const [document, setDocument] = useState<TriggerDocument>(initial);
  return (
    <TriggerWizard
      owner="fixture-owner"
      client={fixture.client}
      document={document}
      initialStep={3}
      onChange={setDocument}
      onSaved={noOp}
      onPublished={noOp}
      onLock={noOp}
    />
  );
}

const noOp = () => undefined;
const label = () => screen.getByRole('textbox', { name: 'Source label' });
const url = () => screen.getByRole('textbox', { name: 'Source URL' });
const button = (name: string | RegExp) => screen.getByRole('button', { name });

async function next(user: ReturnType<typeof userEvent.setup>) {
  await user.click(button('Next'));
}

async function confirm(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole('checkbox', { name: /Publish revision 1 of/ }));
  await user.click(button('Publish revision 1'));
}

it('reviews and retains the exact source through Back, then submits it once before publishing', async () => {
  const user = userEvent.setup();
  const fixture = publisherFixture(initial);
  render(<SourceWizard fixture={fixture} />);
  await user.type(label(), source.label);
  await user.type(url(), source.source_url);
  await next(user);
  expect(screen.getByRole('heading', { name: 'Publish' })).toHaveFocus();
  const review = screen.getByRole('region', { name: 'Source URLs' });
  expect(within(review).getByText('Release notes')).toBeVisible();
  expect(within(review).getByText(source.source_url)).toBeVisible();
  await user.click(button('Back'));
  expect(screen.getByRole('heading', { name: 'Where it lives' })).toHaveFocus();
  expect(label()).toHaveValue(source.label);
  expect(url()).toHaveValue(source.source_url);
  expect(fixture.triggers.createPlacement).not.toHaveBeenCalled();

  await next(user);
  await confirm(user);
  await waitFor(() => expect(fixture.triggers.publish).toHaveBeenCalledOnce());
  expect(fixture.triggers.createPlacement).toHaveBeenCalledExactlyOnceWith(
    initial.id,
    source,
    expect.objectContaining({ idempotencyKey: expect.stringMatching(/:placement$/) }),
  );
  expect(fixture.triggers.createPlacement.mock.invocationCallOrder[0]).toBeLessThan(
    fixture.triggers.publish.mock.invocationCallOrder[0]!,
  );
});

it('blocks partial and invalid sources and focuses the field with the announced error', async () => {
  const user = userEvent.setup();
  const fixture = publisherFixture(initial);
  render(<SourceWizard fixture={fixture} />);
  await user.type(label(), 'é'.repeat(41));
  await next(user);
  expect(label()).toHaveFocus();
  expect(label()).toHaveAttribute('aria-invalid', 'true');
  expect(label()).toHaveAccessibleDescription('Keep the placement label within 80 bytes.');

  await user.clear(label());
  await user.type(label(), source.label);
  await next(user);
  expect(url()).toHaveFocus();
  expect(url()).toHaveAttribute('aria-invalid', 'true');
  expect(url()).toHaveAccessibleDescription('Enter a public HTTPS source URL.');
  expect(screen.getByRole('alert')).toHaveTextContent('Enter a public HTTPS source URL.');
  expect(label()).toHaveValue(source.label);
  expect(fixture.triggers.createPlacement).not.toHaveBeenCalled();
  expect(fixture.triggers.publish).not.toHaveBeenCalled();
});

it('returns to the source field with its submitted value when the service refuses it', async () => {
  const user = userEvent.setup();
  const fixture = publisherFixture(initial);
  render(<SourceWizard fixture={fixture} />);
  await user.type(label(), source.label);
  await user.type(url(), source.source_url);
  await next(user);
  fixture.triggers.createPlacement.mockRejectedValueOnce(
    new ApiError(422, 'Check the source URL.', 'invalid_placement_url', undefined, undefined, {
      field: 'placements.source_url',
    }),
  );
  await confirm(user);
  const rejectedUrl = await screen.findByRole('textbox', { name: 'Source URL' });
  expect(rejectedUrl).toHaveAccessibleDescription('Check the source URL.');
  expect(rejectedUrl).toHaveFocus();
  expect(rejectedUrl).toHaveValue(source.source_url);
  expect(label()).toHaveValue(source.label);
  expect(fixture.triggers.publish).not.toHaveBeenCalled();
});

it('retries an uncertain source with the original key and skips the saved source on publish retry', async () => {
  const user = userEvent.setup();
  const fixture = publisherFixture(initial);
  render(<SourceWizard fixture={fixture} />);
  await user.type(url(), source.source_url);
  await next(user);
  fixture.triggers.createPlacement.mockRejectedValueOnce(new ApiError(503, 'Uncertain'));
  fixture.triggers.publish.mockRejectedValueOnce(new ApiError(503, 'Uncertain'));
  await confirm(user);
  await screen.findByRole('button', { name: 'Retry original request' });
  expect(fixture.triggers.publish).not.toHaveBeenCalled();
  await user.click(button('Retry original request'));
  await waitFor(() => expect(fixture.triggers.publish).toHaveBeenCalledOnce());
  const calls = vi.mocked(fixture.client.triggers.createPlacement).mock.calls;
  expect(calls).toHaveLength(2);
  expect(calls[0]?.[1]).toEqual({ label: '', source_url: source.source_url });
  expect(calls[1]?.[1]).toEqual(calls[0]?.[1]);
  expect(calls[1]?.[2].idempotencyKey).toBe(calls[0]?.[2].idempotencyKey);
  await user.click(await screen.findByRole('button', { name: 'Retry original request' }));
  await screen.findByRole('status');
  expect(fixture.triggers.publish).toHaveBeenCalledTimes(2);
  expect(fixture.triggers.createPlacement).toHaveBeenCalledTimes(2);
});

it('stores the pending source before the first Save draft changes route', async () => {
  const user = userEvent.setup();
  const fixture = publisherFixture();
  const navigate = vi.fn<(route: AppRoute) => void>();
  render(
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={navigate} />,
  );
  await next(user);
  await next(user);
  await user.type(screen.getByRole('textbox', { name: 'title' }), 'Draft with source');
  await next(user);
  await user.type(label(), source.label);
  await user.type(url(), source.source_url);
  await user.click(button('Save draft'));
  await waitFor(() =>
    expect(navigate).toHaveBeenCalledWith({ kind: 'trigger', triggerId: draft.id }),
  );
  expect(fixture.triggers.create).toHaveBeenCalledOnce();
  expect(fixture.triggers.createPlacement.mock.calls).toEqual([
    [draft.id, source, expect.anything()],
  ]);
  expect(fixture.triggers.publish).not.toHaveBeenCalled();
});

it('replays just the source append when its response is lost after a confirmed create', async () => {
  const user = userEvent.setup();
  const fixture = publisherFixture();
  const navigate = vi.fn();
  const page = () => (
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={navigate} />
  );
  const create = vi.spyOn(fixture.client.triggers, 'create');
  const append = vi.spyOn(fixture.client.triggers, 'createPlacement');
  append.mockRejectedValueOnce(new ApiError(503, 'Uncertain'));
  const first = render(page());
  await next(user);
  await next(user);
  await user.type(screen.getByRole('textbox', { name: 'title' }), 'Draft with source');
  await next(user);
  await user.type(label(), source.label);
  await user.type(url(), source.source_url);
  await user.click(button('Add source URL'));
  await screen.findByRole('button', { name: 'Retry original request' });
  first.unmount();

  render(page());
  const retry = await screen.findByRole('button', { name: 'Retry original request' });
  expect(append).toHaveBeenCalledOnce();
  expect(label()).toHaveValue(source.label);
  expect(button('Add source URL')).toBeDisabled();
  await user.click(retry);
  await screen.findByText('plc_readme');

  expect(create).toHaveBeenCalledOnce();
  expect(append).toHaveBeenCalledTimes(2);
  const [firstAppend, replayAppend] = append.mock.calls;
  expect(replayAppend?.slice(0, 2)).toEqual(firstAppend?.slice(0, 2));
  expect(replayAppend?.[2].idempotencyKey).toBe(firstAppend?.[2].idempotencyKey);
  expect(navigate).not.toHaveBeenCalled();
});

it.each(['Add source URL', 'Save draft', 'Publish revision 1'])(
  'continues on the created Trigger after %s is refused and the page reloads',
  async (action) => {
    const user = userEvent.setup();
    const fixture = publisherFixture();
    const navigate = vi.fn();
    const page = () => (
      <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={navigate} />
    );
    const publish = action === 'Publish revision 1';
    const refused = publish ? fixture.triggers.publish : fixture.triggers.createPlacement;
    refused.mockRejectedValueOnce(new ApiError(422, 'Step refused'));
    const first = render(page());
    await next(user);
    await next(user);
    await user.type(screen.getByRole('textbox', { name: 'title' }), 'Retain created Trigger');
    await next(user);
    await user.type(label(), source.label);
    await user.type(url(), source.source_url);
    if (publish) {
      await next(user);
      await confirm(user);
    } else await user.click(button(action));
    await screen.findByText('Step refused');
    expect(fixture.triggers.create).toHaveBeenCalledOnce();
    first.unmount();

    render(page());
    const step = await screen.findByRole('heading', {
      name: /^(What it opens|Where it lives|Publish)$/,
    });
    if (step.textContent === 'What it opens') {
      await next(user);
      await next(user);
      expect(screen.getByRole('textbox', { name: 'title' })).toHaveValue('Retain created Trigger');
      await next(user);
      if (publish) await next(user);
    }
    if (publish) await confirm(user);
    else {
      expect(label()).toHaveValue(source.label);
      await user.click(button(action));
    }

    await waitFor(() => expect(refused).toHaveBeenCalledTimes(2));
    expect(fixture.triggers.create).toHaveBeenCalledOnce();
    expect(refused.mock.calls[1]?.[0]).toBe(draft.id);
    if (publish) expect(fixture.triggers.createPlacement).toHaveBeenCalledOnce();
  },
);

it('recovers a first publish after reload while its create is still pending', async () => {
  const user = userEvent.setup();
  const fixture = publisherFixture();
  const navigate = vi.fn();
  const page = () => (
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={navigate} />
  );
  const create = vi.spyOn(fixture.client.triggers, 'create');
  create.mockImplementationOnce(
    async (_body, { signal }) =>
      new Promise((_, reject) => {
        signal?.addEventListener('abort', () => reject(signal.reason), { once: true });
      }),
  );
  const first = render(page());
  await next(user);
  await next(user);
  await user.type(screen.getByRole('textbox', { name: 'title' }), 'Publish after reload');
  await next(user);
  await next(user);
  await confirm(user);
  await waitFor(() => expect(create).toHaveBeenCalledOnce());
  first.unmount();

  render(page());
  const retry = await screen.findByRole('button', { name: 'Retry original request' });
  expect(create).toHaveBeenCalledOnce();
  expect(fixture.triggers.publish).not.toHaveBeenCalled();
  await user.click(retry);
  await waitFor(() =>
    expect(navigate).toHaveBeenCalledWith({
      kind: 'trigger_embed',
      triggerId: draft.id,
    }),
  );
  const [original, replay] = create.mock.calls;
  expect(replay?.[0]).toEqual(original?.[0]);
  expect(replay?.[1].idempotencyKey).toBe(original?.[1].idempotencyKey);
  expect(fixture.triggers.publish).toHaveBeenCalledOnce();
});

it('retries the original source after publishing access is restored and the editor remounts', async () => {
  const user = userEvent.setup();
  const fixture = publisherFixture(draft);
  const owner = 'fixture-owner';
  const navigate = vi.fn();
  const view = (canPublish: boolean, epoch: number) => (
    <QueryAuthorityEpoch value={epoch}>
      <PublisherCommandProvider owner={owner}>
        {canPublish && (
          <TriggerPublisherPage
            owner={owner}
            client={fixture.client}
            triggerId={draft.id}
            onNavigate={navigate}
          />
        )}
      </PublisherCommandProvider>
    </QueryAuthorityEpoch>
  );
  const rendered = render(view(true, 0));
  await screen.findByRole('heading', { name: 'What it opens' });
  await next(user);
  await next(user);
  await next(user);
  await user.type(label(), source.label);
  await user.type(url(), source.source_url);
  fixture.triggers.createPlacement.mockRejectedValueOnce(new ApiError(503, 'Uncertain'));
  await user.click(button('Add source URL'));
  await screen.findByRole('button', { name: 'Retry original request' });
  rendered.rerender(view(false, 1));
  expect(screen.queryByRole('button', { name: 'Retry original request' })).not.toBeInTheDocument();
  expect(fixture.triggers.createPlacement).toHaveBeenCalledTimes(1);
  rendered.rerender(view(true, 2));
  const retry = await screen.findByRole('button', { name: 'Retry original request' });
  expect(button('Add source URL')).toBeDisabled();
  await user.click(retry);
  await screen.findByText('plc_readme');
  expect(fixture.triggers.createPlacement).toHaveBeenCalledTimes(2);
  const [first, retried] = vi.mocked(fixture.client.triggers.createPlacement).mock.calls;
  expect(retried?.slice(0, 2)).toEqual(first?.slice(0, 2));
  expect(retried?.[2].idempotencyKey).toBe(first?.[2].idempotencyKey);
});
