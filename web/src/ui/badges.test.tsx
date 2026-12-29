import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { Pill } from './Pill';
import { StateDot } from './StateDot';

/**
 * The badge and the state dot — the shared style contracts
 *
 * These replaced one component that was both at once, and the split is the
 * point: a label with no state behind it now has no dot to mis-colour, and a
 * state has a dot without being forced into a pill.
 */

describe('the pill', () => {
  it('is a span until it is given something to do', () => {
    // A span that reacts to clicks is unreachable by keyboard and silent to a
    // screen reader; a button that never does anything announces every static
    // label as pressable. Which element it is has to follow the behaviour.
    const { container } = render(<Pill>required</Pill>);
    expect(container.firstElementChild?.tagName).toBe('SPAN');
    expect(screen.queryByRole('button')).toBeNull();
  });

  it('is a button the moment it is', async () => {
    const user = userEvent.setup();
    const onClick = vi.fn();
    render(<Pill onClick={onClick}>Live</Pill>);

    const pill = screen.getByRole('button', { name: 'Live' });
    await user.click(pill);
    expect(onClick).toHaveBeenCalledOnce();
  });

  it('says whether an interactive pill is the selected one', () => {
    // `active` is drawn, and a drawing is not an announcement. Without the
    // state on the element, a selected filter is selected only for people who
    // can see the fill.
    render(
      <Pill active onClick={vi.fn()}>
        Live
      </Pill>,
    );
    expect(screen.getByRole('button', { name: 'Live' })).toHaveAttribute('aria-pressed', 'true');
  });
});

describe('the state dot', () => {
  // The colours, the ring and its reduced-motion stillness are measured in the
  // browser by e2e/component-styles.check.ts.
  it.each(['done', 'neutral', 'warning', 'ongoing', 'error'] as const)(
    'draws %s as one dot, silently',
    (state) => {
      const { container } = render(<StateDot state={state} />);
      expect(container.childElementCount).toBe(1);
      const dot = container.firstElementChild;
      expect(dot).toHaveAttribute('data-state', state);
      // Hidden from the accessibility tree on purpose: every caller pairs it
      // with the word, and announcing both says the state twice.
      expect(dot).toHaveAttribute('aria-hidden', 'true');
    },
  );
});
