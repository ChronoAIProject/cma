import { useLayoutEffect, useRef, useState } from 'react';
import type { TriggerQuickMessage } from '@cma/client';
import { Button } from '../ui/Button';
import { Tooltip } from '../ui/Tooltip';

export function QuickMessages({
  messages,
  disabled,
  onSend,
}: {
  readonly messages: readonly TriggerQuickMessage[];
  readonly disabled: boolean;
  readonly onSend: (text: string) => void;
}) {
  const row = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState<number>();
  useLayoutEffect(() => {
    const element = row.current;
    if (!element) return;
    const update = () => setWidth(element.clientWidth || undefined);
    update();
    const observer = new ResizeObserver(update);
    observer.observe(element);
    return () => observer.disconnect();
  }, [messages.length]);
  return messages.length === 0 ? null : (
    <div
      ref={row}
      className="agent-quick-messages"
      role="group"
      aria-label="Trigger quick messages"
    >
      {messages.map((message) => (
        <span key={message.name} className="agent-quick-message">
          <Tooltip
            className="agent-quick-message__description"
            anchorRef={row}
            style={
              width === undefined
                ? undefined
                : { width: Math.min(320, width), maxWidth: 'calc(100vw - 24px)' }
            }
            hoverable
            disabledTrigger={disabled}
            trigger={
              <Button
                variant="outline"
                size="sm"
                disabled={disabled}
                onClick={() => onSend(message.text)}
              >
                {message.name}
              </Button>
            }
          >
            {message.description}
          </Tooltip>
        </span>
      ))}
    </div>
  );
}
