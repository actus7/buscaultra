## What changes

<!-- Describe the change in a few sentences. -->

## Why

<!-- The problem or need behind the change. Link the issue, if any: Closes # -->

## How I tested it

<!-- Manual steps and automated tests. For UI or service changes, say which Windows version you tested on. -->

## Checklist

- [ ] Tests added or updated for new logic (bug fixes include a test that fails before the fix)
- [ ] `cargo test --workspace --locked` passes
- [ ] `cargo clippy --workspace --all-targets -- -D warnings` passes with no warnings
- [ ] Commit messages follow Conventional Commits in English (`type: description`)
- [ ] Commits signed off with `git commit -s` (DCO, see CONTRIBUTING.md)
- [ ] Small PR focused on one thing
