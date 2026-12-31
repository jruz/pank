import pank/budget
import pank/sample_status
import pank/status as s

pub fn weekday_utc_peak_boundaries_test() {
  assert !budget.peak(0)
  assert budget.peak(1)
  assert budget.peak(3)
  assert !budget.peak(4)
  assert budget.peak(6)
  assert budget.peak(9)
  assert !budget.peak(10)
  assert budget.peak(4 * 24 + 6)
  assert !budget.peak(5 * 24 + 1)
  assert !budget.peak(6 * 24 + 6)
}

pub fn session_spend_uses_historical_hours_and_current_peak_color_test() {
  let hours = [
    s.Billable("deepseek-flash", 1, 1_000_000, 1_000_000, 1_000_000),
    s.Billable("deepseek-v4-pro", 121, 1_000_000, 1_000_000, 1_000_000),
  ]
  let data =
    s.Status(
      ..sample_status.active(),
      billable: hours,
      utc_hour_of_week: s.Present(0),
      state: "pending",
    )
  assert budget.deepseek(data)
    == #(
      "[[status.label]]Spent: [[status.value]]$4.17",
      "[[status.label]]Balance: [[status.value]]...",
    )
  let stale =
    s.Status(
      ..data,
      state: "failed",
      balance: s.Present("$2.60"),
      utc_hour_of_week: s.Present(1),
    )
  assert budget.deepseek(stale)
    == #(
      "[[status.label]]Spent: [[status.warning]]$4.17",
      "[[status.label]]Balance: [[status.warning]]$2.60",
    )
  assert budget.rows(data, "5h", "7d") == #("5h", "7d")
}

pub fn subcent_spend_rounds_to_six_places_and_trims_zeros_test() {
  let hours = [s.Billable("deepseek-v4-flash", 0, 100, 3000, 89)]
  let data =
    s.Status(..sample_status.active(), billable: hours, state: "failed")
  assert budget.deepseek(data)
    == #(
      "[[status.label]]Spent: [[status.value]]$0.000077",
      "[[status.label]]Balance: [[status.error]]err",
    )
  let tiny =
    s.Status(
      ..data,
      billable: [s.Billable("deepseek-flash", 0, 1000, 0, 0)],
      state: "unavailable",
    )
  assert budget.deepseek(tiny)
    == #(
      "[[status.label]]Spent: [[status.value]]$0.00015",
      "[[status.label]]Balance: [[status.error]]unavailable",
    )
}
