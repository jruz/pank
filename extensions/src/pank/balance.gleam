import pank/document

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

pub fn read(entry: document.Json) {
  case document.get(entry, "total_balance"), document.get(entry, "currency") {
    document.Str(value), document.Str(currency) ->
      case upper(currency, 0) && number(value) {
        True -> Ok(#(currency, value))
        False -> Error(Nil)
      }
    _, _ -> Error(Nil)
  }
}
