import '../../styles/app.css';
import { createRoot } from 'react-dom/client';
import { createDraftsStore } from '../../state/drafts';
import { FoundationExample } from './formFoundation.fixture';

const target = document.getElementById('root');
if (!target) throw new Error('Missing form fixture root.');
const store = createDraftsStore('fixture-owner');
createRoot(target).render(
  new URLSearchParams(location.search).has('two-forms') ? (
    <>
      <section aria-label="First draft">
        <FoundationExample store={store} scope="first" />
      </section>
      <section aria-label="Second draft">
        <FoundationExample store={store} scope="second" />
      </section>
    </>
  ) : (
    <FoundationExample store={store} />
  ),
);
