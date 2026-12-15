import { memo, useContext, useId, useState } from 'react';
import { Button, PressButton } from '../ui/Button';
import { Modal } from '../ui/Modal';
import {
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconRightUpOutline16,
} from '../ui/icons';
import { StateDot } from '../ui/StateDot';
import { ComputerContext } from './environment/context';
import type { ToolCall } from './model';
import { screenOperation, screenOperationTime } from './screenOperations';
import type { ToolGroup } from './timeline';
import { ToolIcon } from './ToolIcon';
import { isPendingTool, toolOutcome, toolOutcomeWord } from './toolStatus';
import { conciseToolError, summarizeTools, toolCategory } from './toolSummary';
import { toolTimingLabel } from './toolTiming';
import styles from './ToolCallRows.module.css';

export function RunningCommandRows({
  tools,
  activeRunId,
}: {
  readonly tools: readonly ToolCall[];
  readonly activeRunId?: string;
}) {
  return tools
    .filter((tool) => tool.kind === 'execute' && toolOutcome(tool, activeRunId) === 'running')
    .map((tool) => (
      <ToolCallLine key={tool.id} tool={tool} activeRunId={activeRunId} livePreview />
    ));
}

function ToolCallLine({
  tool,
  activeRunId,
  livePreview = false,
}: {
  readonly tool: ToolCall;
  readonly activeRunId?: string;
  readonly livePreview?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const computer = useContext(ComputerContext);
  const outcome = toolOutcome(tool, activeRunId);
  const category = toolCategory(tool);
  const title = tool.title.trim() || (category === 'command' ? 'Command' : 'Tool call');
  const screen = screenOperation(tool);
  const duration = toolTimingLabel(tool);
  const outcomeLabel = toolOutcomeWord(outcome, tool.status);
  const failed = outcome === 'failed';
  const result = duration ? (
    <span className={'tool-call__duration ' + styles.duration} title="Recorded tool interval">
      {duration}
    </span>
  ) : null;

  return (
    <article
      className={['agent-event--tool', styles.row, livePreview && styles.liveRow]
        .filter(Boolean)
        .join(' ')}
      aria-label={'Tool call: ' + title}
      data-outcome={outcome}
    >
      {screen ? (
        <div className={'tool-call__screen ' + styles.screenLine}>
          <span className={styles.icon} aria-hidden="true">
            <ToolIcon kind={screen.action} />
          </span>
          <span className={'tool-call__literal ' + styles.literal} title={screen.description}>
            {screen.description}
          </span>
          {tool.exitCode === undefined ? null : <span>Exit code {tool.exitCode}</span>}
          {result}
          {screen.at ? (
            <time dateTime={screen.at}>{screenOperationTime(screen.at)}</time>
          ) : (
            <span aria-label="Time not reported">—</span>
          )}
          {failed ? (
            <Button
              size="sm"
              aria-label={'Show output for ' + screen.description}
              aria-haspopup="dialog"
              icon={<IconRightUpOutline16 />}
              onClick={() => setOpen(true)}
            />
          ) : null}
        </div>
      ) : (
        <div className={styles.line}>
          <PressButton
            placement={styles.detailsPlacement}
            title="Show output"
            aria-haspopup="dialog"
            onPress={() => setOpen(true)}
          >
            <span className={styles.icon} aria-hidden="true">
              <ToolIcon kind={category} />
            </span>
            <span className={'tool-call__literal ' + styles.literal} title={title}>
              {title}
            </span>
            {result}
            <span className={styles.outcome} role="img" aria-label={outcomeLabel}>
              <StateDot
                size={8}
                state={outcome === 'running' ? 'ongoing' : failed ? 'error' : 'neutral'}
              />
              <span className={styles.outcomeText}>{outcomeLabel}</span>
            </span>
          </PressButton>
          {category === 'command' ? (
            <Button
              size="sm"
              aria-label="View in Operations"
              title="View in Operations"
              disabled={!computer}
              icon={<IconRightUpOutline16 />}
              onClick={(event) => computer?.selectTerminal(tool.id, event.currentTarget)}
            />
          ) : null}
        </div>
      )}
      {livePreview && !screen ? (
        <pre className={styles.liveOutput} aria-live="off" aria-label="Latest recorded output">
          {tool.output?.text.slice(-2000) || 'Waiting for command output'}
        </pre>
      ) : null}
      {open ? (
        <Modal open title={title} onClose={() => setOpen(false)}>
          {failed ? <p className={styles.failure}>{conciseToolError(tool)}</p> : null}
          <pre className={styles.output}>{tool.detail ?? title}</pre>
          {tool.exitCode === undefined ? null : <p>Exit code {tool.exitCode}</p>}
          {tool.output ? (
            <pre
              className={styles.output}
              aria-label={category === 'edit' ? 'Recorded diff' : 'Recorded output'}
            >
              {category === 'edit'
                ? tool.output.text.split('\n').map((line, index) => (
                    <span
                      key={index}
                      data-change={
                        line.startsWith('+') && !line.startsWith('+++')
                          ? 'added'
                          : line.startsWith('-') && !line.startsWith('---')
                            ? 'removed'
                            : undefined
                      }
                    >
                      {line}
                      {'\n'}
                    </span>
                  ))
                : tool.output.text}
            </pre>
          ) : null}
          {tool.output?.truncated ? <p>Output truncated</p> : null}
        </Modal>
      ) : null}
    </article>
  );
}

export function ToolCallRow({
  tool,
  activeRunId,
}: {
  readonly tool: ToolCall;
  readonly activeRunId?: string;
}) {
  return (
    <ToolCallGroup
      group={{
        kind: 'tools',
        id: 'tools:' + tool.id,
        items: [tool],
        failed: toolOutcome(tool, activeRunId) === 'failed',
      }}
      activeRunId={activeRunId}
    />
  );
}

export const ToolCallGroup = memo(function ToolCallGroup({
  group,
  activeRunId,
}: {
  readonly group: ToolGroup;
  readonly activeRunId?: string;
}) {
  const [open, setOpen] = useState(false);
  const rowsId = useId();
  const settled = group.items.filter((tool) => !isPendingTool(tool));
  const summary = summarizeTools(group.items, settled);
  const timedCalls = summary.duration === undefined ? 0 : settled.filter(toolTimingLabel).length;
  const timingCoverage =
    timedCalls > 0 && timedCalls < group.items.length
      ? ' · ' + timedCalls + '/' + group.items.length + ' timed'
      : '';
  const durationTitle = summary.durationTitle ? summary.durationTitle + timingCoverage : undefined;
  const failures = group.items.filter((tool) => toolOutcome(tool, activeRunId) === 'failed').length;
  return (
    <div className={styles.group} data-group="">
      <PressButton
        placement={'tool-calls__toggle ' + styles.summaryPlacement}
        aria-expanded={open}
        aria-controls={open ? rowsId : undefined}
        onPress={() => setOpen(!open)}
      >
        <span className={styles.chevron} aria-hidden="true">
          {open ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
        </span>
        <span className={styles.label} title={summary.label}>
          {summary.label}
        </span>{' '}
        <span className={styles.metadata}>
          {summary.countsUnavailable ? <span>· Counts unavailable </span> : null}
          {summary.added === undefined ? null : (
            <>
              <span data-change="added">+{summary.added}</span>{' '}
              <span data-change="removed">−{summary.removed}</span>{' '}
            </>
          )}
          {summary.duration ? (
            <span className={styles.duration} title={durationTitle}>
              {summary.duration}
              {timingCoverage}
            </span>
          ) : null}
          {failures ? <span className={styles.failure}> · {failures} failed</span> : null}
        </span>
      </PressButton>
      {open ? (
        <div className={styles.rows} id={rowsId}>
          {group.items.map((tool) => (
            <ToolCallLine key={tool.id} tool={tool} activeRunId={activeRunId} />
          ))}
        </div>
      ) : null}
    </div>
  );
});
