import pank/document
import pank/provider as p

fn output(id: document.Json, content: document.Json) {
  document.Obj([
    document.Field("type", document.Str("function_call_output")),
    document.Field("call_id", id),
    document.Field("output", content),
  ])
}

fn entry(
  id: document.Json,
  content: document.Json,
  elapsed: document.Json,
  status: document.Json,
  details: document.Json,
) {
  document.Obj([
    document.Field("type", document.Str("tool_result")),
    document.Field("callId", id),
    document.Field("content", content),
    document.Field("durationMs", elapsed),
    document.Field("status", status),
    document.Field("details", details),
  ])
}

fn invocation(item: document.Json) {
  case document.get(item, "arguments") {
    document.Str(s) ->
      document.Obj([
        document.Field("type", document.Str("tool_call")),
        document.Field("callId", document.get(item, "call_id")),
        document.Field("parentCallId", document.get(item, "parentCallId")),
        document.Field("name", document.get(item, "name")),
        document.Field("arguments", document.Parsed(s)),
      ])
    _ -> panic as "Tool call requires JSON arguments"
  }
}

pub fn handle(event: p.Event) {
  case event {
    p.Replay(item) -> {
      let id = document.get(item, "callId")
      let content = document.get(item, "content")
      p.Record(output(id, content))
    }
    p.ToolOutput(id, content) -> p.Record(output(document.Str(id), content))
    p.Invocation(item) ->
      case document.get(item, "type") {
        document.Str("function_call") -> p.Call(item, invocation(item))
        _ -> p.NoCall
      }
    p.Entry(item) ->
      case document.get(item, "type") {
        document.Str("function_call_output") -> {
          let id = document.get(item, "call_id")
          let result = document.get(item, "output")
          p.Record(entry(
            id,
            result,
            document.Null,
            document.Str("success"),
            document.Null,
          ))
        }
        document.Str("function_call") -> p.Record(invocation(item))
        _ -> p.Record(document.Null)
      }
    p.ResultEntry(id, content, elapsed, status, details) ->
      p.Record(entry(
        document.Str(id),
        content,
        document.Num(elapsed),
        status,
        details,
      ))
    _ -> p.Invalid("Expected a session event")
  }
}
