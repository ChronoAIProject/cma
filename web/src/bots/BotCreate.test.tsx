import { renderWithQueryClient as render } from '../test/query';
import { chooseOptionValue } from '../test/select';
import { act, fireEvent, screen, within } from '@testing-library/react';
import userEvent, { type UserEvent } from '@testing-library/user-event';
import type { ComponentProps } from 'react';
import { ApiError } from '@cma/client';
import { afterEach, beforeEach, expect, it, vi } from 'vitest';
import { creationClient } from '../test/creation';
import { BotCreate, type CreationIntent } from './BotCreate';
import { useCreationIntent } from './creationIntent';
import { bot, botClient, BotReads } from './fixtures.test-support';
import type { BotClient } from './model';
import { ServiceBody } from '../services/ServiceBody';
import { requestNavigation } from '../routing/navigationGuard';
import { routePath } from '../routing/routes';
import { createQueryClient } from '../data/queryClient';
import { deferred } from '../data/testing/deferred.test-support';

function Form({ client, navigate }: { client: BotClient; navigate: BotCreateNavigate }) {
  const { intent, retain } = useCreationIntent('owner');
  return (
    <BotReads client={client}>
      <BotCreate
        client={client}
        profiles={creationClient()}
        intent={intent}
        retain={retain}
        onNavigate={navigate}
      />
    </BotReads>
  );
}

type BotCreateNavigate = ComponentProps<typeof BotCreate>['onNavigate'];

function creationForm(container: HTMLElement) {
  const form = container.querySelector('form');
  if (form === null) throw new Error('Consumer creation form is missing');
  return within(form);
}

async function chooseOption(
  user: UserEvent,
  form: ReturnType<typeof within>,
  label: string,
  option: string,
) {
  await user.click(form.getByRole('button', { name: label }));
  const list = within(await screen.findByRole('listbox', { name: label }));
  await user.click(list.getByRole('option', { name: option }));
}

function reloadWarns() {
  const event = new Event('beforeunload', { cancelable: true });
  fireEvent(window, event);
  return event.defaultPrevented;
}

beforeEach(() => {
  vi.stubGlobal(
    'fetch',
    vi.fn().mockResolvedValue(
      new Response(JSON.stringify({ items: [] }), {
        status: 200,
        headers: { 'content-type': 'application/json' },
      }),
    ),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

it('releases the Consumer draft guard when its portal is hidden', async () => {
  const user = userEvent.setup({ delay: null });
  const client = botClient();
  const navigate = vi.fn();
  const view = (visible: boolean) => (
    <ServiceBody visible={visible}>
      <Form client={client} navigate={navigate} />
    </ServiceBody>
  );
  const { rerender } = render(view(true));
  const name = screen.getByLabelText('Consumer name');
  await user.type(name, 'Research bot');
  expect(reloadWarns()).toBe(true);

  const channels = { url: '/event-gateway', state: null };
  await act(() => requestNavigation(channels, () => rerender(view(false))));
  await user.click(screen.getByRole('button', { name: 'Leave without saving' }));
  expect(name).not.toBeVisible();

  const proceed = vi.fn();
  await act(() => requestNavigation({ url: '/agents', state: null }, proceed));
  expect(proceed).toHaveBeenCalledOnce();
  expect(reloadWarns()).toBe(false);

  rerender(view(true));
  expect(name).toBeVisible();
  expect(name).toHaveValue('Research bot');
  expect(reloadWarns()).toBe(true);
  await act(() => requestNavigation(channels, proceed));
  await user.click(screen.getByRole('button', { name: 'Stay' }));
  expect(proceed).toHaveBeenCalledOnce();
});

it('announces a manual connection refresh and settles on the first result', async () => {
  const ready = [{ connection_ref: 'connection-fixture', label: 'Research channel' }];
  const failed = deferred<typeof ready>();
  const recovered = deferred<typeof ready>();
  const connections = vi
    .fn<BotClient['bots']['connections']>()
    .mockResolvedValueOnce(ready)
    .mockImplementationOnce(() => failed.promise)
    .mockImplementationOnce(() => recovered.promise);
  const user = userEvent.setup({ delay: null });
  const view = render(<Form client={botClient({ connections })} navigate={vi.fn()} />, {
    queryClient: createQueryClient(),
  });
  const form = creationForm(view.container);
  await user.type(form.getByLabelText('Consumer name'), 'Research bot');
  await chooseOption(user, form, 'Event Gateway connection', 'Research channel');
  const picker = form.getByRole('button', { name: 'Event Gateway connection' });
  const refresh = form.getByRole('button', { name: 'Refresh Event Gateway connections' });
  const next = form.getByRole('button', { name: 'Continue' });
  expect(next).toBeEnabled();

  await user.click(refresh);
  expect(await form.findByText('Refreshing Event Gateway connections…')).toHaveRole('status');
  expect(picker).toBeDisabled();
  expect(next).toBeDisabled();
  expect(refresh).toHaveFocus();
  await user.keyboard('{Enter}');
  expect(connections).toHaveBeenCalledTimes(2);
  await act(async () =>
    failed.reject(new ApiError(503, 'Connection list unavailable. Try again.')),
  );
  expect(await form.findByRole('alert')).toHaveTextContent(
    'Connection list unavailable. Try again.',
  );
  expect(refresh).not.toHaveAttribute('aria-disabled', 'true');
  expect(picker).toBeDisabled();
  expect(connections).toHaveBeenCalledTimes(2);
  expect(next).toBeDisabled();

  await user.keyboard('{Enter}');
  expect(await form.findByText('Refreshing Event Gateway connections…')).toHaveRole('status');
  expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  await act(async () => recovered.resolve(ready));
  expect(await form.findByText('Event Gateway connections refreshed.')).toBeInTheDocument();
  expect(picker).toBeEnabled();
  expect(form.getByRole('button', { name: 'Event Gateway connection' })).toHaveTextContent(
    'Research channel',
  );
  expect(next).toBeEnabled();
  expect(refresh).toHaveFocus();
  expect(connections).toHaveBeenCalledTimes(3);
});

it('says why no connection can be chosen after polls that failed by themselves', async () => {
  vi.useFakeTimers();
  const advance = (ms = 1) => act(() => vi.advanceTimersByTimeAsync(ms));
  try {
    const ready = [{ connection_ref: 'connection-fixture', label: 'Research channel' }];
    const connections = vi.fn<BotClient['bots']['connections']>().mockResolvedValue(ready);
    const view = render(<Form client={botClient({ connections })} navigate={vi.fn()} />);
    await advance();
    const form = creationForm(view.container);
    const picker = form.getByRole('button', { name: 'Event Gateway connection' });
    const success = 'Event Gateway connections refreshed.';
    const reason = 'The connections must be checked again before you can choose one.';
    fireEvent.click(form.getByRole('button', { name: 'Refresh Event Gateway connections' }));
    await advance();
    expect(form.getByText(success)).toHaveRole('status');
    await advance(20_000);
    expect(form.getByText(success)).toBeInTheDocument();
    expect(picker).toBeEnabled();

    connections.mockRejectedValue(new ApiError(503, 'The list is unavailable.'));
    await advance(10_000);
    expect(picker).toBeDisabled();
    expect(form.queryByText(success)).not.toBeInTheDocument();
    expect(form.getByText(reason)).toHaveRole('status');
    expect(form.queryByRole('alert')).not.toBeInTheDocument();
    // The next poll is no reason to take the explanation away.
    connections.mockReturnValueOnce(deferred<typeof ready>().promise);
    await advance(5_000);
    expect(form.getByText(reason)).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

it('explains a poll that takes too long, and does not repeat an old success after that', async () => {
  vi.useFakeTimers();
  const advance = (ms = 1) => act(() => vi.advanceTimersByTimeAsync(ms));
  try {
    const ready = [{ connection_ref: 'connection-fixture', label: 'Research channel' }];
    const refresh = deferred<typeof ready>();
    const poll = deferred<typeof ready>();
    const connections = vi.fn<BotClient['bots']['connections']>().mockResolvedValue(ready);
    const view = render(<Form client={botClient({ connections })} navigate={vi.fn()} />);
    await advance();
    const form = creationForm(view.container);
    const status = () => form.getAllByRole('status').map(({ textContent }) => textContent);
    const picker = form.getByRole('button', { name: 'Event Gateway connection' });
    connections.mockReturnValueOnce(refresh.promise);
    fireEvent.click(form.getByRole('button', { name: 'Refresh Event Gateway connections' }));
    await advance(12_000);
    expect(status()).toEqual(['Refreshing Event Gateway connections…']);
    await act(async () => refresh.resolve(ready));
    await advance();
    expect(status()).toEqual(['Event Gateway connections refreshed.']);

    connections.mockReturnValueOnce(poll.promise);
    await advance(9_000);
    expect(status()).toEqual(['Event Gateway connections refreshed.']);
    expect(picker).toBeEnabled();
    await advance(2_000);
    expect(status()).toEqual(['The connections must be checked again before you can choose one.']);
    expect(picker).toBeDisabled();
    await act(async () => poll.resolve(ready));
    await advance();
    expect(status()).toEqual(['']);
    expect(picker).toBeEnabled();
  } finally {
    vi.useRealTimers();
  }
});

it('changes nothing on the page while polls succeed', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const ready = [{ connection_ref: 'connection-fixture', label: 'Research channel' }];
    const connections = vi.fn<BotClient['bots']['connections']>().mockResolvedValue(ready);
    const view = render(<Form client={botClient({ connections })} navigate={vi.fn()} />);
    const form = creationForm(view.container);
    const user = userEvent.setup({ delay: null });
    await user.type(form.getByLabelText('Consumer name'), 'Research bot');
    await chooseOption(user, form, 'Event Gateway connection', 'Research channel');
    const next = form.getByRole('button', { name: 'Continue' });
    await vi.waitFor(() => expect(next).toBeEnabled());
    // Every answer takes a while, so that the page can show that a poll is running.
    connections.mockImplementation(async () => {
      await new Promise((resolve) => setTimeout(resolve, 1_000));
      return ready;
    });
    // The closed list of the picker may still be tidying up.
    await act(() => vi.advanceTimersByTimeAsync(2_000));
    const polls = connections.mock.calls.length;
    const before = view.container.innerHTML;
    const changes: string[] = [];
    // Runs after each render. React writes some attributes again although they stay the same.
    const observer = new MutationObserver(() => {
      if (view.container.innerHTML !== before) changes.push(view.container.innerHTML);
    });
    observer.observe(view.container, {
      attributes: true,
      characterData: true,
      childList: true,
      subtree: true,
    });
    // In small steps, because `act` holds some renders back until it ends.
    for (let passed = 0; passed < 65_000; passed += 500)
      await act(() => vi.advanceTimersByTimeAsync(500));
    observer.disconnect();
    expect(connections.mock.calls.length - polls).toBeGreaterThanOrEqual(10);
    expect(changes).toEqual([]);
    expect(next).toBeEnabled();
  } finally {
    vi.useRealTimers();
  }
});

it('says on the last step why the consumer cannot be created', async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    const connections = vi
      .fn<BotClient['bots']['connections']>()
      .mockResolvedValue([{ connection_ref: 'connection-fixture', label: 'Research channel' }]);
    const view = render(<Form client={botClient({ connections })} navigate={vi.fn()} />);
    const form = creationForm(view.container);
    await fill(form);
    const create = form.getByRole('button', { name: 'Create consumer' });
    await vi.waitFor(() => expect(create).toBeEnabled());
    connections.mockRejectedValue(new ApiError(503, 'The list is unavailable.'));
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    expect(create).toBeDisabled();
    expect(
      form.getByText('The connection must be checked again before you can create the consumer.'),
    ).toHaveRole('status');
  } finally {
    vi.useRealTimers();
  }
});

async function fill(form: ReturnType<typeof within>) {
  const user = userEvent.setup({ delay: null });
  await form.findByRole('button', { name: 'Event Gateway connection' });
  expect(form.getByRole('button', { name: 'Continue' })).toBeDisabled();
  await user.type(form.getByLabelText('Consumer name'), 'Research bot');
  await chooseOption(user, form, 'Event Gateway connection', 'Research channel');
  await user.click(form.getByRole('button', { name: 'Continue' }));
  await form.findByRole('heading', { name: 'Configure the Agent inline' });
  await user.type(
    form.getByLabelText('GitHub repository workspace (optional)'),
    'https://github.com/example/project',
  );
  await user.click(form.getByRole('button', { name: 'Continue' }));
  await chooseOption(user, form, 'Admission policy', 'Selected senders in private chats');
  const senders = form.getByLabelText('Sender IDs');
  await user.type(senders, '111,111');
  expect(form.getByRole('button', { name: 'Continue' })).toBeDisabled();
  await user.clear(senders);
  await user.type(senders, '111,222');
  const acknowledgementDelay = form.getByLabelText('Acknowledgement delay (seconds)');
  await user.clear(acknowledgementDelay);
  await user.type(acknowledgementDelay, '1.001');
  await user.click(form.getByRole('button', { name: 'Continue' }));
  return user;
}

it('guards dirty Consumer edits when navigating or reloading without persisting the draft', async () => {
  const user = userEvent.setup({ delay: null });
  const create = vi.fn();
  const navigate = vi.fn();
  const view = render(
    <Form
      client={botClient({ create })}
      navigate={(route) => requestNavigation({ url: routePath(route), state: null }, navigate)}
    />,
  );
  const form = creationForm(view.container);
  expect(reloadWarns()).toBe(false);

  await user.type(form.getByLabelText('Consumer name'), 'Unsaved name');
  expect(reloadWarns()).toBe(true);
  await user.click(screen.getByRole('link', { name: 'Consumers' }));
  expect(navigate).not.toHaveBeenCalled();
  const prompt = () => within(screen.getByRole('dialog', { name: 'Leave without saving?' }));
  await user.click(prompt().getByRole('button', { name: 'Stay' }));
  expect(form.getByLabelText('Consumer name')).toHaveValue('Unsaved name');

  await user.click(screen.getByRole('link', { name: 'Consumers' }));
  await user.click(prompt().getByRole('button', { name: 'Leave without saving' }));
  expect(navigate).toHaveBeenCalledOnce();
  expect(create).not.toHaveBeenCalled();
  expect(sessionStorage.length).toBe(0);
});

it('requires all choices and preserves the exact inline create request after an uncertain response', async () => {
  const create = vi
    .fn()
    .mockRejectedValueOnce(new TypeError('connection lost'))
    .mockResolvedValue({ ...bot, state: 'creating' });
  const navigate = vi.fn();
  const client = botClient({ create });
  const navigateFromForm: BotCreateNavigate = (route) =>
    requestNavigation({ url: routePath(route), state: null }, () => navigate(route));
  const view = render(<Form client={client} navigate={navigateFromForm} />);
  let form = creationForm(view.container);
  const user = await fill(form);
  await user.click(form.getByRole('button', { name: 'Create consumer' }));
  await form.findByRole('button', { name: 'Recover creation' });
  expect(reloadWarns()).toBe(true);
  await user.click(screen.getByRole('link', { name: 'Consumers' }));
  const prompt = () =>
    within(screen.getByRole('dialog', { name: 'Leave with creation unconfirmed?' }));
  expect(navigate).not.toHaveBeenCalled();
  await user.click(prompt().getByRole('button', { name: 'Stay' }));
  expect(form.getByRole('button', { name: 'Recover creation' })).toBeEnabled();
  await user.click(screen.getByRole('link', { name: 'Consumers' }));
  await user.click(prompt().getByRole('button', { name: 'Leave' }));
  expect(navigate).toHaveBeenCalledExactlyOnceWith({ kind: 'bots' });

  view.unmount();
  const recoveredView = render(<Form client={client} navigate={navigateFromForm} />);
  form = creationForm(recoveredView.container);
  expect(reloadWarns()).toBe(true);
  expect(create).toHaveBeenCalledTimes(1);
  expect(
    form.getByText('https://github.com/example/project', { selector: 'dd' }),
  ).toBeInTheDocument();
  await user.click(await form.findByRole('button', { name: 'Recover creation' }));
  expect(create).toHaveBeenCalledTimes(2);
  expect(create.mock.calls[0]?.[0]).toEqual(create.mock.calls[1]?.[0]);
  expect(create.mock.calls[0]?.[0].connection_ref).toBe('connection-fixture');
  expect(create.mock.calls[0]?.[0]).not.toHaveProperty('profile');
  expect(create.mock.calls[0]?.[0].agent).toEqual({
    model: undefined,
    reasoning_effort: 'medium',
    permission_mode: 'guarded',
    system_prompt: '',
    skills: [],
    permissions: { services: [] },
  });
  expect(create.mock.calls[0]?.[1].idempotencyKey).toBe(create.mock.calls[1]?.[1].idempotencyKey);
  expect(create.mock.calls[0]?.[0].admission).toEqual({
    type: 'scoped',
    senders: { type: 'allowlist', ids: ['111', '222'] },
    chats: { type: 'open' },
    groups: 'deny',
  });
  expect(create.mock.calls[0]?.[0].reply.ack_after_ms).toBe(1001);
  expect(navigate).toHaveBeenNthCalledWith(2, { kind: 'bot', botId: bot.bot_id });
  expect(reloadWarns()).toBe(false);
  expect(sessionStorage.length).toBe(0);
});

it('shows the public problem detail and permits correction after an explicit refusal', async () => {
  const view = render(
    <Form
      client={botClient({
        create: vi
          .fn()
          .mockRejectedValue(
            new ApiError(409, 'This Event Gateway connection already has a route.'),
          ),
      })}
      navigate={vi.fn()}
    />,
  );
  const form = creationForm(view.container);
  const user = await fill(form);
  await user.click(form.getByRole('button', { name: 'Create consumer' }));
  await form.findByText('This Event Gateway connection already has a route.');
  expect(form.getByRole('button', { name: 'Back' })).toBeEnabled();
});

it('uses the UTF-8 name limit and accepts Enter once the current connection is valid', async () => {
  const user = userEvent.setup({ delay: null });
  const create = vi.fn();
  const client = botClient({ create });
  const view = render(<Form client={client} navigate={vi.fn()} />);
  const form = creationForm(view.container);
  const name = form.getByLabelText('Consumer name');
  await user.type(name, '猫'.repeat(27));
  await chooseOption(user, form, 'Event Gateway connection', 'Research channel');
  expect(name).toHaveAccessibleDescription(/80 bytes/);
  expect(form.getByRole('button', { name: 'Continue' })).toBeDisabled();
  await user.clear(name);
  await user.type(name, `${'猫'.repeat(26)}AB{Enter}`);
  await form.findByRole('heading', { name: 'Configure the Agent inline' });
  expect(create).not.toHaveBeenCalled();
});

it('creates a default-image consumer without contacting the catalog', async () => {
  const fetcher = vi.fn();
  vi.stubGlobal('fetch', fetcher);
  const create = vi.fn().mockResolvedValue(bot);
  const navigate = vi.fn();
  const view = render(
    <Form
      client={botClient({ create })}
      navigate={(route) => requestNavigation({ url: routePath(route), state: null }, navigate)}
    />,
  );
  const form = creationForm(view.container);
  const user = await fill(form);
  expect(screen.queryByRole('group', { name: 'Runtime image' })).not.toBeInTheDocument();
  await user.click(form.getByRole('button', { name: 'Create consumer' }));
  expect(create.mock.calls[0]?.[0]).not.toHaveProperty('image');
  expect(fetcher).not.toHaveBeenCalled();
  expect(navigate).toHaveBeenCalledOnce();
  expect(screen.queryByRole('dialog', { name: 'Leave without saving?' })).not.toBeInTheDocument();
});

it('submits image-free inline Agent setup without any profile authoring choice', async () => {
  const create = vi.fn().mockResolvedValue(bot);
  const client = botClient({ create });
  const user = userEvent.setup({ delay: null });
  const view = render(<Form client={client} navigate={vi.fn()} />);
  const form = creationForm(view.container);
  await form.findByRole('button', { name: 'Event Gateway connection' });
  await user.type(form.getByLabelText('Consumer name'), 'Inline worker');
  await chooseOption(user, form, 'Event Gateway connection', 'Research channel');
  await user.click(form.getByRole('button', { name: 'Continue' }));
  await user.type(form.getByLabelText('Model'), 'gpt-5');
  await chooseOptionValue(user, form.getByRole('button', { name: 'Reasoning effort' }), 'high');
  await chooseOptionValue(
    user,
    form.getByRole('button', { name: 'Permission level' }),
    'autonomous',
  );
  await user.type(form.getByLabelText('System prompt'), 'Respond with concise updates.');
  await user.click(form.getByRole('button', { name: 'Continue' }));
  await chooseOption(user, form, 'Admission policy', 'Private chats only');
  await user.click(form.getByRole('button', { name: 'Continue' }));
  expect(form.getByText('Agent setup', { selector: 'dt' })).toBeInTheDocument();
  expect(form.getByText('Sandbox', { selector: 'dt' })).toBeInTheDocument();
  expect(form.getByText('Workspace', { selector: 'dt' })).toBeInTheDocument();
  expect(screen.queryByText(/profile/i, { selector: 'dt' })).not.toBeInTheDocument();
  expect(screen.queryByText(/materialize|private runtime revisions/i)).not.toBeInTheDocument();
  await user.click(form.getByRole('button', { name: 'Create consumer' }));
  expect(create.mock.calls[0]?.[0]).toMatchObject({
    connection_ref: 'connection-fixture',
    agent: {
      model: 'gpt-5',
      reasoning_effort: 'high',
      permission_mode: 'autonomous',
      system_prompt: 'Respond with concise updates.',
      skills: [],
      permissions: { services: [] },
    },
  });
  expect(create.mock.calls[0]?.[0]).not.toHaveProperty('profile');
});

it.each([false, true])(
  'retains accurate historical setup labels during recovery (event worker %s)',
  async (eventWorker) => {
    const intent: CreationIntent = {
      key: 'original-consumer-request',
      profileName: eventWorker ? 'Legacy worker' : 'Legacy Agent',
      botName: 'Original channel',
      sandboxProfileName: 'Legacy Sandbox',
      workspaceProfileName: 'Legacy Workspace',
      body: {
        name: 'Original consumer',
        nyxid_bot_id: 'external-original',
        profile: { id: 'agp_old', revision: 2 },
        sandbox_profile: { id: 'sbp_old', revision: 3 },
        workspace_profile: { id: 'wkp_old', revision: 4 },
        ...(eventWorker ? { event_worker_profile: { id: 'ewp_old', revision: 5 } } : {}),
        admission: { type: 'all' },
        reply: { auto_final: true, ack_after_ms: 2000 },
      },
    };
    const create = vi.fn().mockResolvedValue(bot);
    const view = render(
      <BotCreate
        client={botClient({ create })}
        profiles={creationClient()}
        intent={intent}
        retain={vi.fn()}
        onNavigate={vi.fn()}
      />,
    );
    const form = creationForm(view.container);
    expect(
      form.getByText(eventWorker ? 'Historical Event Worker Profile' : 'Historical Agent Profile'),
    ).toBeInTheDocument();
    expect(
      form.getByText(eventWorker ? 'Legacy worker · Version 5' : 'Legacy Agent · Version 2'),
    ).toBeInTheDocument();
    expect(form.getByText('Historical Sandbox Profile')).toBeInTheDocument();
    expect(form.getByText('Legacy Sandbox · Version 3')).toBeInTheDocument();
    expect(form.getByText('Historical Workspace Profile')).toBeInTheDocument();
    expect(form.getByText('Legacy Workspace · Version 4')).toBeInTheDocument();
    expect(screen.queryByText('Created from inline Agent setup')).not.toBeInTheDocument();
    await userEvent
      .setup({ delay: null })
      .click(form.getByRole('button', { name: 'Recover creation' }));
    expect(create).toHaveBeenCalledWith(
      intent.body,
      expect.objectContaining({ idempotencyKey: intent.key }),
    );
  },
);
