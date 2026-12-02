import { createRoot } from 'react-dom/client';
import { createDraftsStore } from '../../state/drafts';
import { FoundationExample } from './formFoundation.fixture';

const target = document.getElementById('root');
if (!target) throw new Error('Missing form fixture root.');
createRoot(target).render(<FoundationExample store={createDraftsStore('fixture-owner')} />);
