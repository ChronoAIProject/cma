import { createRoot } from 'react-dom/client';
import { Composer } from '../../src/agent/Composer';
import '../../src/styles/tokens.css';
import '../../src/styles/base.css';
import '../../src/agent/Agent.css';

createRoot(document.getElementById('composer-fixture')!).render(
  <Composer
    status="ready"
    running={false}
    busy={false}
    inputAvailability={{ allowed: true }}
    onSend={() => {
      throw new Error('Choosing a command must never send the draft.');
    }}
    onStop={() => {
      throw new Error('Dismissing suggestions must never stop the Agent.');
    }}
    availableCommands={[
      { name: 'goal', description: 'Set a goal.' },
      { name: 'status', description: 'Inspect the session.' },
      { name: '$research', description: 'Use the research skill.' },
    ]}
  />,
);
