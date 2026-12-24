import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { Button } from './Button';
import { Picker } from './Picker';

/**
 * Controls — the shared style contracts
 *
 * What these controls do. What they look like — the shared heights, the lift
 * and pressed states, the dropdown rows — needs layout, which jsdom does not
 * do, so e2e/component-styles.check.ts measures it in the browser.
 */

describe('the button', () => {
  it('activates a danger action from the keyboard and leaves it inert when disabled', async () => {
    const user = userEvent.setup();
    const onClick = vi.fn();
    const { rerender } = render(
      <Button variant="danger" onClick={onClick}>
        Remove
      </Button>,
    );

    const button = screen.getByRole('button', { name: 'Remove' });
    button.focus();
    await user.keyboard('{Enter}');
    expect(onClick).toHaveBeenCalledOnce();

    rerender(
      <Button variant="danger" disabled onClick={onClick}>
        Remove
      </Button>,
    );
    await user.click(screen.getByRole('button', { name: 'Remove' }));
    expect(onClick).toHaveBeenCalledOnce();
  });

  it('draws a leading glyph out of the accessible name', () => {
    // It is aria-hidden because the label already says what the button does;
    // announcing both says it twice.
    render(<Button icon={<svg data-testid="glyph" />}>Stop</Button>);
    expect(screen.getByTestId('glyph').parentElement).toHaveAttribute('aria-hidden', 'true');
    expect(screen.getByRole('button').textContent).toBe('Stop');
  });
});

describe('the shared component vocabulary', () => {
  it('pins the field label to its aliases', () => {
    const css = readFileSync(resolve(process.cwd(), 'src/styles/components.css'), 'utf8');
    expect(css).toMatch(
      /\.field__label\s*\{[^}]*color: var\(--dsw-alias-label-caption\)[^}]*font: var\(--dsw-font-xxs-strong-12\)/,
    );
    expect(css).not.toMatch(/\.field__label\s*\{[^}]*text-transform: uppercase/);
  });
});

describe('the value picker', () => {
  const OPTIONS = [
    { value: 'a', label: 'First option' },
    { value: 'b', label: 'Second option' },
    { value: 'c', label: 'Unavailable option', unavailable: 'not available' },
  ] as const;

  function renderPicker(onChange = vi.fn()) {
    render(<Picker label="Agent" value="a" options={OPTIONS} onChange={onChange} />);
    return onChange;
  }

  it('does not choose anything when it opens', async () => {
    // §7: choosing a value and choosing an action look alike and behave
    // differently. Opening one is not picking the row under the pointer.
    const user = userEvent.setup();
    const onChange = renderPicker();
    await user.click(screen.getByRole('button', { name: 'Agent' }));
    expect(screen.getByRole('listbox', { name: 'Agent' })).toBeInTheDocument();
    expect(onChange).not.toHaveBeenCalled();
  });

  it('is operable from the keyboard alone', async () => {
    // §10: every view is fully keyboard operable. A native <select> gave this
    // away for free and this pattern cannot, so it is implemented — and the
    // menu it replaced had no keyboard route at all.
    const user = userEvent.setup();
    const onChange = renderPicker();

    await user.click(screen.getByRole('button', { name: 'Agent' }));
    // Focus lands on the selected row, so arrows move from where you are.
    expect(screen.getByRole('option', { name: 'First option' })).toHaveFocus();

    await user.keyboard('{ArrowDown}{Enter}');
    expect(onChange).toHaveBeenCalledWith('b');
  });

  it('focuses a matching option by typeahead before selection', async () => {
    const user = userEvent.setup();
    const onChange = renderPicker();
    await user.tab();
    const trigger = screen.getByRole('button', { name: 'Agent' });
    expect(trigger).toHaveFocus();

    await user.keyboard('{Enter}');
    await waitFor(() => expect(screen.getByRole('option', { name: 'First option' })).toHaveFocus());
    await user.keyboard('s');
    expect(screen.getByRole('option', { name: 'Second option' })).toHaveFocus();
    expect(onChange).not.toHaveBeenCalled();
    await user.keyboard('{Enter}');
    expect(onChange).toHaveBeenCalledExactlyOnceWith('b');
    await waitFor(() => expect(trigger).toHaveFocus());
  });

  it('focuses search, keeps it separate from selection and clears it after dismissal', async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<Picker label="Agent" value="a" options={OPTIONS} onChange={onChange} searchable />);
    const trigger = screen.getByRole('button', { name: 'Agent' });

    await user.click(trigger);
    const search = screen.getByRole('textbox', { name: 'Search agent' });
    expect(search).toHaveFocus();
    await user.keyboard('absent');
    expect(screen.getByRole('status')).toHaveTextContent('No matching choices.');
    expect(screen.queryByRole('option')).not.toBeInTheDocument();
    await user.keyboard('{Escape}');
    await waitFor(() => expect(trigger).toHaveFocus());
    expect(onChange).not.toHaveBeenCalled();

    await user.click(trigger);
    const reopened = screen.getByRole('textbox', { name: 'Search agent' });
    expect(reopened).toHaveValue('');
    await user.keyboard('second{ArrowDown}');
    const option = screen.getByRole('option', { name: 'Second option' });
    expect(reopened).toHaveAttribute('aria-activedescendant', option.id);
    expect(option).toHaveAttribute('data-focus-visible');
    await user.keyboard('{Enter}');
    expect(onChange).toHaveBeenCalledExactlyOnceWith('b');
  });

  it('wraps rather than stopping at the ends', async () => {
    // A list that stops dead at the last row makes the first one four presses
    // away in a menu of five.
    const user = userEvent.setup();
    renderPicker();
    await user.click(screen.getByRole('button', { name: 'Agent' }));

    await user.keyboard('{ArrowUp}');
    expect(screen.getByRole('option', { name: /Unavailable option/ })).toHaveFocus();
  });

  it('closes on Escape without choosing', async () => {
    const user = userEvent.setup();
    const onChange = renderPicker();
    await user.click(screen.getByRole('button', { name: 'Agent' }));

    await user.keyboard('{Escape}');

    expect(screen.queryByRole('listbox')).toBeNull();
    expect(onChange).not.toHaveBeenCalled();
  });

  it('disables an unavailable option rather than removing it, and says why', async () => {
    // §12: removing it answers "why is it not there" with nothing, and a person
    // who came looking for it concludes the product cannot do it.
    const user = userEvent.setup();
    renderPicker();
    await user.click(screen.getByRole('button', { name: 'Agent' }));

    const unavailable = screen.getByRole('option', { name: /Unavailable option/ });
    expect(unavailable).toHaveAttribute('aria-disabled', 'true');
    expect(unavailable.textContent).toContain('not available');

    // Still reachable, so the reason can actually be read. Choosing it does
    // nothing — the row is listed, not offered.
    unavailable.focus();
    expect(unavailable).toHaveFocus();
    await user.click(unavailable);
    expect(screen.getByRole('listbox')).toBeInTheDocument();
  });

  it('marks only the selected option with a tick', async () => {
    const user = userEvent.setup();
    renderPicker();
    await user.click(screen.getByRole('button', { name: 'Agent' }));
    const ticked = screen
      .getAllByRole('option')
      .filter((option) => option.querySelector('svg') !== null);
    expect(ticked).toEqual([screen.getByRole('option', { name: 'First option' })]);
    expect(ticked[0]).toHaveAttribute('aria-selected', 'true');
  });
});
