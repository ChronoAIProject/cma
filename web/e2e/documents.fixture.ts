import type { Page } from '@playwright/test';
import { LocalStartup } from './agent-startup-fixtures';
export const documentId = `doc_${'a'.repeat(32)}`;
export const initialMarkdown = `# Product brief\n\nA **clear** document with *context* and [a source](https://example.test).\n\n- [x] Research complete\n- [ ] Review findings\n\n| Milestone | Owner |\n| --- | --- |\n| Release | CMA |\n\n[font family="serif"]A thoughtful serif note.[/font] [date value="2026-10-22"]\n\n:::details {open=true}\n\n:::detailsSummary\n\nMore information\n\n:::\n\n:::detailsContent\n\nUseful hidden context.\n\n:::\n\n:::\n\n\`\`\`mermaid\nflowchart LR\n A[Research] --> B[Share]\n\`\`\`\n\nReady for edits.\n`;
/** The status beside the title that says whether the document is saved. */
export const saveStatus = (page: Page) =>
  page.getByRole('status').filter({
    hasText: /^(Saving…|Version changed|Save not confirmed|Unsaved changes|Saved)/,
  });
export class LocalDocuments {
  readonly boundary = new LocalStartup();
  markdown = initialMarkdown;
  document = {
    id: documentId,
    owner_subject: 'local-owner',
    title: 'Product brief',
    revision: 3,
    source_revision: 1,
    sha256: 'a'.repeat(64),
    size_bytes: 100,
    created_at: '2026-10-22T00:00:00Z',
    updated_at: '2026-10-22T00:00:00Z',
    origin_agent_id: null,
    access: 'owner',
  };
  writes: {
    method: string;
    path: string;
    key: string | undefined;
    body: Record<string, unknown>;
  }[] = [];
  reads: { path: string; query: string; token: string | undefined }[] = [];
  comments: {
    id: string;
    author_subject: string;
    body: string;
    document_revision: number;
    created_at: string;
  }[] = [];
  shares: { subject: string; permission: string; display_name?: string }[] = [];
  links: { id: string; permission: string; created_at: string }[] = [];
  exists = true;
  saveFailures = 0;
  deleteFailures = 0;
  revokeFailures = 0;
  saveGate?: Promise<void>;
  registryDocuments?: readonly LocalDocuments['document'][];
  registryPageSize = 50;
  registryFailures = 0;
  registryGate?: { readonly query: string; readonly wait: Promise<void> };
  async route(page: Page, baseURL: string) {
    await this.boundary.route(page, baseURL);
    await page.route('**/api/v1/documents**', async (route) => {
      const request = route.request();
      const url = new URL(request.url());
      const method = request.method();
      if (method === 'GET' && url.pathname === '/api/v1/documents/quota') return route.fallback();
      const body = method === 'GET' ? {} : (request.postDataJSON() as Record<string, unknown>);
      const reply = (json: unknown, status = 200) => route.fulfill({ status, json });
      if (method !== 'GET')
        this.writes.push({
          method,
          path: url.pathname,
          body,
          key: request.headers()['idempotency-key'],
        });
      else
        this.reads.push({
          path: url.pathname,
          query: url.search,
          token: request.headers()['x-cma-document-share-token'],
        });
      if (url.pathname === '/api/v1/documents') {
        if (method === 'POST') {
          this.exists = true;
          this.markdown = String(body.markdown);
          this.document.title = String(body.title);
          return reply(this.document, 201);
        }
        const scope = url.searchParams.get('scope');
        const query = url.searchParams.get('q') ?? '';
        if (this.registryGate?.query === query) await this.registryGate.wait;
        if (this.registryFailures > 0) {
          this.registryFailures--;
          return reply({ detail: 'Artifacts are unavailable' }, 503);
        }
        const documents = this.registryDocuments ?? (this.exists ? [this.document] : []);
        const matches = documents.filter(
          (document) =>
            (scope !== 'owned' || document.access === 'owner') &&
            (scope !== 'shared' || document.access !== 'owner') &&
            document.title.toLowerCase().includes(query.toLowerCase()),
        );
        const offset = Number(url.searchParams.get('cursor') ?? 0);
        const end = offset + this.registryPageSize;
        return reply({
          items: matches.slice(offset, end),
          next: end < matches.length ? String(end) : null,
        });
      }
      if (!this.exists) return reply({ code: 'document_not_found' }, 404);
      if (url.pathname.endsWith('/source'))
        return reply({
          id: this.document.id,
          revision: this.document.source_revision,
          markdown: this.markdown,
        });
      if (url.pathname.endsWith('/comments')) {
        if (method === 'POST') {
          const comment = {
            id: 'comment_1',
            author_subject: 'local-owner',
            body: String(body.body),
            document_revision: this.document.source_revision,
            created_at: this.document.created_at,
          };
          this.comments.push(comment);
          this.document.revision++;
          return reply({ document: this.document, comment }, 201);
        }
        return reply({ items: this.comments, next: null });
      }
      if (url.pathname.endsWith('/share-recipients')) {
        const recipient = { subject: 'Reviewer-A', display_name: 'Local Reviewer' };
        const search = url.searchParams.get('q')?.trim().toLowerCase();
        return reply(
          search && recipient.display_name.toLowerCase().includes(search) ? [recipient] : [],
        );
      }
      if (url.pathname.endsWith('/shares')) return reply(this.shares);
      if (url.pathname.includes('/shares/')) {
        if (method === 'DELETE') {
          if (this.revokeFailures > 0) {
            this.revokeFailures--;
            return reply({ code: 'document_unavailable' }, 503);
          }
          if (body.expected_revision !== this.document.revision)
            return reply({ code: 'document_revision_conflict' }, 409);
          const subject = decodeURIComponent(url.pathname.split('/').pop()!);
          const remaining = this.shares.filter((share) => share.subject !== subject);
          if (remaining.length === this.shares.length)
            return reply({ code: 'document_not_found' }, 404);
          this.shares = remaining;
          this.document.revision++;
          return reply(this.document);
        }
        this.shares.push({
          subject: decodeURIComponent(url.pathname.split('/').pop()!),
          permission: String(body.permission),
        });
        this.document.revision++;
        return reply(this.document);
      }
      if (url.pathname.endsWith('/share-links')) {
        if (method === 'POST') {
          const link = {
            id: 'link_1',
            permission: String(body.permission),
            created_at: this.document.created_at,
          };
          this.links.push(link);
          this.document.revision++;
          return reply({ document: this.document, link });
        }
        return reply(this.links);
      }
      if (url.pathname.includes('/share-links/') && method === 'DELETE') {
        if (body.expected_revision !== this.document.revision)
          return reply({ code: 'document_revision_conflict' }, 409);
        const id = decodeURIComponent(url.pathname.split('/').pop()!);
        const remaining = this.links.filter((link) => link.id !== id);
        if (remaining.length === this.links.length)
          return reply({ code: 'document_not_found' }, 404);
        this.links = remaining;
        this.document.revision++;
        return reply(this.document);
      }
      if (url.pathname === `/api/v1/documents/${this.document.id}`) {
        if (method === 'DELETE') {
          if (this.deleteFailures > 0) {
            this.deleteFailures--;
            return reply({ code: 'document_unavailable' }, 503);
          }
          if (body.expected_revision !== this.document.revision)
            return reply({ code: 'document_revision_conflict' }, 409);
          this.exists = false;
          this.document.revision++;
          return reply({
            id: this.document.id,
            revision: this.document.revision,
            deleted_at: this.document.updated_at,
          });
        }
        if (method === 'PATCH') {
          await this.saveGate;
          if (this.saveFailures > 0) {
            this.saveFailures--;
            return reply({ detail: 'Save could not be confirmed' }, 503);
          }
          if (body.expected_revision !== this.document.revision)
            return reply({ detail: 'Revision conflict' }, 409);
          this.document.revision++;
          this.document.source_revision = this.document.revision;
          this.document.title = String(body.title);
          this.markdown = String(body.markdown);
        }
        return reply(this.document);
      }
      return reply({ detail: 'Unexpected local document route' }, 404);
    });
  }
}
