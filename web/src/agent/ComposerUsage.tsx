import { useEffect, useId, useRef, useState } from 'react';
import type { AgentUsage } from '../api/types';
import { PressButton } from '../ui/Button';
import { Popover } from '../ui/Popover';
import { contextFraction, reportedCachedInput, usageSummary } from './usageDescription';
import styles from './ComposerUsage.module.css';
import composerStyles from './Composer.module.css';

function turnSummary(turn: AgentUsage['currentTurn']) {
  if (turn === undefined) return 'Not reported';
  const cached = reportedCachedInput(turn);
  const input = turn.inputTokens.toLocaleString('en');
  const output = turn.outputTokens.toLocaleString('en');
  const split =
    cached === undefined
      ? 'Cache split unknown'
      : `${(turn.inputTokens - cached).toLocaleString('en')} uncached input · ${cached.toLocaleString('en')} cached input`;
  return `${input} input · ${output} output · ${split}`;
}

export function ComposerUsage({ usage }: { readonly usage?: AgentUsage }) {
  const description = useId();
  const [open, setOpen] = useState<'closed' | 'preview' | 'pinned'>('closed');
  const closeTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(closeTimer.current), []);

  const preview = () => {
    clearTimeout(closeTimer.current);
    setOpen((current) => (current === 'closed' ? 'preview' : current));
  };
  const leave = () => {
    clearTimeout(closeTimer.current);
    closeTimer.current = setTimeout(() => {
      setOpen((current) => (current === 'preview' ? 'closed' : current));
    }, 150);
  };
  const close = () => {
    clearTimeout(closeTimer.current);
    setOpen('closed');
  };
  const toggle = () => {
    clearTimeout(closeTimer.current);
    setOpen((current) => (current === 'pinned' ? 'closed' : 'pinned'));
  };

  const fraction = contextFraction(usage);
  const percent = fraction === undefined ? undefined : `${Math.round(fraction * 100)}%`;
  const summary = usageSummary(usage);
  const rows = [
    [
      'Context',
      usage && percent === undefined ? `${summary.context} · Limit not reported` : summary.context,
    ],
    ['This turn', turnSummary(usage?.currentTurn)],
    ['Agent total', summary.split ? `${summary.total} tokens · ${summary.split}` : summary.total],
  ];

  return (
    <Popover
      open={open !== 'closed'}
      label="Composer usage"
      placement={`composer-usage ${styles.ringPlacement} ${composerStyles.usagePlacement}`}
      cardClassName={styles.card}
      cardHover={{ onHoverStart: preview, onHoverEnd: leave }}
      autoFocus={false}
      onClose={close}
      anchor={(trigger) => (
        <>
          <span hidden id={description}>
            {rows.map(([label, value]) => (
              <span key={label}>
                {label} {value}{' '}
              </span>
            ))}
          </span>
          <PressButton
            {...trigger}
            placement={styles.ring}
            aria-label={`Context usage: ${percent ?? 'not reported'}`}
            aria-describedby={description}
            onHoverStart={preview}
            onHoverEnd={leave}
            onFocus={preview}
            onBlur={leave}
            onPress={toggle}
          >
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
            <span aria-hidden="true">{percent ?? '–'}</span>
          </PressButton>
        </>
      )}
    >
      <dl className={styles.details}>
        {rows.map(([label, value]) => (
          <div className={styles.row} key={label}>
            <dt>{label}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
    </Popover>
  );
}
