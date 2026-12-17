import { Skeleton, SkeletonRows } from '../ui/Skeleton';
import { AgentToolbarFrame } from './AgentToolbarFrame';
import headerStyles from './AgentHeader.module.css';
import './Agent.css';
import './AgentSurfaceStates.css';

export function AgentOpening() {
  return (
    <section className="agent-surface agent-surface--loading" aria-busy="true">
      <AgentToolbarFrame
        ownerLayout
        identity={
          <>
            <span aria-hidden="true" />
            <h1 className="sr-only">Opening task</h1>
            <div className={headerStyles.titlePlacement} aria-hidden="true">
              <Skeleton width="8rem" />
            </div>
          </>
        }
      />
      <div className="agent-loading">
        <SkeletonRows rows={4} label="Opening your agent" />
      </div>
    </section>
  );
}
