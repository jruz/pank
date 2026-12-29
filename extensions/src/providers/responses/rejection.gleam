import pank/document
import pank/provider as p

pub fn decode(status: String, body: document.Json) -> p.Reply {
  let detail = case
    document.child(body, "error", "message"),
    document.get(body, "detail")
  {
    document.Str(s), _ if s != "" -> ": " <> s
    _, document.Str(s) if s != "" -> ": " <> s
    _, _ -> ""
  }
  p.Rejected("HTTP " <> status <> detail)
}
