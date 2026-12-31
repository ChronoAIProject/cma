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

interface ToolDetailsControl {
  readonly selectedId?: string;
  readonly triggerId: string;
  readonly onOpen: (tool: ToolCall) => void;
}

function ToolCallLine({
  tool,
  activeRunId,
  details,
}: {
  readonly tool: ToolCall;
  readonly activeRunId?: string;
  readonly details?: ToolDetailsControl;
}) {
  const [open, setOpen] = useState<'inline' | 'dialog'>();
  const inlineId = useId();
  const computer = useContext(ComputerContext);
  const outcome = toolOutcome(tool, activeRunId);
  const category = toolCategory(tool);
  const title = tool.title.trim() || (category === 'command' ? 'Command' : 'Tool call');
  const screen = screenOperation(tool);
  const duration = toolTimingLabel(tool);
  const outcomeLabel = toolOutcomeWord(outcome, tool.status);
  const failed = outcome === 'failed';
  const running = outcome === 'running';
  const inline = running;
  const inlineOpen = inline && open === 'inline';
  const triggerId = details?.selectedId === tool.id ? details.triggerId : undefined;
  const showDetails = () => {
    if (inline) setOpen(inlineOpen ? undefined : 'inline');
    else if (details) details.onOpen(tool);
    else setOpen('dialog');
  };
  const result = duration ? (
    <span className={'tool-call__duration ' + styles.duration} title="Recorded tool interval">
      {duration}
    </span>
  ) : null;

  return (
    <article
      className={'agent-event--tool ' + styles.row}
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
              id={triggerId}
              size="sm"
              aria-label={'Show output for ' + screen.description}
              aria-haspopup="dialog"
              icon={<IconRightUpOutline16 />}
              onClick={showDetails}
            />
          ) : null}
        </div>
      ) : (
        <div className={styles.line}>
          <PressButton
            id={triggerId}
            placement={styles.detailsPlacement}
            title={inline ? undefined : 'Show output'}
            aria-haspopup={inline ? undefined : 'dialog'}
            aria-expanded={inline ? inlineOpen : undefined}
            aria-controls={inlineOpen ? inlineId : undefined}
            onPress={showDetails}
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
      {inlineOpen ? (
        <div className={styles.inlineDetails} id={inlineId} aria-live="off">
          <ToolCallOutput tool={tool} />
        </div>
      ) : null}
      {open === 'dialog' && !running && !details ? (
        <ToolCallDialog tool={tool} onClose={() => setOpen(undefined)} />
      ) : null}
    </article>
  );
}

export function ToolCallDialog({
  tool,
  onClose,
  getReturnFocus,
}: {
  readonly tool: ToolCall;
  readonly onClose: () => void;
  readonly getReturnFocus?: () => HTMLElement | null;
}) {
  return (
    <Modal open title="Tool details" onClose={onClose} getReturnFocus={getReturnFocus}>
      {toolOutcome(tool, undefined) === 'failed' ? (
        <p className={styles.failure}>{conciseToolError(tool)}</p>
      ) : null}
      <ToolCallOutput tool={tool} />
    </Modal>
  );
}

function ToolCallOutput({ tool }: { readonly tool: ToolCall }) {
  const category = toolCategory(tool);
  const title = tool.title.trim() || (category === 'command' ? 'Command' : 'Tool call');
  return (
    <>
      <pre className={styles.output}>{title}</pre>
      {tool.detail && tool.detail !== title ? (
        <pre className={styles.output}>{tool.detail}</pre>
      ) : null}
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
    </>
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
  details,
}: {
  readonly group: ToolGroup;
  readonly activeRunId?: string;
  readonly details?: ToolDetailsControl;
}) {
  const containsSelectedTool =
    details?.selectedId !== undefined && group.items.some((tool) => tool.id === details.selectedId);
  const [open, setOpen] = useState(containsSelectedTool);
  if (containsSelectedTool && !open) setOpen(true);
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
        </span>
        {failures ? <span className={styles.failure}> · {failures} failed</span> : null}
      </PressButton>
      {open ? (
        <div className={styles.rows} id={rowsId}>
          {group.items.map((tool) => (
            <ToolCallLine key={tool.id} tool={tool} activeRunId={activeRunId} details={details} />
          ))}
        </div>
      ) : null}
    </div>
  );
});

/** Mount only summary controls until a person asks to inspect a step. */
export const ActivityToolRows = memo(function ActivityToolRows({
  tools,
  activeRunId,
  onOpenOperations,
}: {
  readonly tools: readonly ToolCall[];
  readonly activeRunId?: string;
  readonly onOpenOperations?: (id: string) => void;
}) {
  let commandNumber = 0;
  return tools.map((tool, index) => (
    <ActivityToolRow
      key={tool.id}
      tool={tool}
      activeRunId={activeRunId}
      onOpenOperations={onOpenOperations}
      label={tool.kind === 'execute' ? `Command ${++commandNumber}` : `Step ${index + 1}`}
    />
  ));
});

const ActivityToolRow = memo(function ActivityToolRow({
  tool,
  activeRunId,
  onOpenOperations,
  label,
}: {
  readonly tool: ToolCall;
  readonly activeRunId?: string;
  readonly onOpenOperations?: (id: string) => void;
  readonly label: string;
}) {
  const [open, setOpen] = useState(false);
  const detailId = useId();
  const outcome = toolOutcome(tool, activeRunId);
  const screen = screenOperation(tool);
  const outcomeLabel = outcome === 'running' ? 'Running' : toolOutcomeWord(outcome, tool.status);
  const duration = toolTimingLabel(tool);
  return (
    <article className={styles.activityStep} aria-label={label} data-outcome={outcome}>
      <PressButton
        variant="ghost"
        placement={styles.activityStepPlacement}
        aria-label={`${label} ${outcomeLabel}`}
        aria-description={duration === undefined ? undefined : `Recorded tool interval ${duration}`}
        aria-expanded={open}
        aria-controls={open ? detailId : undefined}
        onPress={() => setOpen(!open)}
      >
        <span aria-hidden="true">
          {open ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
        </span>
        <span className={styles.activityStepName}>{label}</span>
        {duration && (
          <span className={styles.duration} title="Recorded tool interval">
            {duration}
          </span>
        )}
        <span className={outcome === 'failed' ? styles.failure : styles.outcomeText}>
          {outcomeLabel}
        </span>
      </PressButton>
      {open && (
        <div id={detailId} className={styles.activityOutput}>
          {screen && (
            <p>
              {screen.description}
              {screen.at && (
                <>
                  {' '}
                  · <time dateTime={screen.at}>{screenOperationTime(screen.at)}</time>
                </>
              )}
            </p>
          )}
          <ToolCallOutput tool={tool} />
          {tool.kind === 'execute' && onOpenOperations && (
            <Button
              size="sm"
              icon={<IconRightUpOutline16 />}
              onClick={() => onOpenOperations(tool.id)}
            >
              View in Operations
            </Button>
          )}
        </div>
      )}
    </article>
  );
});
