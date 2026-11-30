import { describe, expect, it } from 'vitest';
import { githubManagementUrl, parseGitHubInventory } from './githubConnectionSchema';

const manageUrl = 'https://identity.example/keys';
const row = {
  id: 'sample',
  label: 'Sample',
  granted_scopes: ['repo'],
  manage_url: `${manageUrl}/sample`,
};
const response = (connections?: unknown) => ({
  owner: 'owner',
  github: { manage_url: manageUrl, connections },
});

describe('GitHub inventory', () => {
  it('distinguishes empty inventory from missing or null data', () => {
    expect(parseGitHubInventory(response([]), 'owner')).toEqual({
      kind: 'available',
      manageUrl,
      rows: [],
    });
    for (const value of [null, undefined, [row, row]]) {
      expect(parseGitHubInventory(response(value), 'owner')).toEqual({
        kind: 'unavailable',
        manageUrl,
      });
    }
    expect(parseGitHubInventory(response([row]), 'other-owner')).toEqual({ kind: 'unavailable' });
  });

  it('keeps an empty live scope observation separate from an unknown observation', () => {
    const value = parseGitHubInventory(
      response([
        { ...row, account: { login: 'example', observed_scopes: [] } },
        {
          ...row,
          id: 'second',
          manage_url: `${manageUrl}/second`,
          account: { login: 'example', observed_scopes: null },
        },
      ]),
      'owner',
    );
    expect(value.kind).toBe('available');
    if (value.kind === 'available') {
      expect(value.rows.map(({ account }) => account?.observed_scopes)).toEqual([[], null]);
    }
  });

  it('limits management links to HTTPS and exact connection paths', () => {
    for (const url of [
      'javascript:alert(1)',
      'https://identity.example/keys/sample?redirect=elsewhere',
      'https://identity.example/unrelated',
      'https://other.example/keys/sample',
      'https://user@identity.example/keys/sample',
    ])
      expect(githubManagementUrl(url, row.id, manageUrl)).toBeUndefined();
    expect(githubManagementUrl(row.manage_url, row.id, manageUrl)).toBe(row.manage_url);
  });
});
