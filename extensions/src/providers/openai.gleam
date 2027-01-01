import pank/document
import pank/provider as p
import providers/responses

fn parts(xs: List(document.Json)) -> List(document.Json) {
  case xs {
    [] -> []
    [x, ..rest] -> {
      let part = case document.get(x, "type") {
        document.Str("image") -> {
          let mime = document.field(x, "mimeType")
          let data = document.field(x, "data")
          document.Obj([
            document.Field("type", document.Str("input_image")),
            document.Field(
              "image_url",
              document.Str("data:" <> mime <> ";base64," <> data),
            ),
          ])
        }
        _ ->
          document.Obj([
            document.Field("type", document.Str("input_text")),
            document.Field("text", document.get(x, "text")),
          ])
      }
      [part, ..parts(rest)]
    }
  }
}

pub fn handle(event: p.Event) -> p.Reply {
  case event {
    p.Describe(_) ->
      p.Profile(
        "OpenAI (API)",
        3600,
        [],
        p.Http(
          "https://api.openai.com/v1/responses",
          p.Bearer("OPENAI_API_KEY"),
          [],
          [],
          [],
          "",
        ),
      )
    p.Parts(xs) -> p.Content(document.Arr(parts(xs)))
    _ -> responses.handle("openai", event)
  }
}
