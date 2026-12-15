import { AsyncStatus } from '../../ui/AsyncStatus';
import './UsageIdentity.css';
import { useState } from 'react';
import { Button } from '../../ui/Button';
import { IconCopyOutline16 } from '../../ui/icons/IconCopyOutline16';

export function compactIdentity(value: string): string {
  return value.length > 26 ? `${value.slice(0, 14)}…${value.slice(-8)}` : value;
}

export function UsageIdentity({
  value,
  label,
  context,
}: {
  readonly value: string;
  readonly label: string;
  readonly context?: string;
}) {
  const [feedback, setFeedback] = useState('');
  const copyLabel = context ? `Copy ${label} for ${context}` : `Copy ${label}`;
  return (
    <div className="usage-identity">
      <span
        className="usage-identity__value"
        role="group"
        title={value}
        tabIndex={0}
        aria-label={`${label}: ${value}`}
      >
        <code aria-hidden="true">{compactIdentity(value)}</code>
      </span>
      <Button
        variant="ghost"
        size="sm"
        icon={<IconCopyOutline16 />}
        aria-label={copyLabel}
        title={copyLabel}
        onClick={() => {
          void Promise.resolve()
            .then(() => navigator.clipboard.writeText(value))
            .then(
              () => setFeedback(`${label} copied`),
              () => setFeedback('Copy unavailable. Select the full value below.'),
            );
        }}
      />
      {feedback && (
        <AsyncStatus as="span" live="polite" className="usage-identity__feedback">
          {feedback}
        </AsyncStatus>
      )}
      {feedback.startsWith('Copy unavailable') && (
        <code className="usage-identity__full">{value}</code>
      )}
    </div>
  );
}
