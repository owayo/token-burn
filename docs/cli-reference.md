# CLI reference

Every command and option of `token-burn`. The [README](../README.md#usage) shows the everyday commands.

## Commands

| Command | Description |
|---------|-------------|
| `run` | Execute token consumption (default) |
| `list` | List target directories in processing order (ignores `--limit`, does not execute) |
| `status` | Show agent reset status |
| `init` | Initialize config file and prompt templates |
| `attach [SESSION]` | Reattach to the latest run or a specified session |
| `config` | Create, edit, and save configuration in a TUI (requires a TTY) |
| `clean` | Clean up old report directories |

`init` also accepts `--force` (`-f`) to overwrite existing files without confirmation. If the config file is a symbolic link, `prompts/` is created next to the file it points to.

`config` edits the file selected by `--config <PATH>`, creating one if needed. It validates the draft and shows changes before saving. See [Settings TUI](configuration.md#settings-tui) for controls.

`clean` accepts `--older-than` to override the configured `cleanup_after` duration (e.g., `--older-than 3d`). With `--dry-run` it only lists the directories it would remove. A directory that cannot be removed is reported with its path and the rest are still removed; `clean` then exits with a non-zero status.

## Options

| Option | Short | Description |
|--------|-------|-------------|
| `--config <PATH>` | `-c` | Config file path (default: `~/.config/token-burn/config.toml`) |
| `--agent <NAME>` | | Force specific agent |
| `--dry-run` | `-n` | Preview without executing (`run`, `clean`, and `init`) |
| `--fresh` | | Ignore saved state — both the processed history and saved interrupted sessions — and process all targets from scratch |
| `--no-resume` | | Start every target in a new session, ignoring saved interrupted sessions (processed targets are still skipped) |
| `--limit <N>` | `-l` | Maximum number of targets to process (`N >= 1`) |
| `--no-limit` | | Process all targets without limit |
| `--workers <N>` | `-w` | Number of concurrent workers (`N >= 1`, overrides `parallelism`) |
| `--interactive` | `-i` | Configure targets, execution order, workers, and other run settings in a TUI (`run` only, requires a TTY) |
| `--public-only` | | Process only repositories detected as public |
| `--dedup-scope <SCOPE>` | | How widely processed-target history is shared: `global` / `provider` / `agent` (overrides `dedup_scope`) |
| `--help` | `-h` | Show help |
| `--version` | `-V` | Show version |

`--no-resume` ignores [saved interrupted sessions](usage.md#resuming-interrupted-sessions) for a single run while processed targets are still skipped. A target with a saved session starts a new session instead, and the saved session is discarded right before that new session starts — from then on its context is older than the repository. New interruptions during the run are still saved. `--fresh` goes further and ignores both the processed history and the saved sessions.

`--dedup-scope` overrides the configured [`dedup_scope`](configuration.md#sharing-processed-target-history-across-agents) for a single run. Use `--dedup-scope agent` to opt out of sharing and let this account re-visit repositories another account already processed.

`--workers` overrides the configured `parallelism` for a single run. The number of workers that actually start is capped by the number of tasks, and the effective value is shown as `Workers:` in the execution plan (visible with `--dry-run`).

`--interactive` opens a picker before the run and lists every discovered project, including previously processed ones. Processed projects are marked with `✓` and initially unchecked. The first `limit` unprocessed projects are pre-selected, so pressing Enter runs exactly what a non-interactive run would. You can select processed projects to run them again, and the picker opens even when every project has been processed. `--fresh` and explicit paths ignore history, so those projects have no processed mark. Scan settings and `--public-only` still restrict the candidates.

Keys: `↑↓` / `j` `k` to move, `Space` to toggle, `J` / `K` (or `Shift+↑↓`) to move a row and change the order, `a` / `n` to select all or none, `g` / `G` for top and bottom, `Enter` to run, `q` / `Esc` to cancel. The number shown on each selected row is the order workers will process it in, and rows that will resume an interrupted session are marked with `↻`. It needs a real terminal, so it errors out when stdin or stdout is redirected; combine it with `--dry-run` to review the plan without executing.

Press `Tab` (or `Shift` + `Tab`) to switch to run settings. Use `↑↓` / `j` `k` to choose a field and `←→` / `+` `-` to change workers (at least 1), the usage stop threshold (1–100%), or dry-run mode. `Space` also toggles dry-run mode. Initial values come from CLI options and the configuration file; edits apply only to this run and do not rewrite the file.

In settings, `Tab` / `Enter` / `Esc` returns to the target list. Press `Enter` there to confirm; with dry-run enabled, the action reads `Preview` and only displays the plan. `q` / `Ctrl-C` cancels from either screen.

## Target paths

When you pass one or more `PATH` arguments to `run`, scan discovery and state-based skipping are bypassed for those directories. Equivalent paths such as `repo` and `./repo`, and paths that reach the same directory through a symbolic link, count as one, so the same directory is never executed twice in a single run. With `--public-only`, only the paths that belong to a `username` in `[[scan]]` and are detected as public are processed. Saved interrupted sessions still apply, so after a rate limit, re-running the same `token-burn run PATH...` continues the interrupted session.
