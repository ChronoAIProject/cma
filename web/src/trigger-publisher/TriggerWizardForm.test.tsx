import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { ApiError, type TriggerDocument } from '@cma/client';
import { CmaReadScope } from '../api/context';
import { clearSignedOutTab, retainVerifiedTabOwner } from '../auth/tabRecovery';
import { tabCleanup } from '../tabCleanup';
import {
  needsNavigationConfirmation,
  registerNavigationGuard,
  releaseNavigationGuard,
  requestNavigation,
} from '../routing/navigationGuard';
import { ServiceBody } from '../services/ServiceBody';
import { createDraftsStore, formDraftKey } from '../state/drafts';
import { clearPersistedOnSignOut } from '../state/persisted';
import {
  newTriggerDraftScope,
  readTriggerCreate,
  retainTriggerCreate,
} from '../state/triggerCreateRecovery';
import { deferred } from '../data/testing/deferred.test-support';
import { triggerContent } from '../api-client/trigger-authoring/types';
import { agentClient } from '../test/agent';
import { deferCreateAccount } from '../test/createAccount';
import { TriggerPublisherPage } from './TriggerPublisherPage';
import { draft, publisherFixture, renderPublisher as render } from './fixtures';
import { emptySourceDraft } from './sourceDraft';

afterEach(() => {
  releaseNavigationGuard();
  clearPersistedOnSignOut();
  vi.restoreAllMocks();
});

const unrelatedDestination = { url: '/docs', state: null };
const triggerDestination = { url: '/triggers/manage/another', state: null };

function protectUnrelatedEditor() {
  registerNavigationGuard({
    leaves: (target) => target.url === unrelatedDestination.url,
    showConfirmation: vi.fn(),
  });
}

it('advances on Enter in a field, keeps invalid indexed rows focused, and retries after editing', async () => {
  const fixture = publisherFixture();
  const actor = userEvent.setup({ delay: null });
  render(
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={vi.fn()} />,
  );
  const model = await screen.findByRole('textbox', { name: 'Model' });
  await actor.type(model, 'example-model{Enter}');
  expect(screen.getByRole('heading', { name: 'When someone clicks again' })).toHaveFocus();
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  await actor.type(screen.getByRole('textbox', { name: 'title' }), 'Example');
  const add = screen.getByRole('button', { name: 'Add quick message' });
  await actor.click(add);
  const first = within(screen.getByRole('group', { name: 'Quick message 1' }));
  await actor.type(first.getByLabelText('Name'), 'First');
  await actor.type(first.getByLabelText('Description'), 'Description');
  await actor.type(first.getByLabelText('Message text'), 'Text');
  await actor.click(add);
  const second = within(screen.getByRole('group', { name: 'Quick message 2' }));
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  expect(second.getByLabelText('Name')).toHaveFocus();
  for (const label of ['Name', 'Description', 'Message text'])
    expect(second.getByLabelText(label)).toHaveAttribute('aria-invalid', 'true');
  expect(first.getByLabelText('Name')).not.toHaveAttribute('aria-invalid');
  await actor.type(second.getByLabelText('Name'), 'Second');
  expect(second.getByLabelText('Name')).not.toHaveAttribute('aria-invalid');
  expect(second.getByLabelText('Description')).toHaveAttribute('aria-invalid', 'true');
  expect(second.getByLabelText('Message text')).toHaveAttribute('aria-invalid', 'true');
  await actor.type(second.getByLabelText('Description'), 'Description');
  expect(second.getByLabelText('Description')).not.toHaveAttribute('aria-invalid');
  expect(second.getByLabelText('Message text')).toHaveAttribute('aria-invalid', 'true');
  await actor.type(second.getByLabelText('Message text'), 'Text');
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  expect(screen.getByRole('heading', { name: 'Where it lives' })).toHaveFocus();
  expect(fixture.triggers.create).not.toHaveBeenCalled();
});

it('pauses prompts while a kept-alive Trigger draft is hidden and resumes them on return', async () => {
  const fixture = publisherFixture();
  const actor = userEvent.setup({ delay: null });
  const owner = 'fixture-owner';
  const navigate = vi.fn();
  const page = (visible: boolean) => (
    <ServiceBody visible={visible}>
      <TriggerPublisherPage owner={owner} client={fixture.client} onNavigate={navigate} />
    </ServiceBody>
  );
  const originalUrl = window.location.href;
  window.history.replaceState(null, '', '/triggers/manage');
  const view = render(page(true));
  const gateway = { url: '/event-gateway', state: null };
  const dialog = () => screen.queryByRole('dialog', { name: 'Leave without saving?' });
  const unloadAllowed = () => fireEvent(window, new Event('beforeunload', { cancelable: true }));
  try {
    const prompt = await screen.findByRole('textbox', { name: 'System prompt' });
    await actor.type(prompt, 'Synthetic draft');
    expect(unloadAllowed()).toBe(false);

    const leave = vi.fn(() => {
      window.history.replaceState(null, '', gateway.url);
      view.rerender(page(false));
    });
    await act(() => requestNavigation(gateway, leave));
    await actor.click(screen.getByRole('button', { name: 'Stay' }));
    expect(dialog()).not.toBeInTheDocument();
    expect(leave).not.toHaveBeenCalled();
    expect(prompt).toHaveValue('Synthetic draft');

    await act(() => requestNavigation(gateway, leave));
    await actor.click(screen.getByRole('button', { name: 'Leave without saving' }));
    expect(leave).toHaveBeenCalledOnce();
    expect(prompt).not.toBeVisible();

    const next = vi.fn();
    await act(() => requestNavigation({ url: '/bots', state: null }, next));
    expect(next).toHaveBeenCalledOnce();
    expect(dialog()).not.toBeInTheDocument();
    expect(unloadAllowed()).toBe(true);

    const persisted = createDraftsStore(owner);
    try {
      expect(persisted.getState().byScope[formDraftKey(newTriggerDraftScope)]).toContain(
        'Synthetic draft',
      );
    } finally {
      persisted.close();
    }

    window.history.replaceState(null, '', '/triggers/manage');
    view.rerender(page(true));
    expect(prompt).toBeVisible();
    expect(prompt).toHaveValue('Synthetic draft');
    expect(unloadAllowed()).toBe(false);
    // During popstate the browser has already moved to the destination.
    window.history.replaceState(null, '', gateway.url);
    expect(needsNavigationConfirmation(gateway)).toBe(true);
    window.history.replaceState(null, '', '/triggers/manage');

    await act(() => requestNavigation(gateway, leave));
    expect(dialog()).toBeVisible();
    await actor.keyboard('{Escape}');
    expect(dialog()).not.toBeInTheDocument();
    expect(leave).toHaveBeenCalledOnce();
    expect(prompt).toHaveValue('Synthetic draft');
  } finally {
    window.history.replaceState(null, '', originalUrl);
  }
});

it('confirms a same-route new Trigger before discarding the local draft', async () => {
  protectUnrelatedEditor();
  const fixture = publisherFixture();
  const actor = userEvent.setup({ delay: null });
  render(
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={vi.fn()} />,
  );
  const model = await screen.findByRole('textbox', { name: 'Model' });
  await actor.type(model, 'example-model');
  expect(needsNavigationConfirmation(triggerDestination)).toBe(true);
  await actor.click(screen.getByRole('button', { name: 'New Trigger' }));
  expect(screen.getByRole('dialog', { name: 'Leave without saving?' })).toBeVisible();
  await actor.click(screen.getByRole('button', { name: 'Stay' }));
  expect(model).toHaveValue('example-model');
  await actor.click(screen.getByRole('button', { name: 'New Trigger' }));
  await actor.click(screen.getByRole('button', { name: 'Leave without saving' }));
  expect(await screen.findByRole('textbox', { name: 'Model' })).toHaveValue('');
  expect(needsNavigationConfirmation(triggerDestination)).toBe(false);
  expect(needsNavigationConfirmation(unrelatedDestination)).toBe(true);
  expect(fixture.triggers.create).not.toHaveBeenCalled();
});

it('releases the saved Trigger’s guard while other drafts still require confirmation', async () => {
  protectUnrelatedEditor();
  const fixture = publisherFixture();
  const actor = userEvent.setup({ delay: null });
  const navigate = vi.fn();
  render(
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={navigate} />,
  );
  await actor.type(await screen.findByRole('textbox', { name: 'Model' }), 'example-model{Enter}');
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  await actor.type(screen.getByRole('textbox', { name: 'title' }), 'Guarded draft');
  expect(needsNavigationConfirmation(triggerDestination)).toBe(true);

  await actor.click(screen.getByRole('button', { name: 'Save draft' }));
  await screen.findByText('Draft version 1 saved');
  expect(navigate).toHaveBeenCalledOnce();
  expect(needsNavigationConfirmation(triggerDestination)).toBe(false);
  expect(needsNavigationConfirmation(unrelatedDestination)).toBe(true);
});

it.each(['lost response', 'pending response'])(
  'reuses the original create request after reloading an unconfirmed draft with a %s',
  async (interruption) => {
    const fixture = publisherFixture();
    const create = vi.spyOn(fixture.client.triggers, 'create');
    const committed = new Map<string, TriggerDocument>();
    const pending = deferred<TriggerDocument>();
    create.mockImplementation(async ({ content }, { idempotencyKey }) => {
      const stored = committed.get(idempotencyKey);
      if (stored) return stored;
      const document = { ...draft, draft: triggerContent(content) };
      committed.set(idempotencyKey, document);
      if (interruption === 'pending response') return pending.promise;
      throw new TypeError('Response lost after creation');
    });
    const actor = userEvent.setup({ delay: null });
    const page = () => (
      <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={vi.fn()} />
    );
    const first = render(page());
    await actor.type(await screen.findByRole('textbox', { name: 'Model' }), 'example-model{Enter}');
    await actor.click(screen.getByRole('button', { name: 'Next' }));
    await actor.type(screen.getByRole('textbox', { name: 'title' }), 'Recover draft');
    await actor.click(screen.getByRole('button', { name: 'Save draft' }));
    await waitFor(() => expect(create).toHaveBeenCalledOnce());
    if (interruption === 'lost response')
      await screen.findByRole('button', { name: 'Retry original request' });
    const retained = readTriggerCreate('fixture-owner');
    expect(`${retained?.key}:draft`).toBe(create.mock.calls[0]?.[1].idempotencyKey);
    expect(retained?.plan.content).toEqual(create.mock.calls[0]?.[0].content);
    first.unmount();

    render(page());
    const retry = await screen.findByRole('button', { name: 'Retry original request' });
    expect(create).toHaveBeenCalledOnce();
    expect(screen.getByRole('textbox', { name: 'title' })).toHaveValue('Recover draft');
    expect(screen.getByRole('button', { name: 'Save draft' })).toBeDisabled();
    await actor.click(retry);
    await screen.findByText('Draft version 1 saved');
    expect(create).toHaveBeenCalledTimes(2);
    const [original, replay] = create.mock.calls;
    expect(JSON.stringify(replay?.[0])).toBe(JSON.stringify(original?.[0]));
    expect(replay?.[1].idempotencyKey).toBe(original?.[1].idempotencyKey);
    expect(committed.size).toBe(1);
    expect(readTriggerCreate('fixture-owner')).toBeUndefined();
    if (interruption === 'pending response') {
      await act(async () => pending.resolve([...committed.values()][0]!));
      expect(readTriggerCreate('fixture-owner')).toBeUndefined();
      expect(create).toHaveBeenCalledTimes(2);
    }
  },
);

it('checks the live account before resending a restored draft', async () => {
  const owner = 'fixture-owner';
  const key = crypto.randomUUID();
  const content = draft.draft;
  retainTriggerCreate(owner, key, {
    content,
    source: emptySourceDraft,
    action: 'save',
    step: 2,
  });
  const fixture = publisherFixture();
  const readCreateAccount = vi.fn().mockResolvedValue('another-account');
  const actor = userEvent.setup({ delay: null });
  render(
    <CmaReadScope client={agentClient({ readCreateAccount })}>
      <TriggerPublisherPage owner={owner} client={fixture.client} onNavigate={vi.fn()} />
    </CmaReadScope>,
  );
  const retry = await screen.findByRole('button', { name: 'Retry original request' });
  await actor.click(retry);
  await screen.findByText('Your CMA account may have changed.');
  expect(readCreateAccount).toHaveBeenCalledOnce();
  expect(fixture.triggers.create).not.toHaveBeenCalled();
  expect(readTriggerCreate(owner)?.key).toBe(key);
  expect(readTriggerCreate(owner)?.plan.content).toEqual(content);

  const late = deferCreateAccount();
  readCreateAccount.mockReturnValueOnce(late.result);
  await actor.click(screen.getByRole('button', { name: 'Retry original request' }));
  await waitFor(() => expect(readCreateAccount).toHaveBeenCalledTimes(2));
  await act(async () => late.expire());
  await screen.findByText('Could not confirm your CMA account. Try again.');
  await act(async () => late.resolve(owner));
  expect(fixture.triggers.create).not.toHaveBeenCalled();

  readCreateAccount.mockResolvedValue(owner);
  await actor.click(screen.getByRole('button', { name: 'Retry original request' }));
  await screen.findByText('Draft version 1 saved');
  expect(fixture.triggers.create).toHaveBeenCalledExactlyOnceWith(
    { content },
    expect.objectContaining({ idempotencyKey: `${key}:draft` }),
  );
});

it('keeps an Automation request for its owner across an account switch', async () => {
  clearSignedOutTab(tabCleanup);
  const owner = 'fixture-owner';
  retainVerifiedTabOwner(owner, tabCleanup);
  const key = crypto.randomUUID();
  const plan = { content: draft.draft, source: emptySourceDraft, action: 'save' as const, step: 2 };
  retainTriggerCreate(owner, key, plan);
  retainVerifiedTabOwner('another-account', tabCleanup);
  expect(readTriggerCreate('another-account')).toBeUndefined();
  retainVerifiedTabOwner(owner, tabCleanup);
  expect(readTriggerCreate(owner)).toMatchObject({ key, plan });
  clearSignedOutTab(tabCleanup);
  expect(readTriggerCreate(owner)).toBeUndefined();
});

it('keeps the draft editable when a create is refused and permits a new request', async () => {
  const fixture = publisherFixture();
  const create = vi.spyOn(fixture.client.triggers, 'create');
  create.mockRejectedValueOnce(new ApiError(422, 'Creation refused'));
  const actor = userEvent.setup({ delay: null });
  render(
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={vi.fn()} />,
  );
  await actor.type(await screen.findByRole('textbox', { name: 'Model' }), 'example-model{Enter}');
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  const title = screen.getByRole('textbox', { name: 'title' });
  await actor.type(title, 'First submission');
  const save = screen.getByRole('button', { name: 'Save draft' });
  await actor.click(save);
  await screen.findByText('Creation refused');
  expect(readTriggerCreate('fixture-owner')).toBeUndefined();
  expect(title).toBeEnabled();
  await actor.clear(title);
  await actor.type(title, 'Second submission');
  await actor.click(save);

  await screen.findByText('Draft version 1 saved');
  expect(create).toHaveBeenCalledTimes(2);
  const [original, next] = create.mock.calls;
  expect(original?.[1].idempotencyKey).not.toBe(next?.[1].idempotencyKey);
  expect(readTriggerCreate('fixture-owner')).toBeUndefined();
});

it('blocks creation when tab storage cannot retain the request', async () => {
  const fixture = publisherFixture();
  const setItem = Storage.prototype.setItem;
  const storage = vi.spyOn(Storage.prototype, 'setItem').mockImplementation(function (
    this: Storage,
    key,
    value,
  ) {
    if (key.startsWith('cma:trigger-create:')) throw new DOMException('Storage denied');
    setItem.call(this, key, value);
  });
  vi.spyOn(console, 'warn').mockImplementation(() => undefined);
  const actor = userEvent.setup({ delay: null });
  render(
    <TriggerPublisherPage owner="fixture-owner" client={fixture.client} onNavigate={vi.fn()} />,
  );
  await actor.type(await screen.findByRole('textbox', { name: 'Model' }), 'example-model{Enter}');
  await actor.click(screen.getByRole('button', { name: 'Next' }));
  const title = screen.getByRole('textbox', { name: 'title' });
  await actor.type(title, 'Keep my draft');
  const save = screen.getByRole('button', { name: 'Save draft' });
  await actor.click(save);
  await screen.findByText(/Could not save this request for recovery/);
  expect(fixture.triggers.create).not.toHaveBeenCalled();
  expect(title).toHaveValue('Keep my draft');
  storage.mockRestore();
  await actor.click(save);
  await screen.findByText('Draft version 1 saved');
  expect(fixture.triggers.create).toHaveBeenCalledOnce();
});
