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

# upload-artifact stores files relative to the common ancestor of its paths.
# An unrelated directory in the same upload silently moves every replay input.
%w[replay-linux replay-macos].each do |runner|
  replay = jobs.fetch(runner)
  { "reference-parity" => "target/parity/pairs.tsv",
    "reference-stellar" => "target/stellar/latest/verified.tsv" }.each do |name, index|
    downloads = replay.fetch("steps").select do |step|
      step["uses"].to_s.start_with?("actions/download-artifact@") && step.dig("with", "name") == name
    end
    producers = replay.fetch("needs").flat_map { |id| jobs.fetch(id).fetch("steps") }.select do |step|
      step["uses"].to_s.start_with?("actions/upload-artifact@") && step.dig("with", "name") == name
    end
    abort "expected one upload and download for #{name}" unless producers.one? && downloads.one?
    dest = downloads.first.dig("with", "path")
    paths = producers.first.dig("with", "path").lines.map(&:strip).reject(&:empty?)
    unless dest == File.dirname(index) && paths.include?(index) && paths.all? { |p| p.start_with?(dest + "/") }
      abort "#{runner} will not find #{index} at the expected path"
    end
  end
end
puts "Verified #{required.length} validation jobs and both replay layouts"
