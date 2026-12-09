module MongoHarnessCI
  FIXTURES = [
    {'fixture' => 'source-and-shared', 'test-filter' => '--test-skip-pattern=^archive:'},
    {'fixture' => 'archive', 'test-filter' => '--test-name-pattern=^archive:'}
  ].freeze
  FIXTURE_RUN = 'node --test "$MONGO_HARNESS_FILTER" .github/scripts/mongo-contract-tests.test.mjs'
  REGRESSION_RUN = <<~SH
    python3 -B .github/scripts/mongo-contract-shards-tests.py
    ruby .github/scripts/ci-tracks-workflow-tests.rb
  SH

  def self.check(job)
    strategy = {'fail-fast' => false, 'matrix' => {'include' => FIXTURES}}
    raise 'Mongo harness requires both fixture lanes with independent job budgets' unless
      job['strategy'] == strategy && job['timeout-minutes'] == 15

    expected_fixture = {
      'name' => 'Mongo fixture regressions',
      'env' => {'MONGO_HARNESS_FILTER' => '${{ matrix.test-filter }}'},
      'run' => FIXTURE_RUN
    }
    expected_regressions = {
      'name' => 'Mongo shard and workflow regressions',
      'if' => "matrix.fixture == 'source-and-shared'",
      'run' => REGRESSION_RUN
    }
    unless job.fetch('steps').select { |step| step.key?('run') } == [expected_fixture, expected_regressions]
      raise 'Mongo fixture, shard and workflow regressions must execute and propagate failures'
    end
  end

  def self.mutations
    job = ->(documents) { documents.fetch('ci-rust').fetch('jobs').fetch('mongo-harness') }
    fixtures = ->(documents) { job.call(documents).fetch('strategy').fetch('matrix').fetch('include') }
    steps = ->(documents) { job.call(documents).fetch('steps') }
    [
      ->(d) { fixtures.call(d).pop },
      ->(d) { fixtures.call(d)[1]['test-filter'] = fixtures.call(d)[0]['test-filter'] },
      ->(d) { job.call(d).fetch('strategy')['fail-fast'] = true },
      ->(d) { steps.call(d)[-2]['run'] += ' || true' },
      ->(d) { steps.call(d).pop }
    ]
  end
end
