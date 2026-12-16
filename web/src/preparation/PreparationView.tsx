import { useMemo, useState, type ReactNode, type Ref } from 'react';
import type { CmaWebClient } from '../api/client';
import { AgentMascot } from '../brand/AgentMascot';
import { AgentProvisioningProgress } from '../create/AgentProvisioningProgress';
import { formatProvisioningDuration, provisioningDurationMs } from '../create/agentProvisioning';
import { AsyncStatus } from '../ui/AsyncStatus';
import { focusWhenUnclaimed } from '../ui/focusWhenUnclaimed';
import type { PreparationPresentation } from './preparationPresentation';
import { PreparationMessage } from './PreparationMessage';
import { PreparationDraft, type PreparationDraftValue } from './PreparationDraft';
import { usePreparationClock } from './usePreparationClock';
import type { PreparationDisclosure } from './usePreparationDisclosure';
import './PreparationView.css';
import styles from './PreparationFrame.module.css';

export interface PreparationMotionContext {
  readonly client: CmaWebClient;
  readonly viewerId?: string;
  readonly authEpoch?: number;
  readonly visible?: boolean;
}

interface PreparationMotion extends PreparationMotionContext {
  readonly requestKey?: string;
  readonly agentId?: string;
  readonly incarnation?: string;
}

function EvidenceTime({ value, now }: { readonly value: string; readonly now?: number }) {
  const absolute = new Date(value).toLocaleString();
  const relative = formatProvisioningDuration(provisioningDurationMs(value, now));
  return (
    <time dateTime={value} title={absolute} aria-label={absolute} tabIndex={0}>
      {relative === undefined ? absolute : relative === '0s' ? 'Just now' : `${relative} ago`}
    </time>
  );
}

export function PreparationView({
  model,
  motion,
  message,
  recordedProgress,
  details,
  disclosure,
  actions,
  notices,
  draft,
  titleId,
  focusHeading = false,
  framed = false,
  composerHeight,
  composerRef,
}: {
  readonly model: PreparationPresentation;
  readonly motion?: PreparationMotion;
  readonly message?: string;
  readonly recordedProgress?: ReactNode;
  readonly details?: ReactNode;
  readonly disclosure?: PreparationDisclosure;
  readonly actions?: ReactNode;
  readonly notices?: ReactNode;
  readonly draft?: PreparationDraftValue;
  readonly titleId?: string;
  readonly focusHeading?: boolean;
  readonly framed?: boolean;
  readonly composerHeight?: number;
  readonly composerRef?: Ref<HTMLDivElement>;
}) {
  const { client, viewerId, authEpoch, requestKey, agentId, incarnation, visible } = motion ?? {};
  const scope = useMemo(
    () => ({ client, viewerId, authEpoch, requestKey, agentId, incarnation }),
    [client, viewerId, authEpoch, requestKey, agentId, incarnation],
  );
  const { now, frozen } = usePreparationClock(model, visible !== false);
  const [localOpen, setLocalOpen] = useState(false);
  if (model.started) return null;
  const open = disclosure?.open ?? localOpen;
  const hasProgress = Boolean(model.operation || recordedProgress);
  const showReceipt = model.accepted && (model.operation !== undefined || !recordedProgress);
  const mascot = (
    <span inert={visible === false || undefined}>
      <AgentMascot
        visual={model.visual}
        size={48}
        decorative
        playback={{ scope, enabled: model.animate && Boolean(viewerId) }}
      />
    </span>
  );
  return (
    <section
      className={framed ? `preparation ${styles.frame}` : 'preparation'}
      data-preparation-frame={framed || undefined}
      aria-label="Task preparation"
    >
      <header
        className={framed ? `${styles.taskHeader} ${styles.setupHeader}` : 'preparation__header'}
        data-agent-toolbar={framed ? '' : undefined}
      >
        {framed ? mascot : null}
        <h1
          id={titleId}
          tabIndex={focusHeading ? -1 : undefined}
          ref={focusHeading ? focusWhenUnclaimed : undefined}
        >
          {model.title}
        </h1>
      </header>
      <div className={styles.body}>
        <div className={styles.column} data-preparation-column="">
          {message !== undefined ? <PreparationMessage text={message} /> : null}
          <div className="preparation__hero">
            {!framed ? mascot : null}
            {open && hasProgress ? (
              <div>
                <h2>{model.headline}</h2>
              </div>
            ) : (
              <AsyncStatus live="polite">
                <h2>{model.headline}</h2>
              </AsyncStatus>
            )}
          </div>
          {model.error ? (
            <p className="preparation__error" role="alert">
              {model.error}
            </p>
          ) : null}
          {notices}
          {actions ? <div className="preparation__actions">{actions}</div> : null}
          {details || hasProgress || showReceipt ? (
            <details
              ref={disclosure?.detailsRef}
              className="preparation__details"
              open={open}
              onToggle={(event) => (disclosure?.setOpen ?? setLocalOpen)(event.currentTarget.open)}
            >
              <summary>Setup details</summary>
              <div hidden={!open}>
                {showReceipt ? (
                  <p>
                    Request accepted
                    {model.acceptedAt ? (
                      <>
                        {' '}
                        <EvidenceTime value={model.acceptedAt} now={now} />
                      </>
                    ) : null}
                  </p>
                ) : null}
                {model.stage === 'preparing' && model.cloudComputerReady ? (
                  <p>Cloud computer ready</p>
                ) : null}
                {model.progressAt ? (
                  <p>
                    Last progress <EvidenceTime value={model.progressAt} now={now} />
                  </p>
                ) : null}
                {model.operation ? (
                  <AgentProvisioningProgress
                    receipt={model.receipt}
                    operation={model.operation}
                    task={{
                      now,
                      frozen,
                      atLastUpdate: model.timing.atLastUpdate,
                      recordedFinish: model.timing.recordedFinish,
                      stage: model.stage,
                      label: model.label,
                      phaseHistoryUnavailable: false,
                    }}
                  />
                ) : (
                  recordedProgress
                )}
                {details}
              </div>
            </details>
          ) : null}
        </div>
      </div>
      <div className={styles.footer}>
        {draft ? (
          <PreparationDraft
            draft={draft}
            stopped={model.stage === 'failed'}
            framed={framed}
            boxRef={composerRef}
          />
        ) : framed ? (
          <div
            inert
            aria-hidden="true"
            className={styles.emptyDraft}
            data-preparation-composer=""
            style={{ blockSize: composerHeight || undefined }}
          />
        ) : null}
      </div>
    </section>
  );
}
