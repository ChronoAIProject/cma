import { Component, type ReactNode } from 'react';
import { AgentDetailFailure } from './AgentDetailFailure';

/** Isolate a detail subtree failure so the Agent Manager shell stays usable. */
export class AgentDetailBoundary extends Component<{
  readonly children: ReactNode;
  readonly onRetry: () => void;
  readonly onBack: () => void;
}> {
  state = { failed: false };

  static getDerivedStateFromError() {
    return { failed: true };
  }

  render() {
    return this.state.failed ? (
      <AgentDetailFailure
        onBack={this.props.onBack}
        onRetry={() => {
          this.props.onRetry();
          this.setState({ failed: false });
        }}
      />
    ) : (
      this.props.children
    );
  }
}
