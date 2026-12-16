import { vi } from 'vitest';
import { createClient } from '@cma/client';
import { AgentV2Session } from './client';
import { agentTransportJournal } from './journal';
import { commandStatus } from './controls.fixture';
import { json } from './controller.fixture';

export function status(
  id: number,
  kind: 'queued' | 'completed' | 'expired' | 'starting' | 'cancelled' = 'queued',
) {
  const source = commandStatus(`resp_${id}`);
  return {
    ...source,
    receipt: { ...source.receipt, command_id: `cmd_${id}`, agent_order: id },
    status: kind === 'expired' ? 'failed' : kind === 'starting' ? 'in_progress' : kind,
    turn_sequence: kind === 'starting' || kind === 'completed' ? id : null,
    delivery:
      kind === 'starting' ? 'dispatch_fenced' : kind === 'completed' ? 'execution_observed' : null,
    observed_cursor: kind === 'completed' ? id : null,
    failure: kind === 'expired' ? 'queue_timeout' : null,
  };
}
export function entry(id: number) {
  return { response: status(id), command_revision: 7, text: `Message ${id}`, editable: true };
}
export function editReceipt(id: number, revision: number, text: string) {
  return json({
    object: 'cma.response.queued_input',
    edit: {
      ...commandStatus(null),
      status: 'completed',
      turn_sequence: null,
      observed_cursor: null,
      delivery: null,
    },
    response: status(id),
    target: {
      response_id: `resp_${id}`,
      source_command_id: `cmd_${id}`,
      expected_command_revision: revision - 1,
    },
    command_revision: revision,
    text,
  });
}
export function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}
export const unavailable = (code: number, retry?: string) =>
  new Response(
    JSON.stringify({
      error: {
        type: 'server_error',
        code: 'unavailable',
        message: 'Raw diagnostics must stay private',
        param: null,
      },
    }),
    {
      status: code,
      headers: { 'content-type': 'application/json', ...(retry ? { 'retry-after': retry } : {}) },
    },
  );
export function reconciliationHarness(storage: Storage = sessionStorage) {
  let rows: ReturnType<typeof entry>[] = [];
  const currentUser = vi.fn(async () => 'alice');
  const edit = vi.fn(async (): Promise<Response> => {
    throw new Error('Unexpected edit');
  });
  const command = vi.fn(async (id: number): Promise<Response> => json(status(id)));
  const list = vi.fn(async (after: number): Promise<Response> => {
    const remaining = rows.filter((row) => row.response.receipt.agent_order > after);
    const data = remaining.slice(0, 3);
    return json({
      object: 'cma.agent.queued_inputs',
      agent_id: 'agt_1',
      data,
      next_after: remaining.length > 3 ? data.at(-1)!.response.receipt.agent_order : null,
    });
  });
  const fetch = vi.fn<typeof globalThis.fetch>(async (input) => {
    const url = new URL(String(input), 'https://example.test');
    if (url.pathname.endsWith('/queued-inputs'))
      return list(Number(url.searchParams.get('after') ?? 0));
    if (url.pathname.endsWith('/queued-input')) return edit();
    const match = /\/commands\/cmd_(\d+)$/.exec(url.pathname);
    if (match) return command(Number(match[1]));
    throw new Error('Unexpected request');
  });
  const journal = agentTransportJournal(storage, 'alice', 'agt_1');
  journal.select(true);
  const session = new AgentV2Session(createClient({ fetch }), journal, 'alice', {
    storage,
    currentUser,
  });
  return {
    session,
    journal,
    command,
    edit,
    list,
    fetch,
    currentUser,
    setEntries: (entries: ReturnType<typeof entry>[]) => {
      rows = entries;
    },
    setRows: (ids: number[]) => {
      rows = ids.map(entry);
    },
  };
}

export function expiryAfterEdit(admission: 'send' | 'interrupt') {
  const h = reconciliationHarness();
  const admit = (id: number, text: string) => {
    const receipt = { commandId: `cmd_${id}`, responseId: `resp_${id}` };
    if (admission === 'interrupt') {
      const intent = h.journal.interruption.retain({
        key: `interrupt_${id}`,
        responseId: 'resp_active',
        receipt: null,
        body: { text, turn_sequence: 1, expected_agent_revision: 10 },
      });
      h.journal.interruption.accepted(intent.key, { ...receipt, controlId: `cmd_cancel_${id}` });
    } else {
      const input = h.journal.retain(text);
      h.journal.accepted(input.key, receipt);
    }
    h.session.recordAcceptedInput(receipt, text);
  };
  h.setRows([1]);
  h.edit.mockImplementation(async () => {
    h.setRows([]);
    h.command.mockImplementation(async (id) =>
      json(status(id, id === 1 ? 'expired' : 'completed')),
    );
    return editReceipt(1, 8, 'Saved edit');
  });
  return {
    ...h,
    admit,
    reload: () => {
      const journal = agentTransportJournal(sessionStorage, 'alice', 'agt_1');
      return new AgentV2Session(createClient({ fetch: h.fetch }), journal, 'alice', {
        storage: sessionStorage,
        currentUser: h.currentUser,
      });
    },
  };
}
