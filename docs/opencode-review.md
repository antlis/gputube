# OpenCode PR review

`.github/workflows/opencode-review.yml` posts an advisory code review comment on non-draft pull
requests using [OpenCode Go](https://opencode.ai/). The same workflow can be copied into any GitHub
repository.

## Set up a repository

1. Copy `.github/workflows/opencode-review.yml` into the target repository's `.github/workflows/`.
2. In the OpenCode Console (`https://opencode.ai/console`), select the workspace with an active Go
   subscription and create a personal API key (**Account → Personal API keys → Add API key**).
3. Add the key as a repository secret named `OPENCODE_API_KEY`:
   - UI: **Settings → Secrets and variables → Actions → New repository secret**.
   - CLI: `gh secret set OPENCODE_API_KEY --repo owner/repo`.
4. Optional: set a repository variable `OPENCODE_MODEL` to override the default
   `opencode-go/deepseek-v4.1-flash`:
   ```bash
   gh variable set OPENCODE_MODEL --repo owner/repo --body opencode-go/kimi-k3
   ```
5. Commit and push the workflow. Open a non-draft pull request, or push a commit to an existing one,
   to run the review.
6. If the repository needs a different review focus, edit the prompt in the **Review pull request**
   step (for example `async/concurrency bugs` instead of `UI-thread blocking`).

Each review is posted as one sticky pull-request comment. Pushing another commit or re-running the
workflow updates that comment and removes duplicate older review comments. The comment body shows
the update time and links to the workflow run so an in-place update is visible. Findings include
links to the changed lines and short code snippets.

## Triggers and non-blocking behavior

- Runs on `opened`, `synchronize`, `reopened` and `ready_for_review` for non-draft PRs. Draft PRs are
  skipped until marked ready.
- If `OPENCODE_API_KEY` is not set, the review steps are skipped with a notice and the job succeeds.
  Fork PRs do not receive repository secrets, so they are skipped as well.
- If OpenCode fails, exits without output, or produces malformed output, the workflow emits a
  warning, posts no comment and still succeeds. It is advisory only and does not block merging.
- Reviews draw from the API key's OpenCode Go usage limits; nothing runs when no key is configured.

## How the workflow is isolated

The review job runs with only `contents: read` and `pull-requests: read` permissions. It fetches the
PR diff with `gh pr diff` into an empty `$RUNNER_TEMP/review` directory and never checks out the PR
tree. This prevents a PR from adding an `opencode.json`, plugin or other project configuration that
would run with the review job's secrets.

Inside that directory, the workflow writes a temporary `opencode.json` and runs the `reviewer` agent
with `steps: 1`, all tool permissions denied and `websearch: false`. OpenCode receives only
`pr.diff`; it does not get `GITHUB_TOKEN`, a repository checkout or the ability to run commands. The
only secret available to the review step is `OPENCODE_API_KEY`.

The `comment` job is separate and has write permissions (`pull-requests: write`, `issues: write`).
It downloads the review artifact, finds the existing `github-actions[bot]` review comment (or a
legacy unmarked review comment), updates it with the GitHub API and deletes any duplicates. It runs
only for branches in the same repository; fork PRs get a read-only token and are skipped. Before
posting, `@mentions` in the review text are broken with a zero-width space so untrusted PR content
cannot notify users.

The CLI is pinned to `@opencode/cli@2.6.4`. Keep the version pinned, and do not add
`--ignore-scripts` to the install: the package's postinstall script is required and the CLI aborts
when it is skipped.

## Model notes and failure handling

DeepSeek V4.1 Flash is the default because it is much cheaper than Kimi K3 in the Go allowance
(roughly 43,300 versus 98 estimated requests per 5-hour window; Go monthly limits are $100 versus
$15). Kimi K3 is a stronger, slower, more expensive reviewer.

OpenCode Go's DeepSeek lane has a known upstream bug where tool calls can leak as raw
`<｜DSML｜...>` markup in the assistant's text instead of structured tool calls. The `reviewer`
agent avoids this by disabling all tools and running a single text-only step, so tools are not
advertised to the model. As a guard, the workflow rejects empty output and any output containing
the raw `<｜` tag prefix; a legitimate review that merely mentions the word `DSML` is accepted.

If a run logs `OpenCode produced no usable review` or `OpenCode review failed`, no comment is posted
by design. Switch to another Go model with `OPENCODE_MODEL` (for example `opencode-go/kimi-k3`), or
check the **Review pull request** step log for rate limits, authentication errors or network
failures.

## Requirements

- The GitHub-hosted runner needs outbound access to GitHub, npm and `opencode.ai`. For a
  self-hosted runner, ensure those are reachable.
- The repository must allow Actions to run on pull requests and allow the workflow to use the
  `GITHUB_TOKEN` with the listed permissions.
- Corporate or sensitive repositories need approval before sending diffs to the OpenCode Go model
  provider.

## Troubleshooting

- **No comment:** open the workflow run in **Actions**. The review job logs whether the key was
  missing, OpenCode failed, or the output was rejected. The comment job logs `No review to post.`
  when no artifact was uploaded.
- **Comment is missing after a fork PR:** expected; fork PRs do not receive `OPENCODE_API_KEY` and
  do not get comment permissions.
- **Review looks incomplete:** the reviewer sees only the PR diff and cannot inspect the rest of the
  repository, run tests, or read surrounding callers. It is an advisory pass, not a substitute for
  local review.
