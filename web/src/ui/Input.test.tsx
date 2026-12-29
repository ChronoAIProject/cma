import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { Input } from './Input';

/**
 * The text field — the shared style contracts
 *
 * Where the edge lives, on the wrapper and not on the input, is measured in the
 * browser by e2e/component-styles.check.ts.
 */

describe('the text field', () => {
  it('passes everything through to the real input', async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(<Input aria-label="Name" placeholder="unnamed" onChange={onChange} />);

    const field = screen.getByRole('textbox', { name: 'Name' });
    expect(field).toHaveAttribute('placeholder', 'unnamed');

    await user.type(field, 'ok');
    expect(onChange).toHaveBeenCalled();
  });

  it('draws a glyph inside the field, out of the accessible name', () => {
    // The icon is decoration beside a label that already says what the field
    // is for; announcing it says the same thing twice.
    const { container } = render(<Input aria-label="Search" icon={<svg />} />);
    expect(container.querySelector('svg')?.parentElement).toHaveAttribute('aria-hidden', 'true');
    expect(screen.getByRole('textbox', { name: 'Search' })).toBeInTheDocument();
  });
});
