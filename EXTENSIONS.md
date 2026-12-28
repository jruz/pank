# Pank extensions

`just run` builds in Docker, runs Pank on the host and watches `extensions/`.
The executable embeds the same Scheme files and runs without a separate Scheme installation.
Outside the checkout, Pank uses the current directory as the project unless `PANK_PROJECT` is set.

Run `just run --continue` (or `pank -c`) to reopen this project's most recent conversation without sending a message.
If there is no checkpoint, Pank starts fresh.
The interactive `/continue` command resumes the latest project session.

Run `pank --resume` to pick a saved conversation, or `pank --resume ID` to open one directly.
Run `pank --reference` to start a new conversation that can read a saved one, or `pank --reference ID` to choose it directly.
With `-p`, `--resume` and `--reference` need an ID.

## Trust boundary

Use trusted projects and extensions only.
Shell, file and background tools have your local account's permissions and environment.
The build container does **not** isolate the running agent.

Never put keys in Scheme files or prompts.
Extensions are executable code, not a security boundary.
Provider code runs in process and an infinite loop while handling a request can freeze the interface.

Pank stops a file that loops while starting, reloading or drawing and names it.
The interface keeps working with the bundled version until the file is stopped, then returns to the last working version.
`pank -p` exits with an error when `config.scm` loops.

## Customize

Run `pank eject status` to copy a bundled file into `~/.config/pank/` without overwriting existing edits.
Replace `status` with any module below, or use `--extensions-dir DIR` to watch another directory.
Deleting the override restores the embedded implementation.

Pank evaluates the embedded file first, then your override, for every module.
Define only what you want to change.
Bundled functions use your constants, lists and helpers.

| Module                                      | Entry point                          | When evaluated                         |
| ------------------------------------------- | ------------------------------------ | -------------------------------------- |
| [commands](extensions/commands.scm)         | `handle-command`                     | Submitted slash command                |
| [handoff](extensions/handoff.scm)           | `session-workflow`                   | Session commands                       |
| [handoff](extensions/handoff.scm)           | `handoff`                            | Instruction loading and summary text   |
| [handoff](extensions/handoff.scm)           | `summary-prompt`                     | After worker shutdown for handoff      |
| [handoff](extensions/handoff.scm)           | `context-support`                    | Each turn and manual context edits     |
| [handoff](extensions/handoff.scm)           | `context-projection`                 | Context compaction                     |
| [handoff](extensions/handoff.scm)           | `context-handoff`                    | Context compaction                     |
| [handoff](extensions/handoff.scm)           | `agent-action`                       | Non-summary main replies               |
| [handoff](extensions/handoff.scm)           | `reference-prompt`                   | `/reference` and `--reference`         |
| [help](extensions/help.scm)                 | `help-view`, `help-card`             | Help redraw                            |
| [instructions](extensions/instructions.scm) | `instruction-order`                  | Startup, session changes and `/reload` |
| [lifecycle](extensions/lifecycle.scm)       | `lifecycle-command`                  | Messages, Pank tool calls and replies  |
| [lifecycle](extensions/lifecycle.scm)       | `lifecycle-result`                   | After each hook program finishes       |
| [preview](extensions/preview.scm)           | `render-preview`                     | `/preview` or `chat_preview`           |
| [activityline](extensions/activityline.scm) | `render-activityline`                | Activity redraw                        |
| [conversation](extensions/conversation.scm) | `render-response`, `render-markdown` | Conversation redraw                    |
| [context](extensions/context.scm)           | `context-view`, `context-card`       | Context manager redraw                 |
| [sessions](extensions/sessions.scm)         | `sessions-view`, `session-card`      | Session picker redraw                  |
| [sessions](extensions/sessions.scm)         | `read-session-page`                  | `sessions_read` calls                  |
| [layout](extensions/layout.scm)             | `layout`, `layout-blocks`            | Terminal redraw                        |
| [messages](extensions/messages.scm)         | `render-messages`                    | Notification redraw                    |
| [messenger](extensions/messenger.scm)       | `messenger-event`, `messenger-tool`  | Session events and `messenger` calls   |
| [woodpecker](extensions/woodpecker.scm)     | `woodpecker-event`                   | Session events, responses and timers   |
| [exa](extensions/exa.scm)                   | `exa-request`, `exa-response`        | `exa_search` calls                     |
| [mcp](extensions/mcp.scm)                   | `mcp-definitions`, `mcp-response`    | Main and subagent turns, MCP calls     |
| [accounts](extensions/accounts.scm)         | `account-event`                      | Session events and `/account`          |
| [codex-models](extensions/codex-models.scm) | `discovery-event`                    | `/codex-models`, responses and timers  |
| [input](extensions/input.scm)               | `render-prompt`                      | Editor redraw                          |
| [models](extensions/models.scm)             | `select-model`                       | Startup and extension changes          |
| [providers](extensions/providers.scm)       | `register-provider`                  | Startup and extension changes          |
| [statusline](extensions/statusline.scm)     | `render-statusline`                  | Footer redraw                          |
| [tools](extensions/tools.scm)               | `handle-tool`                        | Before each model tool call            |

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

Set `load-agents-md` in a subagent role to choose what it receives:

- `#t` loads global and project instructions.
- `"project"` loads project instructions only.
- `#f` loads none.

Use `pank eject instructions` to customize lookup order in `instructions.scm`.
The two lines returned by `instruction-order` can reorder or omit the bundled sources.

### Commands and tools

Command, preview, handoff and tool handlers use fresh Steel engines per invocation.
Each receives strings and can return at most 65,536 bytes.
Do not depend on state persisting between calls.

Pank stops a handler after about three seconds, or later when the computer is busy.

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

### Events

Add any `.scm` file to the extension directory to load it.
A bundled module's override can use the same functions.

```scheme
(on "tool_end"
  (lambda (event)
    (if (equal? (ui-field event "status") "error")
        (action-steer "Explain the failure before continuing.")
        #f)))
```

- Call `on` with an event name and a function of one argument.
- Read event fields with `ui-field`.
- Every event has `name`, `agent` and `session`.
- `agent` is `main` or the subagent's role.

| Event              | Fields                                            |
| ------------------ | ------------------------------------------------- |
| `session_start`    |                                                   |
| `session_end`      |                                                   |
| `turn_start`       |                                                   |
| `turn_end`         | `outcome`: `done`, `error` or `cancelled`         |
| `message`          | `role`: `user` or `assistant`, `text`             |
| `tool_start`       | `tool`, `call`, `arguments`                       |
| `tool_progress`    | `tool`, `call`, `index`, `status`, `elapsed`      |
| `tool_end`         | `tool`, `call`, `output`, `status`                |
| `model_change`     | `provider`, `model`, `thinking`                   |
| `request_accepted` |                                                   |
| `peer_message`     | `message`: a message from another session         |
| `job_start`        | `id`, `command`                                   |
| `job_end`          | `id`, `outcome`, `notice` (`#f` when silent)      |
| `response`         | `key`, `status`, `body`, `failure`, `retry_after` |
| `timer`            | `key`                                             |
| `command`          | `command`, `arguments`                            |

Return `#f`, one action or a list of actions.

| Action                                            | Effect                                                                |
| ------------------------------------------------- | --------------------------------------------------------------------- |
| `(action-notice text)`                            | Show text in the messages block                                       |
| `(action-tool-notice text)`                       | Show text in the tool views                                           |
| `(action-steer text)`                             | Send a user message to the session that fired                         |
| `(action-steer-turn text)`                        | Send a user message to the turn that fired                            |
| `(action-cancel)`                                 | Cancel the turn that fired                                            |
| `(action-submit text)`                            | Queue text as if typed, starting a turn when idle                     |
| `(action-fact name json)`                         | Publish a live value in the `extensions` field of `ui-snapshot`       |
| `(action-peer-listen directory status)`           | Bring the session online for other sessions                           |
| `(action-peer-status status)`                     | Report `idle` or `busy` to other sessions                             |
| `(action-peer-close)`                             | Take the session offline                                              |
| `(action-fetch key url token-variable)`           | Request a URL with the bearer token in that environment variable      |
| `(action-request key url authentication headers)` | Request a URL with a provider's `authentication` and `headers` values |
| `(action-timer key milliseconds)`                 | Wait without blocking                                                 |
| `(action-refresh-quotas provider)`                | Reload a provider's quotas and resend its paused requests             |

- Handlers run in file name order, then in the order they were registered.
- Each file keeps its own state until it is edited.
- A handler stops after two seconds.
- A failed handler shows its file and event while the others still run.
- A turn waits for its handlers before the next model request.
- Steering from `turn_end` reaches the next turn.
- `action-steer-turn` text is dropped when its turn ends first.
- Delivered steering emits a `message` event before `turn_end`.
- A cancelled tool emits no `tool_end`.
- `tool_progress` reports each codemode read, codemode script and background command.
- `index` is the position of that operation in the call.
- `status` is `running`, `success` or `error`.
- Background commands report progress after `tool_end`.
- With `-p`, notices and submitted text go to stderr.
- `request_accepted` means the model received everything delivered so far.
- `action-fetch` and `action-request` answer with a `response` event carrying the same `key`.
- With `--local-port`, `action-request` goes to the loopback server without credentials.
- `action-fetch` always contacts its own URL.
- `action-timer` answers with a `timer` event carrying the same `key`.
- Reusing a pending `key` replaces the earlier fetch or timer.
- Start each `key` with the extension name because every extension receives these events.
- `command` fires for each slash command that `route-command` maps to `extension`.
- `body` is parsed JSON or text of at most 4 MiB.
- `failure` is `#f` after a successful response.

### Registered tools

```scheme
(register-tool "shout" "Repeat text loudly"
  "{\"type\":\"object\",\"properties\":{\"text\":{\"type\":\"string\"}},\"required\":[\"text\"]}"
  (lambda (arguments) (string-append (string->upper (ui-field arguments "text")) "!")))
```

- Pass the name, description, JSON schema and handler.
- Return text of at most 65,536 bytes within two seconds.
- List the name in a subagent role's `tools` to offer it there.

Call `register-request-tool` when the tool needs an HTTP response:

```scheme
(register-request-tool "lookup" "Look up a word"
  "{\"type\":\"object\",\"properties\":{\"word\":{\"type\":\"string\"}},\"required\":[\"word\"]}"
  '("header" "x-api-key" "LOOKUP_API_KEY")
  (lambda (arguments)
    (tool-request "https://lookup.example/v1" '()
      (string-append "{\"word\":" (json-string (ui-field arguments "word")) "}")))
  (lambda (response) (ui-field (ui-field response "body") "meaning")))
```

- Pass an `authentication` value as in [Providers](#providers).
- Return `tool-request` with a URL, a list of `(name value)` headers and a JSON body to POST.
- Read `status`, `body` and `failure` in the last function as in a `response` event.
- Call `error` there to report a failed tool call.
- Pank hides the tool while its key is not set.

### Keys

- Set a key as an environment variable before starting Pank.
- Or save it by variable name in `~/.config/pank/keys.json`.
- The environment variable takes precedence.

```json
{ "EXA_API_KEY": "..." }
```

### MCP servers

Declare `mcp-servers` in `config.scm` to offer the tools of MCP servers:

```scheme
(define mcp-servers
  '(((name "github")
     (command ("github-mcp-server" "stdio"))
     (keys ("GITHUB_PERSONAL_ACCESS_TOKEN")))
    ((name "linear")
     (url "https://mcp.linear.app/mcp")
     (authentication ("bearer" "LINEAR_API_KEY")))))
```

- Set `command` to run a local server or `url` to reach a remote one over streamable HTTP.
- List the [keys](#keys) a local server needs in `keys`.
- Pass `authentication` and `headers` to a remote server as in [Providers](#providers).
- Each tool is named after its server, such as `github_search_code`.
- Characters other than letters, digits, `_` and `-` become `_`.
- List those names in a subagent role's `tools` to offer them there.
- The first turn waits until every server has answered or failed.
- A server that fails shows its reason and offers no tools.
- Restart Pank to connect to a failed or stopped server again.
- Changing a server in `config.scm` reconnects only that server.
- Set `mcp-startup` in [mcp.scm](extensions/mcp.scm) to the milliseconds a server has to start.
- Local servers run with your local account's permissions and environment.

### Exa

The agent searches the web through `exa_search`.

- Set `EXA_API_KEY` as described in [Keys](#keys).
- Set `exa-results` to the number of results per search.
- Set `exa-result-characters` to the text length of each result.

### Context manager

`/context` lists every turn and the remaining context budget.

- Press Space or Enter to omit or restore the selected turn from the next model request.
- A turn includes its replies and tool calls.
- The conversation and the saved session keep omitted turns.
- A change made during a reply applies when that reply ends.
- Set `context-budget` in [usage.scm](extensions/usage.scm) to change the budget.

### Session references

`/reference` starts a new session whose agent reads a saved one through `sessions_read`.

- The new session starts without the earlier transcript.
- The saved session stays unchanged.
- `sessions_read` resolves a full ID or unique prefix in the current project or the requested `path`.
- It returns user and assistant text unless the agent asks for tool details.
- Set `session-page-bytes` to change the size of each page, up to 65,536 bytes including labels.
- Define `reference-prompt` to change the first message.

### Messenger

Sessions on this machine exchange messages through the `messenger` tool.

- Run `/messenger` to check the connection, mailbox, reachable sessions and recent messages.
- Watch the status line for unread messages.
- Normal messages wait until the recipient is idle.
- Urgent messages steer a busy recipient.
- An urgent message left over when a turn ends starts the next one.
- Sending with unread messages returns them instead of sending the draft.
- Only a reply acknowledges a message.
- Messages disappear when the session ends or `messenger.scm` changes.
- Subagents do not receive messages.
- Set `messenger-directory` to choose where sessions meet, relative to the configuration directory.
- Call `peer-list`, `peer-find` and `peer-send` with that directory from any extension.

### Woodpecker

The agent follows CI pipelines through `woodpecker_watch`, `woodpecker_status` and `woodpecker_unwatch`.

- Set `WOODPECKER_SERVER` and `WOODPECKER_TOKEN` before starting Pank.
- Run `/woodpecker` to check each watch, its last poll and recent updates.
- Watch the status line for active watches and failing connections.
- Updates wait until the agent is idle.
- Failed pipelines arrive with excerpts from the failed steps.
- Lines that look sensitive are left out of those excerpts.
- Network failures, HTTP 429 and HTTP 5xx are retried before a watch stops.
- A stopped watch sends its reason to the agent.
- Watches end with the session or when `woodpecker.scm` changes.
- Set `woodpecker-poll` to the milliseconds between checks.
- Set `woodpecker-retries` to the milliseconds before each retry.

### Codex accounts

`/account` switches Codex to the next saved login and sends `continue`.

- Run `/account name` to choose a login.
- Watch the status line for the active account.
- Every Pank session shares the selected account.
- Save each login by name under `accounts` in `~/.config/pank/auth.json`.
- Copy the login at the top level of that file into one of those entries.
- Set `account-follow-up` to `#f` to switch without sending a message.
- Call `chatgpt-accounts` and `chatgpt-select-account` from any extension.

```json
{
  "access_token": "...",
  "refresh_token": "...",
  "accounts": {
    "personal": { "access_token": "...", "refresh_token": "..." },
    "work": { "access_token": "...", "refresh_token": "..." }
  }
}
```

### Codex models

`/codex-models` downloads the models available to the active Codex login.

- Add a discovered model to `models` in `config.scm` as `codex/name:level`.
- Run it again to refresh the list.
- Pank keeps the previous list when a refresh fails.
- The downloaded list replaces the bundled Codex models.
- Models declared in your own `providers/codex.scm` take precedence.
- Delete `~/.config/pank/models/codex.json` to return to the bundled models.
- Call `saved-provider-models` and `save-provider-models` from any extension.

### DeepSeek account

`/deepseek` shows the account status, remaining balance and endpoint.

- Run `/deepseek models` to download the available models.
- Run `/deepseek endpoint URL` to send requests and the API key to a trusted base URL.
- Run `/deepseek endpoint reset` to return to the default endpoint.
- Call `saved-provider-base`, `save-provider-base` and `reset-provider-base` from any extension.

### Provider and cache

```scheme
(define models '("codex/gpt-6.3-astra:medium"))
```

- List presets as `provider/model:level` in cycle order in [config.scm](extensions/config.scm).
- Use `codex` for the existing ChatGPT login.
- Use `openai` for the public Responses API and `OPENAI_API_KEY`, billed separately.
- Use `deepseek` for DeepSeek and `DEEPSEEK_API_KEY`, billed separately.
- Use `claude-agent` for Claude through the installed and signed-in Claude Code.
- Choose a model and level declared by that provider.

Unknown models, unsupported levels and other invalid edits pause sends until corrected.
A turn and all its tool continuations use one provider; the next turn sends active history to the selected backend.
Use `/new` first to start fresh.

`--local-port` sends each endpoint's path to a loopback test server without authentication.
The session cache key survives `/resume`, while `/new` generates a new one.
Changing tools, reasoning effort, model or earlier turns can break prefix reuse.

Above the input, Pank counts down the last five minutes before the prompt cache expires, then shows how long ago it expired.

- Run `/reference-this` to continue an expired conversation in a fresh session.
- Set `cache-seconds` in a [provider](#providers) to change the lifetime.
- Set `cache-warning-seconds` in [messages.scm](extensions/messages.scm) to change when the countdown starts.
- Run `/cache` to compare each request with the one before it.
- Read `changed` to find what altered the prefix.
- Read `prefix unchanged` as a miss Pank did not cause.
- Requests from before a restart end with `[saved]`.
- Session files store prefix fingerprints, never copies of the prompt in them.
- Change the report with `cache-report` in [usage.scm](extensions/usage.scm).

### Providers

- Add `providers/<name>.scm` to the extension directory to define a provider.
- Edit it while Pank runs to hot-reload it.
- Call `register-provider` again to replace only the fields you pass.
- Use `provider-fields` to copy another provider's definition.

```scheme
(register-provider "acme"
  (append
    (list
      (cons 'label "Acme")
      (cons 'endpoint "https://api.acme.example/v1/responses")
      (cons 'authentication '("bearer" "ACME_API_KEY"))
      (cons 'models '(("rocket" 200000 "low" "medium" "high"))))
    (provider-fields "openai")))
```

Declare each model as its name, context window and thinking levels in cycle order.
Use `#f` when the context window is unknown.

| Field                | Value                                                                                |
| -------------------- | ------------------------------------------------------------------------------------ |
| `label`              | Display name                                                                         |
| `models`             | List of model declarations                                                           |
| `cache-seconds`      | Prompt cache lifetime after its last use, or `#f` to hide the warning                |
| `endpoint`           | Request URL or a procedure returning it                                              |
| `authentication`     | `("chatgpt")`, `("bearer" "ENV_NAME")`, `("header" "NAME" "ENV_NAME")` or `("none")` |
| `headers`            | List of `(name value)`                                                               |
| `session-headers`    | Header names that carry the session cache key                                        |
| `request-body`       | Function of model, effort, instructions, input, tools and cache as JSON              |
| `event-kind`         | Function from a stream event to its JSON kind                                        |
| `response-event`     | Function from a kind to an action and JSON pointer                                   |
| `rejection`          | Function from a rejected status, body and Unix time to its message and usage limit   |
| `normalize-complete` | Function from the final payload to `output` and `usage` JSON                         |
| `normalize-item`     | Function applied to each output item                                                 |
| `normalize-limits`   | Function applied to streamed quota limits                                            |
| `quota-headers`      | Lists of minutes, used percent and reset header names                                |
| `quota-paths`        | JSON pointers to streamed quota windows                                              |
| `quota-slot`         | Function from window minutes to `short`, `long` or `ignore`                          |
| `status-endpoint`    | Quota URL or `#f`                                                                    |
| `status-windows`     | Function from the quota response to window JSON                                      |

Define these fields instead of the request fields to run a local process that exchanges JSON lines:

| Field            | Value                                                                            |
| ---------------- | -------------------------------------------------------------------------------- |
| `process-launch` | Function of instructions and tools to the command and its startup input          |
| `process-select` | Function of model and effort to launch arguments and input for a running process |
| `process-resume` | Function from the saved session to launch arguments                              |
| `process-input`  | Function of mode, new history items, note and job notice to input lines          |
| `process-event`  | Function from an output line to an activity                                      |

Or define `acp-config` instead of the request or process fields to run an ACP stdio server in Rust core:

| Field        | Value                                                                                                                                      |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------ |
| `acp-config` | Zero-argument function returning command, arguments, environment, hidden, missing, signed_out, auth_method, model_option and effort_option |

- Return `text`, `calls`, `finished`, `failed`, `limits`, `message`, `reply`, `ready`, `started` or `ignore` as the activity `type`.
- Return `text`, `message`, `complete`, `limits`, `error`, `failed` or `ignore` from `response-event`.
- Add `limit` with `resets_at` in Unix seconds to a `failed` activity caused by a usage limit.
- Return `message` when the text that follows belongs to a new message.
- Follow every action except `ignore` and `message` with a space and a JSON pointer.
- Translate history from Responses items in `request-body`.
- Return Responses items from `normalize-item`.
- Wrap content only your provider understands as a `provider_block` item with `provider` and `block` strings.
- Skip `provider_block` items from other providers in `request-body`.
- See [claude-agent.scm](extensions/providers/claude-agent.scm) for a provider that runs a local process.
- See [codex.scm](extensions/providers/codex.scm) for every field in use.

### Rendering

File change events reload renderers, including during replies.
An invalid edit keeps the previous renderer and shows the error with its cause.

An invalid layout at startup falls back to the bundled layout until the file is fixed.
Return text, keep redraws fast and avoid side effects.

### Layout blocks

- Define block order in `layout-blocks` in [layout.scm](extensions/layout.scm).
- Return each block as `(list name height gap visible)`.
- Use string names to select the built-in blocks or a custom renderer.
- Assign `"fill"` height to the conversation.
- Keep exactly one visible `"fill"` block.
- Use `"auto"` to measure a text block's wrapped content.
- Use a positive integer to cap a block at that many rows.
- Capped blocks shrink before `"auto"` blocks on short terminals.
- Set `gap` to the number of rows before the block.
- Set visibility with `#t` or `#f`.
- Use `#f` to stop a block's renderer.
- Empty and hidden blocks consume no rows or gaps.
- Return three space-separated numbers from `layout`.
- Set the first number to conversation spacing.
- Set the second number to input padding.
- Set the third number to panel margin.
- Define `(render-messages feedback hints errors)` in [messages.scm](extensions/messages.scm).
- Accept string arguments in that renderer.
- Define `(render-activityline event)` in [activityline.scm](extensions/activityline.scm).
- Expect `#f` while no tool call is shown.
- Set `activityline-seconds` to the whole seconds a finished call stays visible.
- Read the same fields as `tool-card`, plus `agent` for a subagent's call.
- Call any helper from [tool-view.scm](extensions/tool-view.scm) there.
- Define `(render-working state frame)` in [input.scm](extensions/input.scm) for the left of the input's top border.
- Define `(render-scroll-label messages columns)` in [input.scm](extensions/input.scm) for the right of that border.
- Read `messages` as the number of new replies below.
- Fit the scroll label in `columns`.
- Return text or `ui-style` and `ui-row` values from those three functions.
- Return `"bottom"` from `on-mouse` to jump to the latest message.
- Read `scroll-label` in its `target` argument when the pointer is on the scroll label.
- Scroll oversized messages with Alt+PageUp, Alt+PageDown or the wheel over the block.
- Set the overflow hint with the `messages-overflow` event in [interface.scm](extensions/interface.scm).
- Set the undelivered message color and style with `message-pending-style` in [interface.scm](extensions/interface.scm).
- Combine `ui-style` names with spaces, such as `"muted italic"`.
- Create `<name>.scm` with a zero-argument `render-block` for each custom block.
- Return newline-separated text from custom renderers.
- Prefix a custom row with a color name and a space to style it.
- Read shared runtime facts through `ui-snapshot`.
- Edit layout and block files while Pank runs to hot-reload them.

### Input and statusline

Keep the original draft in `render-prompt`'s return value.
The editor places `▏` at the insertion point, moving a trailing `▏` if present.
Neither the cursor nor soft wraps are sent.

- Use `pank eject statusline` to install a standalone replacement.
- Edit `statusline.scm` to define a zero-argument `render-statusline`.
- Read runtime facts through `ui-snapshot` and `ui-field`.
- See [src/facts.rs](src/facts.rs) for named fields.
- Read custom facts from the `extensions` field.

Return newline-separated rows with color tags such as `[[cyan]]` and `[[reset]]`.
Keep formatting helpers in the replacement file.
See [examples/plan/statusline.scm](examples/plan/statusline.scm) for an opt-in dashboard.

```scheme
(define (render-statusline)
  (define facts (ui-snapshot))
  (string-append (ui-field facts "provider") " | "
    (ui-field (ui-field facts "session") "state")))
```

## Terminal reference

| Shortcut or command              | Behavior                                                                                |
| -------------------------------- | --------------------------------------------------------------------------------------- |
| Left/Right, Home/End             | Move by grapheme or to a line boundary                                                  |
| Shift+Enter, Ctrl+J, Alt+Enter   | Insert a newline; some terminals cannot distinguish Shift+Enter from Enter              |
| Enter                            | Send or queue in order; up to four previews appear above the editor                     |
| Ctrl+C                           | Cancel the active turn, not the queue; exit when idle                                   |
| `?`                              | List shortcuts by view from an empty draft or a tool view; Esc returns                  |
| `/help`                          | Show available commands                                                                 |
| `/new`, `/clear`, `/clw`         | Start fresh without deleting checkpoints                                                |
| `/sessions`                      | List ten recent native checkpoints                                                      |
| `/resume [id]`                   | Pick a saved session, or restore one by ID                                              |
| `/reference [id]`                | Start a new session that can read a saved one                                           |
| `/reference-this`                | Start a new session that can read the current one                                       |
| `/context`                       | Open the context manager                                                                |
| `/omit N`, `/restore N`          | Reversibly filter whole turns including tools, numbered from one                        |
| `/usage`, `/cache`               | Inspect the last successful turn, or cache reads, writes and prefix changes per request |
| `/codex-models`                  | Refresh the models available to the active Codex login                                  |
| `/messenger`                     | Inspect messages between sessions and who is online                                     |
| `/woodpecker`                    | Inspect CI watches, their last poll and recent updates                                  |
| `/compact`                       | Continue in this session without tool history                                           |
| `/handoff`                       | Summarize and continue in a fresh session                                               |
| `/continue`                      | Resume the latest session for this project                                              |
| `/jobs`, `/job N`, `/stop-job N` | List, inspect or cancel process-owned jobs                                              |
| Alt+O, `/toggle-tools`           | Hide or restore tool rows without modifying history                                     |
| `/preview running`               | Render synthetic data; also accepts `pending`, `failure` and `monitoring-error`         |

`usage_status` lets the agent inspect the calling request and previous rounds of the current turn.
Cached reads are a subset of input, not additional usage; `--` means unavailable.
Remaining space uses a 400,000-token display budget, not a provider guarantee.

Pank compacts before a request once the context reaches 400,000 tokens or 75% of the model's window.
`/compact` and the `compact_context` tool do the same on demand.

- The main agent and each subagent continue in the same session with a fresh context.
- The fresh context keeps every user and assistant message, including omitted turns.
- Tool calls and results stay in the saved session, which the agent reads through `sessions_read`.
- A subagent gets `sessions_read` after compaction, even if its role does not list it.
- Subagents, background jobs and queued steering are kept.
- The turn stops with an error when the messages alone exceed the budget.
- `/compact` waits for the active turn to finish.
- Set `context-budget` or `window-percent` in [usage.scm](extensions/usage.scm) to change the budget.
- Define `context-handoff` in [handoff.scm](extensions/handoff.scm) to change the message.
- Return the restored `roles` and the `message` as JSON from `context-projection`.
- Add each custom provider to `provider-context-actions` in [handoff.scm](extensions/handoff.scm).
- List `"fresh"` there to allow compaction.
- List `"edit"` there to allow `/context`, `/omit` and `/restore`.

The main agent can also request a handoff by replying with exactly `/handoff`.
Pank saves the full transcript before sending the summary alone in a fresh session.
Drafts and queue entries are memory-only and are not restored by `/resume`.

The `background` tool supports `start` with `command`, `list`, and `status` or `stop` with `id`.
Pank keeps eight running jobs, 32 recent completions and a 4 KiB combined tail per job.
Jobs survive session switches but are stopped on normal exit; completion does not start a new model turn.

In Herdr, OSC 7501 reports Pank's foreground state and clears on exit.
It stays working while any subagent runs, then returns to the main agent's state.
A batch of queued prompts stays working until the final turn settles.

## Diagnostics

- Run `pank logs` to find the private local logs.
- Set their detail with `--log-level`.
- Match the `request` field to follow one request across its attempts.
- Read `stage` and `failure` on `request_failed` to find the cause.
- Read `extension` and `operation` on `extension_failed` to find a broken handler.
- Read `kind` on `script_failed` for the Scheme error type.
- Logs never contain messages or credentials.

## Verification

Run `just check`, `just test`, `expect tests/reload.exp rust` and `slop-detector all`.
The terminal fixture runs a fresh binary with disposable state, a local Responses server and a separate Git repository.
