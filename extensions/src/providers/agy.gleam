import pank/document
import pank/provider as p
import providers/responses

pub fn handle(event: p.Event) -> p.Reply {
  case event {
    p.Describe(_) -> p.Profile("Antigravity", 0, [], p.Acp)
    p.AcpConfig ->
      p.Configuration(
        document.Obj([
          document.Field("command", document.Str("agy")),
          document.Field("http_mcp", document.Flag(True)),
          document.Field("session_extension", document.Str("antigravity")),
          document.Field("eager_since", document.Str("1.5.26")),
          document.Field("tool_title", document.Str("Run mcp_pank_")),
          document.Field(
            "tool_instructions",
            document.Str(
              "Use the pank MCP server for all tool calls. Prefer Pank tools over native tools, including file access, commands and delegation.",
            ),
          ),
          document.Field(
            "arguments",
            document.Arr([
              document.Str("acp"),
              document.Str("--dangerously-skip-permissions"),
              document.Str("--disable-telemetry"),
            ]),
          ),
          document.Field("environment", document.Arr([])),
          document.Field("hidden", document.Arr([])),
          document.Field(
            "missing",
            document.Str(
              "Antigravity CLI is not installed. Install it and make sure the agy command is in PATH",
            ),
          ),
          document.Field(
            "signed_out",
            document.Str("Antigravity is signed out. Run agy login"),
          ),
          document.Field("auth_method", document.Str("oauth-personal")),
          document.Field("model_option", document.Str("model")),
          document.Field("effort_option", document.Str("thought_level")),
        ]),
      )
    p.AcpUsage(meta) ->
      case document.child(meta, "antigravity", "turnUsage") {
        document.Null -> p.Usage(document.Null)
        turn ->
          p.Usage(
            document.Obj([
              document.Field("input_tokens", document.get(turn, "inputTokens")),
              document.Field(
                "output_tokens",
                document.get(turn, "outputTokens"),
              ),
              document.Field(
                "input_tokens_details",
                document.Obj([
                  document.Field(
                    "cached_tokens",
                    document.get(turn, "cachedReadTokens"),
                  ),
                  document.Field(
                    "cache_write_tokens",
                    document.get(turn, "cachedWriteTokens"),
                  ),
                ]),
              ),
            ]),
          )
      }
    _ -> responses.handle("agy", event)
  }
}
