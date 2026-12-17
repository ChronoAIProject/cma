import { mergeProps, useFocusable, useHover, useObjectRef } from 'react-aria';
import {
  Tooltip as AriaTooltip,
  TooltipTrigger,
  TooltipTriggerStateContext,
} from 'react-aria-components/Tooltip';
import {
  cloneElement,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  type CSSProperties,
  type ComponentProps,
  type HTMLAttributes,
  type ReactElement,
  type RefAttributes,
  type ReactNode,
  type RefObject,
} from 'react';
import { usePresenceExiting } from './Presence';

type TooltipTriggerElement = ReactElement<HTMLAttributes<HTMLElement> & RefAttributes<HTMLElement>>;

interface TooltipProps {
  readonly trigger: TooltipTriggerElement;
  readonly children: ReactNode;
  readonly className: string;
  readonly placement?: 'top start' | 'top end' | 'end';
  readonly offset?: number;
  readonly anchorRef?: RefObject<HTMLElement | null>;
  readonly style?: CSSProperties;
  readonly hoverable?: boolean;
  readonly isDisabled?: boolean;
  readonly disabledTrigger?: boolean;
  readonly pressToToggle?: boolean;
  readonly dismissOnMenuFocus?: boolean;
}

export function Tooltip({
  trigger,
  children,
  className,
  placement = 'top start',
  offset = 8,
  anchorRef,
  style,
  hoverable = false,
  isDisabled = false,
  disabledTrigger,
  pressToToggle = false,
  dismissOnMenuFocus = false,
}: TooltipProps) {
  const ownerExiting = usePresenceExiting();
  return (
    <TooltipTrigger
      trigger="focus"
      delay={0}
      closeDelay={hoverable ? 150 : 0}
      isDisabled={isDisabled}
      shouldCloseOnPress={!pressToToggle}
    >
      <TooltipTriggerArea
        disabled={disabledTrigger}
        tooltipDisabled={isDisabled}
        pressToToggle={pressToToggle}
        dismissOnMenuFocus={dismissOnMenuFocus}
      >
        {trigger}
      </TooltipTriggerArea>
      {!ownerExiting && !isDisabled && (
        <TooltipContent
          className={className}
          placement={placement}
          offset={offset}
          triggerRef={anchorRef}
          style={style}
          hoverable={hoverable}
        >
          {children}
        </TooltipContent>
      )}
    </TooltipTrigger>
  );
}

function TooltipTriggerArea({
  children,
  disabled,
  tooltipDisabled,
  pressToToggle,
  dismissOnMenuFocus,
}: {
  readonly children: TooltipTriggerElement;
  readonly disabled?: boolean;
  readonly tooltipDisabled: boolean;
  readonly pressToToggle: boolean;
  readonly dismissOnMenuFocus: boolean;
}) {
  const state = useContext(TooltipTriggerStateContext);
  const ownerExiting = usePresenceExiting();
  const triggerRef = useObjectRef(children.props.ref);
  const { focusableProps } = useFocusable({ isDisabled: disabled }, triggerRef);
  // React Aria's trigger suppresses hover until pointer modality is established.
  // The explicit hover hook also handles the first pointer entry after keyboard input.
  const { hoverProps } = useHover({
    isDisabled: ownerExiting || tooltipDisabled,
    onHoverStart: () => {
      const focused = triggerRef.current?.ownerDocument.activeElement;
      if (!ownerExiting && !(dismissOnMenuFocus && focused?.closest('[role="menu"]')))
        state?.open(true);
    },
    onHoverEnd: () => state?.close(),
  });
  useLayoutEffect(() => {
    if ((ownerExiting || tooltipDisabled) && state?.isOpen) state.close(true);
  }, [ownerExiting, state, tooltipDisabled]);
  useEffect(() => {
    const owner = triggerRef.current?.ownerDocument;
    if (!dismissOnMenuFocus || !state?.isOpen || !owner) return;
    const dismiss = (event: FocusEvent) => {
      if (event.target instanceof Element && event.target.closest('[role="menu"]'))
        state.close(true);
    };
    owner.addEventListener('focusin', dismiss);
    return () => owner.removeEventListener('focusin', dismiss);
  }, [dismissOnMenuFocus, state, triggerRef]);
  const bindTrigger = useCallback(
    (element: HTMLElement | null) => {
      triggerRef.current = element;
    },
    [triggerRef],
  );
  useEffect(() => {
    if (ownerExiting || tooltipDisabled || !pressToToggle || !state?.isOpen) return;
    const dismissOutside = (event: PointerEvent) => {
      if (event.target instanceof Node && !triggerRef.current?.contains(event.target))
        state.close(true);
    };
    document.addEventListener('pointerdown', dismissOutside);
    return () => document.removeEventListener('pointerdown', dismissOutside);
  }, [ownerExiting, pressToToggle, state, tooltipDisabled, triggerRef]);
  const trigger = cloneElement(children, {
    ...mergeProps(focusableProps, disabled ? {} : hoverProps, children.props),
    ref: bindTrigger,
    ...(pressToToggle &&
      !tooltipDisabled && {
        'aria-expanded': !ownerExiting && state?.isOpen,
        onClick: (event) => {
          if (ownerExiting) return;
          children.props.onClick?.(event);
          if (state?.isOpen) state.close(true);
          else state?.open(true);
        },
      }),
  });

  if (disabled === undefined) return trigger;

  return (
    <span style={{ display: 'contents' }} {...(disabled ? hoverProps : undefined)}>
      {trigger}
    </span>
  );
}

function TooltipContent({
  hoverable,
  ...props
}: Omit<ComponentProps<typeof AriaTooltip>, 'render'> & { readonly hoverable: boolean }) {
  const state = useContext(TooltipTriggerStateContext);
  return (
    <AriaTooltip
      {...props}
      style={{ zIndex: undefined, ...props.style }}
      onPointerEnter={
        hoverable
          ? (event) => {
              if (event.pointerType !== 'touch') state?.open(true);
            }
          : undefined
      }
      onPointerLeave={hoverable ? () => state?.close() : undefined}
    />
  );
}
