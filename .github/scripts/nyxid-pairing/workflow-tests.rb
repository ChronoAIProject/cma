#!/usr/bin/env ruby
require 'yaml'

root = File.expand_path('../../..', __dir__)
path = File.join(root, '.github/workflows/nyxid-pairing.yml')
workflow = YAML.safe_load(File.read(path))

def check(condition)
  raise 'NyxID pairing workflow contract failed' unless condition
end

def validate(workflow)
  check(workflow.fetch('on', workflow[true]) == {'workflow_dispatch' => nil})
  check(workflow['permissions'] == {'contents' => 'read'})
  check(!workflow.to_s.match?(/\b(?:vars|secrets)\s*[.\[]/))
  check(workflow['jobs'].keys == ['pairing'])
  job = workflow['jobs']['pairing']
  check(job['runs-on'] == 'ubuntu-24.04' && (1..90).cover?(job['timeout-minutes']))
  check(!job.key?('permissions') && !job.key?('services') && !job.key?('continue-on-error'))
  steps = job.fetch('steps')
  check(steps.none? { |step| step.key?('continue-on-error') })
  pins = {
    'actions/checkout' => 'fbc6f3992d24b796d5a048ff273f7fcc4a7b6c09',
    'dtolnay/rust-toolchain' => '39008827e6b4319a349e9a42dfc90579dd25f1ca',
    'actions/upload-artifact' => 'cf430e030ddbb5b0abf93d22962f4752f3646cd9'
  }
  actions = steps.select { |step| step.key?('uses') }
  check(actions.map { |step| step['uses'] } == pins.map { |name, sha| "#{name}@#{sha}" })
  check(actions.first['with'] == {'persist-credentials' => false})
  upload = actions.last
  check(upload['if'] == 'always()')
  check(upload['with'] == {
    'name' => 'nyxid-pairing-receipts',
    'path' => '${{ runner.temp }}/nyxid-pairing-receipts.log',
    'retention-days' => 7, 'if-no-files-found' => 'ignore'
  })
  contracts = steps.find { |step| step['name'] == 'Runner and workflow contracts' }
  check(contracts && !contracts.key?('if'))
  %w[run-tests.py workflow-tests.rb].each { |test| check(contracts['run'].include?(test)) }
  install = steps.find { |step| step['name'] == 'Install build dependencies' }
  check(install && install['run'].include?('build-essential cmake'))
  fetch = steps.find { |step| step['name'] == 'Fetch pinned public NyxID source without credentials' }
  check(fetch && fetch['env'] == {'GIT_TERMINAL_PROMPT' => '0'})
  check((1..5).cover?(fetch['timeout-minutes']))
  %w[nyxid-commit credential.helper= core.askPass= --depth=1].each do |part|
    check(fetch['run'].include?(part))
  end
  check(fetch['run'].include?('https://github.com/ChronoAIProject/NyxID.git "$pin"'))
  check(fetch['run'].include?('checkout -q --detach FETCH_HEAD'))
  check(fetch['run'].include?('rev-parse HEAD)" = "$pin"'))
  run = steps.find { |step| step['name'] == 'Pair the ignored loopback tests' }
  check(run && !run.key?('if') && (1..70).cover?(run['timeout-minutes']))
  check(run['run'] == '.github/scripts/nyxid-pairing/run.sh "$RUNNER_TEMP/nyxid-source" "$RUNNER_TEMP/nyxid-pairing-receipts.log"')
  check(steps.index(contracts) < steps.index(fetch) && steps.index(fetch) < steps.index(run))
end

validate(workflow)
check(File.read(File.join(__dir__, 'nyxid-commit')) == 'cca29bc6bcb235e8604c460c3913e01bf75ceb6c')
check(File.executable?(File.join(__dir__, 'run.sh')))
[
  ->(w) { w[true]['pull_request'] = nil },
  ->(w) { w[true]['merge_group'] = nil },
  ->(w) { w['permissions']['contents'] = 'write' },
  ->(w) { w['jobs']['pairing']['env']['EXAMPLE'] = '${{ vars.EXAMPLE }}' },
  ->(w) { w['jobs']['pairing']['steps'][0]['uses'] = 'actions/checkout@main' },
  ->(w) { w['jobs']['pairing']['steps'][0]['with']['persist-credentials'] = true },
  ->(w) { w['jobs']['pairing']['steps'][1]['if'] = 'false' },
  ->(w) { w['jobs']['pairing']['steps'][-2]['continue-on-error'] = true },
  ->(w) { w['jobs']['pairing']['steps'][-2]['run'] += ' || true' },
  ->(w) { w['jobs']['pairing']['steps'][-1]['with']['path'] = '${{ runner.temp }}/*' },
  ->(w) { w['jobs']['pairing']['steps'][-1]['with']['retention-days'] = 8 },
  ->(w) { w['jobs']['pairing']['steps'][-1]['if'] = 'success()' }
].each do |mutation|
  copy = Marshal.load(Marshal.dump(workflow))
  mutation.call(copy)
  begin
    validate(copy)
  rescue RuntimeError
    next
  end
  abort 'Unsafe pairing workflow mutation accepted'
end
puts 'NyxID pairing workflow and mutation contracts passed'
