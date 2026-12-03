import { createRoot } from 'react-dom/client';
import { ContextRing } from '../../src/agent/ContextRing';
import { QuickMessages } from '../../src/agent/QuickMessages';
import '../../src/styles/tokens.css';
import '../../src/styles/base.css';
import '../../src/agent/Agent.css';

createRoot(document.getElementById('tooltip-fixture')!).render(
  <>
    <ContextRing
      usage={{
        agentId: 'fixture',
        throughSeq: 1,
        inputTokens: 9,
        outputTokens: 2,
        contextUsed: 9,
        contextWindow: 100,
      }}
    />
    <QuickMessages
      messages={[
        {
          name: 'Summarize plan',
          description: 'Summarize the current plan.',
          text: 'Summarize the current plan.',
        },
      ]}
      disabled={false}
      onSend={() => {
        throw new Error('The tooltip must leave the draft untouched.');
      }}
    />
  </>,
);
