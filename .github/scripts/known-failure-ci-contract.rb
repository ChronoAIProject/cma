# A successful Rust track must reconcile all applicable shard evidence.
module KnownFailureCIContract
  TRACK = '${{ inputs.track }}'
  PACKAGES = '${{ inputs.packages }}'
  HAS_UNIT = "contains(fromJSON(inputs.packages), 'cma') || contains(fromJSON(inputs.packages), '*')"
  HAS_MONGO = "inputs.track == 'am'"
  ORDINARY = "matrix.shard != 'isolated'"
  APPLICABLE = "#{HAS_MONGO} || #{HAS_UNIT}"
  DIRECTORY = '${{ runner.temp }}/known-failure-evidence'
  PREFIX = 'known-failures-${{ github.sha }}-${{ inputs.track }}'
  PERMISSIONS = {'contents' => 'read', 'actions' => 'read'}.freeze

  def self.upload(name, condition, suffix)
    {'name' => name, 'if' => condition,
     'uses' => 'actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9',
     'with' => {'name' => "#{PREFIX}-#{suffix}", 'path' => "#{DIRECTORY}/",
                'overwrite' => true, 'retention-days' => 3, 'if-no-files-found' => 'error'}}
  end

  MONGO_ENV = {'CMA_MONGO_KNOWN_FAILURE_EVIDENCE_DIR' => DIRECTORY, 'TRACK' => TRACK}.freeze
  MONGO_STEPS = [
    {'name' => 'Seal completed Mongo shard evidence', 'if' => ORDINARY,
     'env' => {'MONGO_SHARD' => '${{ matrix.shard }}', 'TRACK' => TRACK},
     'run' => 'python3 -B ../.github/scripts/ci_tracks/known_failure_coverage.py mongo-shard "$RUNNER_TEMP/known-failure-evidence/shard.json"'},
    upload('Retain Mongo known-failure evidence', ORDINARY, 'mongo-${{ strategy.job-index }}')
  ].freeze
  UNIT_STEPS = [
    {'name' => 'Record compiled known-failure inventory', 'if' => "matrix.shard == 1 && (#{APPLICABLE})",
     'shell' => 'bash', 'run' => <<~BASH},
       bash ../.github/scripts/backend-nextest.sh list --message-format json --run-ignored all --ignore-default-filter -E 'package(=cma)' |
         python3 -B ../.github/scripts/ci_tracks/known_failure_coverage.py inventory "$RUNNER_TEMP/known-failure-evidence/inventory.json"
     BASH
    {'name' => 'Tests', 'env' => {'SHARD' => '${{ matrix.shard }}',
      'CMA_NEXTEST_KNOWN_FAILURE_EVIDENCE' => "#{DIRECTORY}/unit.json"},
     'run' => 'python3 ../.github/scripts/ci_tracks/rust.py tests --shard "$SHARD"'},
    upload('Retain unit known-failure evidence', "(matrix.shard == 1 && #{HAS_MONGO}) || #{HAS_UNIT}",
           'unit-${{ matrix.shard }}')
  ].freeze
  RESULT_STEPS = [
    {'env' => {'NEEDS' => '${{ toJSON(needs) }}', 'TRACK' => TRACK}, 'run' => 'python3 .github/scripts/ci_tracks/children.py rust'},
    {'name' => 'Verify all registered failures ran', 'if' => "always() && (#{APPLICABLE})", 'timeout-minutes' => 5,
     'env' => {'GH_TOKEN' => '${{ github.token }}', 'TRACK' => TRACK, 'TRACK_PACKAGES' => PACKAGES}, 'run' => <<~BASH}
       gh run download "$GITHUB_RUN_ID" --pattern "known-failures-$GITHUB_SHA-$TRACK-*" --dir "$RUNNER_TEMP/known-failure-coverage"
       python3 -B .github/scripts/ci_tracks/known_failure_coverage.py verify "$RUNNER_TEMP/known-failure-coverage"
     BASH
  ].freeze

  def self.mutations
    result = ->(documents) { documents.fetch('ci-rust').fetch('jobs').fetch('result') }
    steps = ->(documents) { result.call(documents).fetch('steps') }
    [
      ->(d) { steps.call(d).pop },
      ->(d) { steps.call(d).last['continue-on-error'] = true },
      ->(d) { steps.call(d).last['if'] = 'false' },
      ->(d) { steps.call(d).last['if'] = APPLICABLE },
      ->(d) { steps.call(d)[1]['run'] += ' || true' },
      ->(d) { result.call(d)['needs'].delete('mongo') }
    ]
  end

  def self.check(rust)
    tests = rust.fetch('tests')
    steps = tests.fetch('steps')
    archive = steps.index { |s| s['uses'] == './.github/actions/rust-archive' }
    require_check(archive && steps.drop(archive + 1) == UNIT_STEPS &&
      tests.dig('env', 'TRACK') == TRACK && tests.dig('env', 'TRACK_PACKAGES') == PACKAGES &&
      tests.dig('env', 'CMA_NEXTEST_REUSE') == '1' &&
      !tests.key?('if') && !tests.key?('continue-on-error'), 'unit known-failure evidence required')

    result = rust.fetch('result')
    require_check(result.fetch('steps').drop(1) == RESULT_STEPS &&
      result['permissions'] == PERMISSIONS && !result.key?('continue-on-error'),
      'Rust track must verify known-failure coverage after child results')
  end
end
