---
name: zumic-fuzz-ci-failure-investigation
description: Investigate a failed Zumic fuzz CI target job by downloading GitHub Actions job logs plus fuzz artifacts (libFuzzer reproducers, crash files, corpus) and correlating the failure with local Zumic source code. Use when the user provides a failed fuzz CI target/job URL or asks to diagnose Zumic fuzz CI failures.
---

# Zumic Fuzz CI Failure Investigation

Investigate failed fuzz-test jobs for **`MiCkEyZzZ/zumic`** from a local checkout.
The purpose is to download the failed job's CI output and fuzz artifacts, then
explain the likely cause by correlating the evidence with Zumic source.

Always pass `--repo MiCkEyZzZ/zumic` to `gh`; local remotes may point to forks.
Keep the workflow read-only: do not rerun jobs, cancel workflows, push, comment
on PRs, or delete artifacts unless the user explicitly asks.

## Scope

Use this skill for fuzz only.

- `.github/workflows/develop.yml` → `fuzztest` job (needs `gather-and-upload`,
  timeout 30m). Runs the reusable action `.github/actions/fuzz/action.yml`.
- `.github/workflows/property-tests.yml` → `nightly-fuzzing` job (extended
  proptest runs, not libFuzzer).

The reusable action runs:

```bash
cargo fuzz run <target> --fuzz-dir fuzz -D -s none \
  -- -max_total_time=<seconds> [--features=unstable]
```

Targets live in `fuzz/targets/`: `decode_value`, `encode_roundtrip`.
Corpus: `fuzz/corpus/`. Crash files: `fuzz/crash-*`. Artifact dumps:
`fuzz/artifacts/<target>/`.

## Inputs

The normal user input is a **CI target/job URL**. Treat it as the primary source
of truth. Example:

```text
https://github.com/MiCkEyZzZ/zumic/actions/runs/<RUN_ID>/job/<JOB_ID>
```

Fallback inputs: workflow run URL, run id + target/mode/artifact/PR/branch/SHA.

Parse ids from URLs:

```bash
REPO=MiCkEyZzZ/zumic
RUN_ID=<...>
JOB_ID=<...>
```

When the input is a job URL, do not ask for the target name first; use the job id
to fetch metadata, then derive the target from the job/matrix configuration.

## Prerequisites

- `gh` must be installed and authenticated (`gh auth status`). Actions logs and
  artifacts commonly require authentication even for a public repo.
- `jq`, `unzip`, and standard shell tools are useful for reducing logs.
- Use the local zumic checkout for source analysis. If the run's head SHA is not
  the current checkout, inspect the code at the run's SHA before making claims.
- Use a scratch directory outside the source tree, such as `/tmp/zumic-fuzz-ci/$RUN_ID`.

## 1. Capture run and job metadata

```bash
mkdir -p /tmp/zumic-fuzz-ci/$RUN_ID
cd /tmp/zumic-fuzz-ci/$RUN_ID
gh run view "$RUN_ID" --repo "$REPO" \
  --json databaseId,name,displayTitle,event,headBranch,headSha,status,conclusion,createdAt,updatedAt,url,workflowName \
  > run.json
gh api "repos/$REPO/actions/runs/$RUN_ID/jobs?per_page=100" \
  --paginate --jq '.jobs[]' \
  | jq -s '{jobs: .}' > jobs.json
```

## 2. Download CI output for the failed job

```bash
gh run view "$RUN_ID" --repo "$REPO" --job "$JOB_ID" --log > job-$JOB_ID.log
gh api "repos/$REPO/actions/jobs/$JOB_ID/logs" > job-$JOB_ID.log
```

Inspect the `Run Fuzz Test` step first. Capture: exact target name, `max_total_time`,
panic/assertion/backtrace or libFuzzer crash output, generated crash/reproducer path.

## 3. Understand fuzz artifacts

- `fuzz/crash-<hash>` — libFuzzer crash input files; the hash suffix maps to the
  first bytes of the crashing input. Read the file content (it is the raw input).
- `fuzz/corpus/<target>/` — interesting inputs.
- `fuzz/artifacts/<target>/` — uploaded crash/reproducer artifacts.
- libFuzzer output in the job log names the reproducer path when one is produced.

## 4. Build a layered diagnosis model

For zumic (single-node store, decode/encode + persistence on top), trace:

```text
libFuzzer crash/assertion on <target>
  -> Value encode/decode panic or invariant violation
  -> possible malformed input / roundtrip mismatch
  -> persistence (AOF) impact, if applicable
```

## 5. Inspect the tested source revision

```bash
HEAD_SHA=$(jq -r '.headSha // empty' run.json)
git worktree add --detach /tmp/zumic-fuzz-ci/$RUN_ID/source "$HEAD_SHA"
```

## 6. Classify the cause

- **Product bug**: zumic panics or returns wrong results on generated input.
- **Fuzz/test bug**: target/generator/checker makes an invalid assumption or misses
  an async condition.
- **Flake/race**: timing/order/resource issue, supported by timeouts/retries.
- **Unknown**: logs/artifacts expired or evidence conflicts.

## 7. Final response format

```markdown
## Summary
- Likely cause: <one sentence>
- Confidence: high|medium|low
- Classification: product bug|fuzz/test bug|flake/race|unknown

## Evidence
- `<job log or artifact path>`: quoted line(s)
- `<source-file:line>`: relevant code path

## Reasoning
<short chain from fuzz target -> CI output -> artifact logs -> source code>

## Alternative hypotheses
- <hypothesis>: <supporting and weakening evidence>

## Next steps
1. <minimal fix, reproduction command, or verification command>
2. <rerun command or extra log needed, if any>

## What would disprove this
- <specific rerun, artifact, log line, or reproducer result that would change the diagnosis>
```

Local reproduction command:

```bash
cargo fuzz run <target> --fuzz-dir fuzz -D -s none -- -max_total_time=60
```
