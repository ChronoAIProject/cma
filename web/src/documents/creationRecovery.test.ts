import { afterEach, expect, it, vi } from 'vitest';
import { readCreationRecovery, writeCreationRecovery } from './creationRecovery';

const owner = 'owner-a';
const key = `cma:document-creation:${JSON.stringify([location.origin, owner])}`;
const recovery = {
  request: {
    title: 'Example document',
    key: '00000000-0000-4000-8000-000000000001',
    startedAt: '2026-01-01T00:00:00.000Z',
  },
  uncertain: true,
};

afterEach(() => {
  vi.restoreAllMocks();
  sessionStorage.clear();
});

it('restores an existing session record for its owner and keeps the write format compatible', () => {
  sessionStorage.setItem(key, JSON.stringify({ version: 1, recovery }));
  expect(readCreationRecovery(owner).recovery).toMatchObject(recovery);
  expect(readCreationRecovery('owner-b')).toEqual({});

  const failed = { ...recovery, status: 503 };
  expect(writeCreationRecovery(owner, failed)).toBeUndefined();
  expect(JSON.parse(sessionStorage.getItem(key) ?? 'null')).toEqual({
    version: 1,
    recovery: failed,
  });
  expect(readCreationRecovery(owner).recovery).toMatchObject(failed);
  expect(writeCreationRecovery(owner)).toBeUndefined();
  expect(sessionStorage.getItem(key)).toBeNull();
});

it('reports a corrupt record without removing the saved recovery evidence', () => {
  const corrupt = JSON.stringify({
    version: 1,
    recovery: { ...recovery, request: { ...recovery.request, startedAt: 'invalid' } },
  });
  sessionStorage.setItem(key, corrupt);
  expect(readCreationRecovery(owner)).toEqual({
    error: expect.stringContaining('session storage'),
  });
  expect(sessionStorage.getItem(key)).toBe(corrupt);
});

it('reports blocked reads and failed writes before the caller can dispatch', () => {
  vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
    throw new Error('Blocked');
  });
  expect(readCreationRecovery(owner)).toEqual({
    error: expect.stringContaining('session storage'),
  });

  vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
    throw new Error('Quota exceeded');
  });
  expect(writeCreationRecovery(owner, recovery)).toContain('session storage');
});
