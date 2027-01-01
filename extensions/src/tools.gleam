import pank/document as d
import pank/tools

pub fn handle(event: tools.Event) -> d.Json {
  case event {
    tools.Registry(strategy, minimum) -> {
      let rest = [
        d.Parsed(
          "[\"codemode\",{\"type\":\"function\",\"name\":\"codemode\",\"description\":\"JavaScript: supply paths and source (async function body). Use await yieldNow() to pause after outstanding calls settle and return new output. Up to four paused scripts per live session. Call codemode with only resume or stop set to the returned single-use handle. Each yield gives a fresh handle; execution and capture limits are cumulative. Return text or a JSON value, or emit with text() and console.log(). Use store(key, value) and load(key) for JSON snapshots by string key in this live session only (private to each agent, missing returns undefined). Pass paths: [] for dynamic tools. When enabled, await tools.read({path}) for text or an image, tools.find({pattern,path?}) for paths, tools.grep({pattern,path?}) for matches, or await tools.bash({command, timeout?}) for {output, exit_code, wall_time_seconds, truncated, full_output_path} including nonzero exits. Outputs up to 1 MiB; read full_output_path via job://. ALL_TOOLS lists enabled names. api() returns descriptions and signatures; api('query') ranks matches by name and description. Await enabled methods like tools.edit, write, sessions_list/search/read, background_start/list/status/wait/stop, background_input, context_status, debug_errors, debug_ui and extension/MCP methods with their direct argument objects for text. Direct hooks and overrides apply. No recursive codemode, compaction or delegation. Calls reject on denial or failure. Use Promise.allSettled for independent calls. Preload any number of paths in order (text: 64 KiB per read, 16 MiB total; images: 4 MiB raw total). Dynamic calls run up to eight at a time, 2 MiB per argument object. Arrays files (strings, JS image blocks or null for failed reads) and paths (path strings) follow request order. Preloaded read errors are reported separately. Return only useful output. Return an image directly or call image({mimeType,data}) with base64 PNG or JPEG (4 MiB decoded total, where image results are supported). JS text capture up to 16 MiB; oversized reports include a job:// path to read more. No direct filesystem or module access. Paths also accept job://ID[/N] or read query objects {path,start,end,ranges,tail,pattern,context,after}.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"resume\":{\"type\":\"string\"},\"stop\":{\"type\":\"string\"},\"language\":{\"type\":\"string\",\"enum\":[\"javascript\"]},\"paths\":{\"type\":\"array\",\"items\":{\"anyOf\":[{\"type\":\"string\"},{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"},"
          <> read_fields(strategy)
          <> "\"start\":{\"type\":\"integer\",\"minimum\":1},\"end\":{\"type\":\"integer\",\"minimum\":1},\"tail\":{\"type\":\"integer\",\"minimum\":1},\"pattern\":{\"type\":\"string\"},\"context\":{\"type\":\"integer\",\"minimum\":0},\"after\":{\"type\":\"string\"}},\"required\":[\"path\"],\"additionalProperties\":false}]}},\"timeout_ms\":{\"type\":\"integer\",\"minimum\":1,\"maximum\":60000,\"default\":2000,\"description\":\"Cumulative execution milliseconds excluding tool waits.\"},\"max_output_bytes\":{\"type\":\"integer\",\"minimum\":128,\"maximum\":65536,\"default\":65536,\"description\":\"Inline UTF-8 text bytes excluding images, including any retained output notice.\"},\"source\":{\"type\":\"string\",\"maxLength\":65536,\"description\":\"Script source, at most 65536 UTF-8 bytes.\"}},\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"debug_errors\",{\"type\":\"function\",\"name\":\"debug_errors\",\"description\":\"Read active errors in the current terminal session. Reports sanitized diagnoses and locations when available, not history or preview messages.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{},\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"debug_ui\",{\"type\":\"function\",\"name\":\"debug_ui\",\"description\":\"List UI scenarios, show one by its exact listed name in place, or clear the preview. No listener I/O or submissions.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"action\":{\"type\":\"string\",\"enum\":[\"list\",\"show\",\"clear\"]},\"scenario\":{\"type\":\"string\",\"description\":\"Required only for show\"}},\"required\":[\"action\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"ui_control\",{\"type\":\"function\",\"name\":\"ui_control\",\"description\":\"Operate the current live terminal, not previews. Inspect before acting. snapshot returns visible text and dimensions; scope modal crops to the open dialog. colors adds [row,column,length,foreground,background] runs in zero-based cells. Clear drafts first. Open requires modal. main/subagents switch tools pages. toggle changes tool output. focus switches search/list. close backs out one level. No typing, submissions or credential access. Direct calls only.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"action\":{\"type\":\"string\",\"enum\":[\"inspect\",\"snapshot\",\"open\",\"main\",\"subagents\",\"up\",\"down\",\"page_up\",\"page_down\",\"top\",\"bottom\",\"focus\",\"fullscreen\",\"toggle\",\"close\"]},\"scope\":{\"type\":\"string\",\"enum\":[\"screen\",\"modal\"]},\"colors\":{\"type\":\"boolean\"},\"modal\":{\"type\":\"string\",\"enum\":[\"tools\",\"help\",\"palette\",\"context\",\"sessions\",\"jobs\"]}},\"required\":[\"action\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"jobs\",{\"type\":\"function\",\"name\":\"background_start\",\"description\":\"Start concurrent operations under one ID. Use command entries for enabled Bash. Tool entries support enabled text read (image files require direct read or codemode), find, grep, write, edit, sessions_list/search/read, context_status, debug_errors, debug_ui and extension/MCP tools. Hooks and overrides apply per entry. No job control, codemode, delegation or compaction. Each entry is {command, cwd?, interactive?, ready?, alert?} or {tool, arguments}, e.g. {tool: 'exa_search', arguments: {query: 'Rust'}}.\\nPank resumes you automatically on completion, failure or interactive output, even after you end your turn, unless explicitly stopped. Continue other work or end your turn. Do not sleep or poll. Output retained at job://ID/N.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"commands\":{\"type\":\"array\",\"minItems\":1,\"items\":{\"anyOf\":[{\"type\":\"object\",\"properties\":{\"tool\":{\"type\":\"string\",\"minLength\":1},\"arguments\":{\"type\":\"object\",\"additionalProperties\":true}},\"required\":[\"tool\",\"arguments\"],\"additionalProperties\":false},{\"type\":\"object\",\"properties\":{\"command\":{\"type\":\"string\",\"minLength\":1,\"description\":\"Bash command to run\"},\"cwd\":{\"type\":\"string\",\"minLength\":1,\"description\":\"Working directory (defaults to the workspace)\"},\"interactive\":{\"type\":\"boolean\",\"description\":\"Opt in to background_input for non-secret prompts. Default: stdin closed.\"},\"ready\":{\"type\":\"string\",\"description\":\"Wake once on matching output regex\"},\"alert\":{\"type\":\"string\",\"description\":\"Rate-limited matching output regex\"}},\"required\":[\"command\"],\"additionalProperties\":false}]}},\"timeout\":{\"type\":\"integer\",\"minimum\":0,\"description\":\"Seconds per operation. Omit for configured deadline, 0 for unlimited.\"}},\"required\":[\"commands\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"jobs\",{\"type\":\"function\",\"name\":\"background_list\",\"description\":\"List active background jobs with their IDs and commands.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"include_completed\":{\"type\":\"boolean\",\"description\":\"Also list recently completed jobs\"}},\"required\":[],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"jobs\",{\"type\":\"function\",\"name\":\"background_input\",\"description\":\"Send one printable line (up to 511 UTF-8 bytes, newline appended) after fresh output from an interactive background Bash command. Inspect background_status first. Never answer credential prompts or send secrets. Output remains at job://ID/N.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"id\":{\"type\":\"integer\",\"minimum\":1,\"description\":\"Background job ID\"},\"number\":{\"type\":\"integer\",\"minimum\":1,\"description\":\"One-based command number\"},\"line\":{\"type\":\"string\",\"maxLength\":511}},\"required\":[\"id\",\"number\",\"line\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"jobs\",{\"type\":\"function\",\"name\":\"background_status\",\"description\":\"Show the status and recent output of each command under one background job ID.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"id\":{\"type\":\"integer\",\"minimum\":1,\"description\":\"ID returned by background_start\"}},\"required\":[\"id\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"jobs\",{\"type\":\"function\",\"name\":\"background_stop\",\"description\":\"Stop all remaining commands under one background job ID.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"id\":{\"type\":\"integer\",\"minimum\":1,\"description\":\"ID returned by background_start\"}},\"required\":[\"id\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"compact\",{\"type\":\"function\",\"name\":\"context_refresh\",\"description\":\"Refresh context and continue automatically when accumulated tool history is no longer useful. Only available above "
          <> d.decimal(minimum)
          <> " input tokens. Check context_status first. Pank refreshes automatically at the context limit. With saved history access, restores the latest conversation page without tool calls or results and includes PLAN.md when available. Use sessions_read for earlier pages. Active subagents and background jobs continue running.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{},\"required\":[],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"usage\",{\"type\":\"function\",\"name\":\"context_status\",\"description\":\"Read the manual and automatic refresh thresholds, current context selection, estimated space remaining and per-request token counts for this turn, including this request. Cached tokens are a subset of input. -- means unavailable. Does not change the selection.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{},\"required\":[],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[\"shell\",{\"type\":\"function\",\"name\":\"bash\",\"description\":\"Run a Bash command from the current directory with the user environment. Returns a report and retained job://ID/1 readable with read or codemode.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"command\":{\"type\":\"string\"},\"timeout\":{\"type\":\"integer\",\"minimum\":0,\"description\":\"Seconds per command at launch. Omit for the configured deadline, 0 for unlimited.\"}},\"required\":[\"command\"],\"additionalProperties\":false}}]",
        ),
        read(strategy),
        d.Parsed(
          "[\"write\",{\"type\":\"function\",\"name\":\"write\",\"description\":\"Write a regular file by absolute or relative path. Parent directories must exist.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"},\"content\":{\"type\":\"string\"}},\"required\":[\"path\",\"content\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[{\"search\":\"find\"},{\"type\":\"function\",\"name\":\"find\",\"description\":\"Find file names with fd. Returns paths. Supply a regex pattern and optional workspace directory path. Respects ignore files. Returns truncated and full_output_path (job://) with results.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\",\"minLength\":1},\"pattern\":{\"type\":\"string\"}},\"required\":[\"pattern\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[{\"search\":\"grep\"},{\"type\":\"function\",\"name\":\"grep\",\"description\":\"Search file contents with rg. Returns matches of {path,line,text} with one-based line numbers. Supply a regex pattern and optional workspace directory path. Respects ignore files. Returns truncated and full_output_path (job://) with results.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\",\"minLength\":1},\"pattern\":{\"type\":\"string\"}},\"required\":[\"pattern\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[{\"sessions\":\"list\"},{\"type\":\"function\",\"name\":\"sessions_list\",\"description\":\"List saved Pank sessions by recent activity with first user messages. Defaults to this project. Set path to a project or all:true for all projects. Skip offset results; limit defaults to 20, 0 returns all.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\",\"minLength\":1},\"all\":{\"type\":\"boolean\"},\"offset\":{\"type\":\"integer\",\"minimum\":0},\"limit\":{\"type\":\"integer\",\"minimum\":0}},\"required\":[],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[{\"sessions\":\"search\"},{\"type\":\"function\",\"name\":\"sessions_search\",\"description\":\"Search saved Pank user and assistant messages for literal text. Read matching turns with sessions_read. Defaults to this project. Set path to a project or all:true for all projects. Skip offset results; limit defaults to 20, 0 returns all.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\",\"minLength\":1},\"query\":{\"type\":\"string\",\"minLength\":1},\"all\":{\"type\":\"boolean\"},\"offset\":{\"type\":\"integer\",\"minimum\":0},\"limit\":{\"type\":\"integer\",\"minimum\":0}},\"required\":[\"query\"],\"additionalProperties\":false}}]",
        ),
        d.Parsed(
          "[{\"sessions\":\"read\"},{\"type\":\"function\",\"name\":\"sessions_read\",\"description\":\"Read a saved Pank conversation by ID or unique prefix in this project or another project specified by path. Set tools:true for tool calls. Set turn to read a single turn. Pages start at 1. Count backwards with -1 for the latest page, -2 for the previous page.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\",\"minLength\":1},\"id\":{\"type\":\"string\",\"minLength\":1},\"page\":{\"type\":\"integer\",\"not\":{\"const\":0}},\"turn\":{\"type\":\"integer\",\"minimum\":1},\"tools\":{\"type\":\"boolean\"}},\"required\":[\"id\"],\"additionalProperties\":false}}]",
        ),
      ]
      d.Arr(edits(strategy, rest))
    }
    _ -> d.Null
  }
}

fn edits(strategy: tools.Strategy, rest: List(d.Json)) -> List(d.Json) {
  case strategy {
    tools.All -> [
      exact(),
      hashline("edit_hashline"),
      patch("edit_patch"),
      ast_edit(),
      ..rest
    ]
    tools.Exact -> [exact(), ..rest]
    tools.Hashline -> [hashline("edit"), ..rest]
    tools.Patch -> [patch("edit"), ..rest]
  }
}

fn ast_edit() -> d.Json {
  d.Parsed(
    "[{\"edit\":{\"method\":\"ast\",\"limit\":64}},{\"type\":\"function\",\"name\":\"edit_ast\",\"description\":\"Preview up to 64 syntax matches in a Rust, JavaScript, TypeScript, TSX or Python file (1 MiB max). Send path, pattern and rewrite using ast-grep syntax, e.g. old($A) to new($A). Review the matched nodes, then send only the same path and preview token to apply. Tokens are private, single-use, expire in five minutes; only four are retained.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"},\"pattern\":{\"type\":\"string\"},\"rewrite\":{\"type\":\"string\"},\"preview\":{\"type\":\"string\"}},\"required\":[\"path\"],\"additionalProperties\":false}}]",
  )
}

fn exact() -> d.Json {
  d.Parsed(
    "[{\"edit\":{\"method\":\"exact\",\"limit\":64}},{\"type\":\"function\",\"name\":\"edit\",\"description\":\"Atomically replace 1-64 exact text spans in one UTF-8 file. Each nonempty old must occur exactly once in the original. Spans cannot overlap. Use empty new to delete.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"},\"edits\":{\"type\":\"array\",\"items\":{\"type\":\"object\",\"properties\":{\"old\":{\"type\":\"string\"},\"new\":{\"type\":\"string\"}},\"required\":[\"old\",\"new\"],\"additionalProperties\":false}}},\"required\":[\"path\",\"edits\"],\"additionalProperties\":false}}]",
  )
}

fn hashline(name: String) -> d.Json {
  d.Parsed(
    "[{\"edit\":{\"method\":\"hashline\",\"limit\":64}},{\"type\":\"function\",\"name\":\""
    <> name
    <> "\",\"description\":\"Atomically edit 1-64 distinct original lines in one UTF-8 file. Copy NUMBER#HASH anchors from anchored reads. Use before/after to insert, replace to overwrite, delete with lines: [] to remove. Supply unprefixed lines without line breaks. Any file change invalidates old anchors. Reuse the fresh nearby anchors returned on success.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"},\"edits\":{\"type\":\"array\",\"items\":{\"type\":\"object\",\"properties\":{\"anchor\":{\"type\":\"string\"},\"op\":{\"type\":\"string\",\"enum\":[\"before\",\"after\",\"replace\",\"delete\"]},\"lines\":{\"type\":\"array\",\"items\":{\"type\":\"string\"}}},\"required\":[\"anchor\",\"op\",\"lines\"],\"additionalProperties\":false}}},\"required\":[\"path\",\"edits\"],\"additionalProperties\":false}}]",
  )
}

fn patch(name: String) -> d.Json {
  d.Parsed(
    "[{\"edit\":{\"method\":\"patch\",\"limit\":64}},{\"type\":\"function\",\"name\":\""
    <> name
    <> "\",\"description\":\"Apply a UTF-8 patch (1-64 changes). Wrap in *** Begin Patch and *** End Patch lines. Use *** Add File: path with +lines, *** Delete File: path, or *** Update File: path optionally followed by *** Move to: newpath. Use @@ or @@ anchor line before each ordered hunk; prefix exact context with space, deletions with -, insertions with +. Optional *** End of File pins final hunk. Use distinct workspace-relative paths with existing parents; adds and moves require unused destinations.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{\"patch\":{\"type\":\"string\"}},\"required\":[\"patch\"],\"additionalProperties\":false}}]",
  )
}

fn read_fields(strategy: tools.Strategy) -> String {
  let anchors = case strategy {
    tools.All -> "\"anchors\":{\"type\":\"boolean\"},"
    tools.Exact | tools.Hashline | tools.Patch -> ""
  }
  anchors
  <> "\"ranges\":{\"type\":\"array\",\"description\":\"Text files only: sorted disjoint inclusive 1-based ranges instead of other filters. Repeat ranges with after to resume.\",\"minItems\":1,\"maxItems\":64,\"items\":{\"type\":\"object\",\"properties\":{\"start\":{\"type\":\"integer\",\"minimum\":1},\"end\":{\"type\":\"integer\",\"minimum\":1}},\"required\":[\"start\",\"end\"],\"additionalProperties\":false}},"
}

fn read(strategy: tools.Strategy) -> d.Json {
  let anchors = case strategy {
    tools.All ->
      "Set anchors:true for NUMBER#HASH|text rows for edit_hashline. +offset denotes a continued line. "
    tools.Hashline ->
      "File rows use NUMBER#HASH|text. Copy the anchor before | for edit. +offset denotes a continued line. "
    tools.Exact | tools.Patch -> ""
  }
  d.Parsed(
    "[\"read\",{\"type\":\"function\",\"name\":\"read\",\"description\":\""
    <> anchors
    <> "Read a regular file (absolute or relative path, including PNG or JPEG images up to 4 MiB without text filters; image output depends on provider support) or retained job://ID[/N] (1-based command). Up to 64 KiB per text page (including SVG). Filter before paging with inclusive 1-based start/end or tail, regex pattern and context (0-64 lines). Filtered or large files show numbered lines. Resume on the same path with after instead of start or tail; repeat pattern, context and end.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"},"
    <> read_fields(strategy)
    <> "\"start\":{\"type\":\"integer\",\"minimum\":1},\"end\":{\"type\":\"integer\",\"minimum\":1},\"tail\":{\"type\":\"integer\",\"minimum\":1},\"pattern\":{\"type\":\"string\"},\"context\":{\"type\":\"integer\",\"minimum\":0},\"after\":{\"type\":\"string\"}},\"required\":[\"path\"],\"additionalProperties\":false}}]",
  )
}
