import pank/document

pub fn reverse(xs: List(a), acc: List(a)) -> List(a) {
  case xs {
    [] -> acc
    [x, ..rest] -> reverse(rest, [x, ..acc])
  }
}

pub fn portable(
  history: List(document.Json),
  acc: List(document.Json),
) -> List(document.Json) {
  case history {
    [] -> reverse(acc, [])
    [item, ..rest] ->
      case document.get(item, "type") {
        document.Str("provider_block") -> portable(rest, acc)
        _ -> portable(rest, [item, ..acc])
      }
  }
}
