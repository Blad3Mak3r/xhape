---
name: git-workflow
description: Use for Xhape Git branches, staging, commits, pushes, pull requests, CI status or failures, merge and rebase conflicts, tags and releases. Runs in the current session and preserves repository Git safeguards.
---

# Xhape Git workflow

Follow the authoritative Git workflow in [AGENTS.md](../../../AGENTS.md). Do not delegate routine Git work.
Use only authorized operations; do not merge, force-push, enable auto-merge, tag or release without explicit authorization.
Do not bypass hooks or signing. Never include attribution or session links in commit/PR text.

## Inspect before changing history

Run `git status --short --branch`, `git branch --show-current`, `git diff` and `git diff --staged` (stat first if large),
and `git log --oneline -10`. Use the current worktree, not the original repository root. Inspect the base and
the full diff; leave unrelated files and secrets untouched. Use the requested base (native-ui for migration work);
never commit directly to an integration branch. If using a Git hosting API, inspect equivalent refs and diffs.

## Commit and share

- Stage explicit paths only. Keep commits incremental, cohesive and in the repository's English conventional style (subject <= 72 characters).
- Use a heredoc or temporary message file for multiline commit or PR text. Inspect the resulting commit and branch.
- First push: `git push -u origin <branch>`; later: `git push`. On non-fast-forward rejection, fetch and inspect;
  do not force-push to resolve it. Never use bare stash/pop; if unavoidable, use a unique named stash and verify its SHA before applying/dropping it.
- Review `git log <base>..HEAD --oneline` and `git diff <base>...HEAD --stat` plus relevant hunks before opening a PR.
  Use `gh pr create --base <base>` (or an equivalent hosting tool), with Summary, Changes and Validation sections.
  Report exactly which checks ran, which did not and why. Use `gh pr edit` to keep the description current.
- Inspect CI via `gh pr checks`, `gh run view <run-id> --log-failed`, or equivalent tools. Diagnose the actual
  failure, run the narrowest relevant check, and update the branch; never claim pending or missing checks passed.

## Conflicts and releases

Read all conflict regions with surrounding context. Preserve both sides' intent; stop and report if behavior is
ambiguous instead of silently choosing a side. Check for remaining markers, run appropriate targeted checks
(e.g. Rust formatting if Rust files changed), stage explicit files and continue only the authorized merge/rebase.
Do not abort an existing operation unasked. Tags/releases require explicit authorization; follow repository release
instructions and never move or delete an existing tag.

## Report

Provide branch, commit(s), push status, PR URL, omitted changes, checks and blockers. On failure include the exact
error and resulting repository state. The main session retains responsibility for the whole task.
