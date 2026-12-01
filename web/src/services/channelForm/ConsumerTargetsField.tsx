import { useId } from 'react';
import { Button } from '../../ui/Button';
import { Choice, Section } from './Fields';
import {
  consumerIdError,
  formatConsumerOption,
  type ChannelConsumerOption,
  type ConsumerTargetsValidation,
} from './routingValidation';
import { useServerFieldError } from './ValidationPath';

export function ConsumerTargetsField({
  path,
  label,
  value,
  consumers,
  maxTargets,
  validation,
  requireReady = false,
  onChange,
}: {
  path: string;
  label: string;
  value: unknown;
  consumers: readonly ChannelConsumerOption[];
  maxTargets: number;
  validation: Pick<ConsumerTargetsValidation, 'error' | 'itemErrors'>;
  requireReady?: boolean;
  onChange: (next: string[]) => void;
}) {
  const errorId = useId();
  const serverError = useServerFieldError(path);
  const sectionError = validation.error ?? serverError;
  const targets = Array.isArray(value)
    ? value.map((item) => (typeof item === 'string' ? item : String(item)))
    : [];
  const used = new Set(targets);
  const eligible = requireReady ? consumers.filter((consumer) => !consumer.pending) : consumers;
  const nextUnused = eligible.find((consumer) => !used.has(consumer.id));
  const emptyHint = requireReady
    ? 'All ready channel consumers are already targeted.'
    : 'All channel consumers are already targeted.';

  return (
    <Section title={label} path={path}>
      {sectionError ? (
        <p id={errorId} className="channel-field-error">
          {sectionError}
        </p>
      ) : null}
      {targets.map((item, targetIndex) => {
        const otherSelected = new Set(targets.filter((_, i) => i !== targetIndex));
        const options: { value: string; label: string; unavailable?: string }[] = consumers.map(
          (consumer) => ({
            value: consumer.id,
            label: formatConsumerOption(consumer),
            unavailable:
              requireReady && consumer.pending
                ? 'Pending setup'
                : otherSelected.has(consumer.id)
                  ? 'Already targeted'
                  : undefined,
          }),
        );
        if (!options.some((option) => option.value === item)) {
          options.push({
            value: item,
            label: item.trim() ? item : '(empty)',
            unavailable: consumerIdError(item) ? 'Invalid consumer ID' : 'Not attached',
          });
        }
        const overflowRow = targets.length > maxTargets && targetIndex >= maxTargets;
        const sectionInvalidRow = Boolean(serverError) && targetIndex === 0;
        const showSectionError = Boolean(sectionError) && (overflowRow || sectionInvalidRow);
        return (
          <div className="channel-form-row" key={targetIndex}>
            <Choice
              path={`${path}/${targetIndex}`}
              label={`${label} ${targetIndex + 1}`}
              value={item}
              options={options}
              validationMessage={validation.itemErrors[targetIndex]}
              invalid={showSectionError}
              describedBy={showSectionError ? errorId : undefined}
              onChange={(next) =>
                onChange(targets.map((current, i) => (i === targetIndex ? next : current)))
              }
            />
            <Button
              onClick={() => onChange(targets.filter((_, i) => i !== targetIndex))}
              aria-label={`Remove ${label} ${targetIndex + 1}`}
            >
              Remove
            </Button>
          </div>
        );
      })}
      <Button
        aria-describedby={sectionError ? errorId : undefined}
        disabled={targets.length >= maxTargets || !nextUnused}
        onClick={() => {
          if (nextUnused) onChange([...targets, nextUnused.id]);
        }}
      >
        Add {label}
      </Button>
      {!nextUnused && targets.length > 0 && targets.length < maxTargets ? (
        <p className="channel-field-hint">{emptyHint}</p>
      ) : null}
    </Section>
  );
}
