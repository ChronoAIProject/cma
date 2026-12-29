import '../../src/styles/app.css';
import { createRoot } from 'react-dom/client';
import { ComposerUsage } from '../../src/agent/ComposerUsage';
import { QuickMessages } from '../../src/agent/QuickMessages';
import '../../src/styles/tokens.css';
import '../../src/styles/base.css';
import '../../src/agent/Agent.css';

createRoot(document.getElementById('tooltip-fixture')!).render(
  <>
    <ComposerUsage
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
