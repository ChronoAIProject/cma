import { useEffect, useId, useRef, type ReactNode } from 'react';
import { announce } from '@react-aria/live-announcer';

interface AsyncStatusProps {
  readonly kind: 'loading' | 'error' | 'empty' | 'refresh' | 'complete';
  readonly message: string;
  /** A new completed result may have the same message as the previous one. */
  readonly revision?: number;
  readonly className?: string;
  readonly as?: 'p' | 'span' | 'div';
  /** Text-only markup for a single announcement with several styled fragments. */
  readonly children?: ReactNode;
}

export function AsyncStatus(props: AsyncStatusProps) {
  // Each message gets its own reference so a deferred announcement cannot
  // accidentally read a later result.
  return (
    <StatusMessage key={JSON.stringify([props.kind, props.message, props.revision])} {...props} />
  );
}

function StatusMessage({
  kind,
  message,
  className,
  children,
  as: Element = 'p',
}: AsyncStatusProps) {
  const id = useId();
  const source = useRef<HTMLElement>(null);
  useEffect(() => {
    const timer = window.setTimeout(() => {
      const element = source.current;
      // A retained page can finish a request while its portal or panel is hidden.
      if (
        !element?.isConnected ||
        element.closest('[hidden], [inert], [aria-hidden="true"]') ||
        element.checkVisibility?.({ visibilityProperty: true }) === false
      ) {
        return;
      }
      announce({ 'aria-labelledby': id }, kind === 'error' ? 'assertive' : 'polite');
    }, 0);
    return () => window.clearTimeout(timer);
  }, [id, kind]);
  return (
    <Element
      id={id}
      className={className}
      ref={(element) => {
        source.current = element;
      }}
    >
      {children ?? message}
    </Element>
  );
}
