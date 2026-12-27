(define (session-index-tool action name description query required)
  (string-append "[{\"sessions\":\"" action "\"},{\"type\":\"function\",\"name\":\"" name
    "\",\"description\":\"" description
    " Defaults to this project. Set path to a project or all:true for all projects. Skip offset results; limit defaults to 20, 0 returns all.\",\"strict\":false,"
    "\"parameters\":{\"type\":\"object\",\"properties\":{" query
    "\"path\":{\"type\":\"string\",\"minLength\":1},\"all\":{\"type\":\"boolean\"},"
    "\"offset\":{\"type\":\"integer\",\"minimum\":0},\"limit\":{\"type\":\"integer\",\"minimum\":0}},"
    "\"required\":[" required "],\"additionalProperties\":false}}]"))

(define (tool-registry)
  (string-append "["
      "[\"edit\",{\"type\":\"function\",\"name\":\"edit\",\"description\":\"Atomically replace 1-64 exact text spans in one UTF-8 file up to 1 MiB. Each nonempty old must occur exactly once in the original. Spans cannot overlap. Use empty new to delete.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"},\"edits\":{\"type\":\"array\",\"items\":{\"type\":\"object\",\"properties\":{\"old\":{\"type\":\"string\"},\"new\":{\"type\":\"string\"}},\"required\":[\"old\",\"new\"],\"additionalProperties\":false}}},\"required\":[\"path\",\"edits\"],\"additionalProperties\":false}}]"
      "," "[\"codemode\",{\"type\":\"function\",\"name\":\"codemode\",\"description\":\"Read up to 8 paths concurrently (64 KiB each). Define a sandboxed Steel Scheme function (define (run a b) (string-append a b)) with one argument per path in order. Failed reads pass #f and report errors. Return only useful text (64 KiB, 2 seconds). No write or shell API. Use edit separately.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{\"paths\":{\"type\":\"array\",\"items\":{\"type\":\"string\"}},\"source\":{\"type\":\"string\"}},\"required\":[\"paths\",\"source\"],\"additionalProperties\":false}}]"
      "," "[\"preview\",{\"type\":\"function\",\"name\":\"chat_preview\",\"description\":\"Render an explicitly synthetic pipeline card for layout tests. Never queries CI.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{\"state\":{\"type\":\"string\",\"enum\":[\"pending\",\"running\",\"failure\",\"monitoring-error\"]}},\"required\":[\"state\"],\"additionalProperties\":false}}]"
      "," "[\"jobs\",{\"type\":\"function\",\"name\":\"background_start\",\"description\":\"Start one or more jobs to run concurrently under one ID.\\nYou get one report when all commands finish, unless explicitly stopped.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"commands\":{\"type\":\"array\",\"minItems\":1,\"items\":{\"type\":\"object\",\"properties\":{\"command\":{\"type\":\"string\",\"minLength\":1,\"description\":\"Bash command to run\"},\"cwd\":{\"type\":\"string\",\"minLength\":1,\"description\":\"Working directory (defaults to the workspace)\"}},\"required\":[\"command\"],\"additionalProperties\":false}},\"timeout\":{\"type\":\"integer\",\"minimum\":0,\"description\":\"Seconds per command. Omit for configured deadline, 0 for unlimited.\"}},\"required\":[\"commands\"],\"additionalProperties\":false}}]"
      "," "[\"jobs\",{\"type\":\"function\",\"name\":\"background_list\",\"description\":\"List active background jobs with their IDs and commands.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"include_completed\":{\"type\":\"boolean\",\"description\":\"Also list recently completed jobs\"}},\"required\":[],\"additionalProperties\":false}}]"
      "," "[\"jobs\",{\"type\":\"function\",\"name\":\"background_status\",\"description\":\"Show the status and recent output of each command under one background job ID.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"id\":{\"type\":\"integer\",\"minimum\":1,\"description\":\"ID returned by background_start\"}},\"required\":[\"id\"],\"additionalProperties\":false}}]"
      "," "[\"jobs\",{\"type\":\"function\",\"name\":\"background_stop\",\"description\":\"Stop all remaining commands under one background job ID.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"id\":{\"type\":\"integer\",\"minimum\":1,\"description\":\"ID returned by background_start\"}},\"required\":[\"id\"],\"additionalProperties\":false}}]"
      "," "[\"usage\",{\"type\":\"function\",\"name\":\"usage_status\",\"description\":\"Read the current context selection, estimated space remaining and per-request token counts for this turn, including this request. Cached tokens are a subset of input. -- means unavailable. Does not change the selection.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{},\"required\":[],\"additionalProperties\":false}}]"
      "," "[\"unavailable\",{\"name\":\"select_turn\"}]"
      "," "[\"shell\",{\"type\":\"function\",\"name\":\"shell\",\"description\":\"Run a Bash command from the current directory with the user environment. Maximum 65536 output bytes per stream.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"command\":{\"type\":\"string\"},\"timeout\":{\"type\":\"integer\",\"minimum\":0,\"description\":\"Seconds per command at launch. Omit for the configured deadline, 0 for unlimited.\"}},\"required\":[\"command\"],\"additionalProperties\":false}}]"
      "," (session-index-tool "list" "sessions_list"
             "List saved Pank sessions by recent activity with first user messages." "" "")
      "," (session-index-tool "search" "sessions_search"
             "Search saved Pank user and assistant messages for literal text. Read matching turns with sessions_read."
             "\"query\":{\"type\":\"string\",\"minLength\":1}," "\"query\"")
      "," "[{\"sessions\":\"read\"},{\"type\":\"function\",\"name\":\"sessions_read\",\"description\":\"Read a saved Pank conversation by ID or unique prefix in this project or another project specified by path. Returns the user and assistant text in order, labelled by turn. Tool calls and outputs are left out unless tools is true. Set turn to read a single turn, such as with tools:true for its tool details. Long conversations are split into pages.\",\"strict\":false,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\",\"minLength\":1},\"id\":{\"type\":\"string\",\"minLength\":1},\"page\":{\"type\":\"integer\",\"minimum\":1,\"description\":\"Omit for the first page.\"},\"turn\":{\"type\":\"integer\",\"minimum\":1},\"tools\":{\"type\":\"boolean\"}},\"required\":[\"id\"],\"additionalProperties\":false}}]"
      "," "[\"read\",{\"type\":\"function\",\"name\":\"read\",\"description\":\"Read a regular file by absolute or relative path, up to 65536 bytes.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"}},\"required\":[\"path\"],\"additionalProperties\":false}}]"
      "," "[\"write\",{\"type\":\"function\",\"name\":\"write\",\"description\":\"Write a regular file by absolute or relative path, up to 1048576 bytes. Parent directories must exist.\",\"strict\":true,\"parameters\":{\"type\":\"object\",\"properties\":{\"path\":{\"type\":\"string\"},\"content\":{\"type\":\"string\"}},\"required\":[\"path\",\"content\"],\"additionalProperties\":false}}]"
      "]"))

(define (handle-tool name arguments) #f)

(define (session-tool name arguments entries) #f)

(define (tool-response content details status entries)
  (string-append "{\"content\":" (json-string content) ",\"details\":" details
                 ",\"status\":" (json-string status) ",\"entries\":" entries "}"))

(define (session-append namespace data)
  (string-append "{\"namespace\":" (json-string namespace) ",\"data\":" data "}"))

(define (session-read entries namespace)
  (json-at entries (string-append "/" namespace)))
