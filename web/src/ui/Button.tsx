import type { ComponentPropsWithRef, MouseEvent, ReactNode } from 'react';
import {
  Button as AriaButton,
  type ButtonProps as AriaButtonProps,
} from 'react-aria-components/Button';
import styles from './Button.module.css';

/**
 * The one button — the shared style contracts
 *
 * A capsule, not a rectangle. The variants are fill families rather than
 * loudness levels: `primary` is the one action a surface exists for, `ghost`
 * is everything else and is the default, `outline` is the answer that is not
 * the primary one beside it, `toolbar` is a control sitting on dark chrome,
 * `quiet` is a softly bordered surface control, and `danger` is a tinted
 * destructive action.
 *
 * Height lives on the control and every control is `box-sizing: border-box`,
 * because `outline` carries a 1px border and the others do not: under
 * content-box the two render 2px apart and sit a pixel out of line in the
 * same row. That is not a thing anyone catches in review, and it is exactly
 * what a shared component is for.
 */

/** The fill family, each backed by its own token set. */
export type ButtonVariant = 'primary' | 'ghost' | 'outline' | 'quiet' | 'toolbar' | 'danger';

/** The responsive size is for rebuilt surfaces. Existing rows retain their sizes. */
export type ButtonSize = 'md' | 'sm' | 'responsive';

interface ButtonProps extends Omit<ComponentPropsWithRef<'button'>, 'className'> {
  readonly children?: ReactNode;
  readonly variant?: ButtonVariant;
  readonly size?: ButtonSize;
  /** A leading 16px glyph. Sized by the button so callers cannot drift. */
  readonly icon?: ReactNode;
  /**
   * Extra classes for placement only. Never for colour, depth or size.
   * Sole exception: task-home landing controls (composer toolbar, send,
   * repository chip, templates, recovery actions) and repository dialog
   * controls, documented in Web_Style 2026-11-05.
   */
  readonly placement?: string;
  /**
   * Refuse the press for now, such as until an answer is here or a value is confirmed again. The
   * button keeps the keyboard focus, which `disabled` would take away, and a screen reader still
   * finds it. This is the only way to do that; `aria-disabled` alone does not refuse anything.
   */
  readonly held?: boolean;
}

/** A submit button would send its form, also when the user presses Enter in a field. */
const refusePress = (event: MouseEvent) => event.preventDefault();

export function Button({
  children,
  variant = 'ghost',
  size = 'md',
  icon,
  placement,
  type = 'button',
  held = false,
  ...rest
}: ButtonProps) {
  /*
   * No reason prop, deliberately. §12: why a control cannot be used is stated
   * once per row, beside the controls it explains, and never stacked into
   * each one — which made every disabled control taller than its neighbour.
   */
  const iconOnly = icon != null && children == null;

  return (
    <button
      type={type}
      className={buttonClassName(variant, size, iconOnly, placement)}
      {...rest}
      {...(held && { 'aria-disabled': true, onClick: refusePress })}
    >
      {icon == null ? null : (
        <span className={`button__icon ${styles['button__icon']}`} aria-hidden="true">
          {icon}
        </span>
      )}
      {children}
    </button>
  );
}

interface PressButtonProps extends Omit<AriaButtonProps, 'render' | 'className'> {
  readonly placement?: string;
  readonly variant?: ButtonVariant;
  readonly size?: ButtonSize;
  readonly title?: string;
  readonly busy?: boolean;
  /** As for `Button`. */
  readonly held?: boolean;
}

export function PressButton({
  placement,
  variant,
  size,
  title,
  busy,
  held = false,
  isDisabled,
  ...props
}: PressButtonProps) {
  return (
    <AriaButton
      {...props}
      isDisabled={held || isDisabled}
      className={placement}
      render={({ className, ...buttonProps }) => (
        <Button
          {...buttonProps}
          variant={variant}
          size={size}
          placement={className}
          title={title}
          // React Aria refuses the press. It has to see the click to end that press, or it takes
          // the next one for a part of it. The button itself only has to stay in reach.
          {...(held && { disabled: isDisabled, 'aria-disabled': true })}
          aria-busy={busy}
        />
      )}
    />
  );
}

/** Shares the Button treatment with a link or a library-owned control. */
export function buttonClassName(
  variant: ButtonVariant,
  size: ButtonSize,
  iconOnly = false,
  placement?: string,
) {
  const hooks = ['button', `button--${variant}`, `button--${size}`];
  if (iconOnly) hooks.push('button--icon-only');
  return [...hooks, ...hooks.map((hook) => styles[hook]), placement].filter(Boolean).join(' ');
}
