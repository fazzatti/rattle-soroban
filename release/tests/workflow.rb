# frozen_string_literal: true

# Check the real release predicate with synthetic Actions results. These
# tests execute only the jq expression, never a shell step from the workflow.
require "json"
require "open3"
require "yaml"

file = File.expand_path("../../.github/workflows/release.yml", __dir__)
jobs = YAML.safe_load(File.read(file), aliases: true).fetch("jobs")
checks = jobs.fetch("checks")
required = checks.fetch("needs")
abort "every validation job must be required" unless required.sort == (jobs.keys - %w[checks release]).sort
abort "report skipped jobs" unless checks.fetch("if") == "always()"
abort "release must wait for validation" unless jobs.dig("release", "needs").sort == %w[checks version]

predicate = checks.fetch("steps").first.fetch("run")[/jq -e '([^']+)'/, 1]
abort "no release predicate found" unless predicate
success = required.to_h { |id| [id, { "result" => "success" }] }
check = lambda do |results, expected|
  _, err, status = Open3.capture3("jq", "-e", predicate, stdin_data: JSON.generate(results))
  abort "unexpected check result for #{results.keys.length} jobs #{err}" unless status.exitstatus == expected
end
check.call(success, 0)
check.call(success.reject { |id, _| id == required.first }, 1)
%w[skipped failure cancelled].each do |result|
  check.call(success.merge(required.last => { "result" => result }), 1)
end

# The two release binaries must receive the complete proof directory.
%w[replay-linux replay-macos].each do |runner|
  replay = jobs.fetch(runner)
  uploads = replay.fetch("needs").flat_map { |id| jobs.fetch(id).fetch("steps") }
  [[uploads, "upload"], [replay.fetch("steps"), "download"]].each do |steps, action|
    transfers = steps.select do |step|
      step["uses"].to_s.start_with?("actions/#{action}-artifact@") &&
        step.dig("with", "name") == "contract-proofs"
    end
    unless transfers.one? && transfers.first.dig("with", "path") == "target/replay"
      abort "#{runner} requires one #{action} of the contract proof directory"
    end
  end
end
puts "Verified #{required.length} validation jobs and both replay layouts"
