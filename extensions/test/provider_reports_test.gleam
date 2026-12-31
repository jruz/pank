import pank/account as a
import pank/document as d
import pank/provider as p
import providers/claude
import providers/codex
import providers/deepseek as adapter
import providers/deepseek/account as deepseek

const base = "https://deepseek.invalid"

fn balance(currency: String, total: String) {
  d.Obj([
    d.Field("currency", d.Str(currency)),
    d.Field("total_balance", d.Str(total)),
  ])
}

pub fn deepseek_reports_remaining_credit_on_demand_test() {
  let stage = case deepseek.update(a.Command("balance", base)) {
    a.Notice(_, stage) -> stage
    _ -> panic as "Expected a.Notice(_, stage)"
  }
  assert stage == a.Balance(base)
  assert deepseek.update(a.Resume(stage))
    == a.Request(
      base <> "/user/balance",
      p.Bearer("DEEPSEEK_API_KEY"),
      [],
      stage,
    )
  let balances = [balance("USD", "12.30"), balance("CNY", "0.00")]
  let body =
    d.Obj([
      d.Field("is_available", d.Flag(True)),
      d.Field("balance_infos", d.Arr(balances)),
    ])
  assert deepseek.update(a.Response(stage, 200, "", 0, body, base, []))
    == a.notice(
      "DeepSeek account: available\nRemaining balance: 12.30 USD, 0.00 CNY\nEndpoint: "
      <> base
      <> "/responses",
    )
}

fn status(available, entries) {
  let body =
    d.Obj([
      d.Field("is_available", d.Flag(available)),
      d.Field("balance_infos", d.Arr(entries)),
    ])
  adapter.handle(p.Status(body))
}

pub fn status_prefers_usd_and_validates_balance_test() {
  let yuan = balance("CNY", "9.00")
  let dollars = balance("USD", "1.23")
  assert status(True, [yuan, dollars]) == p.Balance("$1.23")
  assert status(True, [yuan]) == p.Balance("¥9.00")
  assert status(False, [yuan]) == p.Unavailable
  assert status(True, []) == p.Balance("not-available")
  let invalid = balance("USD", "[[status.error]]")
  assert status(True, [invalid]) == p.Invalid("Invalid balance")
}

fn window(minutes: Int, used: d.Json, reset: d.Json) {
  d.Obj([
    d.Field("window_minutes", d.Num(minutes)),
    d.Field("used_percent", used),
    d.Field("reset_at", reset),
  ])
}

pub fn codex_status_reports_both_quota_windows_test() {
  let primary =
    d.Obj([
      d.Field("limit_window_seconds", d.Num(18_000)),
      d.Field("used_percent", d.Num(0)),
      d.Field("reset_at", d.Num(1_800_000_000)),
    ])
  let secondary =
    d.Obj([
      d.Field("limit_window_seconds", d.Num(604_800)),
      d.Field("used_percent", d.Num(83)),
      d.Field("reset_at", d.Null),
    ])
  let limits =
    d.Obj([
      d.Field("primary_window", primary),
      d.Field("secondary_window", secondary),
    ])
  let body = d.Obj([d.Field("rate_limit", limits)])
  assert codex.handle(p.Status(body))
    == p.Windows([
      window(300, d.Num(0), d.Num(1_800_000_000)),
      window(10_080, d.Num(83), d.Null),
    ])
}

pub fn claude_usage_reports_fractional_quota_and_utc_reset_test() {
  let state = case claude.handle(p.Launch("", d.Null)) {
    p.Launched(_, state) -> state
    _ -> panic as "Expected p.Launched(_, state)"
  }
  let weekly =
    d.Obj([
      d.Field("utilization", d.Real(12.5)),
      d.Field("resets_at", d.Str("2026-01-01T00:00:00Z")),
    ])
  let limits = d.Obj([d.Field("seven_day", weekly)])
  let response =
    d.Obj([
      d.Field("subtype", d.Str("success")),
      d.Field("request_id", d.Str("usage")),
      d.Field("response", d.Obj([d.Field("rate_limits", limits)])),
    ])
  let line =
    d.Obj([
      d.Field("type", d.Str("control_response")),
      d.Field("response", response),
    ])
  let report = case claude.handle(p.Line(line, state)) {
    p.Activity(report, _) -> report
    _ -> panic as "Expected p.Activity(report, _)"
  }
  assert d.field(report, "type") == "limits"
  assert d.array(report, "windows")
    == [
      window(10_080, d.Real(12.5), d.Num(1_767_225_600)),
    ]
}
