import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { parse } from 'postcss';
import { describe, expect, it, vi } from 'vitest';
import { Button } from './Button';
import { Picker } from './Picker';

/**
 * Controls — the shared style contracts
 *
 * The two shared control heights and no others, `box-sizing: border-box`
 * everywhere, the lift state contract, and one dropdown pattern. jsdom does
 * not lay out, so the height rule is checked where it is actually decided:
 * in the stylesheets, which is also where a sixth height would be introduced.
 */

const SRC = resolve(process.cwd(), 'src');

describe('the control heights', () => {
  it('keeps the legacy button sizes and adds a shared responsive size', () => {
    const css = readFileSync(join(SRC, 'ui', 'Button.module.css'), 'utf8');
    const heights = [...css.matchAll(/^\s*height:\s*(.+);/gm)].map((match) => match[1]);
    expect(new Set(heights)).toEqual(new Set(['40px', '32px', '16px', '36px', '44px']));
    expect(css).toMatch(/\.button\s*\{[^}]*border-radius: 10px/);
    expect(css).toMatch(/\.button--sm\s*\{[^}]*border-radius: 6px/);
    expect(css).toMatch(/\.button--md\.button--icon-only\s*\{[^}]*width: 40px/);
    expect(css).toMatch(/\.button--sm\.button--icon-only\s*\{[^}]*width: 32px/);
  });

});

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

  it('takes the disabled treatment, and the reason lives beside it', () => {
    // §12: disabled, never removed — and the reason is a sibling
    // .control-reason drawn once per row, never stacked into the key, which
    // made every disabled control taller than its enabled neighbour.
    render(
      <div>
        <Button disabled>Pause resource</Button>
        <span className="control-reason">This resource is not running</span>
      </div>,
    );
    const button = screen.getByRole('button', { name: 'Pause resource' });
    expect(button).toBeDisabled();
    expect(button.textContent).not.toContain('This resource is not running');

    // Dimmed rather than recoloured, so a primary button that cannot be
    // pressed is still recognisably the one somebody is looking for.
    const buttonCss = readFileSync(join(SRC, 'ui', 'Button.module.css'), 'utf8');
    expect(buttonCss).toMatch(
      /\.button\[aria-disabled='true'\],\s*\.button:disabled\s*\{[^}]*opacity: 0\.4/,
    );
    expect(buttonCss).toMatch(/\.button:disabled\s*\{[^}]*cursor: not-allowed/);

    // The reason class is part of the shared vocabulary, and stays there.
    const components = readFileSync(join(SRC, 'styles', 'components.css'), 'utf8');
    expect(components).toMatch(/\.control-reason\s*\{/);
  });

  it('draws a leading glyph in a fixed box, out of the accessible name', () => {
    // The slot is 16px whatever the glyph draws itself at, so a row of
    // buttons keeps its labels on one baseline. It is aria-hidden because the
    // label already says what the button does; announcing both says it twice.
    const { container } = render(<Button icon={<svg data-testid="glyph" />}>Stop</Button>);
    const slot = container.querySelector('.button__icon');
    expect(slot).not.toBeNull();
    expect(slot).toHaveAttribute('aria-hidden', 'true');
    expect(screen.getByRole('button').textContent).toBe('Stop');
  });

});

describe('the shared component vocabulary', () => {
  it('keeps the four cross-sheet transition owners in one shared rule', () => {
    const css = readFileSync(join(SRC, 'styles', 'components.css'), 'utf8');
    expect(css).toMatch(/\.button,\s*\.pill,\s*\.row-item,\s*\.input\s*\{\s*transition:/);
    expect(css).toMatch(
      /prefers-reduced-motion: reduce[\s\S]*\.button,\s*\.pill,\s*\.row-item,\s*\.input\s*\{\s*transition: none/,
    );
  });

  it('settles a pressed button to 96% and keeps it still under reduced motion', () => {
    const css = readFileSync(join(SRC, 'ui', 'Button.module.css'), 'utf8');
    expect(css).toMatch(
      /\.button:active:not\(:disabled, \[aria-disabled='true'\]\) \{\s*scale: 0\.96;/,
    );
    expect(css).toMatch(
      /prefers-reduced-motion: reduce[\s\S]*\.button:active:not\(:disabled, \[aria-disabled='true'\]\) \{\s*scale: none;/,
    );
    const shared = readFileSync(join(SRC, 'styles', 'components.css'), 'utf8');
    expect(shared).toMatch(/scale var\(--ds-transition-duration-fast\)/);
  });

  it('pins the field, failure, progress, and skeleton idioms to their aliases', () => {
    const css = readFileSync(join(SRC, 'styles', 'components.css'), 'utf8');
    expect(css).toMatch(
      /\.field__label\s*\{[^}]*color: var\(--dsw-alias-label-caption\)[^}]*font: var\(--dsw-font-xxs-strong-12\)/,
    );
    expect(css).not.toMatch(/\.field__label\s*\{[^}]*text-transform: uppercase/);
    expect(css).toMatch(
      /\.notice--fail\s*\{[^}]*background: var\(--dsw-alias-interactive-bg-hover-danger\)[^}]*border-left: 2px solid var\(--dsw-alias-state-error-primary\)/,
    );
    expect(css).toMatch(
      /\.progress__fill\s*\{[^}]*background: var\(--dsw-alias-state-business-primary\)[^}]*box-shadow: var\(--dsw-glow-accent\)/,
    );
    expect(css).toMatch(/\.skeleton\s*\{[^}]*background: var\(--dsw-alias-bg-skeleton\)/);
    expect(css).toMatch(
      /\.skeleton::after\s*\{[^}]*animation: skeleton-shimmer 1\.6s var\(--ds-ease-in-out\) infinite/,
    );
    expect(css).toMatch(
      /prefers-reduced-motion: reduce[\s\S]*\.skeleton::after\s*\{[^}]*display: none[^}]*animation: none/,
    );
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

  it('uses the shared focus ring for the risk acknowledgement', () => {
    const css = readFileSync(join(SRC, 'ui', 'RiskConfirmation.css'), 'utf8');
    expect(css).toMatch(
      /\.risk__acknowledgement input:focus-visible\s*\{[^}]*box-shadow: var\(--focus-ring\)/,
    );
  });

  it('renders selection as a tick and styles Picker options independently of Menu', async () => {
    const user = userEvent.setup();
    renderPicker();
    await user.click(screen.getByRole('button', { name: 'Agent' }));
    const selected = screen.getByRole('option', { name: 'First option' });
    const other = screen.getByRole('option', { name: 'Second option' });
    const disabled = screen.getByRole('option', { name: /Unavailable option/ });
    expect(selected).toHaveClass('picker__option');
    expect(selected).toHaveAttribute('aria-selected', 'true');
    expect(selected.querySelector('.picker__check')).toBeInTheDocument();
    expect(other.querySelector('.picker__check')).toBeNull();
    expect(disabled).toHaveClass('picker__option');
    expect(disabled).toHaveAttribute('aria-disabled', 'true');

    const css = parse(readFileSync(join(SRC, 'ui', 'Picker.css'), 'utf8'));
    const declarations = (selector: string) => {
      const properties: Record<string, string> = {};
      css.walkRules((rule) => {
        if (rule.selectors.includes(selector))
          rule.walkDecls((declaration) => {
            properties[declaration.prop] = declaration.value;
          });
      });
      return properties;
    };
    expect(declarations('.picker__option')).toMatchObject({
      'min-height': '40px',
      'border-radius': '7px',
      'box-sizing': 'border-box',
    });
    expect(declarations('.picker__option')).not.toHaveProperty('background');
    expect(declarations(".picker__option[data-hovered]:not([aria-disabled='true'])")).toMatchObject(
      {
        background: 'var(--dsw-alias-interactive-bg-hover)',
      },
    );
    expect(declarations(".picker__option[aria-disabled='true']")).toMatchObject({
      cursor: 'not-allowed',
    });
    expect(declarations('.picker__option[data-focus-visible]')).toMatchObject({
      'box-shadow': 'var(--focus-ring)',
    });
    expect(declarations('.picker__check')).toMatchObject({ flex: 'none' });
    css.walkRules((rule) => {
      if (/\.picker__option[^,]*\[(?:data-selected|aria-selected)/.test(rule.selector))
        expect(
          rule.nodes.some((node) => node.type === 'decl' && node.prop.startsWith('background')),
        ).toBe(false);
    });
  });
});
