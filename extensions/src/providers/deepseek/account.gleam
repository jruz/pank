import pank/account as a
import pank/document
import pank/provider as p

fn base(saved: String) {
  case saved {
    "" -> "https://api.deepseek.com"
    _ -> saved
  }
}

fn endpoint(url: String) {
  a.notice("DeepSeek endpoint: " <> base(url) <> "/responses")
}

fn command(args: String, url: String) {
  case args {
    "" | "balance" | "status" ->
      a.Notice("Checking DeepSeek account...", a.Balance(url))
    "models" | "models refresh" ->
      a.Notice("Refreshing DeepSeek models...", a.Models(url))
    "endpoint" -> endpoint(url)
    "endpoint reset" -> a.ResetBase
    "endpoint " <> target -> a.SaveBase(target)
    _ ->
      a.notice(
        "Use /deepseek status | balance | models | endpoint [trusted base URL | reset]",
      )
  }
}

fn request(url: String, stage: a.Stage) {
  a.Request(url, p.Bearer("DEEPSEEK_API_KEY"), [], stage)
}

fn upper(s: String, n: Int) {
  case s {
    "" -> n == 3
    "A" <> x
    | "B" <> x
    | "C" <> x
    | "D" <> x
    | "E" <> x
    | "F" <> x
    | "G" <> x
    | "H" <> x
    | "I" <> x
    | "J" <> x
    | "K" <> x
    | "L" <> x
    | "M" <> x
    | "N" <> x
    | "O" <> x
    | "P" <> x
    | "Q" <> x
    | "R" <> x
    | "S" <> x
    | "T" <> x
    | "U" <> x
    | "V" <> x
    | "W" <> x
    | "X" <> x
    | "Y" <> x
    | "Z" <> x -> upper(x, n + 1)
    _ -> False
  }
}

fn amount(s: String, decimal: Bool, seen: Bool) {
  case s {
    "" -> seen
    "." <> x if !decimal -> amount(x, True, seen)
    "0" <> x
    | "1" <> x
    | "2" <> x
    | "3" <> x
    | "4" <> x
    | "5" <> x
    | "6" <> x
    | "7" <> x
    | "8" <> x
    | "9" <> x -> amount(x, decimal, True)
    _ -> False
  }
}

fn number(s: String) {
  case s {
    "-" <> x -> amount(x, False, False)
    _ -> amount(s, False, False)
  }
}

fn balances(xs: List(document.Json), acc: String, sep: String) {
  case xs {
    [] -> acc
    [x, ..rest] ->
      case document.get(x, "total_balance"), document.get(x, "currency") {
        document.Str(value), document.Str(currency) ->
          case upper(currency, 0) && number(value) {
            True -> balances(rest, acc <> sep <> value <> " " <> currency, ", ")
            False -> "not reported"
          }
        _, _ -> "not reported"
      }
  }
}

fn account(body: document.Json, url: String) {
  case document.get(body, "is_available"), document.get(body, "balance_infos") {
    document.Flag(available), document.Arr(entries) -> {
      let status = case available {
        True -> "available"
        False -> "unavailable"
      }
      let remaining = case entries {
        [] -> "not reported"
        _ -> balances(entries, "", "")
      }
      a.notice(
        "DeepSeek account: "
        <> status
        <> "\nRemaining balance: "
        <> remaining
        <> "\nEndpoint: "
        <> url
        <> "/responses",
      )
    }
    _, _ -> a.notice("DeepSeek returned invalid account or balance data.")
  }
}

fn valid(s: String) {
  case s {
    "" -> True
    "a" <> x
    | "b" <> x
    | "c" <> x
    | "d" <> x
    | "e" <> x
    | "f" <> x
    | "g" <> x
    | "h" <> x
    | "i" <> x
    | "j" <> x
    | "k" <> x
    | "l" <> x
    | "m" <> x
    | "n" <> x
    | "o" <> x
    | "p" <> x
    | "q" <> x
    | "r" <> x
    | "s" <> x
    | "t" <> x
    | "u" <> x
    | "v" <> x
    | "w" <> x
    | "x" <> x
    | "y" <> x
    | "z" <> x -> valid(x)
    "A" <> x
    | "B" <> x
    | "C" <> x
    | "D" <> x
    | "E" <> x
    | "F" <> x
    | "G" <> x
    | "H" <> x
    | "I" <> x
    | "J" <> x
    | "K" <> x
    | "L" <> x
    | "M" <> x
    | "N" <> x
    | "O" <> x
    | "P" <> x
    | "Q" <> x
    | "R" <> x
    | "S" <> x
    | "T" <> x
    | "U" <> x
    | "V" <> x
    | "W" <> x
    | "X" <> x
    | "Y" <> x
    | "Z" <> x -> valid(x)
    "0" <> x
    | "1" <> x
    | "2" <> x
    | "3" <> x
    | "4" <> x
    | "5" <> x
    | "6" <> x
    | "7" <> x
    | "8" <> x
    | "9" <> x
    | "_" <> x
    | "-" <> x
    | "." <> x -> valid(x)
    _ -> False
  }
}

fn member(id: String, ids: List(String)) {
  case ids {
    [] -> False
    [x, ..rest] -> x == id || member(id, rest)
  }
}

fn row(id: String) {
  document.Arr([
    document.Str(id),
    document.Str("1048576"),
    document.Str("none"),
    document.Str("low"),
    document.Str("high"),
    document.Str("max"),
  ])
}

fn add(id: String, ids: List(String), rows: List(document.Json)) {
  case member(id, ids) {
    True -> rows
    False -> [row(id), ..rows]
  }
}

fn save(ids: List(String), rows: List(document.Json), ordered: List(String)) {
  case ids {
    [] -> {
      let all = {
        let pro = add("deepseek-v4-pro", ordered, [])
        add("deepseek-flash", ordered, pro)
      }
      a.SaveModels(
        append(rows, all),
        a.Report("DeepSeek models refreshed: " <> document.join(ordered, ", ")),
      )
    }
    [id, ..rest] -> save(rest, [row(id), ..rows], [id, ..ordered])
  }
}

fn append(rows: List(document.Json), tail: List(document.Json)) {
  case rows {
    [] -> tail
    [x, ..rest] -> [x, ..append(rest, tail)]
  }
}

fn invalid() {
  a.notice("DeepSeek models not refreshed: invalid or empty model list.")
}

fn catalog(entries: List(document.Json), ids: List(String)) {
  case entries, ids {
    [], [] -> invalid()
    [], _ -> save(ids, [], [])
    [x, ..rest], _ ->
      case document.get(x, "id") {
        document.Str(id) if id != "" ->
          case valid(id), member(id, ids) {
            False, _ -> invalid()
            True, True -> catalog(rest, ids)
            True, False -> catalog(rest, [id, ..ids])
          }
        _ -> invalid()
      }
  }
}

fn response(
  stage: a.Stage,
  status: Int,
  reason: String,
  body: document.Json,
  url: String,
) {
  case stage, status, reason {
    a.Balance(old), _, _ | a.Models(old), _, _ if old != url ->
      a.notice("DeepSeek endpoint changed. Repeat the request.")
    _, 401, _ | _, 403, _ | _, _, "authentication" ->
      a.notice("DeepSeek authentication failed. Check DEEPSEEK_API_KEY.")
    a.Balance(_), _, "" -> account(body, url)
    a.Models(_), _, "" -> {
      let entries = document.array(body, "data")
      catalog(entries, [])
    }
    _, 0, _ -> a.notice("DeepSeek request failed: " <> reason)
    _, _, _ ->
      a.notice("DeepSeek request failed: HTTP " <> document.decimal(status))
  }
}

pub fn update(event: a.Event) -> a.Effect {
  case event {
    a.Subscribe -> a.Listen("/deepseek")
    a.Command(args, saved) -> {
      let url = base(saved)
      command(args, url)
    }
    a.Resume(a.Balance(url) as stage) -> request(url <> "/user/balance", stage)
    a.Resume(a.Models(url) as stage) -> request(url <> "/models", stage)
    a.Response(stage, status, reason, _, body, saved, _) -> {
      let url = base(saved)
      response(stage, status, reason, body, url)
    }
    a.Stored(a.Report(message), _) -> a.notice(message)
    a.Stored(a.Endpoint, saved) -> endpoint(saved)
    a.InvalidBase ->
      a.notice(
        "Use a trusted HTTPS base URL without credentials, query or fragment. HTTP is allowed on loopback only.",
      )
    _ -> a.Done
  }
}
