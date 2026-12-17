import type { AgentDetail, SandboxEvent } from '../api/types';
import { AgentMascot } from '../brand/AgentMascot';
import { ProvisioningProgress } from '../sandbox/ProvisioningProgress';
import { agentProgress } from '../sandbox/progress';
import { StateDot } from '../ui/StateDot';
import type { AgentController } from './controller';
import './AgentStatusPanel.css';

export function agentPreparation(detail: AgentDetail, events: readonly SandboxEvent[] = []) {
  const steps = agentProgress(detail, events);
  const preparing = detail.status === 'starting' || steps.some((step) => step.status !== 'Done');
  const failed = detail.failure !== undefined || (preparing && detail.status === 'failed');
  return preparing || failed ? { steps, failed } : undefined;
}

export function AgentStatusPanel({
  detail,
  preparation,
  observation,
}: {
  readonly detail: AgentDetail;
  readonly preparation: NonNullable<ReturnType<typeof agentPreparation>>;
  readonly observation: AgentController['progressObservation'];
}) {
  const { steps, failed } = preparation;
  const observed = observation?.sandbox.id === detail.sandbox.id ? observation : undefined;
  const uncertain = observed === undefined || observed.stale;
  const title = failed
    ? 'Agent needs attention'
    : uncertain
      ? 'We can’t confirm setup progress'
      : 'Getting its cloud computer ready';
  return (
    <section
      className="agent-status-panel"
      aria-label="Agent preparation"
      data-layout={!uncertain && !failed ? 'preparing' : 'compact'}
    >
      <AgentMascot
        visual={{ action: failed ? 'failed' : uncertain ? 'idea' : 'preparing', label: title }}
        size={!uncertain && !failed ? 96 : 48}
        decorative
      />
      <div className="agent-status-panel__body">
        <div aria-live="polite">
          <h2>{title}</h2>
          <p className="agent-status-panel__state">
            <StateDot state={failed ? 'error' : uncertain ? 'neutral' : 'ongoing'} />
            {failed
              ? 'Setup needs attention'
              : uncertain
                ? 'Last confirmed: Preparing'
                : 'Preparing'}
          </p>
          {uncertain ? (
            <p>The latest state is unavailable. This does not confirm that the task failed.</p>
          ) : null}
          {!failed && !uncertain ? (
            <p>Setup progress will appear here as it is confirmed.</p>
          ) : null}
          {observed?.observedAt && Number.isFinite(Date.parse(observed.observedAt)) ? (
            <p className="agent-status-panel__time">
              Environment last checked:{' '}
              <time dateTime={observed.observedAt}>
                {new Date(observed.observedAt).toLocaleTimeString()}
              </time>
            </p>
          ) : null}
        </div>
        <details className="agent-status-panel__details">
          <summary>Setup details</summary>
          <ProvisioningProgress
            title="Recorded setup progress"
            steps={steps}
            failure={detail.failure}
          />
        </details>
      </div>
    </section>
  );
}
