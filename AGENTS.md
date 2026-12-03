# Agent notes

## Pull requests

- PR titles describe the change in plain language, e.g. "Change playback speed" or "Search
  libraries". Never use a conventional-commit title (`feat: …`, `fix(scope): …`):
  release-please builds the changelog from merged PRs, and a commit-style PR title breaks it.
- Commit messages, unlike PR titles, do follow conventional commits; the lefthook `commit-msg`
  hook checks them.
