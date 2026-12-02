import { useId } from 'react';
import { Tooltip } from '../ui/Tooltip';
import type { AgentUsage } from '../api/types';
import { contextFraction, usageDefinitions, usageSummary } from './usageDescription';
import './ContextRing.css';

/** The ring's radius in its 20px box, leaving room for the stroke. */
const RADIUS = 8;
const CIRCUMFERENCE = 2 * Math.PI * RADIUS;

/**
 * Context and token usage as one ring in the composer — the shared style contracts
 *
 * The figures used to take a whole text row under the input. They are read
 * occasionally, so the ring carries the one thing worth seeing at a glance —
 * how full the context window is — and the tooltip holds the rest.
 *
 * A persistent description makes the usage available before the tooltip opens.
 *
 * Absence is never drawn as zero: without both context figures the ring is
 * only its track, and every unreported figure says so in words.
 */
export function ContextRing({ usage }: { readonly usage?: AgentUsage }) {
  const descriptionId = useId();
  const fraction = contextFraction(usage);
  const { context, total, split, turn } = usageSummary(usage);
  const description = (
    <>
      <span className="context-ring__row">
        <span className="context-ring__term">Context</span>{' '}
        <span className="context-ring__value">{context}</span>{' '}
        <span className="context-ring__definition">{usageDefinitions.context}</span>
      </span>{' '}
      <span className="context-ring__row">
        <span className="context-ring__term">Total tokens</span>{' '}
        <span className="context-ring__value">
          {total}
          {split === undefined ? null : (
            <>
              {' '}
              <span className="context-ring__detail">{split}</span>
            </>
          )}
        </span>{' '}
        <span className="context-ring__definition">{usageDefinitions.total}</span>
      </span>{' '}
      {turn === undefined ? null : (
        <>
          <span className="context-ring__row">
            <span className="context-ring__term">This turn</span>{' '}
            <span className="context-ring__value">{turn}</span>{' '}
            <span className="context-ring__definition">{usageDefinitions.turn}</span>
          </span>{' '}
        </>
      )}
      <span>{usageDefinitions.billing}</span>
    </>
  );
  return (
    <span className="context-ring">
      <span id={descriptionId} hidden>
        {description}
      </span>
      <Tooltip
        className="context-ring__tooltip"
        placement="top end"
        offset={6}
        pressToToggle
        trigger={
          <button
            type="button"
            className="context-ring__button"
            aria-label="Context usage"
            aria-describedby={descriptionId}
          >
            <svg viewBox="0 0 20 20" width="20" height="20" aria-hidden="true" focusable="false">
              <circle className="context-ring__track" cx="10" cy="10" r={RADIUS} />
              {fraction === undefined || fraction === 0 ? null : (
                <circle
                  className="context-ring__arc"
                  cx="10"
                  cy="10"
                  r={RADIUS}
                  strokeDasharray={`${String(CIRCUMFERENCE * fraction)} ${String(CIRCUMFERENCE)}`}
                  transform="rotate(-90 10 10)"
                />
              )}
            </svg>
          </button>
        }
      >
        {description}
      </Tooltip>
    </span>
  );
}
