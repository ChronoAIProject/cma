import { createElement } from 'react';
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { expect, it } from 'vitest';
import type { Example } from '../dev-catalogue/example';

const modules = import.meta.glob<{ group: string; examples: readonly Example[] }>(
  '../dev-catalogue/wave2-environment/examples.tsx',
  { eager: true },
);
const examples = Object.values(modules).flatMap((module) => module.examples);

it('discovers the three Environment examples from the catalogue entry point', () => {
  expect(Object.values(modules).map(({ group }) => group)).toEqual(['Environment details']);
  expect(examples.map(({ name }) => name)).toEqual([
    'Environment Overview',
    'Environment Tools & Skills',
    'Environment Machine',
  ]);
});

it.each([
  ['Environment Overview', 'Tasks', 'Empty', 'No tasks yet'],
  ['Environment Tools & Skills', 'Connected tools', 'Empty', 'No connected tools'],
  ['Environment Machine', 'Resources & runtime', 'Empty', 'No workspaces yet'],
  ['Environment Machine', 'Resources & runtime', 'Retired', 'Workspaces are no longer available'],
] as const)('renders %s with its %s section and %s state', async (name, section, state, text) => {
  const example = examples.find((entry) => entry.name === name);
  expect(example).toBeDefined();
  render(createElement(example!.render));
  expect(screen.getByRole('region', { name: section })).toBeVisible();
  await userEvent.click(screen.getByRole('button', { name: state }));
  expect(screen.getByText(text, { exact: false })).toBeVisible();
});
