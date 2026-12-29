import pank/document
import pank/provider as p

pub fn body(
  request: p.Request,
  history: List(document.Json),
  reasoning: List(document.Field),
  options: List(document.Field),
) -> p.Reply {
  let p.ModelId(model) = request.model
  let p.Effort(effort) = request.effort
  let fields = case request.cache {
    document.Null -> options
    key -> [document.Field("prompt_cache_key", key), ..options]
  }
  p.Body(
    document.Obj([
      document.Field("model", document.Str(model)),
      document.Field("instructions", document.Str(request.instructions)),
      document.Field("input", document.Arr(history)),
      document.Field("tools", request.tools),
      document.Field("store", document.Flag(False)),
      document.Field("stream", document.Flag(True)),
      document.Field(
        "reasoning",
        document.Obj([
          document.Field("effort", document.Str(effort)),
          ..reasoning
        ]),
      ),
      ..fields
    ]),
  )
}
