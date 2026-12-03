import { useState } from 'react';
import { createRoot } from 'react-dom/client';
import type { EventWorkerProfileInput, EventWorkerProfileRecord } from '@cma/client';
import corpus from '../../../../api/crates/layer1-public/tests/fixtures/public-contract/event-worker-profiles.json';
import { creationClient } from '../../test/creation';
import { requestNavigation } from '../../routing/navigationGuard';
import { routePath } from '../../routing/routes';
import { EventWorkerEditor } from './Editor';

const record = corpus.cases[0]!.response.body as unknown as EventWorkerProfileRecord;
const profiles = creationClient();
const client = {
  get: async () => record,
  create: async (source: EventWorkerProfileInput) => ({ ...record, source }),
  update: async () => record,
  retire: async () => record,
};

function Fixture() {
  const [saved, setSaved] = useState(false);
  return saved ? (
    <p>Worker profile saved</p>
  ) : (
    <EventWorkerEditor
      client={client}
      profiles={profiles}
      profileId="new"
      viewerId="fixture-owner"
      onNavigate={(route) =>
        requestNavigation({ url: routePath(route), state: null }, () => setSaved(true))
      }
    />
  );
}

createRoot(document.getElementById('root')!).render(<Fixture />);
