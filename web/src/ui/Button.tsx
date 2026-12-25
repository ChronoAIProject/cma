import type { ComponentPropsWithRef, ReactNode } from 'react';
import {
  Button as AriaButton,
  type ButtonProps as AriaButtonProps,
} from 'react-aria-components/Button';

/** Unconverted page sheets still select this class. It goes with the last of them. */
const hookClass = 'button';

/*
 * Unavailable is dimmed rather than recoloured, so a primary button that cannot be pressed is
 * still recognisably the primary button. A pending label that shows keeps its full contrast.
 */
const baseClass =
  'group/button inline-flex cursor-pointer items-center justify-center gap-1 transition-control disabled:cursor-not-allowed disabled:opacity-disabled data-visible-pending:opacity-100';

/** The fill family, each backed by its own token set. */
const variantClasses = {
  primary:
    'bg-primary text-on-primary hover:bg-primary-hover hover:not-focus-visible:shadow-accent-hover active:bg-primary-active',
  ghost: 'text-label-primary hover:bg-hover active:bg-active',
  /** The answer that is not the primary one beside it. */
  outline: 'border border-l3 text-label-primary hover:border-l4 hover:bg-hover',
  /** Stays readable while it is focusable and waiting for access. */
  quiet:
    'border border-l2 bg-layer-1 text-label-primary hover:border-l3 active:border-l4 aria-disabled:opacity-100',
  /** A control sitting on dark chrome, with a light label in either theme. */
  toolbar: 'bg-toolbar text-on-toolbar hover:bg-toolbar-hover',
  /** Destructive, but still only one press: confirmation remains a separate act. */
  danger:
    'border border-error-subtle bg-error-subtle text-error hover:border-error hover:bg-wash-error',
} as const;

/** A press settles the button; reduced motion keeps it still. */
const pressClass = 'active:scale-press motion-reduce:active:scale-none';

/** Forced colors do not paint a shadow, so the second utility draws an outline there. */
const ringClass = 'focus-visible:shadow-focus focus-visible:outline-hidden';

/** An icon-only button is square at every size, unless its caller gives it another width. */
const sizeClasses = {
  md: {
    shape: `h-10 rounded-10 text-14 ${pressClass} ${ringClass}`,
    label: 'px-3.5',
    icon: 'base:w-10',
  },
  sm: {
    shape: `h-8 rounded-6 text-12 ${pressClass} ${ringClass}`,
    label: 'px-2.5',
    icon: 'base:w-8',
  },
  /** For rebuilt surfaces. Existing rows retain their sizes. */
  responsive: {
    shape:
      'min-h-9 rounded-10 text-14 focus-visible:shadow-none focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-brand max-sidebar:min-h-11',
    label: 'px-3.5',
    icon: 'h-9 max-sidebar:h-11 base:w-9 max-sidebar:base:w-11',
  },
} as const;

/*
 * One box size rather than whatever the glyph draws itself at, so a row of buttons has its labels
 * on one baseline no matter which glyphs they carry.
 */
const iconClass = 'inline-flex size-4 flex-none items-center justify-center';
const busyIconClass =
  'group-aria-busy/button:*:animate-spin motion-reduce:group-aria-busy/button:*:animate-none';

export type ButtonVariant = keyof typeof variantClasses;
export type ButtonSize = keyof typeof sizeClasses;

interface ButtonProps extends Omit<ComponentPropsWithRef<'button'>, 'className'> {
  readonly children?: ReactNode;
  readonly variant?: ButtonVariant;
  readonly size?: ButtonSize;
  /** A leading 16px glyph. Sized by the button so callers cannot drift. */
  readonly icon?: ReactNode;
  /**
   * Layout utilities only, never colour, depth or size. Lint checks converted callers.
   * Unconverted ones pass a class of their own sheet, which may still adjust more.
   */
  readonly placement?: string;
}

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
export function Button({
  children,
  variant = 'ghost',
  size = 'md',
  icon,
  placement,
  type = 'button',
  ...rest
}: ButtonProps) {
  /*
   * No reason prop, deliberately. §12: why a control cannot be used is stated
   * once per row, beside the controls it explains, and never stacked into
   * each one — which made every disabled control taller than its neighbour.
   */
  const iconOnly = icon != null && children == null;

  return (
    <button {...rest} type={type} className={buttonClassName(variant, size, iconOnly, placement)}>
      {icon == null ? null : (
        <span
          className={variant === 'quiet' ? `${iconClass} ${busyIconClass}` : iconClass}
          aria-hidden="true"
        >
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
}

export function PressButton({ placement, variant, size, title, busy, ...props }: PressButtonProps) {
  return (
    <AriaButton
      {...props}
      className={placement}
      render={({ className, ...buttonProps }) => (
        <Button
          {...buttonProps}
          variant={variant}
          size={size}
          placement={className}
          title={title}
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
  const sizeClass = sizeClasses[size];
  return [
    hookClass,
    baseClass,
    variantClasses[variant],
    sizeClass.shape,
    iconOnly ? sizeClass.icon : sizeClass.label,
    placement,
  ]
    .filter(Boolean)
    .join(' ');
}
