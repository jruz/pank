# Pank extensions

`just run` builds in Docker, runs Pank on the host and watches `extensions/`.
The executable embeds the same Scheme files and runs without a separate Scheme installation.
Outside the checkout, Pank uses the current directory as the project unless `PANK_PROJECT` is set.

Run `just run --continue` (or `pank -c`) to reopen this project's most recent conversation without sending a message.
If there is no checkpoint, Pank starts fresh.
The interactive `/continue` command is different: it starts a new session from `PLAN.md`.

## Trust boundary

Use trusted projects and extensions only.
Shell, file and background tools have your local account's permissions and environment.
The build container does **not** isolate the running agent.

Never put keys in Scheme files or prompts.
Extensions are executable code, not a security boundary.
Provider and renderer code runs in process and an infinite loop there can freeze the interface.

## Customize

Run `pank eject status` to copy a bundled file into `~/.config/pank/` without overwriting existing edits.
Replace `status` with any module below, or use `--extensions-dir DIR` to watch another directory.
Deleting the override restores the embedded implementation.

| Module                                      | Entry point                   | When evaluated                         |
| ------------------------------------------- | ----------------------------- | -------------------------------------- |
| [commands](extensions/commands.scm)         | `handle-command`              | Submitted slash command                |
| [handoff](extensions/handoff.scm)           | `handoff`                     | `/handoff` or `/continue`              |
| [instructions](extensions/instructions.scm) | `instruction-order`           | Startup, session changes and `/reload` |
| [preview](extensions/preview.scm)           | `render-preview`              | `/preview` or `chat_preview`           |
| [prompt](extensions/prompt.scm)             | `render-prompt`               | Editor redraw                          |
| [provider](extensions/provider.scm)         | `provider`, `model`, `effort` | Idle and before each turn              |
| [status](extensions/status.scm)             | `render-dashboard`            | Footer redraw                          |
| [tools](extensions/tools.scm)               | `handle-tool`                 | Before each model tool call            |

### Project instructions

`/instructions` lists selected paths from lowest to highest priority.
`/reload` rereads the policy and files together, retaining the previous snapshot on failure.
Starting a new chat or resuming a checkpoint reads current instructions, not a saved copy.

| Scope          | Search order (first nonblank file wins)                                  |
| -------------- | ------------------------------------------------------------------------ |
| Global         | `~/.config/pank/`, `~/.pank/`, then `$CODEX_HOME/` (default `~/.codex/`) |
| Each directory | `.pank/`, `.codex/`, then the directory itself                           |

Each location checks `AGENTS.override.md` before `AGENTS.md`.
Under your home directory, Pank applies parent rules down to the working directory, excluding home itself.
Elsewhere, it starts at the nearest Git root, or just the working directory if there is none.

Only use trusted workspaces: selected files become model instructions, with deeper rules taking precedence.
The combined prompt addition is limited to 64 KiB and stays stable between reloads.
The isolated `/review` request does not include these instructions.

Use `pank eject instructions` to customize lookup order in `instructions.scm`.
The two lines returned by `instruction-order` can reorder or omit the bundled sources.

### Commands and tools

Command, preview, handoff and tool handlers use fresh Steel engines per invocation.
Each receives strings, with a two-second evaluation timeout and a maximum return size of 65,536 bytes.
Do not depend on state persisting between calls.

`handle-command` can map a command to a native slash command or display a local notice.
Return `#f` to continue normal processing; unrecognized text can be sent to the model.
Aliases are expanded once.

```scheme
(define (handle-command command)
  (cond ((equal? command "/fresh") "/new")
        ((equal? command "/hello") "Local response")
        (else #f)))
```

`handle-tool` receives a name and a JSON argument string.
Return `#f` to delegate or a string to replace the native result without executing it.
Invalid overrides return an error to the model instead of running the native tool.

```scheme
(define (handle-tool name arguments)
  (if (equal? name "write") "Write disabled in this demo" #f))
```

This is not a write protection mechanism: other tools, including shell and background, can still change files.

### Provider and cache

```scheme
(define provider "codex")
(define model "gpt-6.3-astra")
(define effort "medium")
```

`codex` uses the existing ChatGPT login.
`openai` uses the public Responses API and `OPENAI_API_KEY`, billed separately.
Choose a model and effort supported by that backend.

Invalid edits pause sends until corrected.
A turn and all its tool continuations use one provider; the next turn sends active history to the selected backend.
Use `/new` first to start fresh.

`--local-port` routes requests to a loopback test server without sending authentication.
The session cache key survives `/resume`, while `/new` generates a new one.
Changing tools, reasoning effort, model or earlier turns can break prefix reuse.

### Rendering

Renderers are checked every 250 ms, including during replies.
An invalid edit keeps the previous renderer and shows an error.
Use a nonempty string, keep redraws fast and avoid side effects.

Keep the original draft in `render-prompt`'s return value.
The editor places `▏` at the insertion point, moving a trailing `▏` if present.
Neither the cursor nor soft wraps are sent.

```scheme
(render-dashboard model state effort path input cached completed total short short-reset long long-reset account)
```

All arguments are strings; an empty numeric field means unavailable.
`state` is `idle` or `streaming`.
`input` and `cached` reflect the last request of the last successful turn.

`completed` and `total` count project plan checkboxes.
`short` and `long` are reported **used** quota percentages for 5h and 7d, while the bars show **remaining** quota.
Reset values are minutes from now.

Return newline-separated rows with `[[accent]]`, `[[dim]]`, `[[success]]`, `[[warning]]`, `[[error]]` or `[[text]]` color tags.
Older `render-footer` functions receive the first twelve arguments.
For a compact footer, replace the whole file with:

```scheme
(define (render-status model state)
  (string-append model " | " state))
```

## Terminal reference

| Shortcut or command                 | Behavior                                                                                   |
| ----------------------------------- | ------------------------------------------------------------------------------------------ |
| Left/Right, Home/End                | Move by grapheme or to a line boundary                                                     |
| Shift+Enter, Ctrl+J, Alt+Enter      | Insert a newline; some terminals cannot distinguish Shift+Enter from Enter                 |
| Enter                               | Send or queue in order; up to four previews appear above the editor                        |
| Ctrl+C                              | Cancel the active turn, not the queue; exit when idle                                      |
| `/help`                             | Show available commands                                                                    |
| `/new`, `/clear`, `/clw`            | Start fresh without deleting checkpoints                                                   |
| `/sessions`, `/resume [id]`         | List ten recent native checkpoints or restore by ID; plain `/resume` includes legacy chats |
| `/context`, `/omit N`, `/restore N` | Inspect or reversibly filter whole turns including tools, numbered from one                |
| `/usage`, `/cache`                  | Inspect the last successful turn and per-request cache reads and writes                    |
| `/handoff`                          | Ask the current model to update and verify `PLAN.md`                                       |
| `/continue`                         | Checkpoint, start fresh and ask the model to read the plan                                 |
| `/review`                           | Send only the staged diff to a tool-free reviewer on the active provider                   |
| `/jobs`, `/job N`, `/stop-job N`    | List, inspect or cancel process-owned jobs                                                 |
| Alt+O, `/toggle-tools`              | Hide or restore tool rows without modifying history                                        |
| `/preview running`                  | Render synthetic data; also accepts `pending`, `failure` and `monitoring-error`            |

`usage_status` lets the agent inspect the calling request and previous rounds of the current turn.
Cached reads are a subset of input, not additional usage; `--` means unavailable.
Remaining space uses a 400,000-token display budget, not a provider guarantee.

At 80% the bundled footer suggests `/handoff` without sending another request.
Review `PLAN.md` before `/continue`; it must be readable, nonempty and at most 65,536 bytes.
Drafts and queue entries are memory-only and are not restored by `/resume`.

`/review` uses `git diff --cached` without external diff drivers or text conversion.
Check staged files for sensitive content first; diffs over 65,536 bytes are rejected, not truncated.
Review feedback stays in the terminal and never becomes parent history.

The `background` tool supports `start` with `command`, `list`, and `status` or `stop` with `id`.
Pank keeps eight running jobs, 32 recent completions and a 4 KiB combined tail per job.
Jobs survive session switches but are stopped on normal exit; completion does not start a new model turn.

In Herdr, OSC 7501 reports Pank's foreground state and clears on exit.
A batch of queued prompts stays working until the final turn settles.

## Verification

Run `just check`, `just test`, `expect tests/reload.exp rust` and `slop-detector all`.
The terminal fixture runs a fresh binary with disposable state, a local Responses server and a separate Git repository.
