import accounts
import pank/accounts as a

fn request(event) {
  accounts.handle(a.Input(a.NoAccount, event, a.Unavailable, False))
}

pub fn login_test() {
  let assert a.Decision(
    a.NoAccount,
    [a.Subscriptions("codex", "OpenAI", _, _, _)],
  ) = request(a.Command("/login", ""))
  assert request(a.Command("/login", "cancel")) == a.Decision(a.NoAccount, [])
}
