import pank/document as d
import pank/tools

pub fn handle(event: tools.Event) -> d.Json {
  case event {
    tools.Startup -> d.Num(30_000)
    tools.Describe(server, tool) -> {
      let name = server <> "_" <> d.field(tool, "name")
      let description = d.field(tool, "description")
      let schema = d.get(tool, "inputSchema")
      let parameters = case schema, d.get(schema, "properties") {
        d.Obj([]), _ ->
          d.Obj([
            d.Field("type", d.Str("object")),
            d.Field("properties", d.Obj([])),
          ])
        d.Obj(fields), d.Null ->
          d.Obj([d.Field("properties", d.Obj([])), ..fields])
        _, _ -> schema
      }
      d.Obj([
        d.Field("type", d.Str("function")),
        d.Field("strict", d.Flag(False)),
        d.Field("name", d.Str(name)),
        d.Field("description", d.Str(description)),
        d.Field("parameters", parameters),
      ])
    }
    tools.Received(_server, data) -> {
      let output = case d.array(data, "content") {
        [] -> d.Encoded(d.get(data, "structuredContent"))
        items -> d.Str(blocks(items))
      }
      case d.get(data, "isError") {
        d.Flag(True) -> d.Obj([d.Field("Err", output)])
        _ -> d.Obj([d.Field("Ok", output)])
      }
    }
    _ -> d.Null
  }
}

fn blocks(items: List(d.Json)) -> String {
  case items {
    [] -> ""
    [item] -> block(item)
    [item, ..rest] -> block(item) <> "\n" <> blocks(rest)
  }
}

fn block(item: d.Json) -> String {
  case d.field(item, "type"), d.child(item, "resource", "text") {
    "text", _ -> d.field(item, "text")
    "resource_link", _ -> d.field(item, "uri")
    _, d.Str(body) -> body
    kind, _ -> "[" <> kind <> " content omitted]"
  }
}
