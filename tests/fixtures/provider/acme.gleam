import pank/document as d
import pank/provider as p
import providers/responses

pub fn handle(event: p.Event) -> p.Reply {
  case event {
    p.Describe(_) -> p.Profile("Acme", 0, [p.Model("rocket", 100_000, ["low", "high"])], p.Http("https://fixture.invalid/launch?stream=1", p.Anonymous, [p.Header("X-Acme", "yes")], [], [], ""))
    p.Build(request) -> {
      let p.ModelId(model) = request.model
      let p.Effort(effort) = request.effort
      p.Body(d.Obj([d.Field("engine", d.Str(model)), d.Field("power", d.Str(effort)), d.Field("items", d.Arr(request.history))]))
    }
    p.Stream(raw) -> case d.get(raw,"kind"), d.get(raw,"value") {
      d.Str("piece"), d.Str(text) -> p.Text(text)
      d.Str("fail"), d.Str(reason) -> p.Failure(reason)
      d.Str("end"), content -> p.Completed([d.Obj([d.Field("role", d.Str("assistant")),d.Field("content", content)])],d.Null)
      _, _ -> p.Ignore
    }
    _ -> responses.handle("acme",event)
  }
}
