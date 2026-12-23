# Usage

How a run orders and resumes its targets, how the native runtime works, and what it leaves behind. The [README](../README.md#usage) shows the everyday commands, and [cli-reference.md](cli-reference.md) lists every command and option.

## Processing order

Targets are processed **least-recently-modified first**: the repository whose newest file change is the oldest goes first. `defer` keeps its priority, and visibility groups public repositories ahead of private ones **only when at least one `[[scan]]` sets `public_first = true`**. The reordering happens within those groups, and it is a stable sort, so targets sharing a modification time keep their original order. Repositories whose modification time cannot be determined go last within their group. Targets that will [resume an interrupted session](#resuming-interrupted-sessions) are placed ahead of the modification-time order within their group. `token-burn run PATH...` keeps the order given on the command line.

When every `[[scan]]` sets `public_first = false` (or the config has no `[[scan]]` at all), visibility is left out of the sort key entirely, so the order depends only on `defer` and modification time. This matters together with `limit`: while visibility grouping is active, private repositories are never reached as long as at least `limit` public repositories remain queued.

Without this, the processing order was fixed, so every run took the first `limit` targets from the same list head. The already-processed cutoff (`skip_within`, or the previous reset) is an absolute time window, so once a run falls outside it the whole history is invalidated at once and the same head repositories are picked again — while the tail is never reached.

The order is based on the repository's own last file modification time rather than the recorded processing time, so a run that was cut short by a rate limit (and therefore changed nothing) is not treated as progress. The timestamp comes from the newest mtime among files listed by `git ls-files`, which naturally excludes build artifacts and `.gitignore`d paths while still picking up uncommitted edits. `list` and `run` print it next to each target as `(modified: ...)` so the resulting order can be verified at a glance.

## Resuming interrupted sessions

When a Claude Code task ends because the account hit a rate limit (for example `You've hit your session limit · resets 2:30pm (Asia/Tokyo)`), token-burn saves that session's ID. The next `token-burn run` that picks the same repository with the same agent continues the interrupted session with `claude --resume <session_id>` and a continuation prompt instead of starting the work over:

1. `token-burn run` — a task is cut off by the rate limit. It is still reported as failed, its session ID is saved, and the end-of-run summary says so (`↻ Saved 1 interrupted session — run the same command again to continue it`, with the reset time when known).
2. Run the same command again: `token-burn run`, or `token-burn run ~/GitHub/my-repo` for a single repository. If the interruption recorded when the five-hour window resets and that time has not come yet, the whole run starts paused until then — the same pause a run uses when the five-hour window fills up, since that window belongs to the account and would reject the other tasks too. With ai-usage integration, the run refetches usage when it starts and does not wait if a manual reset (or anything else) has already refilled the window; a refill during the pause also resumes the run early (see [Resuming early after a manual reset](rate-limits.md#resuming-early-after-a-manual-reset)). It stops instead if waiting would pass the deadline, and the execution plan shows the hold.
3. The target is listed with a `↻ resume` line (short session ID and when it was rate limited), moved to the front of its group, and continues where the interrupted session stopped.

A saved session is resumed only when all of the following hold. Otherwise the target starts a new session, `list` / `run` show why the saved session was not used, and the unused saved session is discarded right before the new session starts. Keeping it would let a later run go back to that older session if the new one ended without being saved (for example on a retryable error).

- Resuming is enabled: neither `--no-resume` nor `--fresh` is given, and `resume_interrupted` is not `false`.
- The agent's `command` does not pass its own session flags (`--resume` / `-r`, `--continue` / `-c`, `--session-id`, `--fork-session`, `--no-session-persistence`, `--from-pr`). If it does, an added `--resume` would conflict with them, so interrupted sessions of that agent are neither saved nor resumed (a session saved earlier is listed with the reason it is not used).
- The target's prompt is unchanged since the interruption. Continuing old instructions after you edited them makes no sense.
- No agent within the current [`dedup_scope`](configuration.md#sharing-processed-target-history-across-agents) has processed the target since the interruption — with `dedup_scope = "global"`, for example, another account may have finished it in the meantime.

There is no fixed expiry. Claude Code deletes old transcripts according to its own retention settings, so whether a session still exists is found out by resuming it:

| Outcome of the resumed task | Saved session |
|-----------------------------|---------------|
| Success | Removed; the target is recorded in `state.json` |
| Rate-limited again | Saved again with the new interruption time and a cleared failure count, so the next run continues the same session |
| The session no longer exists | Removed, and a new session starts right away with the original prompt in the same task. That attempt is logged to `<NNNN>_<name>.fresh.jsonl` / `.fresh.log` next to the original log |
| A temporary failure before launch (the command exits with code 75 and leaves no result) | Kept unchanged and not counted as a failure. The task is recorded as a retry, and the next run resumes the same session again |
| Any other failure, including a crash that leaves no result (except exit code 75) | Kept, since failures such as an expired login are not the session's fault. After 3 failed resume attempts it is dropped, and the next run starts fresh |
| Retryable error or cancellation (Ctrl-C) | Kept unchanged |

Exit code 75 (`EX_TEMPFAIL` in sysexits.h) means "gave up for a temporary reason before starting the agent". If your `command` is a wrapper script that syncs settings before launching `claude`, make it exit with 75 on temporary pre-launch failures such as a sync conflict or a lock timeout. The agent never ran a single turn, so the task is counted neither as a failure nor as a failed resume attempt, and the next run processes it again (the same applies to agents other than `claude`). Any other non-zero exit still counts as a failure. Claude Code itself never exits with 75, so this cannot be mistaken for a crash that leaves no result, such as failing to load a transcript. Counting these would let parallel workers that start at the same moment and collide in the wrapper push saved sessions toward the 3-attempt limit until they are dropped.

The built-in continuation prompt (in English) tells Claude that the previous session was cut off by a rate limit and this one continues it; to check the repository first (`git status`, the current branch, `git worktree list`, uncommitted changes); that subagents and background tasks that were running have stopped, so their results must be verified rather than assumed; not to blindly repeat operations that already completed, such as commits, pushes, and releases; and then to finish the rest of the original instructions. Replace it with [`[prompts].resume`](configuration.md#prompts).

Only `claude` agents are covered, and only when the task ended on a rate limit. Retryable errors (such as `API Error: Connection closed mid-response`), crashes, cancellations, and logging-pipeline failures still start over on the next run, and Codex sessions are not resumed. Sessions are saved per agent: a transcript lives in that account's `CLAUDE_CONFIG_DIR`, so another account cannot continue it.

Resumable targets are moved to the front of their group. `defer` and `public_first` grouping still come first, but within a group resumable targets go ahead of the least-recently-modified order: an interrupted repository was being modified right up to the interruption, so oldest-first ordering alone would push it to the end, where `limit` could drop it before it is ever resumed. `token-burn run PATH...` keeps the command-line order and still resumes. For a resumed task, the execution plan shows `Resume: <session id>` and the continuation prompt as its prompt, and the `-i` picker marks the row with `↻`.

Saved sessions are stored in `resume.json` next to `state.json` (default `~/.config/token-burn/resume.json`) and updated with the same sidecar lock and atomic rename. They live in a separate file so that `state.json` keeps its format and older token-burn versions can still read it. `--no-resume` ignores saved sessions for one run, and `resume_interrupted = false` turns the feature off entirely.

## Native split-screen execution

`token-burn run` displays the monitor and worker panes in its own ratatui interface. No tmux installation is required. Each worker has a pseudo-terminal for terminal input, colors, and resize events. Narrow terminals show the selected pane; workers that do not fit on screen keep running.

| Key | Action |
|-----|--------|
| `Tab` / `Shift-Tab` / `Left` `Right` | Select a pane |
| `z` | Zoom or restore the selected pane |
| `a` | Enter a directory path to add to the current run; Enter adds it, Esc cancels |
| `PageUp` / `PageDown`, `k` / `j` | Scroll the selected worker (up to 5,000 lines) |
| `End` | Return to live output |
| `i` | Forward input to the selected worker |
| `Ctrl-G` | Leave input mode |
| `d` / `q` | Detach and keep execution running |
| `Ctrl-C` | Stop starting tasks and wait for running tasks; press again while stopped to force termination |

Added directories join the end of the queue with the current agent and prompt settings, including a dedicated prompt from `[[targets]]` if configured. Relative paths use the directory from which you attached the TUI; `~` and paths containing spaces are supported. Invalid and duplicate directories leave the input open with an error. The run waits while this input is open, even if its existing tasks finish. A disconnected client releases that wait automatically. Stopping, expired, and `--public-only` runs do not accept additional directories.

In input mode, keys and pasted text go to the selected worker, including `Ctrl-C`. Use `Ctrl-G` first to stop the whole run. Codex stdin remains `/dev/null`. If a worker stops accepting input, its pending input stays in order while stop requests and controls for other workers continue to be processed.

```bash
# Reattach to the last run started with the default configuration
token-burn attach

# Reattach using another configuration
token-burn --config ./config.toml attach

# Use the session path printed when detaching
token-burn attach /path/to/report/.runtime
```

Execution runs independently of the screen. Detaching or losing the terminal leaves deadline checks, usage gates, and pause recovery active. Only one screen can attach to each session. Attaching to a completed session displays its final summary.

Tasks start only after all pseudo-terminals are ready. Startup failure terminates workers already created. Every run uses its own directory, leaving other runs and queues alone. Workers and the monitor share the original reset timestamp, so startup work cannot extend the deadline.

Completion prints the final tally and log path. Up to 20 failure or retry reasons follow it; all reasons are saved to `errors.txt`. A failure to save that file produces a warning and does not prevent the summary or cleanup. Session metadata and the last screen are retained in `.runtime/` within the report directory; prompts, executable scripts, and the agent's environment values are deleted after completion. Report cleanup skips active runs. With redirected stdin or stdout, the client waits without drawing and prints the final summary.

A temporary failure to publish a screen snapshot leaves workers running and is retried. Startup metadata is saved before workers can claim tasks. Execution scripts and prompts are cleaned up after errors, and when a run fails to start, as well as after successful completion. A symlinked configuration uses the same session lookup for `run` and `attach`.

Only one run can be active for a configuration at a time. Use `token-burn attach` to return to its screen.

## Dry run

- **Dry run**: Preview execution plan without running commands
- **Credential-safe command display**: Redacts environment assignments and common credential option values as `<redacted>` in dry-run plans, the monitor, and ai-usage startup errors while executing the original values unchanged. Only `KEY=VALUE` pairs that precede the executable (the `env FOO=1 cmd` prefix) count as environment assignments — subcommand options such as `codex -c model='gpt-5.3-codex'` or the auto-injected `-c approval_policy=never` stay visible, since hiding them would defeat the point of a dry run. Assignments after options such as `env -u KEY` (also when bundled, as in `env -iu KEY`) are also redacted; `env -S` / `--split-string` arguments are redacted in full

## Logs and state

Claude Code informational notices appear on their own line in the worker pane and formatted log. Task notifications show elapsed time when Claude Code reports it, even when the notification has no token counts. Tool names, task states, and metadata in the result footer are formatted on one line per entry, with terminal control sequences removed.

Result classification and interrupted-session recording read Claude Code JSONL one line at a time. Both use the same result selection rule and skip trailing notification turns that performed no work when an earlier result is available.

- **Classification failures**: An abnormal classifier exit records a failure even if the AI command exited successfully
- **Collision-safe logs**: Per-task logs are numbered to avoid overwrite when display names collide
- **Logging pipeline safety**: Marks a task failed if `format-stream` / `format-codex`, `tee`, or raw jsonl capture fails instead of recording it as completed. A target directory deleted or renamed between scan and execution is reported accurately as `target directory is unavailable` instead of an unrelated logging pipeline failure
- **Interrupted-session persistence**: Saves resume information and updates failed-resume counts before publishing completion markers, so automatic session teardown cannot interrupt those writes
- **Concurrent-safe state**: Parallel workers update `state.json` with atomic rename under a stable sidecar lock file; malformed or unreadable existing state aborts the update without overwriting previously recorded history

Logs are written under `report_dir` (default `~/Documents/token-burn`), and report directories of runs that finished longer than `cleanup_after` ago are deleted automatically; see [Settings](configuration.md#settings).
