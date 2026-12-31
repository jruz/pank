import pank/facts
import pank/status as s

pub fn peak(utc_hour_of_week: Int) {
  let hour = utc_hour_of_week % 24
  utc_hour_of_week < 120
  && { { hour >= 1 && hour < 4 } || { hour >= 6 && hour < 10 } }
}

fn nanodollars(b: s.Billable) {
  let rates = case b.model {
    "deepseek-v4-pro" -> #(660, 22, 1980)
    _ -> #(150, 3, 600)
  }
  let #(input, read, output) = rates
  let cost = b.uncached * input + b.cached * read + b.output * output
  case peak(b.utc_hour_of_week) {
    True -> cost * 2
    False -> cost
  }
}

fn fraction(n: Int, scale: Int) {
  case n {
    0 -> ""
    _ -> s.number(n / scale) <> fraction(n % scale, scale / 10)
  }
}

fn money(total: Int) {
  case total < 10_000_000 {
    True ->
      case { total + 500 } / 1000 {
        0 -> "$0"
        micros -> "$0." <> fraction(micros, 100_000)
      }
    False -> {
      let cents = { total + 5_000_000 } / 10_000_000
      "$"
      <> s.number(cents / 100)
      <> "."
      <> s.number(cents / 10 % 10)
      <> s.number(cents % 10)
    }
  }
}

fn sum(hours: List(s.Billable), total: Int) {
  case hours {
    [] -> money(total)
    [hour, ..rest] -> sum(rest, total + nanodollars(hour))
  }
}

fn balance(data: s.Status) {
  case data.balance, data.state {
    s.Present(amount), "failed" -> "[[status.warning]]" <> amount
    s.Present(amount), _ -> "[[status.value]]" <> amount
    _, "failed" -> "[[status.error]]err"
    _, "unavailable" -> "[[status.error]]unavailable"
    _, _ -> "[[status.value]]..."
  }
}

pub fn deepseek(data: s.Status) {
  let busy = case data.utc_hour_of_week {
    s.Present(hour) -> peak(hour)
    s.Absent -> False
  }
  let color = case busy {
    True -> "[[status.warning]]"
    False -> "[[status.value]]"
  }
  let spent = sum(data.billable, 0)
  #(
    "[[status.label]]Spent: " <> color <> spent,
    "[[status.label]]Balance: " <> balance(data),
  )
}

pub fn rows(data: s.Status, short: String, long: String) {
  case facts.provider_name(data.facts.provider) {
    "deepseek" -> deepseek(data)
    _ -> #(short, long)
  }
}
