import type { ComponentProps } from 'react';
import { render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
import { agentMascotAssets } from '../brand/agentMascotAssets';
import { navigationFixture } from '../test/hierarchy';
import { emptyTemplate } from './taskTemplateModel';
import { TaskHomeLayout } from './TaskHomeLayout';

type Props = ComponentProps<typeof TaskHomeLayout>;
const props: Props = {
  titleId: 'home-title',
  contextual: false,
  submitted: false,
  home: { navigation: { status: 'ready', items: [] } },
  onNavigate: vi.fn(),
  children: <textarea aria-label="Your task" defaultValue="Keep my draft" />,
};

/** The character above the first task, hidden from assistive technology with its frame. */
const STAGE = 'header > [aria-hidden="true"] > [data-testid="agent-mascot"]';

it('renders one static rest poster and no recent tasks on first visit', () => {
  const { container } = render(<TaskHomeLayout {...props} />);
  const stage = container.querySelector(STAGE);
  // The moving sprite would be a second image beside the poster.
  const images = stage?.querySelectorAll('img');
  expect(images).toHaveLength(1);
  expect(images?.[0]).toHaveAttribute('src', agentMascotAssets.rest.light.posters[48]);
  expect(images?.[0]).toHaveAttribute('width', '96');
  expect(screen.getByRole('heading', { name: 'Give it a job.' })).toBeVisible();
  expect(screen.queryByRole('region', { name: 'Your crew' })).toBeNull();
});

const excluded: [string, Partial<Props>][] = [
  ['no navigation', { home: undefined }],
  ['loading', { home: { navigation: { status: 'loading' } } }],
  ['error', { home: { navigation: { status: 'error', message: 'Unavailable' } } }],
  [
    'stale empty navigation',
    { home: { navigation: { status: 'ready', items: [], refreshError: 'Unavailable' } } },
  ],
  ['crew', { home: { navigation: { status: 'ready', items: navigationFixture() } } }],
  ['shared scope', { home: { ...props.home, scope: 'shared' } }],
  ['organization scope', { home: { ...props.home, scope: 'organization' } }],
  ['contextual', { contextual: true, contextLabel: 'Existing workspace' }],
  ['template', { template: emptyTemplate('research') }],
  ['submitted', { submitted: true }],
];

it.each(excluded)('keeps the draft and omits the stage for %s', (_, overrides) => {
  const { container, rerender } = render(<TaskHomeLayout {...props} />);
  const input = screen.getByLabelText('Your task');
  rerender(<TaskHomeLayout {...props} {...overrides} />);
  expect(container.querySelector(STAGE)).toBeNull();
  expect(screen.getByLabelText('Your task')).toBe(input);
  expect(input).toHaveValue('Keep my draft');
});
