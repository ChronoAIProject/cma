import '../test/connectedAccounts';
import { act, fireEvent, render, screen } from '@testing-library/react';
import type { ReactElement } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ApiError } from '@cma/client';
import type { CmaWebClient } from '../api/client';
import { agentClient } from '../test/agent';
import {
  creationClient,
  CREATION_AGENT,
  CREATION_SANDBOX,
  CREATION_WORKSPACE,
} from '../test/creation';
import { retrySentence } from '../vocabulary/limits';
import { InlineWorkspaceCard } from './InlineWorkspaceCard';
import { NewAgentCard } from './NewAgentCard';
import { NewSandboxCard } from './NewSandboxCard';
import { NewWorkspaceCard } from './NewWorkspaceCard';

const reveal = vi.fn();
beforeEach(() => {
  vi.useFakeTimers();
  reveal.mockClear();
  Element.prototype.scrollIntoView = reveal;
});
afterEach(() => {
  Reflect.deleteProperty(Element.prototype, 'scrollIntoView');
  vi.useRealTimers();
  vi.restoreAllMocks();
});
const tick = (ms = 0) => act(() => vi.advanceTimersByTimeAsync(ms));
const press = async (name: string) => {
  fireEvent.click(screen.getByRole('button', { name }));
  await tick();
};
const trust = () => fireEvent.click(screen.getByRole('checkbox', { name: 'I trust this profile' }));

const shared = { catalog: creationClient(), onCreated: vi.fn(), onClose: vi.fn() };
const cards: Record<
  string,
  {
    readonly command: keyof CmaWebClient;
    readonly submit: string;
    readonly card: (client: CmaWebClient) => ReactElement;
    readonly prepare?: () => unknown;
  }
> = {
  Sandbox: {
    command: 'createSandbox',
    submit: 'Create sandbox',
    card: (client) => <NewSandboxCard {...shared} client={client} initial={CREATION_SANDBOX} />,
    prepare: trust,
  },
  Workspace: {
    command: 'createWorkspace',
    submit: 'Create workspace',
    card: (client) => (
      <NewWorkspaceCard
        {...shared}
        client={client}
        sandboxId="sbx_1"
        initial={CREATION_WORKSPACE}
      />
    ),
    prepare: trust,
  },
  'inline Workspace': {
    command: 'createInlineWorkspace',
    submit: 'Create workspace',
    card: (client) => <InlineWorkspaceCard {...shared} client={client} sandboxId="sbx_1" />,
  },
  Agent: {
    command: 'createAgent',
    submit: 'Create agent',
    card: (client) => (
      <NewAgentCard
        {...shared}
        client={client}
        workspaceId="wsp_1"
        initial={CREATION_AGENT}
        onChanged={vi.fn()}
      />
    ),
    prepare: async () => {
      await press('Continue');
      await press('Continue');
    },
  },
};

const refusals = {
  rate_limited: { status: 429, text: 'Too many requests in a short time.', retry: undefined },
  sandbox_capacity_unavailable: {
    status: 503,
    text: 'Sandbox capacity is temporarily full.',
    retry: 'Retry creation',
  },
} as const;

describe.each(Object.keys(cards))('a new %s refused', (name) => {
  const { command, submit, card, prepare } = cards[name]!;
  const refuse = async (code: keyof typeof refusals, retryAfterMs?: number) => {
    const { status, text, retry = submit } = refusals[code];
    const create = vi
      .fn()
      .mockRejectedValue(new ApiError(status, 'Refused', code, undefined, retryAfterMs));
    render(card(agentClient({ [command]: create, readCreateAccount: async () => 'owner' })));
    await tick();
    await prepare?.();
    await tick();
    await press(submit);
    expect(create).toHaveBeenCalledOnce();
    const button = () => screen.getByRole<HTMLButtonElement>('button', { name: retry });
    return {
      create,
      text,
      button,
      held: () => button().disabled || button().getAttribute('aria-disabled') === 'true',
    };
  };

  it.each(['rate_limited', 'sandbox_capacity_unavailable'] as const)(
    'waits until the time stated for %s',
    async (code) => {
      const { create, text, button, held } = await refuse(code, 35_000);
      expect(screen.getByRole('alert').textContent).toBe(
        `${text} ${retrySentence(Date.now() + 35_000)}`,
      );
      expect(held()).toBe(true);
      // The button can be visible while its reason is still below the fold.
      expect(reveal.mock.contexts).toContain(screen.getByRole('alert'));
      await tick(34_999);
      fireEvent.click(button());
      await tick();
      expect(held()).toBe(true);
      expect(create).toHaveBeenCalledOnce();
      await tick(1);
      expect(held()).toBe(false);
      fireEvent.click(button());
      await tick();
      expect(create).toHaveBeenCalledTimes(2);
      expect(held()).toBe(true);
    },
  );

  it.each(['rate_limited', 'sandbox_capacity_unavailable'] as const)(
    'can be sent again at once when %s states no time',
    async (code) => {
      const { create, text, button, held } = await refuse(code);
      expect(screen.getByRole('alert').textContent).toBe(`${text} Wait a moment, then try again.`);
      expect(held()).toBe(false);
      expect(reveal.mock.contexts).not.toContain(screen.getByRole('alert'));
      fireEvent.click(button());
      await tick();
      expect(create).toHaveBeenCalledTimes(2);
    },
  );

  if (name === 'Sandbox')
    it('does not send from the name field during the stated wait', async () => {
      const { create } = await refuse('rate_limited', 35_000);
      const form = screen.getByLabelText('Name (optional)').closest('form')!;
      fireEvent.submit(form);
      await tick();
      expect(create).toHaveBeenCalledOnce();
      await tick(35_000);
      fireEvent.submit(form);
      await tick();
      expect(create).toHaveBeenCalledTimes(2);
    });
});
