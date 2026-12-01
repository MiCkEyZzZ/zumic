# AGENTS.md

Conventions for maintainers, contributors and automated coding agents working in
this repository. The same rules apply to humans and to AI agents acting on their
behalf.

## Workflow: Issue-Driven Development (Required)

Every change to code or infrastructure must follow a tracked issue:

1. **Issue first** — create a GitHub Issue before starting work. It must describe
   *why* the change is needed (motivation) and *what* will change.
2. **Branch from clean `main`** — before starting, verify that `origin/main` is
   green (CI is not failing). If `main` is broken, fix `main` first, then start
   new work.
3. **PR must be linked to the original issue** — the PR body must reference the
   issue (for example, `Closes #123`), and the issue must contain motivation and
   expected outcome.
4. **Do not merge a PR that breaks `main`** — all required checks must pass and
   the tree must remain clean.
5. **Close the issue after merge** — one issue = one merge = one closure.
6. **Do not reopen closed issues** — create a new issue for new context or
   follow-up work.
7. **One issue, one branch, one PR** — do not mix multiple tasks in the same
   branch: no drive-by refactors, CI infrastructure changes, or documentation
   edits “along the way”. Each task gets its own branch from `main`, its own PR,
   and its own issue reference in the PR body. Splitting mixed work after the
   fact is expensive: separating an already-pushed branch usually requires a
   force-push, and using `git revert` is risky because merging that branch after
   a second PR may silently undo the second PR’s work. If a task turns out to be
   incidental, create a separate issue and branch for it.

## Commits and Pushes

- **Agents commit and push only on explicit user command.** The phrase
  “commit and push” is permission. The agent must not decide this on its own.
- **Conventional Commits**: `feat`, `fix`, `chore`, `docs`, `test`, `refactor`,
  `ci`, `perf`, `build`, `style`, `release`, `hotfix`.
- **Scope** should identify the affected area/module/workspace crate, for example:
  `engine`, `storage`, `aof`, `zdb`, `network`, `zsp`, `command`, `database`,
  `auth`, `pubsub`, `config`, `cli`, `server`, `logging`, `error`, `ci`, `docs`,
  `deps`. The scope must reflect the actual area of change.
- Normal changes go to a feature branch and then to a PR.

## Quality Before PR

- Before opening a PR, the agent/author must ensure the changes do not break
  `main`.
- Run relevant local checks at minimum: `cargo fmt -- --check`,
  `cargo clippy --all-targets --all-features -- -D warnings`, and relevant
  tests/targets for the affected area.
- For infrastructure changes (CI, release, tooling), describe how the change was
  verified and the rollback risk in the PR.

## Documentation and Consistency

- Changes that affect behavior, configuration, CLI, protocol, or development
  process must include updates to the relevant documentation (`README.md`,
  `CONTRIBUTING.md`, `docs/`, workflow docs, etc.).
- If inconsistencies are found between documentation, CI, and the actual process,
  track them as a separate issue and fix them in a separate PR.
