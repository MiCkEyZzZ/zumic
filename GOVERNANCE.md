# Governance

This document describes how the Zumic project is organized, how decisions are
made, and how a contribution moves from an idea to `main`. It complements
[CONTRIBUTING.md](CONTRIBUTING.md), [AGENTS.md](AGENTS.md),
[CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) and [SECURITY.md](SECURITY.md).

If these documents disagree, the order of precedence is:

1. [SECURITY.md](SECURITY.md) — vulnerability handling.
2. [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) — expected behavior.
3. This document — roles and decision making.
4. [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md) — day-to-day
   contribution mechanics.

An inconsistency between these documents should be reported as a separate issue
instead of being worked around silently.

## Project model

Zumic is an open-source key-value store written in Rust and licensed under
Apache-2.0. At this stage the project has a single maintainer,
[@MiCkEyZzZ](https://github.com/MiCkEyZzZ), who acts as the project lead and has
the final say on technical and organizational decisions.

The model is intentionally lightweight: there is no foundation, committee or
voting body. The goal is to keep the process predictable for contributors while
leaving room to grow into shared maintainership as the contributor base grows.

By contributing to the project you agree that your contribution is licensed
under the same Apache-2.0 license as the project. No separate CLA or DCO sign-off
is required at this time.

## Roles

### Users

Anyone who runs Zumic, reports bugs or asks questions. Users are not expected to
contribute code, but are expected to follow the Code of Conduct in project
spaces.

### Contributors

Anyone who opens an issue, sends a pull request, improves documentation or helps
with triage. A contribution does not require prior permission, but it must
follow the contribution workflow below. Contributors keep the copyright of their
work.

### Reviewers

Trusted contributors who have shown good judgment and knowledge of part of the
codebase. Reviewers may be invited by the maintainer to review pull requests in
their area. Review is advisory: the maintainer still makes the final merge
decision.

### Maintainers

Maintainers have write access, review and merge pull requests, triage issues,
manage releases and enforce the project rules. They are responsible for keeping
`main` green and for documenting significant decisions.

The current maintainer is [@MiCkEyZzZ](https://github.com/MiCkEyZzZ). New
maintainers are added as described in "Becoming a maintainer" below.

## Decision making

The project uses **lazy consensus**: a proposal is accepted when no maintainer
objects within a reasonable review window, and the maintainer confirms it in the
issue or pull request.

Significant changes require an approved issue **before** implementation. A
change is significant when it affects:

- the public API or command semantics;
- the ZSP wire protocol;
- the ZDB/AOF on-disk format or upgrade and migration behavior;
- security, authentication or access control;
- CI, release or dependency policy.

Such issues should state the motivation, the proposed change, alternatives
considered, and the migration or rollback plan. Small fixes, typo corrections
and documentation updates do not need a separate design discussion, but they
still need an issue when they change behavior.

If contributors disagree, discussion stays in the issue or pull request. The
maintainer makes the final decision and records the rationale there. A closed
decision is not reopened; new evidence is handled in a new issue.

The project is maintained on a best-effort basis. There is no response-time or
fix-time guarantee, and the project may pause when the maintainer is
unavailable.

## Contribution workflow

The canonical process is described in [AGENTS.md](AGENTS.md). The short version
is:

1. **Issue first.** Every code or infrastructure change starts with an issue
   that explains *why* the change is needed and *what* will change. Use the
   issue templates when they fit.
2. **One issue, one branch, one pull request.** Do not mix unrelated fixes,
   refactors, documentation edits or CI changes in the same branch.
3. **Branch from clean `main`.** Before starting, make sure the latest `main` is
   green. If `main` is broken, fix it first in its own change.
4. **Pull request.** The title follows
   [Conventional Commits](https://www.conventionalcommits.org/). The description
   states the scope, the summary, how the change was tested, and links the issue
   with `Closes #<number>`. Unresolved questions and known limitations should be
   explicit.
5. **Checks must pass.** At minimum:
   - `cargo fmt -- --check`
   - `cargo clippy --all-targets --all-features -- -D warnings`
   - the relevant tests for the touched area
   - documentation updates for behavior, configuration, CLI, protocol or process
     changes
6. **Review and merge.** A maintainer reviews the change. The author does not
   merge their own pull request. The maintainer chooses the merge strategy;
   merge commits are preferred when preserving contributor authorship matters.
7. **Close the loop.** The linked issue is closed after the merge. Follow-up
   work gets a new issue, even if it is closely related.

Pull requests that do not follow this workflow may be asked to split or restart.
Repeated drive-by changes may be closed.

## AI-assisted contributions

AI tools are allowed, but the contributor remains responsible for the result. In
particular:

- The author must understand the change well enough to explain and defend it
  during review.
- The use of a coding assistant should be disclosed in the pull request when it
  produced a substantial part of the change.
- Generated code must be reviewed, tested and formatted like any other code.
  "It compiles" is not a test plan.
- Unverified assumptions and generated code the author does not understand must
  be called out explicitly instead of being hidden.

A pull request that looks like an unreviewed AI dump may be closed and
redirected to a smaller, well-scoped issue. Automated agents acting on behalf of
a contributor must follow the same rules and must not commit, push or merge
without the human's explicit instruction.

## Review expectations

- Reviews are best effort. The maintainer aims to respond to new pull requests
  and issues in a reasonable time, but cannot promise a deadline.
- A pull request may be closed after a long period of inactivity. Work can be
  resumed in a new pull request that references the old discussion.
- GitHub requires maintainer approval before workflows run for first-time
  contributors. The maintainer will approve the run once the pull request looks
  legitimate; this is a platform safety gate, not a rejection.

## Communication

GitHub issues and pull requests are the source of truth for technical decisions.
Real-time chat, if listed in [CONTRIBUTING.md](CONTRIBUTING.md), is fine for
quick questions, but any decision that affects the project must be recorded in
the relevant issue or pull request.

## Becoming a maintainer

Contributors become eligible for reviewer or maintainer access after a sustained
record of high-quality contributions: code, tests, documentation, triage or
review. There is no fixed quota.

The process is:

1. A contributor asks for more responsibility, or the maintainer proposes it.
2. The maintainer evaluates the contribution history, judgment and adherence to
   this process.
3. Access is granted gradually, with the least privilege needed: review first,
   then merge or release rights.
4. Access may be reduced or removed after prolonged inactivity or a Code of
   Conduct violation. The decision is documented in the repository.

## Releases

Zumic follows [Semantic Versioning](https://semver.org/). Releases are tagged
`vX.Y.Z` and produced by the release workflow. Each release updates
[CHANGELOG.md](CHANGELOG.md), and breaking changes are called out explicitly.
Only maintainers create releases.

## Security

Do not report vulnerabilities in public issues. Follow [SECURITY.md](SECURITY.md)
and contact the maintainers privately. The maintainer coordinates the fix, the
release and public disclosure.

## Code of Conduct

All project spaces are covered by [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).
Enforcement is handled by the maintainer; reports are kept confidential.

## Amendments

Changes to this document are proposed by pull request and require maintainer
approval. The pull request should explain what changed and why. Once merged, the
new text applies to subsequent contributions; it does not retroactively change
decisions that were already made.
