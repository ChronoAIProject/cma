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
  expect(scope.additions.map(({ label }) => label)).toEqual(['Calendar', 'Service unavailable']);
  expect(scope.unchanged).toEqual([]);
  expect(scope.unnamedAddition).toBe(true);
});
