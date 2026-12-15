import { screenOperation, screenOperationTime } from './screenOperations';
import { memo, useContext, useId, useState } from 'react';
import type { ToolCall } from './model';
import {
  IconChevronDownOutline14,
  IconChevronRightOutline14,
  IconRightUpOutline16,
} from '../ui/icons';
import type { ToolGroup } from './timeline';
import { toolOutcome, toolOutcomeWord } from './toolStatus';
import { ComputerContext } from './environment/context';
import { toolTimingLabel } from './toolTiming';
import { toolCategory, summarizeTools, conciseToolError } from './toolSummary';
import { StateDot } from '../ui/StateDot';
import { ToolIcon } from './ToolIcon';
import './ToolCallRows.css';

export function RunningCommandRows({
  tools,
  activeRunId,
}: {
  readonly tools: readonly ToolCall[];
  readonly activeRunId?: string;
}) {
  return tools
    .filter((tool) => tool.kind === 'execute' && toolOutcome(tool, activeRunId) === 'running')
    .map((tool) => <ToolCallLine key={tool.id} tool={tool} activeRunId={activeRunId} />);
}

export function ToolCallLine({
  tool,
  activeRunId,
}: {
  readonly tool: ToolCall;
  readonly activeRunId?: string;
}) {
  const [open, setOpen] = useState(false);
  const computer = useContext(ComputerContext);
  const outcome = toolOutcome(tool, activeRunId);
  const category = toolCategory(tool);
  const running = outcome === 'running' && category === 'command';
  const title = tool.title.trim() ? tool.title : category === 'command' ? 'Command' : 'Tool call';
  const screen = screenOperation(tool);
  const duration = toolTimingLabel(tool);
  const detailsId = useId();
  const outcomeLabel = toolOutcomeWord(outcome, tool.status);
  return (
    <article
      className="agent-event--tool"
      aria-label={`Tool call: ${title}`}
      data-outcome={outcome}
    >
      {screen ? (
        <div className="tool-call__line tool-call__screen">
          <span className="tool-call__icon" aria-hidden="true">
            <ToolIcon kind={screen.action} />
          </span>
          <span className="tool-call__literal" title={title}>
            {screen.description}
          </span>
          {tool.exitCode === undefined ? null : <span>Exit code {tool.exitCode}</span>}
          {duration ? (
            <span className="tool-call__duration" title="Recorded tool interval">
              {duration}
            </span>
          ) : null}
          {screen.at ? (
            <time dateTime={screen.at}>{screenOperationTime(screen.at)}</time>
          ) : (
            <span aria-label="Time not reported">—</span>
          )}
        </div>
      ) : (
        <div className="tool-call__line">
          <button
            type="button"
            className="tool-call__expand"
            aria-expanded={open}
            aria-controls={open ? detailsId : undefined}
            onClick={() => setOpen(!open)}
          >
            <span className="tool-call__icon" aria-hidden="true">
              <ToolIcon kind={category} />
            </span>
            <span className="tool-call__literal" title={title}>
              {title}
            </span>
            {duration === undefined ? null : (
              <span className="tool-call__duration" title="Recorded tool interval">
                {duration}
              </span>
            )}
            <span className="tool-call__outcome" role="img" aria-label={outcomeLabel}>
              <StateDot
                size={8}
                state={
                  outcome === 'running' ? 'ongoing' : outcome === 'failed' ? 'error' : 'neutral'
                }
              />
              {outcomeLabel}
            </span>
          </button>
          {category === 'command' ? (
            <button
              type="button"
              className="tool-call__terminal"
              aria-label="View in Operations"
              title="View in Operations"
              disabled={!computer}
              onClick={(event) => {
                event.stopPropagation();
                computer?.selectTerminal(tool.id, event.currentTarget);
              }}
            >
              <IconRightUpOutline16 />
            </button>
          ) : null}
        </div>
      )}
      {outcome === 'failed' ? <p className="tool-call__error">{conciseToolError(tool)}</p> : null}
      {open || running ? (
        <div id={open ? detailsId : undefined} className="tool-call__details">
          {open ? <pre>{tool.detail ?? title}</pre> : null}
          {open && tool.exitCode !== undefined ? <p>Exit code {tool.exitCode}</p> : null}
          {tool.output || (running && !open) ? (
            <pre
              className={open ? undefined : 'tool-call__live-output'}
              aria-live={running ? 'off' : undefined}
              aria-label={
                open
                  ? category === 'edit'
                    ? 'Recorded diff'
                    : 'Recorded output'
                  : 'Latest recorded output'
              }
            >
              {!open
                ? tool.output?.text.slice(-2000) || 'Waiting for command output'
                : category === 'edit' && tool.output
                  ? tool.output.text.split('\n').map((line, index) => (
                      <span
                        key={index}
                        className={
                          line.startsWith('+') && !line.startsWith('+++')
                            ? 'tool-call__added'
                            : line.startsWith('-') && !line.startsWith('---')
                              ? 'tool-call__removed'
                              : undefined
                        }
                      >
                        {line}
                        {'\n'}
                      </span>
                    ))
                  : tool.output?.text}
            </pre>
          ) : null}
          {open && tool.output?.truncated ? <p>Output truncated</p> : null}
        </div>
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
        id: `tools:${tool.id}`,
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
  const summary = summarizeTools(group.items);
  const timedCalls =
    summary.duration === undefined
      ? 0
      : group.items.filter((tool) => toolTimingLabel(tool) !== undefined).length;
  const timingCoverage =
    timedCalls > 0 && timedCalls < group.items.length
      ? ` · ${timedCalls}/${group.items.length} timed`
      : '';
  const durationTitle = summary.durationTitle ? summary.durationTitle + timingCoverage : undefined;
  const failures = group.items.filter((tool) => toolOutcome(tool, activeRunId) === 'failed').length;
  return (
    <div className="tool-calls" data-group="">
      <button
        type="button"
        className="tool-calls__toggle"
        aria-expanded={open}
        aria-controls={open ? rowsId : undefined}
        onClick={() => setOpen(!open)}
      >
        <span className="tool-calls__chevron" aria-hidden="true">
          {open ? <IconChevronDownOutline14 /> : <IconChevronRightOutline14 />}
        </span>
        <span className="tool-calls__count">{summary.label}</span>
        {summary.countsUnavailable ? <span>· Counts unavailable</span> : null}
        {summary.added === undefined ? null : (
          <>
            {' '}
            <span className="tool-call__added">+{summary.added}</span>{' '}
            <span className="tool-call__removed">−{summary.removed}</span>
          </>
        )}
        {summary.duration ? (
          <>
            {' '}
            <span className="tool-call__duration" title={durationTitle}>
              {summary.duration}
              {timingCoverage}
            </span>
          </>
        ) : null}
        {failures ? (
          <>
            {' '}
            <span className="tool-calls__failed">· {failures} failed</span>
          </>
        ) : null}
      </button>
      {open ? (
        <div className="tool-calls__rows" id={rowsId}>
          {group.items.map((tool) => (
            <ToolCallLine key={tool.id} tool={tool} activeRunId={activeRunId} />
          ))}
        </div>
      ) : null}
    </div>
  );
});
