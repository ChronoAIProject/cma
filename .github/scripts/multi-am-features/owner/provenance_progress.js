(async () => {
  const controlId = 'agent-provenance-v1';
  const progress = d.agent_provenance_progress;
  const claimHold = 'waitAfterCommandFinishesExecution';
  const pristine = {_id: controlId, protocol: 1, phase: 'ready', revision: 0, owner: null,
    cursor: null, last_receipt: null, 'counts.scanned': 0};
  const now = new Date();
  if (scope.action === 'defer') {
    const deferred = await progress.updateOne({...pristine, next_sweep_at: new Date(0)},
      {$set: {next_sweep_at: new Date(now.getTime() + 2 * 60 * 60 * 1000)}});
    print(JSON.stringify({deferred: deferred.modifiedCount === 1}));
    return;
  }

  const {action, agentId, sandboxId, operationId, app, unknown} = scope;
  const owner = 'native-am-fixture-owner';
  const sha = value => require('crypto').createHash('sha256').update(value).digest('hex');
  const sameTransaction = command => command?.lsid?.id && command.txnNumber != null && command.autocommit === false;
  const transaction = command => [command.lsid.id, command.txnNumber].map(String).join(':');
  const targetRead = command => sameTransaction(command) && command.aggregate === 'agents'
    && command.$db === d.getName() && command.pipeline?.[0]?.$match?._id === agentId
    && command.pipeline.some(stage => stage.$lookup?.from === 'agent_creation_provenance'
      && stage.$lookup.as === 'creation' && stage.$lookup.pipeline?.[0]?.$match?._id === agentId);
  const claim = command => {
    const query = command?.query;
    const set = command?.update?.[0]?.$set;
    return sameTransaction(command) && command.findAndModify === progress.getName()
      && command.$db === d.getName() && query?._id === controlId
      && Number(query.protocol) === 1 && typeof query.run === 'string' && query.run.length > 0
      && query.revision != null && Number.isSafeInteger(Number(query.revision)) && Number(query.revision) >= 0
      && query.fence != null && Number.isSafeInteger(Number(query.fence)) && Number(query.fence) >= 0
      && command.new === true && typeof set?.owner?.$literal === 'string'
      && set.revision?.$add?.[0] === '$revision' && Number(set.revision.$add[1]) === 1;
  };

  async function logs() {
    const result = await admin.runCommand({getLog: 'global'});
    if (result.ok !== 1) throw Error('provenance_progress_profile_log_failed');
    return result.log.map(line => EJSON.parse(line)).filter(row => row.msg === 'Slow query'
      && row.attr?.appName === app).map(row => row.attr);
  }

  async function claimedTransaction(command) {
    // The global log is shared by both Managers and can evict a successful
    // claim while the aggregate is still waiting. Read the filtered profiler.
    const matches = await d.getCollection('system.profile').find({
      appName: app, 'command.findAndModify': progress.getName(),
      'command.lsid': command.lsid, 'command.txnNumber': command.txnNumber,
      nMatched: 1, nModified: 1,
    }, {command: 1}).limit(2).toArray();
    const [row] = matches;
    return matches.length === 1 && claim(row.command) ? row.command : null;
  }

  async function heldClaims() {
    const held = (await admin.aggregate([
      {$currentOp: {allUsers: true}},
      {$match: {active: true, appName: app, failpointMsg: claimHold,
        'command.findAndModify': progress.getName(), 'command.autocommit': false}},
      {$limit: 3},
    ]).toArray());
    if (held.length > 2 || held.some(row => !claim(row.command))) {
      throw Error('provenance_progress_claim_candidates_unbound');
    }
    const candidates = held.map(({command, opid}) => ({
      transaction_sha256: sha(transaction(command)),
      operation_sha256: sha(String(opid) + ':' + transaction(command)),
    })).sort((a, b) => a.transaction_sha256.localeCompare(b.transaction_sha256));
    if (new Set(candidates.map(row => row.transaction_sha256)).size !== candidates.length) {
      throw Error('provenance_progress_claim_candidates_unbound');
    }
    return candidates;
  }

  async function unmatchedClaim(digest) {
    const rows = await d.getCollection('system.profile').find({
      appName: app, 'command.findAndModify': progress.getName(),
      nMatched: 0, nModified: 0,
    }, {command: 1}).limit(16).toArray();
    return rows.length < 16
      && rows.filter(({command}) => claim(command) && sha(transaction(command)) === digest).length === 1;
  }

  if (action === 'arm_claim' || action === 'stop_claim') {
    const enable = action === 'arm_claim';
    const configured = await admin.runCommand({configureFailPoint: claimHold, mode: enable ? 'alwaysOn' : 'off',
      ...(enable ? {data: {ns: d.getName() + '.' + progress.getName(), commands: ['findAndModify']}} : {})});
    if (configured.ok !== 1) throw Error('provenance_progress_claim_hold_not_configured');
    print(JSON.stringify({configured: enable}));
    return;
  }

  if (action === 'verify') {
    const candidates = new Set(scope.claims.map(row => row.transaction_sha256));
    const aborted = (await logs()).filter(row => row.errCode === 112 && sameTransaction(row.command)
      && row.command.update === 'agents' && row.command.$db === d.getName()
      && candidates.has(sha(transaction(row.command))));
    let exact = false;
    if (aborted.length === 1 && await claimedTransaction(aborted[0].command)) {
      const {lsid, txnNumber} = aborted[0].command;
      const reads = await d.getCollection('system.profile').find({
        appName: app, 'command.aggregate': 'agents', 'command.lsid': lsid,
        'command.txnNumber': txnNumber, nreturned: 1,
      }, {command: 1}).limit(2).toArray();
      exact = reads.length === 1 && targetRead(reads[0].command);
    }
    const proven = exact ? sha(transaction(aborted[0].command)) : null;
    // A failed comparison also pauses after command execution. Qualify the
    // winner after release, when the profiler records actual write outcomes.
    for (const candidate of candidates) {
      if (candidate !== proven && !await unmatchedClaim(candidate)) exact = false;
    }
    print(JSON.stringify({aborted: exact, ...(exact ? {transaction_sha256: proven} : {})}));
    return;
  }

  if (!unknown && (action === 'sample' || action === 'release')) {
    const claims = await heldClaims();
    if (action === 'release') {
      if (!claims.length || JSON.stringify(claims) !== JSON.stringify(scope.claims)) {
        throw Error('provenance_progress_claim_changed');
      }
      const stopped = await admin.runCommand({configureFailPoint: claimHold, mode: 'off'});
      if (stopped.ok !== 1) throw Error('provenance_progress_claim_hold_not_released');
      print(JSON.stringify({released: true}));
    } else {
      print(JSON.stringify({claims}));
    }
    return;
  }

  if (action === 'sample') {
    const operations = await admin.aggregate([
      {$currentOp: {allUsers: true}},
      {$match: {active: true, appName: app, 'command.$db': d.getName(),
        'command.aggregate': 'agents', 'command.autocommit': false}},
      {$limit: 16},
    ]).toArray();
    const targets = [];
    const matchingReads = operations.filter(({command}) => targetRead(command));
    for (const operation of matchingReads) {
      const claimed = await claimedTransaction(operation.command);
      if (claimed) targets.push({operation, claimRevision: Number(claimed.query.revision)});
    }
    if (targets.length > 1) throw Error('provenance_progress_multiple_held_reads');
    const held = targets[0]?.operation;
    const identity = held ? transaction(held.command) : null;
    print(JSON.stringify({transaction_sha256: held ? sha(String(held.opid) + ':' + identity) : null,
      commit_transaction_sha256: identity ? sha(identity) : null,
      ...(held ? {claim_revision: targets[0].claimRevision} : {})}));
    return;
  }

  const successfulCounts = {'counts.scanned': 1, 'counts.recorded': 1,
    'counts.retained': 0, 'counts.skipped': 0, 'counts.errors': 0};
  async function sweepReceipt(control, state) {
    if (state?.phase !== 'sweep_finished' || typeof state.run !== 'string'
        || state.last_receipt !== 'sweep:' + state.run) return null;
    return await control.findOne({_id: state.last_receipt, last_receipt: state.last_receipt,
      run: state.run, phase: 'sweep_finished', owner: null, cursor: null, ...successfulCounts});
  }

  const creationKey = {_id: agentId, 'record.agent_id': agentId, 'record.sandbox_id': sandboxId,
    'record.owner.kind': 'person', 'record.owner.subject': owner,
    'record.provisioning_origin.type': 'lifecycle', 'record.provisioning_origin.operation_id': operationId};
  const canonical = value => EJSON.stringify(value, {relaxed: false});
  const session = d.getMongo().startSession();
  try {
    session.startTransaction({readConcern: {level: 'snapshot'}});
    const snapshot = session.getDatabase(d.getName());
    const creation = snapshot.agent_creation_provenance;
    const control = snapshot.agent_provenance_progress;
    const row = await creation.findOne(creationKey);
    const agent = await snapshot.agents.findOne({_id: agentId, sandbox_id: sandboxId, owner, status: 'ready',
      'record.origin.type': 'lifecycle', 'record.origin.operation_id': operationId},
    {revision: 1, last_seq: 1});
    const sandbox = await snapshot.sandboxes.findOne({_id: sandboxId, owner, origin_operation_id: operationId,
      status: 'active'}, {_id: 1});
    const candidates = await snapshot.agents.find({}, {_id: 1}).limit(2).toArray();
    if (!agent || !sandbox || candidates.length !== 1 || candidates[0]._id !== agentId) {
      throw Error('provenance_progress_requires_sole_ready_agent');
    }

    if (action === 'original' || action === 'arm') {
      if (row?.record?.creation_origin?.kind !== 'manual' || !row.record.created_by) {
        throw Error('provenance_progress_original_creation_unbound');
      }
      if (action === 'original') {
        print(JSON.stringify(canonical(row)));
        return;
      }
      if (canonical(row) !== scope.original) throw Error('provenance_progress_original_creation_changed');
      // Only the completed prior fixture sweep enables the second observation.
      const before = await control.findOne({_id: controlId});
      const priorReceipt = unknown ? await sweepReceipt(control, before) : null;
      if (unknown && (!priorReceipt || await control.countDocuments({_id: /^sweep:/}, {limit: 2}) !== 1)) {
        throw Error('provenance_progress_prior_receipt_unbound');
      }
      const previous = unknown ? {_id: controlId, phase: 'sweep_finished', cursor: agentId,
        revision: before.revision, run: before.run, last_receipt: before.last_receipt, ...successfulCounts} : pristine;
      const armed = await control.updateOne({...previous, next_sweep_at: {$gt: now}},
        {$set: {next_sweep_at: now, ...(unknown ? {lease_until: now} : {})}});
      const removed = await creation.deleteOne(creationKey);
      if (armed.modifiedCount !== 1 || removed.deletedCount !== 1) throw Error('provenance_progress_not_armed');
      await session.commitTransaction();
      print(JSON.stringify({armed: true, agent_revision: Number(agent.revision),
        ...(unknown ? {previous_sweep_sha256: sha(before.run), previous_receipt: canonical(priorReceipt)} : {})}));
      return;
    }

    const recovered = row?.record?.creation_origin?.kind === 'legacy_unknown' && row.record.created_by === null;
    if (action === 'observe') {
      const state = await control.findOne({_id: controlId, cursor: agentId});
      const counts = state?.counts;
      const recorded = Number(counts?.scanned) === 1 && Number(counts?.recorded) === 1
        && ['retained', 'skipped', 'errors'].every(key => Number(counts?.[key]) === 0);
      const receipt = await sweepReceipt(control, state);
      if (unknown && receipt) {
        const original = EJSON.parse(scope.previous_receipt, {relaxed: false});
        const finished = await control.find({_id: /^sweep:/}).limit(3).toArray();
        if (receipt._id === original._id || finished.length !== 2
            || !finished.some(row => canonical(row) === scope.previous_receipt)
            || !finished.some(row => row._id === receipt._id)) {
          throw Error('provenance_progress_commit_sweep_receipts_unbound');
        }
      }
      print(JSON.stringify({recorded: recovered && recorded, agent_revision: Number(agent.revision),
        sweep_finished: Boolean(receipt),
        ...(unknown && receipt ? {sweep_sha256: sha(state.run), new_sweep_receipts: 1} : {})}));
      return;
    }
    if (action !== 'restore') throw Error('provenance_progress_action_required');
    const original = EJSON.parse(scope.original, {relaxed: false});
    if (original?._id !== agentId || original.record?.creation_origin?.kind !== 'manual') {
      throw Error('provenance_progress_restore_original_unbound');
    }
    if (!row) {
      if (await creation.findOne({_id: agentId})) throw Error('provenance_progress_restore_foreign_row');
      await creation.insertOne(original);
    } else if (canonical(row) !== scope.original) {
      const derived = {...original, record: {...original.record,
        creation_origin: {kind: 'legacy_unknown'}, created_by: null}};
      if (!recovered || canonical(row) !== canonical(derived)) throw Error('provenance_progress_derived_creation_changed');
      const restored = await creation.replaceOne({...creationKey, 'record.creation_origin.kind': 'legacy_unknown',
        'record.created_by': null}, original);
      if (restored.modifiedCount !== 1) throw Error('provenance_progress_restore_lost');
    }
    // Prevent an unrelated follow-up sweep from interfering with the other
    // serial fixture cases. The next normal use of this database is teardown.
    const state = await control.findOne({_id: controlId});
    if (state?.owner != null) {
      const deferred = await control.updateOne({_id: controlId, revision: state.revision, run: state.run},
        {$set: {next_sweep_at: new Date(now.getTime() + 2 * 60 * 60 * 1000)}});
      if (deferred.modifiedCount !== 1) throw Error('provenance_progress_restore_control_changed');
    }
    await session.commitTransaction();
    print(JSON.stringify({restored: true}));
  } finally {
    await session.endSession();
  }
})();
