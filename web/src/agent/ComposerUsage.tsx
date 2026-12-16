import { useId, type ReactNode } from 'react';
import type { AgentUsage } from '../api/types';
import { Button } from '../ui/Button';
import { IconArrowUpOutline16 } from '../ui/icons';
import { Tooltip } from '../ui/Tooltip';
import {
  contextFraction,
  reportedCachedInput,
  usageDefinitions,
  usageSummary,
} from './usageDescription';
import styles from './ComposerUsage.module.css';
import composerStyles from './Composer.module.css';

const compact = new Intl.NumberFormat('en', {
  notation: 'compact',
  maximumSignificantDigits: 3,
  useGrouping: false,
});

function count(value?: number) {
  return value === undefined ? '–' : compact.format(value).replace('K', 'k');
}

function Indicator({
  label,
  details,
  children,
}: {
  readonly label: string;
  readonly details: ReactNode;
  readonly children: ReactNode;
}) {
  const description = useId();
  return (
    <>
      <span hidden id={description}>
        {details}
      </span>
      <Tooltip
        className={styles.tooltip!}
        placement="top end"
        offset={6}
        hoverable
        pressToToggle
        trigger={
          <Button placement={styles.button} aria-label={label} aria-describedby={description}>
            {children}
          </Button>
        }
      >
        {details}
      </Tooltip>
    </>
  );
}

export function ComposerUsage({ usage }: { readonly usage?: AgentUsage }) {
  const fraction = contextFraction(usage);
  const turn = usage?.currentTurn;
  const cached = turn && reportedCachedInput(turn);
  const summary = usageSummary(usage);
  const context = (
    <>
      <strong>Context usage</strong> <span>{summary.context}</span>{' '}
      {usage && fraction === undefined ? <span>Context limit not reported</span> : null}
      <span>{usageDefinitions.context}</span>
    </>
  );
  const tokens = (
    <>
      <strong>This turn</strong>{' '}
      {turn ? (
        <>
          <span>
            {turn.inputTokens.toLocaleString('en')} input · {turn.outputTokens.toLocaleString('en')}{' '}
            output
          </span>{' '}
          <span>
            {cached === undefined
              ? 'Cache split unknown'
              : `${(turn.inputTokens - cached).toLocaleString('en')} uncached input · ${cached.toLocaleString('en')} cached input`}
          </span>{' '}
        </>
      ) : (
        <span>Not reported</span>
      )}
      <span>{usageDefinitions.turn}</span>
      <strong>Agent total</strong>{' '}
      <span>
        {summary.total}
        {summary.split && ` tokens · ${summary.split}`}
      </span>{' '}
      <span>{usageDefinitions.total}</span>
      <span>{usageDefinitions.billing}</span>
    </>
  );

  return (
    <span className={`${styles.usage} ${composerStyles.usagePlacement}`}>
      <Indicator label="Context usage" details={context}>
        <svg width="44" height="44" viewBox="0 0 44 44" aria-hidden="true" focusable="false">
          <circle className={styles.track} cx="22" cy="22" r="20" />
          {fraction !== undefined && fraction > 0 && (
            <circle
              className={styles.arc}
              cx="22"
              cy="22"
              r="20"
              pathLength="1"
              strokeDasharray={`${fraction} 1`}
              transform="rotate(-90 22 22)"
            />
          )}
        </svg>
        <span aria-hidden="true">
          {fraction === undefined ? '–' : `${Math.round(fraction * 100)}%`}
        </span>
      </Indicator>
      <Indicator label="Turn token usage" details={tokens}>
        <span className={styles.tokens} aria-hidden="true">
          <span>
            <IconArrowUpOutline16 size={8} />
            {count(turn?.inputTokens)}
          </span>
          <span>
            <IconArrowUpOutline16 size={8} />
            {count(turn?.outputTokens)}
          </span>
        </span>
      </Indicator>
    </span>
  );
}
