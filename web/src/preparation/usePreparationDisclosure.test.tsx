import { fireEvent, render, screen } from '@testing-library/react';
import { useRef } from 'react';
import { expect, it } from 'vitest';
import { usePreparationDisclosure } from './usePreparationDisclosure';

function Preparation({ scope, stage }: { readonly scope: object; readonly stage: string }) {
  const root = useRef<HTMLElement>(null);
  const { open, setOpen, detailsRef } = usePreparationDisclosure(scope, root);
  return (
    <section ref={root}>
      <button>Other action</button>
      <details
        ref={detailsRef}
        key={stage}
        open={open}
        onToggle={(event) => setOpen(event.currentTarget.open)}
      >
        <summary>Setup details</summary>
        <p>{stage}</p>
      </details>
    </section>
  );
}

it('carries open details and summary focus across the same Agent handoff', () => {
  const scope = {};
  const view = render(<Preparation scope={scope} stage="Opening" />);
  const summary = screen.getByText('Setup details');
  const details = summary.closest('details')!;
  details.open = true;
  fireEvent(details, new Event('toggle'));
  summary.focus();

  view.rerender(<Preparation scope={scope} stage="Preparing" />);
  const current = screen.getByText('Setup details');
  expect(current).not.toBe(summary);
  expect(current).toHaveFocus();
  expect(current.closest('details')).toHaveAttribute('open');

  view.rerender(<Preparation scope={{}} stage="Another Agent" />);
  expect(screen.getByText('Setup details')).not.toHaveFocus();
  expect(screen.getByText('Setup details').closest('details')).not.toHaveAttribute('open');
});

it('keeps focus on the control selected before the handoff', () => {
  const scope = {};
  const view = render(<Preparation scope={scope} stage="Opening" />);
  screen.getByText('Setup details').focus();
  const other = screen.getByRole('button', { name: 'Other action' });
  other.focus();

  view.rerender(<Preparation scope={scope} stage="Preparing" />);
  expect(other).toHaveFocus();
});
