import pank/document as d
import pank/provider as p
import providers/responses

fn stream(kind: String, fields: List(d.Field)) -> p.Reply {
  let raw = d.Obj([d.Field("type", d.Str(kind)), ..fields])
  responses.handle("DeepSeek", p.Stream(raw))
}

pub fn failed_requires_response_test() {
  assert stream("response.failed", [])
    == p.Invalid("Invalid failure: expected object at /response")
}

pub fn incomplete_rejects_non_object_response_test() {
  assert stream("response.incomplete", [d.Field("response", d.Arr([]))])
    == p.Invalid("Invalid failure: expected object at /response")
}

pub fn failed_preserves_provider_error_test() {
  let response =
    d.Obj([
      d.Field("status", d.Str("failed")),
      d.Field("error", d.Obj([d.Field("message", d.Str("Overloaded"))])),
    ])
  assert stream("response.failed", [d.Field("response", response)])
    == p.Failed(response)
}

pub fn incomplete_preserves_provider_reason_test() {
  let details = d.Obj([d.Field("reason", d.Str("max_output_tokens"))])
  let response =
    d.Obj([
      d.Field("status", d.Str("incomplete")),
      d.Field("incomplete_details", details),
    ])
  assert stream("response.incomplete", [d.Field("response", response)])
    == p.Failed(response)
}
