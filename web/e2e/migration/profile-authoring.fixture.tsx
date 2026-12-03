import { createClient } from '@cma/client';
import { createRoot } from 'react-dom/client';
import { QueryClientProvider } from '@tanstack/react-query';
import { createProfileViewsClient } from '../../src/api/profiles';
import { createQueryClient } from '../../src/data/queryClient';
import { ProfileViews } from '../../src/profiles/ProfileViews';
import '../../src/styles/tokens.css';
import '../../src/styles/design-platform.css';
import '../../src/styles/effects-typography.css';
import '../../src/styles/scrollbar.css';
import '../../src/styles/base.css';
import '../../src/styles/components.css';

const kind = new URLSearchParams(location.search).get('kind');
const root = document.getElementById('root');
if (!root || (kind !== 'agent' && kind !== 'workspace' && kind !== 'sandbox'))
  throw new Error('Select a profile kind for the fixture.');

createRoot(root).render(
  <QueryClientProvider client={createQueryClient()}>
    <ProfileViews
      client={createProfileViewsClient(createClient())}
      route={{ kind: 'profile', profileKind: kind, profileId: 'new' }}
      viewerId="local-author"
      onNavigate={() => {}}
    />
  </QueryClientProvider>,
);
