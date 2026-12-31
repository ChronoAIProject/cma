import { Suspense, useState, type ComponentProps } from 'react';
import type { AgentDetail } from '../api/types';
import { useCmaClient } from '../api/context';
import { lazyRoute } from '../routing/lazyRoute';
import { Modal } from '../ui/Modal';
import { AsyncStatus } from '../ui/AsyncStatus';
import { AgentHeader } from './AgentHeader';
import { usePromptAvailability } from '../data/agentAuxiliary/promptAvailability';
import { hasRetainedPromptIntent } from '../state/retainedPrompt';
import { statusLabel } from '../vocabulary/status';

const AgentShareLinksDialog = lazyRoute(() =>
  import('../resources/AgentShareLinksDialog').then(({ AgentShareLinksDialog }) => ({
    default: AgentShareLinksDialog,
  })),
);
const AgentPreferencesDialog = lazyRoute(() =>
  import('./AgentPreferencesDialog').then(({ AgentPreferencesDialog }) => ({
    default: AgentPreferencesDialog,
  })),
);
const SkillsSettings = lazyRoute(() =>
  import('./SkillsSettings').then(({ SkillsSettings }) => ({ default: SkillsSettings })),
);

/** Owner-only tools reuse the same public authorization for the conversation. */
export function OwnerAgentHeader({
  detail,
  readOnly,
  rechecking = false,
  busy = false,
  requestPending = false,
  historyIncomplete = false,
  actionsBusy = false,
  onTitleUpdated,
  ...header
}: Omit<ComponentProps<typeof AgentHeader>, 'readOnly' | 'onShare' | 'ownerLayout'> & {
  readonly detail: AgentDetail;
  readonly readOnly: boolean;
  readonly busy?: boolean;
  readonly requestPending?: boolean;
  readonly historyIncomplete?: boolean;
  readonly actionsBusy?: boolean;
  readonly onTitleUpdated?: (title: string) => void;
}) {
  const client = useCmaClient();
  const source = detail.workspace.source;
  const repository =
    (!readOnly || rechecking) &&
    (!header.accessUncertain || rechecking) &&
    source &&
    source.type !== 'empty' &&
    URL.canParse(source.url)
      ? new URL(source.url).pathname.replace(/^\/|\.git$/g, '')
      : undefined;
  const configReason = agentConfigurationReason({
    status: header.status,
    sandboxStatus: header.parentSandbox?.status,
    requestPending,
    historyIncomplete,
    busy: busy || actionsBusy,
  });
  const configBusy = configReason !== undefined;
  const [menuOpen, setMenuOpen] = useState(false);
  const canInspectPrompt = () =>
    !readOnly &&
    !!header.viewerId &&
    !!client.readAgentPreferences &&
    hasRetainedPromptIntent(header.viewerId, detail.id);
  const canReviewPrompt = menuOpen && canInspectPrompt();
  const promptReason = usePromptAvailability(
    client,
    detail.id,
    header.viewerId,
    menuOpen &&
      !readOnly &&
      !configBusy &&
      !!client.readAgentPreferences &&
      !!client.updateAgentPreferences,
  );
  const [dialog, setDialog] = useState<'share' | 'skills' | 'rename' | 'prompt'>();
  // After the first open, keep the dialog mounted so a dismissed share write
  // or revocation can still be confirmed on reopening.
  const shareScope = JSON.stringify([header.viewerId, detail.id]);
  const [visitedShare, setVisitedShare] = useState<string>();
  return (
    <>
      <AgentHeader
        {...header}
        ownerLayout={detail.firstMessage?.purpose === 'task' ? 'task' : 'agent'}
        parentSandbox={readOnly && !rechecking ? undefined : header.parentSandbox}
        rechecking={rechecking}
        accessUncertain={header.accessUncertain && !rechecking}
        repository={repository}
        branch={repository ? detail.worktree.branch : undefined}
        readOnly={readOnly && !header.accessUncertain}
        onActionsOpenChange={setMenuOpen}
        onShare={
          (readOnly && !rechecking) || !client.resourceViews
            ? undefined
            : () => {
                setVisitedShare(shareScope);
                setDialog('share');
              }
        }
        menu={[
          {
            id: 'rename-agent',
            label: 'Rename',
            disabled:
              readOnly ||
              !client.readAgentPreferences ||
              !client.updateAgentPreferences ||
              actionsBusy,
            reason: readOnly
              ? 'Only the task owner can rename it.'
              : !client.readAgentPreferences || !client.updateAgentPreferences
                ? 'Task preferences are unsupported by this client.'
                : actionsBusy
                  ? 'Another action is still being confirmed.'
                  : undefined,
          },
          {
            id: 'update-prompt',
            label: 'Update system prompt',
            disabled:
              readOnly ||
              !client.readAgentPreferences ||
              (!canReviewPrompt &&
                (!client.updateAgentPreferences || configBusy || promptReason !== undefined)),
            reason: readOnly
              ? 'Only the task owner can update its system prompt.'
              : canReviewPrompt
                ? 'Review the pending system prompt change. New changes remain blocked until it is resolved.'
                : !client.readAgentPreferences || !client.updateAgentPreferences
                  ? 'Task preferences are unsupported by this client.'
                  : (configReason ?? promptReason),
          },
          {
            id: 'update-skills',
            label: 'Update skills',
            disabled:
              readOnly || !client.readAgentSkills || !client.installAgentSkill || configBusy,
            reason: readOnly
              ? 'Only the task owner can update its skills.'
              : !client.readAgentSkills || !client.installAgentSkill
                ? 'Agent skills are unsupported by this client.'
                : configReason,
          },
          ...(header.menu ?? []),
        ]}
        onMenuSelect={(id) => {
          if (id === 'rename-agent') setDialog('rename');
          else if (id === 'update-prompt') {
            if (!readOnly && (canInspectPrompt() || (!configBusy && promptReason === undefined)))
              setDialog('prompt');
          } else if (id === 'update-skills') setDialog('skills');
          else header.onMenuSelect?.(id);
        }}
      />
      {readOnly || rechecking ? null : (
        <>
          {dialog === 'rename' || dialog === 'prompt' ? (
            <Suspense
              fallback={
                <AsyncStatus className="sr-only" kind="loading" message="Loading task settings" />
              }
            >
              <AgentPreferencesDialog
                agentId={detail.id}
                viewerId={header.viewerId}
                mode={dialog}
                currentTitle={header.title}
                active={dialog === 'prompt' && configBusy}
                onTitleUpdated={onTitleUpdated}
                onClose={() => setDialog(undefined)}
              />
            </Suspense>
          ) : null}
          <Modal
            open={dialog === 'skills'}
            title="Choose skills"
            description="Add skills to this Agent. Each installation uses the version you choose."
            onClose={() => setDialog(undefined)}
          >
            {dialog === 'skills' ? (
              <Suspense fallback={<AsyncStatus kind="loading" message="Loading skills" />}>
                <SkillsSettings
                  agentId={detail.id}
                  viewerId={header.viewerId}
                  active
                  catalogOpen
                  onClose={() => setDialog(undefined)}
                  busy={configBusy}
                />
              </Suspense>
            ) : null}
          </Modal>
        </>
      )}
      {client.resourceViews &&
      visitedShare === shareScope &&
      (!readOnly || header.accessUncertain) ? (
        <Suspense
          fallback={
            <AsyncStatus className="sr-only" kind="loading" message="Loading Agent sharing" />
          }
        >
          <AgentShareLinksDialog
            client={client.resourceViews}
            ownerId={header.viewerId}
            agentId={detail.id}
            open={dialog === 'share'}
            paused={readOnly || rechecking}
            onClose={() => setDialog(undefined)}
          />
        </Suspense>
      ) : null}
    </>
  );
}

function agentConfigurationReason({
  status,
  sandboxStatus,
  requestPending,
  historyIncomplete,
  busy,
}: {
  status: AgentDetail['status'];
  sandboxStatus: AgentDetail['sandbox']['status'] | undefined;
  requestPending: boolean;
  historyIncomplete: boolean;
  busy: boolean;
}): string | undefined {
  if (status === 'paused' && sandboxStatus === 'paused')
    return 'The Sandbox is paused. Resume it before updating Agent settings.';
  if (status === 'working') return 'Wait for the active turn to finish.';
  if (status === 'waiting_approval')
    return 'Resolve the pending approval before updating settings.';
  if (status !== 'ready')
    return `Agent status is ${statusLabel(status)}. Updates require a Ready Agent.`;
  if (requestPending) return 'Wait for the current request to be confirmed.';
  if (historyIncomplete) return 'Wait for conversation history to sync before updating settings.';
  if (busy) return 'Wait until the Agent and its pending actions are idle.';
}
