import type { ComponentProps } from 'react';
import { render, screen } from '@testing-library/react';
import { expect, it, vi } from 'vitest';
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

it('renders one static rest poster and no recent tasks on first visit', () => {
  const { container } = render(<TaskHomeLayout {...props} />);
  const stage = container.querySelector('.task-home__first-mascot');
  expect(stage).toHaveAttribute('aria-hidden', 'true');
  expect(stage?.querySelectorAll('.agent-mascot__poster')).toHaveLength(1);
  expect(stage?.querySelector('.agent-mascot__poster')).toHaveAttribute('width', '96');
  expect(stage?.querySelector('.agent-mascot__sprite')).toBeNull();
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
  expect(container.querySelector('.task-home__first-mascot')).toBeNull();
  expect(screen.getByLabelText('Your task')).toBe(input);
  expect(input).toHaveValue('Keep my draft');
});
