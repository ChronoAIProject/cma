import { useEffect, useRef, type ComponentPropsWithoutRef } from 'react';
import { announce } from '@react-aria/live-announcer';

interface AsyncStatusProps {
  readonly kind: 'loading' | 'error' | 'empty' | 'refresh' | 'complete';
  readonly message: string;
  /** What a screen reader hears instead, if the message needs its surroundings to be understood. */
  readonly announcement?: string;
  /** A new completed result may have the same message as the previous one. */
  readonly revision?: number;
  readonly className?: string;
  readonly as?: 'p' | 'span';
}

type StatusRegionProps = Omit<ComponentPropsWithoutRef<'div'>, 'role'> & {
  readonly as?: 'div' | 'p' | 'span' | 'section';
  readonly live: 'polite' | 'assertive';
};

export function AsyncStatus(props: AsyncStatusProps | StatusRegionProps) {
  if ('live' in props) {
    const { as: Element = 'div', live, ...region } = props;
    // A persistent region lets assistive technology observe updates to rich or named content.
    return (
      <Element
        {...region}
        role={live === 'assertive' ? 'alert' : 'status'}
        aria-live={live === 'polite' ? live : undefined}
      />
    );
  }
  // A new settled revision can repeat the same text.
  return (
    <StatusMessage key={JSON.stringify([props.kind, props.message, props.revision])} {...props} />
  );
}

function StatusMessage({
  kind,
  message,
  announcement = message,
  className,
  as: Element = 'p',
}: AsyncStatusProps) {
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
      // The announcement can outlive the visible status during a transition.
      announce(announcement, kind === 'error' ? 'assertive' : 'polite');
    }, 0);
    return () => window.clearTimeout(timer);
  }, [kind, announcement]);
  return (
    <Element
      className={className}
      ref={(element) => {
        source.current = element;
      }}
    >
      {message}
    </Element>
  );
}
