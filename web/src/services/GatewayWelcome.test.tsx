import { render, screen, within } from '@testing-library/react';
import { expect, it } from 'vitest';
import { GatewayWelcome } from './GatewayWelcome';

it.each(['channel', 'consumer'] as const)(
  'describes the %s welcome journey as a figure',
  (kind) => {
    render(<GatewayWelcome kind={kind} onCreate={() => {}} />);
    const figure = screen.getByRole('figure', { name: 'Illustrative event journey' });
    for (const title of [
      'Your application',
      'Your conversations',
      'Event channel',
      'Chrono Agent',
    ]) {
      expect(within(figure).getByText(title, { exact: true })).toBeVisible();
    }
    expect(figure).toHaveAccessibleDescription(
      'Custom events and conversations flow through an event channel to a Chrono Agent.',
    );
    expect(figure.querySelector('button, a[href], [tabindex], [role="application"]')).toBeNull();
    expect(screen.getByRole('button', { name: `New ${kind}` })).toBeEnabled();
  },
);
