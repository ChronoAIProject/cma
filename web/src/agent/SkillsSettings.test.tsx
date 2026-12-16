import { createClient } from '@cma/client';
import { render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { CmaClientProvider } from '../api/context';
import type { AgentSkillsView } from '../api/client';
import { agentClient } from '../test/agent';
import { referenceClient } from '../test/references';
import { AgentSkillsError, agentSkillsClient } from '../api/rest/agentSkills';
import { SkillsSettings } from './SkillsSettings';

afterEach(() => vi.restoreAllMocks());
const empty: AgentSkillsView = { items: [], pending: false, can_install: true };
const pending: AgentSkillsView = {
  items: [{ id: 'typescript', version: '1.2', source: 'ornn', status: 'pending' }],
  pending: true,
  can_install: false,
};
const installed: AgentSkillsView = {
  items: [{ ...pending.items[0]!, status: 'installed' }],
  pending: false,
  can_install: true,
};
function profiles() {
  const p = referenceClient();
  return {
    ...p,
    authoring: {
      ...p.authoring!,
      searchSkills: vi.fn().mockResolvedValue({
        items: [{ id: 'typescript', name: 'TypeScript', versions: ['1.2'] }],
      }),
    },
  };
}
// The catalogue waits behind the closed Add skills disclosure until asked for.
const openCatalog = () => userEvent.click(screen.getByText('Add skills', { selector: 'summary' }));

it('lists accessible Ornn releases and shows installed only after the Agent confirms it', async () => {
  const read = vi.fn().mockResolvedValue(empty);
  const install = vi.fn().mockImplementation(async () => {
    read.mockResolvedValue(pending);
    return pending;
  });
  render(
    <CmaClientProvider
      client={agentClient({ readAgentSkills: read, installAgentSkill: install })}
      profiles={profiles()}
    >
      <SkillsSettings agentId="agent-one" active busy={false} />
    </CmaClientProvider>,
  );
  await openCatalog();
  const button = await screen.findByRole('button', { name: 'Install TypeScript' });
  await userEvent.click(button);
  await screen.findByText('Waiting for the Agent to confirm installation.');
  expect(button).toBeDisabled();
  expect(screen.queryByText('1.2 · Installed')).not.toBeInTheDocument();
  expect(install).toHaveBeenCalledWith(
    'agent-one',
    { id: 'typescript', version: '1.2' },
    expect.objectContaining({ idempotencyKey: expect.any(String) }),
  );
  read.mockResolvedValue(installed);
  await screen.findByText('1.2 · Installed', {}, { timeout: 2500 });
  expect(
    within(screen.getByRole('list', { name: 'Available Ornn skills' })).getByRole('button', {
      name: 'Install TypeScript',
    }),
  ).toBeDisabled();
});
it('retries the identical install intent after a lost response', async () => {
  const install = vi
    .fn()
    .mockRejectedValueOnce(new Error('Lost install response'))
    .mockResolvedValue(pending);
  render(
    <CmaClientProvider
      client={agentClient({ readAgentSkills: async () => empty, installAgentSkill: install })}
      profiles={profiles()}
    >
      <SkillsSettings agentId="agent-one" active busy={false} />
    </CmaClientProvider>,
  );
  await openCatalog();
  await userEvent.click(await screen.findByRole('button', { name: 'Install TypeScript' }));
  await screen.findByText('Lost install response');
  expect(screen.getByRole('button', { name: 'Install TypeScript' })).toBeDisabled();
  await userEvent.click(screen.getByRole('button', { name: 'Retry installation' }));
  await waitFor(() => expect(install).toHaveBeenCalledTimes(2));
  expect(install.mock.calls[1]?.[1]).toEqual(install.mock.calls[0]?.[1]);
  expect(install.mock.calls[1]?.[2].idempotencyKey).toBe(install.mock.calls[0]?.[2].idempotencyKey);
});
it('uses authenticated Agent skill routes and rejects contradictory status responses', async () => {
  const fetcher = vi.fn<typeof fetch>().mockResolvedValue(Response.json(pending, { status: 202 }));
  const client = agentSkillsClient(createClient({ fetch: fetcher }).agents);
  await expect(
    client.installAgentSkill!(
      'agent/one',
      { id: 'typescript', version: '1.2' },
      { idempotencyKey: 'same' },
    ),
  ).resolves.toEqual(pending);
  expect(fetcher).toHaveBeenCalledWith(
    '/api/v1/agents/agent%2Fone/skills',
    expect.objectContaining({
      method: 'POST',
      credentials: 'include',
      cache: 'no-store',
      redirect: 'error',
      headers: expect.objectContaining({ 'content-type': 'application/json' }),
      body: JSON.stringify({ id: 'typescript', version: '1.2' }),
    }),
  );
  expect(new Headers(fetcher.mock.calls[0]?.[1]?.headers).get('Idempotency-Key')).toBe('same');
  fetcher.mockResolvedValue(Response.json({ ...pending, pending: false }));
  await expect(client.readAgentSkills!('agent-one')).rejects.toThrow('invalid skill status');
  fetcher.mockResolvedValue(Response.json({ items: [], pending: false }));
  await expect(client.readAgentSkills!('agent-one')).rejects.toThrow('invalid skill status');
});

it('keeps catalog and installed status visible but disables installs on a retained runtime', async () => {
  const install = vi.fn();
  render(
    <CmaClientProvider
      client={agentClient({
        readAgentSkills: async () => ({
          ...installed,
          items: [{ ...installed.items[0]!, id: 'existing-skill' }],
          can_install: false,
        }),
        installAgentSkill: install,
      })}
      profiles={profiles()}
    >
      <SkillsSettings agentId="agent-one" active busy={false} />
    </CmaClientProvider>,
  );
  expect(await screen.findByText('1.2 · Installed')).toBeVisible();
  await openCatalog();
  expect(await screen.findByRole('button', { name: 'Install TypeScript' })).toBeDisabled();
  expect(
    screen.getByText('This Agent runtime does not support installing skills yet.'),
  ).toBeVisible();
  await userEvent.click(screen.getByRole('button', { name: 'Install TypeScript' }));
  expect(install).not.toHaveBeenCalled();
});

it('refreshes install capability when the Agent finishes its current turn', async () => {
  let ready = false;
  const read = vi.fn().mockImplementation(async () => ({ ...empty, can_install: ready }));
  const client = agentClient({ readAgentSkills: read, installAgentSkill: vi.fn() });
  const profileClient = profiles();
  const view = (busy: boolean) => (
    <CmaClientProvider client={client} profiles={profileClient}>
      <SkillsSettings agentId="agent-one" active busy={busy} />
    </CmaClientProvider>
  );
  const { rerender } = render(view(true));
  expect(await screen.findByRole('button', { name: 'Install TypeScript' })).toBeDisabled();
  ready = true;
  rerender(view(false));
  await waitFor(() =>
    expect(screen.getByRole('button', { name: 'Install TypeScript' })).toBeEnabled(),
  );
  expect(read).toHaveBeenCalledTimes(2);
});

it('retains a failed installation and does not offer an unsupported retry or version change', async () => {
  const install = vi.fn();
  render(
    <CmaClientProvider
      client={agentClient({
        readAgentSkills: async () => ({
          ...installed,
          items: [{ ...installed.items[0]!, status: 'failed', error: 'Installation was refused.' }],
        }),
        installAgentSkill: install,
      })}
      profiles={profiles()}
    >
      <SkillsSettings agentId="agent-one" active busy={false} />
    </CmaClientProvider>,
  );
  expect(await screen.findByText('1.2 · Installation failed')).toBeVisible();
  await openCatalog();
  const button = await screen.findByRole('button', { name: 'Install TypeScript' });
  expect(button).toBeDisabled();
  expect(button).toHaveTextContent('Installation failed');
  expect(screen.getByRole('button', { name: 'Version for TypeScript' })).toBeDisabled();
  expect(
    screen.getByText('This installation failed. This Agent cannot retry or replace this skill.'),
  ).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Retry installation' })).not.toBeInTheDocument();
  await userEvent.click(button);
  expect(install).not.toHaveBeenCalled();
});

it.each(['installed', 'pending', 'failed'] as const)(
  'shows the saved %s version even when the catalog only offers a newer release',
  async (status) => {
    render(
      <CmaClientProvider
        client={agentClient({
          readAgentSkills: async () => ({
            items: [{ ...installed.items[0]!, version: '1.1', status }],
            pending: status === 'pending',
            can_install: status !== 'pending',
          }),
          installAgentSkill: vi.fn(),
        })}
        profiles={profiles()}
      >
        <SkillsSettings agentId="agent-one" active busy={false} />
      </CmaClientProvider>,
    );
    const version = await screen.findByRole('button', { name: 'Version for TypeScript' });
    expect(version).toHaveTextContent('1.1');
    expect(version).not.toHaveTextContent('1.2');
    expect(version).toBeDisabled();
  },
);

it('lists installed skills while the catalogue stays behind a closed Add skills disclosure', async () => {
  render(
    <CmaClientProvider
      client={agentClient({ readAgentSkills: async () => installed, installAgentSkill: vi.fn() })}
      profiles={profiles()}
    >
      <SkillsSettings agentId="agent-one" active busy={false} />
    </CmaClientProvider>,
  );
  const status = within(await screen.findByRole('list', { name: 'Agent skill status' }));
  expect(await status.findByText('TypeScript')).toBeVisible();
  expect(status.getByText('1.2 · Installed')).toBeVisible();
  const disclosure = screen.getByText('Add skills', { selector: 'summary' }).closest('details');
  expect(disclosure).not.toHaveAttribute('open');
  const search = screen.getByRole('textbox', { name: 'Search available Ornn skills' });
  const install = await screen.findByRole('button', { name: 'Install TypeScript' });
  expect(search).not.toBeVisible();
  expect(install).not.toBeVisible();
  await openCatalog();
  expect(disclosure).toHaveAttribute('open');
  expect(search).toBeVisible();
  expect(install).toBeVisible();
  expect(disclosure).toContainElement(screen.getByRole('list', { name: 'Available Ornn skills' }));
});

it('shows a catalogue failure and its retry inside the Add skills disclosure', async () => {
  const profileClient = profiles();
  profileClient.authoring.searchSkills.mockRejectedValueOnce(new Error('Catalog offline'));
  render(
    <CmaClientProvider
      client={agentClient({ readAgentSkills: async () => empty, installAgentSkill: vi.fn() })}
      profiles={profileClient}
    >
      <SkillsSettings agentId="agent-one" active busy={false} />
    </CmaClientProvider>,
  );
  const failure = await screen.findByText('The catalog is temporarily unavailable. Try again.');
  const disclosure = screen.getByText('Add skills', { selector: 'summary' }).closest('details');
  expect(disclosure).toContainElement(failure);
  expect(failure).not.toBeVisible();
  expect(screen.getByText('No additional skills installed.')).toBeVisible();
  await openCatalog();
  expect(failure).toBeVisible();
  const retry = screen.getByRole('button', { name: 'Retry Ornn catalog' });
  expect(disclosure).toContainElement(retry);
  await userEvent.click(retry);
  expect(await screen.findByRole('button', { name: 'Install TypeScript' })).toBeVisible();
  expect(
    screen.queryByText('The catalog is temporarily unavailable. Try again.'),
  ).not.toBeInTheDocument();
  expect(profileClient.authoring.searchSkills).toHaveBeenCalledTimes(2);
});

it('starts a fresh user attempt with a fresh key after a definitive busy refusal', async () => {
  const install = vi
    .fn()
    .mockRejectedValueOnce(new AgentSkillsError('Wait until idle, then try again.', 409))
    .mockResolvedValue(pending);
  render(
    <CmaClientProvider
      client={agentClient({ readAgentSkills: async () => empty, installAgentSkill: install })}
      profiles={profiles()}
    >
      <SkillsSettings agentId="agent-one" active busy={false} />
    </CmaClientProvider>,
  );
  await openCatalog();
  await userEvent.click(await screen.findByRole('button', { name: 'Install TypeScript' }));
  expect(await screen.findByText(/When the Agent is ready, use Install/)).toBeVisible();
  expect(screen.queryByRole('button', { name: 'Retry installation' })).not.toBeInTheDocument();
  await userEvent.click(screen.getByRole('button', { name: 'Install TypeScript' }));
  await waitFor(() => expect(install).toHaveBeenCalledTimes(2));
  expect(install.mock.calls[1]?.[1]).toEqual(install.mock.calls[0]?.[1]);
  expect(install.mock.calls[1]?.[2].idempotencyKey).not.toBe(
    install.mock.calls[0]?.[2].idempotencyKey,
  );
});

it.each([
  [403, /permission to install/],
  [409, /When the Agent is ready, use Install/],
] as const)('shows a definite %s refusal in the Environment drawer', async (status, message) => {
  const install = vi.fn().mockRejectedValue(new AgentSkillsError('Synthetic refusal', status));
  render(
    <CmaClientProvider
      client={agentClient({ readAgentSkills: async () => empty, installAgentSkill: install })}
      profiles={profiles()}
    >
      <SkillsSettings agentId="agent-one" catalogDrawerFor="Task one" active busy={false} />
    </CmaClientProvider>,
  );
  await userEvent.click(await screen.findByRole('button', { name: 'Add skill to Task one' }));
  const drawer = within(screen.getByRole('dialog', { name: 'Add skill to Task one' }));
  await userEvent.click(await drawer.findByRole('button', { name: 'Install TypeScript' }));
  expect(await drawer.findByRole('alert')).toHaveTextContent(message);
  expect(drawer.queryByRole('button', { name: 'Retry installation' })).not.toBeInTheDocument();
  expect(screen.queryByText('Synthetic refusal')).not.toBeInTheDocument();
});
