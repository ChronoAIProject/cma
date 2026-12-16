import { render, screen, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, expect, it, vi } from 'vitest';
import { accessRequests } from '../agent/accessRequests';
import { CmaClientProvider } from '../api/context';
import { connectionClient } from '../connections/client';
import type { RequestableServiceCatalogClient } from '../profiles/client';
import { AGENT_DETAIL, agentClient } from '../test/agent';
import { referenceClient } from '../test/references';
import { SandboxToolAccess } from './SandboxAccess';

const baseline = ['chrono-llm-public', 'ornn-api'];
const storage = { id: 'storage', name: 'File Storage' };
const proofTool = { id: 'proof-tool', name: 'Proof Tool' };

function showTools(reach: readonly string[], catalog: RequestableServiceCatalogClient) {
  return render(
    <CmaClientProvider
      client={agentClient()}
      profiles={{
        ...referenceClient(),
        authoring: { ...referenceClient().authoring!, ...catalog },
      }}
    >
      <SandboxToolAccess
        detail={{ ...AGENT_DETAIL, reach }}
        owner="owner"
        active
        sandboxRevision={1}
      />
    </CmaClientProvider>,
  );
}

afterEach(() => vi.restoreAllMocks());

it.each(['legacy', 'requestable'] as const)(
  'keeps a granted tool visible and reversible while removing it in the %s picker',
  async (view) => {
    const user = userEvent.setup();
    vi.spyOn(connectionClient, 'check').mockResolvedValue({
      owner: 'owner',
      ready: true,
      checked_at: '2026-10-21T00:00:00Z',
      services: [],
    });
    const replace = vi.spyOn(accessRequests, 'replace');
    showTools([...baseline, storage.id, proofTool.id], {
      listServices: vi.fn().mockResolvedValue([storage, proofTool]),
      listRequestableServices:
        view === 'requestable'
          ? vi.fn().mockResolvedValue({ kind: 'complete', items: [storage, proofTool] })
          : undefined,
    });

    const remove = await screen.findByRole('button', { name: 'Remove Proof Tool' });
    await user.click(remove);
    const dialog = within(screen.getByRole('dialog', { name: 'Add tools' }));
    const search =
      view === 'requestable'
        ? await dialog.findByRole('searchbox', { name: 'Search services' })
        : await dialog.findByRole('textbox', { name: 'Find a tool' });
    await user.type(search, 'No matching tool');
    expect(await dialog.findByText('Pending removal')).toBeVisible();
    const undo =
      view === 'requestable'
        ? dialog.getByRole('button', { name: 'Undo removal of Proof Tool' })
        : dialog.getByRole('checkbox', { name: 'Proof Tool' });
    if (view === 'legacy') expect(undo).not.toBeChecked();
    await user.click(undo);
    expect(dialog.queryByText('Pending removal')).not.toBeInTheDocument();
    expect(dialog.getByRole('button', { name: 'Save tools' })).toBeDisabled();

    await user.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(remove).toBeVisible();
    expect(replace).not.toHaveBeenCalled();
  },
);

it('display names from the requestable catalog after reopening an Environment with a saved grant', async () => {
  showTools([...baseline, proofTool.id], {
    listServices: vi.fn().mockResolvedValue([storage]),
    listRequestableServices: vi.fn().mockResolvedValue({ kind: 'complete', items: [proofTool] }),
  });

  const tools = within(screen.getByRole('region', { name: 'Connected tools' }));
  const remove = await tools.findByRole('button', { name: 'Remove Proof Tool' });
  expect(remove).toBeVisible();
  expect(tools.getByText('Access granted')).toBeVisible();
  expect(tools.queryByText('Tool unavailable')).not.toBeInTheDocument();
});
