import { fireEvent, render, screen } from '@testing-library/react';
import { expect, it } from 'vitest';
import { usePreparationTimestampFocus } from './usePreparationTimestampFocus';

function Frame({ checking }: { readonly checking: boolean }) {
  const root = usePreparationTimestampFocus(!checking, checking);
  return (
    <>
      <button>Other action</button>
      <section ref={root}>
        {checking ? (
          <p>Checking</p>
        ) : (
          <time dateTime="2026-01-01T00:00:00Z" tabIndex={0}>
            Accepted
          </time>
        )}
      </section>
    </>
  );
}

it('restores the same timestamp after a read verification removes it', () => {
  const { rerender } = render(<Frame checking={false} />);
  screen.getByText('Accepted').focus();
  rerender(<Frame checking />);
  expect(document.activeElement).toBe(document.body);
  rerender(<Frame checking={false} />);
  expect(screen.getByText('Accepted')).toHaveFocus();
});

it('preserves new focus and does not reclaim it after a pointer interaction', () => {
  const { rerender } = render(<Frame checking={false} />);
  screen.getByText('Accepted').focus();
  rerender(<Frame checking />);
  const other = screen.getByRole('button', { name: 'Other action' });
  other.focus();
  rerender(<Frame checking={false} />);
  expect(other).toHaveFocus();
  screen.getByText('Accepted').focus();
  rerender(<Frame checking />);
  fireEvent.pointerDown(document.body);
  rerender(<Frame checking={false} />);
  expect(document.activeElement).toBe(document.body);
});
