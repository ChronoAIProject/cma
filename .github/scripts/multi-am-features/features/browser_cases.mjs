import {retentionBrowser} from './retention_browser.mjs';
import {createDocumentAfterLostReply} from './document_creation_browser.mjs';
import {documentEditAndConflict} from './document_edit_browser.mjs';
import {documentFormat} from './document_format_browser.mjs';
import {documentLinkBrowser} from './document_link_browser.mjs';
import {documentBrowse} from './document_browse_browser.mjs';
import {documentPeople} from './document_people_browser.mjs';
import {documentCommentBrowser} from './document_comment_browser.mjs';
import {openPreparedBrowser} from '../prepared_browser.mjs';
import {rateLimitEvidence, retainFailure, withRestoration} from '../failure.mjs';
import {accountAppearance, accountBuildVersion, accountDocumentation, accountSignIn, accountSignOut,
  accountTextSize, accountOperationsDenied, gatewayDocumentation, gatewayNavigation, legacyNavigation} from './account_browser.mjs';
import {taskDraft, taskNavigation} from './task_navigation.mjs';

export function createBrowserCases({config, user, admin, record, currentPhase}) {
  let activeBrowserCase;
  async function withBrowser(am_origins, run, name) {
    const browser = await openPreparedBrowser({...config, am_origins, observeBrowserRateLimit(am, evidence) {
      if (activeBrowserCase?.am === am) activeBrowserCase.rateLimit ??= evidence;
    }});
    let outcome;
    await withRestoration(async () => { outcome = await run(browser); }, () => browser.close(),
      (stage, error) => retainFailure(config.output_dir, stage, error, {case: name}));
    return outcome;
  }

  async function browserCase(am, iteration, name, run) {
    const start = performance.now();
    const row = {case: name, phase: currentPhase(), iteration, ams: [am], real_browser: true, verdict: 'RUNNING'};
    const observation = {am};
    activeBrowserCase = observation;
    try { await run(row); row.verdict = 'PASS'; }
    catch (error) {
      row.verdict = 'FAIL';
      row.browser_failure = error?.name === 'TimeoutError' ? 'timeout' : 'assertion_or_transport_error';
      if (error?.response?.status === 429) {
        const {timing, retry_after: after, body} = error.response;
        row.rate_limit = rateLimitEvidence(timing?.method, timing?.route, after, body?.code, timing?.am);
      } else if (observation.rateLimit) {
        row.rate_limit = observation.rateLimit;
      }
      throw error;
    }
    finally {
      activeBrowserCase = undefined;
      row.elapsed_ms = performance.now() - start;
      await record(row);
    }
  }

  async function sharedBrowserCases(ams, witness) {
    const cases = [['user.account_appearance', accountAppearance], ['user.account_text_size', accountTextSize],
      ['user.account_build_version', page => accountBuildVersion(page, config.expected_api_source)],
      ['user.navigation_admin_denied', page => accountOperationsDenied(page, config.owner_id)],
      ['user.account_documentation', page => accountDocumentation(page, witness.agentId)],
      ['user.navigation_legacy_routes', legacyNavigation],
      ['user.navigation_tasks', page => taskNavigation(page, witness)],
      ['user.navigation_eg_transition', page => gatewayNavigation(page, witness, config.owner_id)],
      ['user.task_draft', page => taskDraft(page, witness, {owner: config.owner_id,
        recipient: 'native-am-fixture-admin', recipientCookie: config.recipient_browser_session_cookie})]];
    if (config.eg_origin) cases.push(['eg.public_documentation', gatewayDocumentation]);
    await withBrowser(ams, async browser => {
      const privateDocuments = {};
      for (let iteration = 1; iteration <= 3; iteration++) {
        for (const am of ['a', 'b']) {
          await browser.forIngress(am, async ({page}) => {
            for (const [name, run] of cases) {
              await browserCase(am, iteration, name, () => run(page));
            }
            await browserCase(am, iteration, 'admin.settings_retention_browser', row => retentionBrowser({
              page, admin, ingress: am, observation: row.retention = {}, ownerId: config.owner_id, adminId: 'native-am-fixture-admin',
              adminCookie: config.recipient_browser_session_cookie,
              recordFailure: (stage, error) => retainFailure(config.matrix_output, stage, error,
                {case: 'admin.settings_retention_browser', phase: currentPhase(), iteration}),
            }));
            let document;
            await browserCase(am, iteration, 'user.documents_browser_create_after_lost_reply', async () => {
              document = await createDocumentAfterLostReply({page, ingress: am, user, ownerId: config.owner_id});
            });
            await browserCase(am, iteration, 'user.documents_browser_edit_and_conflict', () =>
              documentEditAndConflict({page, ingress: am, user, document}));
            await browserCase(am, iteration, 'user.documents_browser_people_sharing', () => documentPeople({
              page, ingress: am, owner: user, recipient: admin, documentId: document.id, recipientId: 'native-am-fixture-admin',
              recordFailure: (stage, error) => retainFailure(config.matrix_output, stage, error,
                {case: 'user.documents_browser_people_sharing', phase: currentPhase(), iteration}),
            }));
            if (iteration === 1) await browserCase(am, iteration, 'user.documents_browser_comment', () =>
              documentCommentBrowser({page, user, ingress: am, documentId: document.id, ownerId: config.owner_id,
                recordFailure: (stage, error) => retainFailure(config.matrix_output, stage, error,
                  {case: 'user.documents_browser_comment', phase: currentPhase(), iteration})}));
            if (iteration === 1) await browserCase(am, iteration, 'user.documents_browser_format', () =>
              documentFormat({page, ingress: am, user, documentId: document.id,
                recordFailure: (stage, error) => retainFailure(config.matrix_output, stage, error,
                  {case: 'user.documents_browser_format', phase: currentPhase(), iteration})}));
            if (iteration === 1) privateDocuments[am] = document.id;
            if (iteration === 2) await browserCase(am, iteration, 'user.documents_browser_link_sharing', () =>
              documentLinkBrowser({page, ingress: am, owner: user, recipient: admin, ownerId: config.owner_id,
                recipientId: 'native-am-fixture-admin', recipientCookie: config.recipient_browser_session_cookie,
                documentId: document.id, privateDocumentId: privateDocuments[am],
                recordFailure: (stage, error) => retainFailure(config.matrix_output,
                  stage, error, {case: 'user.documents_browser_link_sharing', phase: currentPhase(), iteration})}));
            await browserCase(am, iteration, 'user.documents_browser_browse', () => documentBrowse({page, ingress: am,
              user, admin, ownerId: config.owner_id, recordFailure: (stage, error) =>
                retainFailure(config.matrix_output, stage, error, {case: 'user.documents_browser_browse', phase: currentPhase(), iteration})}));
          });
          await browser.forIngress(am, async ({page}) => {
            const peer = am === 'a' ? 'b' : 'a';
            await browserCase(am, iteration, 'user.account_sign_in', () => accountSignIn(page, config.owner_id));
            await browserCase(am, iteration, 'user.account_sign_out', () => accountSignOut(page, ams[peer], config.host));
          }, {freshSession: true});
        }
      }
    }, 'account_browser');
  }

  return {withBrowser, browserCase, sharedBrowserCases};
}
