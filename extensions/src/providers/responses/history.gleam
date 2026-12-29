import pank/document
import pank/list

pub fn portable(
  history: List(document.Json),
  acc: List(document.Json),
) -> List(document.Json) {
  case history {
    [] -> list.reverse(acc)
    [item, ..rest] ->
      case document.get(item, "type") {
        document.Str("provider_block") -> portable(rest, acc)
        _ -> portable(rest, [item, ..acc])
      }
  }
}
