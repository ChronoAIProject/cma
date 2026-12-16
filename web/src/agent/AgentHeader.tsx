import { useContext, useEffect, useState, type Ref } from 'react';
import type { AgentStatus } from '../api/types';
import { AgentMascot } from '../brand/AgentMascot';
import { agentVisual } from '../brand/agentVisual';
import styles from './AgentSurfaceStates.module.css';
import { sandboxStatusPresentation, type SandboxStatusObservation } from '../sandbox/presentation';
import { AccessConversation } from './AgentAccessRequests';
import type { ActivityStatus } from './activityStatus';
import { Button } from '../ui/Button';
import { Badge, toneDot } from '../ui/Badge';
import { AsyncStatus } from '../ui/AsyncStatus';
import type { TaskAcceptance } from '@cma/client';
import { acceptanceForTurn, taskAcceptanceStatus } from './taskAcceptance';
import { Menu, type MenuEntry } from '../ui/Menu';
import { elapsedTime } from './workspaceTime';
import {
  IconBranchOutline16,
  IconCodeBracketsOutline16,
  IconEllipsisOutline16,
  IconComputerOutline16,
  IconFolderOpenOutline16,
  IconShareOutline16,
} from '../ui/icons';
import headerStyles from './AgentHeader.module.css';
import { AgentToolbarFrame } from './AgentToolbarFrame';
import timeline from './TurnLayout.module.css';
import { OPEN_RUNTIME_UPDATE, OPEN_SANDBOX_TO_RESUME } from '../shell/treeActions';
import { taskWords } from '../shell/taskStatus';
import { statusLabel } from '../vocabulary/status';

/** The conversation's compact, always-visible toolbar. Panels never own the stream. */
export function AgentHeader({
  title,
  ownerLayout,
  status,
  parentSandbox,
  environmentHref,
  onOpenEnvironment,
  onOpenProgress,
  readOnly = false,
  activityStatus,
  activeRunStartedAt,
  repository,
  branch,
  turnId,
  taskAcceptance,
  headingRef,
  accessUncertain = false,
  rechecking = false,
  menu = [],
  onMenuSelect,
  onActionsOpenChange,
  moreActions = [],
  onMoreAction,
  filesOpen = false,
  onFilesOpenChange,
  onOpenFiles,
  onOpenTerminal,
  onShare,
  onViewDeletionStatus,
  onReviewEnvironment,
}: {
  readonly title: string;
  readonly ownerLayout?: 'task' | 'agent';
  readonly status: AgentStatus;
  readonly parentSandbox?: SandboxStatusObservation;
  readonly environmentHref?: string;
  readonly onOpenEnvironment?: () => void;
  readonly onOpenProgress?: () => void;
  readonly readOnly?: boolean;
  readonly activityStatus?: ActivityStatus;
  readonly turnId?: string;
  readonly taskAcceptance?: TaskAcceptance;
  readonly activeRunStartedAt?: string;
  readonly repository?: string;
  readonly branch?: string;
  readonly headingRef?: Ref<HTMLHeadingElement>;
  readonly viewerId?: string;
  readonly accessUncertain?: boolean;
  readonly rechecking?: boolean;
  readonly menu?: readonly MenuEntry[];
  readonly onMenuSelect?: (id: string) => void;
  readonly onActionsOpenChange?: (open: boolean) => void;
  readonly moreActions?: readonly MenuEntry[];
  readonly onMoreAction?: (id: string) => void;
  readonly filesOpen?: boolean;
  readonly onFilesOpenChange?: (open: boolean, opener: HTMLButtonElement) => void;
  readonly onOpenFiles?: (opener: HTMLButtonElement) => void;
  readonly onOpenTerminal?: (opener: HTMLButtonElement) => void;
  readonly onShare?: () => void;
  readonly onViewDeletionStatus?: () => void;
  readonly onReviewEnvironment?: () => void;
}) {
  const acceptance = status === 'ready' ? acceptanceForTurn(taskAcceptance, turnId) : undefined;
  const completed = activityStatus === 'completed';
  const displayStatus =
    completed && (status === 'working' || status === 'waiting_approval') ? 'ready' : status;
  const visual = agentVisual({
    status: accessUncertain ? undefined : displayStatus,
    sandbox: parentSandbox,
    task: taskAcceptanceStatus(acceptance) ?? (completed ? undefined : activityStatus),
    acceptance,
    turnId,
  });
  const accessProgress = useContext(AccessConversation)?.progress;
  const label = accessProgress ?? visual.label;
  const tone = accessProgress
    ? 'neutral'
    : visual.action === 'working'
      ? 'active'
      : visual.action === 'question'
        ? 'warning'
        : visual.action === 'failed'
          ? 'error'
          : 'neutral';
  const sandbox =
    parentSandbox && !accessUncertain ? sandboxStatusPresentation(parentSandbox) : undefined;
  const sandboxTone = sandbox?.tone === 'active' ? 'neutral' : (sandbox?.tone ?? 'neutral');
  const SandboxPill = environmentHref && !rechecking ? 'a' : 'span';
  const startedAt = tone === 'active' ? Date.parse(activeRunStartedAt ?? '') : NaN;
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    if (!Number.isFinite(startedAt)) return;
    const timer = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(timer);
  }, [startedAt]);
  const [open, setMenuOpen] = useState(false);
  const setOpen = (value: boolean) => {
    setMenuOpen(value);
    onActionsOpenChange?.(value);
  };
  const remove = moreActions.find((item) => item.id === 'delete_agent');
  const removeEnvironment = moreActions.find((item) => item.id === 'delete_sandbox');
  const stop = moreActions.find((item) => item.id === 'stop_agent' && !('type' in item));
  const resume = moreActions.find((item) => item.id === OPEN_SANDBOX_TO_RESUME);
  const runtimeUpdate = moreActions.find((item) => item.id === OPEN_RUNTIME_UPDATE);
  const action = (id: string, label: string, reason: string): MenuEntry => {
    const item = [...menu, ...moreActions].find((item) => item.id === id && !('type' in item));
    return item ? { ...item, label } : { id, label, disabled: true, reason };
  };
  const taskItems: MenuEntry[] = [
    action('rename-agent', 'Rename', 'Only the task owner can rename it.'),
    action(
      'update-prompt',
      'Update system prompt',
      'Only the task owner can update its system prompt.',
    ),
    action('update-skills', 'Update skills', 'Only the task owner can update its skills.'),
    action(
      'export_retained_conversation',
      'Export retained conversation',
      'Conversation export is unavailable with this access.',
    ),
    action(
      'export_history',
      'Export raw history',
      'History export is unavailable with this access.',
    ),
    ...(onReviewEnvironment ? [{ id: 'view_environment', label: 'Review environment' }] : []),
    ...(resume ? [resume] : []),
    ...(runtimeUpdate ? [runtimeUpdate] : []),
    ...(onOpenProgress
      ? [{ id: 'environment-progress', label: 'Sandbox operation progress' }]
      : []),
    {
      id: 'deletion-status',
      label: 'View deletion status',
      disabled: !onViewDeletionStatus,
      reason: !onViewDeletionStatus ? 'No deletion is in progress.' : undefined,
    },
    ...(stop || remove || removeEnvironment
      ? [{ type: 'separator', id: 'before-delete' } as const]
      : []),
    ...(stop ? [stop] : []),
    ...(remove && !('type' in remove) ? [{ ...remove, label: 'Delete task', danger: true }] : []),
    ...(removeEnvironment ? [removeEnvironment] : []),
  ];
  const taskItemIds = new Set(taskItems.map(({ id }) => id));
  const suppliedItems = menu.filter(({ id }) => !taskItemIds.has(id));
  return (
    <AgentToolbarFrame
      ownerLayout={ownerLayout !== undefined}
      identity={
        <>
          <AgentMascot visual={visual} size={ownerLayout === 'task' ? 48 : 32} decorative />
          <h1 ref={headingRef} tabIndex={-1} className="agent-toolbar__heading" aria-label={title}>
            <span className={headerStyles.titlePlacement}>
              <span className="agent-toolbar__title" title={title}>
                {title}
              </span>
            </span>
            {repository ? (
              <small
                className="agent-toolbar__repository"
                title={[repository, branch].filter(Boolean).join(' · ')}
              >
                <IconBranchOutline16 size={13} />
                <span>
                  {repository}
                  {branch ? ` · ${branch}` : ''}
                </span>
              </small>
            ) : null}
          </h1>
        </>
      }
    >
      <div className="agent-toolbar__status" title={accessProgress ?? visual.detail}>
        <span
          className={`agent-toolbar__pill ${styles.activityStatus} ${timeline.activePhase}`}
          data-tone={tone}
        >
          {toneDot(tone)}
          {accessProgress || label === taskWords.loading || label === statusLabel('ready') ? (
            <AsyncStatus as="span" kind="refresh" message={label} />
          ) : (
            <span>{label}</span>
          )}
          {now >= startedAt ? (
            <time dateTime={`PT${Math.floor((now - startedAt) / 1000)}S`}>
              {elapsedTime(now - startedAt)}
            </time>
          ) : null}
        </span>
        {sandbox || (environmentHref && !accessUncertain) ? (
          <SandboxPill
            href={rechecking ? undefined : environmentHref}
            onClick={
              !rechecking && onOpenEnvironment
                ? (event: React.MouseEvent) => {
                    if (
                      event.button !== 0 ||
                      event.metaKey ||
                      event.ctrlKey ||
                      event.shiftKey ||
                      event.altKey
                    )
                      return;
                    event.preventDefault();
                    onOpenEnvironment();
                  }
                : undefined
            }
            className={`agent-toolbar__pill ${styles.sandboxStatus}`}
            data-sandbox-status={sandbox?.status ?? 'unknown'}
            data-rechecking={rechecking || undefined}
            data-tone={sandboxTone}
          >
            {toneDot(sandboxTone)}
            {sandbox ? `Sandbox · ${sandbox.label}` : 'Sandbox'}
          </SandboxPill>
        ) : null}
        {readOnly ? <Badge tone="neutral">Read only</Badge> : null}
      </div>
      <div className="agent-toolbar__actions">
        {onOpenFiles ? (
          <Button
            size="sm"
            icon={<IconFolderOpenOutline16 />}
            aria-label="Show Agent files"
            title="Files"
            disabled={rechecking}
            onClick={(event) => onOpenFiles(event.currentTarget)}
          >
            <span className="agent-toolbar__tool-label">Files</span>
          </Button>
        ) : null}
        {onFilesOpenChange ? (
          <Button
            size="sm"
            icon={<IconComputerOutline16 />}
            aria-label={filesOpen ? 'Hide Agent computer' : 'Show Agent computer'}
            title={filesOpen ? 'Hide Agent computer' : 'Show Agent computer'}
            aria-expanded={filesOpen}
            disabled={rechecking}
            aria-controls="agent-files-panel"
            onClick={(event) => onFilesOpenChange(!filesOpen, event.currentTarget)}
          >
            <span className="agent-toolbar__tool-label">Desktop</span>
          </Button>
        ) : null}
        {onOpenTerminal ? (
          <Button
            size="sm"
            icon={<IconCodeBracketsOutline16 />}
            aria-label="Terminal output"
            title="Terminal"
            disabled={rechecking}
            onClick={(event) => onOpenTerminal(event.currentTarget)}
          >
            <span className="agent-toolbar__tool-label">Terminal</span>
          </Button>
        ) : null}
        {onShare ? (
          <Button
            size="sm"
            icon={<IconShareOutline16 />}
            aria-label="Share"
            title="Share"
            disabled={rechecking}
            onClick={onShare}
          />
        ) : null}
        <Menu
          open={open && !rechecking}
          align="end"
          placement="agent-toolbar__menu"
          label="More Agent actions"
          items={[...suppliedItems, ...taskItems]}
          anchor={
            <Button
              size="sm"
              icon={<IconEllipsisOutline16 />}
              aria-label="More Agent actions"
              title="More"
              disabled={rechecking}
              aria-haspopup="menu"
              aria-expanded={open && !rechecking}
              onClick={() => setOpen(!open)}
            />
          }
          onClose={() => setOpen(false)}
          onSelect={(id) => {
            setOpen(false);
            if (rechecking) return;
            if (id === 'deletion-status') onViewDeletionStatus?.();
            else if (id === 'view_environment') onReviewEnvironment?.();
            else if (id === 'environment-progress') onOpenProgress?.();
            else if (
              id === 'stop_agent' ||
              id === 'delete_agent' ||
              id === 'delete_sandbox' ||
              id === OPEN_SANDBOX_TO_RESUME ||
              id === OPEN_RUNTIME_UPDATE ||
              id === 'export_history' ||
              id === 'export_retained_conversation'
            )
              onMoreAction?.(id);
            else {
              const item = suppliedItems.find((entry) => entry.id === id);
              if (item && !('type' in item) && item.href !== undefined)
                window.location.assign(item.href);
              else onMenuSelect?.(id);
            }
          }}
        />
      </div>
    </AgentToolbarFrame>
  );
}
