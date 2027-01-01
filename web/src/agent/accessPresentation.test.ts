import { expect, it } from 'vitest';
import { accessServiceScope } from './accessPresentation';

const entries = [
  { id: 'api-github', catalogId: 'github', name: 'GitHub' },
  { id: 'calendar', catalogId: 'calendar', name: 'Calendar' },
  { id: 'dropbox', catalogId: 'dropbox', name: 'Dropbox' },
  { id: 'storage', catalogId: 'storage', name: 'Storage' },
];

it('shows all additions and collapses only unique unchanged grants', () => {
  const scope = accessServiceScope({
    proposed: ['calendar', 'ornn-api', 'dropbox', 'calendar', 'storage'],
    confirmedGrants: ['calendar'],
    reviewGithubConnection: false,
    catalog: entries,
  });

  expect(scope.additions).toEqual([
    { id: 'ornn-api', label: 'Ornn', state: 'Required' },
    { id: 'dropbox', label: 'Dropbox', state: 'Requested' },
    { id: 'storage', label: 'Storage', state: 'Requested' },
  ]);
  expect(scope.unchanged).toEqual([
    { id: 'calendar', label: 'Calendar', state: 'Already granted' },
  ]);
  expect(scope.unnamedAddition).toBe(false);
});

it('shows GitHub outside unchanged grants when its connection needs approval', () => {
  const scope = accessServiceScope({
    proposed: ['api-github', 'calendar'],
    confirmedGrants: ['api-github', 'calendar'],
    reviewGithubConnection: true,
    catalog: entries,
  });
  expect(scope.additions.map(({ label }) => label)).toEqual(['GitHub']);
  expect(scope.unchanged.map(({ label }) => label)).toEqual(['Calendar']);
});

it('keeps the scope visible without confirmed reach and identifies unnamed additions', () => {
  const scope = accessServiceScope({
    proposed: ['calendar', 'unknown-service'],
    confirmedGrants: [],
    reviewGithubConnection: false,
    catalog: entries,
  });
  expect(scope.additions.map(({ label }) => label)).toEqual([
    'Calendar',
    'unknown-service (not connected)',
  ]);
  expect(scope.unchanged).toEqual([]);
  expect(scope.unnamedAddition).toBe(true);
});

it('uses the catalog first and names only missing requested additions without granting them', () => {
  const scope = accessServiceScope({
    proposed: ['api-github', 'missing', 'missing', 'granted', 'extra', 'other'],
    requested: ['api-github', 'missing', 'granted', 'other'],
    confirmedGrants: ['granted'],
    reviewGithubConnection: false,
    catalog: [{ id: 'api-github', name: 'Repository host' }],
  });
  expect(scope.additions.map(({ label }) => label)).toEqual([
    'Repository host',
    'missing (not connected)',
    'Service unavailable',
    'other (not connected)',
  ]);
  expect(scope.missingServices?.message).toBe('Connect missing and other before approving access.');
  expect(scope.unnamedAddition).toBe(true);
});

it('does not infer a missing connection from a pending read or a blank catalog name', () => {
  for (const catalog of [undefined, [{ id: 'api-github', name: '  ' }]]) {
    const scope = accessServiceScope({
      proposed: ['api-github'],
      confirmedGrants: [],
      reviewGithubConnection: false,
      catalog,
    });
    expect(scope.additions[0]?.label).toBe('GitHub');
    expect(scope.missingServices).toBeUndefined();
    expect(scope.unnamedAddition).toBe(true);
  }
});
