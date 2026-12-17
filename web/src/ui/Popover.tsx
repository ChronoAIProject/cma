import { useEffect, useId, useRef } from 'react';
import type { ReactNode } from 'react';
import { useHover } from 'react-aria/useHover';
import { Popover as AriaPopover } from 'react-aria-components/Popover';
import type { MenuAlign, MenuSide } from './menuPlacement';
import { usePresenceExiting } from './Presence';
import { focusable } from './plate';
import './Popover.css';
import './OverlayMotion.css';

interface PopoverTriggerProps {
  readonly 'aria-haspopup': 'dialog';
  readonly 'aria-expanded': boolean;
  readonly 'aria-controls': string | undefined;
}

export function Popover({
  open,
  anchor,
  label,
  onClose,
  children,
  side = 'top',
  align = 'end',
  placement,
  cardClassName,
  cardHover,
  autoFocus = true,
}: {
  readonly open: boolean;
  /** Render the trigger in place with its dialog relationship. */
  readonly anchor: (props: PopoverTriggerProps) => ReactNode;
  /** The card's accessible name. */
  readonly label: string;
  readonly onClose: () => void;
  readonly children: ReactNode;
  readonly side?: MenuSide;
  readonly align?: MenuAlign;
  /** Extra class on the in-place root, for placing the trigger in its row. */
  readonly placement?: string;
  /** Extra class on the card, for its owner's contents. */
  readonly cardClassName?: string;
  readonly cardHover?: { readonly onHoverStart: () => void; readonly onHoverEnd: () => void };
  /** Hover previews leave keyboard focus where it is. */
  readonly autoFocus?: boolean;
}) {
  const dialogId = useId();
  const root = useRef<HTMLSpanElement>(null);
  const card = useRef<HTMLDivElement>(null);
  const hadCardFocus = useRef(false);
  const pressedInside = useRef<Event | undefined>(undefined);
  const parentExiting = usePresenceExiting();
  const active = open && !parentExiting;
  const { hoverProps } = useHover({ ...cardHover, isDisabled: !active || !cardHover });

  useEffect(() => {
    if (!active || !autoFocus || card.current === null) return;
    const first =
      card.current.querySelector<HTMLElement>('[data-autofocus]') ?? focusable(card.current)[0];
    first?.focus({ preventScroll: true });
  }, [active, autoFocus]);

  const wasOpen = useRef(false);
  useEffect(() => {
    const closing = wasOpen.current && !active;
    wasOpen.current = active;
    if (!closing) return;
    const ownedFocus = hadCardFocus.current;
    hadCardFocus.current = false;
    if (!ownedFocus || parentExiting) return;
    const focused = document.activeElement;
    if (focused === document.body || card.current?.contains(focused)) {
      root.current?.querySelector('button')?.focus({ preventScroll: true });
    }
  }, [active, parentExiting]);

  useEffect(() => {
    if (!active) return;
    // Nonmodal overlays leave the underlying controls interactive. React events
    // from a nested portal reach the card before this document listener.
    const onPointerDown = (event: PointerEvent) => {
      if (pressedInside.current === event) return;
      if (event.target instanceof Node && root.current?.contains(event.target)) return;
      onClose();
    };
    document.addEventListener('pointerdown', onPointerDown);
    return () => document.removeEventListener('pointerdown', onPointerDown);
  }, [active, onClose]);

  return (
    <span
      ref={root}
      className={placement ? `popover-root ${placement}` : 'popover-root'}
      onKeyDown={(event) => {
        // Hover previews can still have focus on the trigger.
        if (
          active &&
          event.key === 'Escape' &&
          !event.defaultPrevented &&
          event.target instanceof Node &&
          root.current?.contains(event.target)
        ) {
          event.preventDefault();
          event.stopPropagation();
          onClose();
        }
      }}
    >
      {anchor({
        'aria-haspopup': 'dialog',
        'aria-expanded': active,
        'aria-controls': active ? dialogId : undefined,
      })}
      <AriaPopover
        ref={(element) => {
          element?.toggleAttribute('inert', !active);
          if (active) element?.removeAttribute('aria-hidden');
          else element?.setAttribute('aria-hidden', 'true');
        }}
        triggerRef={root}
        isOpen={active}
        onOpenChange={(next) => {
          if (!next && active) onClose();
        }}
        isNonModal
        shouldCloseOnInteractOutside={(element) => !root.current?.contains(element)}
        placement={side === 'right' ? 'right top' : `${side} ${align}`}
        offset={4}
        containerPadding={12}
        className="popover-positioner"
        style={{ zIndex: 1100 }}
        onPointerDown={(event) => {
          pressedInside.current = event.nativeEvent;
        }}
        onClick={(event) => event.stopPropagation()}
      >
        <div
          {...hoverProps}
          ref={card}
          id={dialogId}
          role="dialog"
          aria-label={label}
          className={cardClassName ? `popover ${cardClassName}` : 'popover'}
          onFocus={() => {
            hadCardFocus.current = true;
          }}
          onBlur={(event) => {
            if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) {
              hadCardFocus.current = false;
            }
          }}
        >
          {children}
        </div>
      </AriaPopover>
    </span>
  );
}
