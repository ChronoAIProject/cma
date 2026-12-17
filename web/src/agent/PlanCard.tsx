import { useId, useState } from 'react';
import { AsyncStatus } from '../ui/AsyncStatus';
import {
  IconCheckOutline14,
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconQueueOutline14,
  IconQuestionOutline14,
} from '../ui/icons';
import { StateDot } from '../ui/StateDot';
import type { StatusTone } from '../vocabulary/status';
import type { TaskAcceptance } from '@cma/client';
import { taskAcceptanceLabel, taskAcceptanceReason } from './taskAcceptance';
import type { ConversationState, PlanSnapshot } from './model';
import { planAnchor, reportedPlanProgress } from './plans';
import './PlanCard.css';

/**
 * The step words the rest of the product uses for progress. A status this
 * client does not know is shown as reported, muted, rather than mapped to the
 * nearest word, which would claim progress the Agent never stated.
 */
export function planStatus(status: string): { readonly word: string; readonly tone: StatusTone } {
  switch (status) {
    case 'completed':
      return { word: 'Done', tone: 'neutral' };
    case 'in_progress':
      return { word: 'In progress', tone: 'active' };
    case 'pending':
      return { word: 'Waiting', tone: 'muted' };
    default:
      return { word: status, tone: 'muted' };
  }
}

export function PlanCard({
  plan,
  active = true,
  outcome,
  taskAcceptance,
}: {
  readonly plan: PlanSnapshot;
  readonly active?: boolean;
  readonly outcome?: NonNullable<ConversationState['turnOutcomes']>[string];
  readonly taskAcceptance?: TaskAcceptance;
}) {
  const [chosen, setChosen] = useState<boolean>();
  const open = chosen ?? active;
  const stepsId = useId();
  const { completed, currentIndex, multiple, known, summary } = reportedPlanProgress(plan);
  const acceptance = taskAcceptanceLabel(taskAcceptance);
  const reason = taskAcceptanceReason(taskAcceptance);
  const showOutcome = !active && (acceptance !== undefined || outcome !== 'interrupted');
  return (
    <section
      className="plan-card"
      data-active={active || undefined}
      aria-label="Plan"
      id={planAnchor(plan)}
      tabIndex={-1}
    >
      <div className="plan-card__header">
        <span className="plan-card__eyebrow" aria-hidden="true">
          Plan
        </span>
        <AsyncStatus className="plan-card__status" live="polite" aria-atomic="true">
          {showOutcome ? (
            <span className="plan-card__summary">
              {acceptance
                ? [acceptance, reason].filter(Boolean).join(' · ')
                : outcome === 'completed'
                  ? known && completed === plan.entries.length && plan.entries.length > 0
                    ? `Turn ended · ${completed} plan ${completed === 1 ? 'step' : 'steps'} reported complete`
                    : known
                      ? 'Turn ended · Check unfinished plan steps and output.'
                      : 'Turn ended · Check plan progress and output.'
                  : outcome === 'failed'
                    ? 'Response failed'
                    : 'Outcome unknown'}
            </span>
          ) : null}
          {!showOutcome || !known || completed !== plan.entries.length ? (
            <span className="plan-card__summary">{summary}</span>
          ) : null}
          {known ? null : <span className="plan-card__current">Progress unknown</span>}
          {multiple ? <span className="plan-card__current">Multiple steps in progress</span> : null}
          {!active || currentIndex < 0 ? null : (
            <span className="plan-card__current plan-card__current-step">
              Current step {currentIndex + 1}: {plan.entries[currentIndex]!.title}
            </span>
          )}
        </AsyncStatus>
      </div>
      {known && open ? (
        <div
          className="plan-card__progress"
          role="progressbar"
          aria-label="Reported plan progress"
          aria-valuemin={0}
          aria-valuemax={plan.entries.length}
          aria-valuenow={completed}
          aria-valuetext={summary}
        >
          <span style={{ width: `${(completed / plan.entries.length) * 100}%` }} />
        </div>
      ) : null}
      <button
        type="button"
        className="plan-card__toggle"
        aria-expanded={open}
        aria-controls={open ? stepsId : undefined}
        onClick={() => setChosen(!open)}
      >
        {open ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
        {active ? (open ? 'Hide plan' : 'Show plan') : 'View plan'}
      </button>
      {open ? (
        <ol className="plan-card__steps" id={stepsId}>
          {plan.entries.map((entry, index) => {
            const { word, tone } = planStatus(entry.status);
            return (
              <li className="plan-card__step" key={index} data-status={entry.status}>
                <span className="plan-card__title">{entry.title}</span>
                <span className="plan-card__icon" data-tone={tone}>
                  {entry.status === 'completed' ? (
                    <IconCheckOutline14 />
                  ) : entry.status === 'in_progress' ? (
                    // The shared live dot, at the 14px footprint of the other
                    // step glyphs: a still spinner glyph reads as frozen.
                    <StateDot state="ongoing" size={14} />
                  ) : entry.status === 'pending' ? (
                    <IconQueueOutline14 />
                  ) : (
                    <IconQuestionOutline14 />
                  )}
                  <span className="plan-card__word">{word}</span>
                </span>
              </li>
            );
          })}
        </ol>
      ) : null}
    </section>
  );
}
