import { describe, expect, it } from 'vitest';
import { ProtocolError, repositoryAccessProjection } from '../index.js';

const checkedAt = '2026-01-01T00:00:00Z';
const grant = {
  id: 'grant-a',
  label: 'Work account',
  checked_at: checkedAt,
  state: 'active',
  account: { login: 'example', account_key: 'owner-scoped-key' },
  source: 'personal',
  reported_scopes: null,
  observed_scopes: [],
  manage_url: 'https://connections.example/keys/grant-a',
};
const projection = {
  target: { type: 'agent_service_access', id: 'agent-1', services: ['api-github'] },
  checked_at: checkedAt,
  inventory: {
    status: 'complete',
    connections: [grant, { ...grant, id: 'grant-b', manage_url: undefined }],
  },
  binding: {
    state: 'applied',
    applied_connection_id: 'grant-a',
    scope_revision: 7,
    credential_generation: 8,
  },
  assessment: {
    connection_id: 'grant-b',
    operation: 'public_repository_write',
    scope_status: 'insufficient',
    missing_capabilities: ['public_repository_write'],
    accepted_scope_sets: [['public_repo'], ['repo']],
    repository_status: 'not_checked',
    reference_status: 'not_checked',
    checked_at: checkedAt,
  },
  actions: {
    can_preview: true,
    can_approve_exact_connection: true,
    can_replace_retained_task_connection: false,
    manage_url: 'https://connections.example/keys',
  },
};

describe('repository-access projection', () => {
  it('accepts a legacy report without inventing connection facts', () => {
    expect(repositoryAccessProjection({ owner: 'owner', github: {} })).toEqual({});
  });

  it('keeps grant identity, missing scope evidence and binding separate from assessment', () => {
    const facts = repositoryAccessProjection({ ux_v1: projection }).ux_v1;
    expect(facts).toEqual(projection);
    expect(facts?.inventory.connections.map((connection) => connection.id)).toEqual([
      'grant-a',
      'grant-b',
    ]);
    expect(facts?.binding.applied_connection_id).toBe('grant-a');
    expect(facts?.assessment?.connection_id).toBe('grant-b');
  });

  it('rejects malformed facts and unsafe navigation', () => {
    for (const ux_v1 of [
      { ...projection, inventory: { status: 'unknown', connections: [] } },
      { ...projection, checked_at: 'not a timestamp' },
      { ...projection, target: { type: 'agent_service_access', id: 'agent-1' } },
      {
        ...projection,
        actions: { ...projection.actions, manage_url: 'https://user@connections.example/keys' },
      },
    ]) {
      expect(() => repositoryAccessProjection({ ux_v1 })).toThrow(ProtocolError);
    }
  });
});
