#!/usr/bin/env bash
# Repository settings for the dev/main flow (README, "Geliştirme"). Run once by a repository
# admin with an authenticated GitHub CLI; running it again updates the rulesets in place.
#
#   scripts/github-settings.sh [owner/repo]
#
# - default branch: dev (new PRs target it; scheduled workflows run from it)
# - ruleset "dev": changes only through PRs, squash merges, CI green; no force push or deletion
# - ruleset "main": the same, but merge commits only (dev -> main at release; squash would make
#   the two histories diverge)
# Repository admins can bypass both rules in an emergency.
set -euo pipefail

repo=${1:-develooper1994/kap-cli}

# CI jobs that run on every pull request (ci.yml, dependency-review.yml). release.yml jobs are
# left out: they run only when packaging files change, and a required check that never starts
# would block the PR.
checks=(
  "fmt + clippy"
  "unused dependencies"
  "test (ubuntu-latest)"
  "test (windows-latest)"
  "test (macos-latest)"
  "msrv (1.89)"
  "python 3.9 (ubuntu-24.04)"
  "python 3.9 (windows-latest)"
  "python 3.9 (macos-latest)"
  "python 3.13 (ubuntu-latest)"
  "python 3.13 (windows-latest)"
  "python 3.13 (macos-latest)"
  "cargo-deny (advisories, licenses, sources)"
  "address sanitizer"
  "miri (undefined behaviour)"
  "fuzz (archive)"
  "fuzz (document)"
  "fuzz (java_bytes)"
  "fuzz (statement)"
  "fuzz (text)"
  "fuzz (xlsx)"
  "coverage"
  "review"
)

ruleset() { # name branch merge-method
  local contexts
  contexts=$(printf '%s\n' "${checks[@]}" | jq -R '{context: .}' | jq -s .)
  jq -n --arg name "$1" --arg branch "refs/heads/$2" --arg method "$3" --argjson checks "$contexts" '{
    name: $name,
    target: "branch",
    enforcement: "active",
    conditions: {ref_name: {include: [$branch], exclude: []}},
    bypass_actors: [{actor_id: 5, actor_type: "RepositoryRole", bypass_mode: "always"}],
    rules: [
      {type: "deletion"},
      {type: "non_fast_forward"},
      {type: "pull_request", parameters: {
        required_approving_review_count: 0,
        dismiss_stale_reviews_on_push: false,
        require_code_owner_review: false,
        require_last_push_approval: false,
        required_review_thread_resolution: false,
        allowed_merge_methods: [$method]
      }},
      {type: "required_status_checks", parameters: {
        strict_required_status_checks_policy: false,
        required_status_checks: $checks
      }}
    ]
  }'
}

apply() { # name branch merge-method
  local id
  # this repository's own rulesets only (not an organisation's), all pages
  id=$(gh api --paginate "repos/$repo/rulesets?includes_parents=false&per_page=100" \
    --jq ".[] | select(.name == \"$1\" and .source_type == \"Repository\") | .id" | head -n 1)
  if [ -n "$id" ]; then
    ruleset "$@" | gh api -X PUT "repos/$repo/rulesets/$id" --input - --jq '"updated ruleset " + .name'
  else
    ruleset "$@" | gh api -X POST "repos/$repo/rulesets" --input - --jq '"created ruleset " + .name'
  fi
}

gh api "repos/$repo/branches/dev" --jq '"dev at " + .commit.sha' >/dev/null
gh api -X PATCH "repos/$repo" -F allow_squash_merge=true -F allow_merge_commit=true \
  -F delete_branch_on_merge=false --jq '"merge methods: squash and merge commits"'
# Sent on its own: sent together with the settings above, GitHub once kept the old value.
default=$(gh api -X PATCH "repos/$repo" -f default_branch=dev --jq .default_branch)
[ "$default" = dev ] || { echo "error: default branch is still $default" >&2; exit 1; }
echo "default branch: $default"
apply dev dev squash
apply main main merge
