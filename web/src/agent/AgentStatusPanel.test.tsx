import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { AGENT_DETAIL } from '../test/agent';
import { sandboxFixture } from '../test/hierarchy';
import { AgentStatusPanel, agentPreparation } from './AgentStatusPanel';
import type { ComponentProps } from 'react';

const preparing = { ...AGENT_DETAIL, status: 'starting' as const, readyAt: undefined };

it.each([
  [false, false, 'preparing', 96],
  [true, false, 'idea', 48],
  [false, true, 'failed', 48],
  [true, true, 'failed', 48],
] as const)(
  'uses a still pixel poster with uncertain=%s and failed=%s',
  (stale, failed, action, size) => {
    const { container } = render(
      <Panel
        detail={{
          ...preparing,
          failure: failed ? { class: 'setup', detail: 'Failed' } : undefined,
        }}
        observation={{ sandbox: sandboxFixture(), stale }}
      />,
    );
    const poster = container.querySelector('.agent-mascot__poster');
    expect(poster).toHaveAttribute('src', expect.stringContaining(`/${action}/poster-`));
    expect(poster).toHaveAttribute('width', String(size));
    expect(container.querySelector('.agent-mascot__artwork')).toHaveAttribute(
      'aria-hidden',
      'true',
    );
    expect(container.querySelector('.agent-mascot__sprite')).toBeNull();
  },
);

it('shows preparing until a real ready snapshot arrives, with recorded details collapsed', () => {
  const props = {
    observation: { sandbox: sandboxFixture(), stale: false },
  };
  const { rerender } = render(<Panel {...props} detail={preparing} />);
  expect(screen.getByRole('heading', { name: 'Getting its cloud computer ready' })).toBeVisible();
  expect(screen.getByText('Setup details').closest('details')).not.toHaveAttribute('open');
  fireEvent.click(screen.getByText('Setup details'));
  expect(screen.getByRole('region', { name: 'Recorded setup progress' })).toHaveTextContent(
    'Preparing the agentIn progress',
  );
  rerender(<Panel {...props} detail={AGENT_DETAIL} />);
  expect(screen.queryByRole('region', { name: 'Agent preparation' })).not.toBeInTheDocument();
});

it('labels stale preparation honestly and uses only the actual environment observation time', () => {
  const observation = {
    sandbox: sandboxFixture(),
    stale: true,
    observedAt: '2026-01-02T03:04:05Z',
  };
  const { container, rerender } = render(<Panel detail={preparing} observation={observation} />);
  expect(screen.getByText('Last confirmed: Preparing')).toBeVisible();
  expect(screen.getByRole('heading', { name: 'We can’t confirm setup progress' })).toBeVisible();
  expect(container.querySelector('time')).toHaveAttribute('datetime', observation.observedAt);
  rerender(<Panel detail={preparing} observation={{ ...observation, observedAt: undefined }} />);
  expect(container.querySelector('time')).toBeNull();
  expect(screen.queryByText(/12 minutes|Ready to work/)).not.toBeInTheDocument();
});

it('ignores timestamps from another environment and invalid timestamps', () => {
  const props = {
    detail: preparing,
  };
  const { container, rerender } = render(
    <Panel
      {...props}
      observation={{
        sandbox: { ...sandboxFixture(), id: 'other' },
        stale: true,
        observedAt: '2026-01-02T03:04:05Z',
      }}
    />,
  );
  expect(container.querySelector('time')).toBeNull();
  rerender(
    <Panel
      {...props}
      observation={{ sandbox: sandboxFixture(), stale: false, observedAt: 'invalid' }}
    />,
  );
  expect(container.querySelector('time')).toBeNull();
});

it.each(['ready', 'working', 'waiting_approval', 'paused', 'stopped'] as const)(
  'does not render a setup panel for an initialized Agent in %s',
  (status) => {
    render(<Panel detail={{ ...AGENT_DETAIL, status }} observation={undefined} />);
    expect(screen.queryByRole('region')).not.toBeInTheDocument();
  },
);

it('preserves the real setup failure and remediation behind details', () => {
  render(
    <Panel
      detail={{
        ...preparing,
        failure: {
          class: 'preparation',
          detail: 'Setup failed',
          remediation: 'Review configuration',
        },
      }}
      observation={undefined}
    />,
  );
  expect(screen.getByRole('heading', { name: 'Agent needs attention' })).toBeVisible();
  fireEvent.click(screen.getByText('Setup details'));
  expect(screen.getByText('Review configuration')).toBeVisible();
});

it('keeps uncertainty when a failed observation has been cleared during a longer outage', () => {
  render(<Panel detail={preparing} observation={undefined} />);
  expect(screen.getByText('Last confirmed: Preparing')).toBeVisible();
  expect(
    screen.queryByRole('heading', { name: 'Getting its cloud computer ready' }),
  ).not.toBeInTheDocument();
});

function Panel(props: Omit<ComponentProps<typeof AgentStatusPanel>, 'preparation'>) {
  const preparation = agentPreparation(props.detail);
  return preparation && <AgentStatusPanel {...props} preparation={preparation} />;
}
