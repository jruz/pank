import listeners/messenger
import pank/document as d
import pank/listener as l
import pank/sources

const message =
  "message-id: m1\nfrom: alice\nproject: /test\npriority: normal\nmessage:\nReady for review"

fn update(state, event) {
  let text =
    l.Text(
      fn(_, _) { panic as "Unexpected split" },
      fn(_, _) { panic as "Unexpected contains" },
      fn(body) {
        assert body == message
        84
      },
    )
  messenger.update(state, event, text)
}

fn reply(recipient) {
  let args =
    d.Obj([
      d.Field("action", d.Str("reply")),
      d.Field("replyTo", d.Str("m1")),
      d.Field("to", d.Str(recipient)),
      d.Field("message", d.Str("Reviewed")),
    ])
  l.Invoke("call-1", "messenger", args, "[]")
}

fn withheld_reply() {
  let initial = messenger.register().initial
  let busy = update(initial, l.TurnStarted(l.User)).state
  let incoming =
    d.Obj([
      d.Field("id", d.Str("m1")),
      d.Field("sentAt", d.Num(1000)),
      d.Field("senderProjectPath", d.Str("/test")),
      d.Field("senderId", d.Str("alice")),
      d.Field("priority", d.Str("normal")),
      d.Field("message", d.Str("Ready for review")),
    ])
  let inbox = update(busy, l.Inbox(incoming))
  let assert [l.Publish("unread", sources.Text("1")), l.Report("status", _)] =
    inbox.effects
  let assert l.Updated(held, [_, _, l.Respond(body, _, _)]) =
    update(inbox.state, reply("alice"))
  let assert "Message NOT sent." <> _ = body
  held
}

pub fn only_matching_success_and_acceptance_release_reply_test() {
  let held = withheld_reply()
  let unrelated = l.ToolSettled("call-2", "messenger", l.Done)
  assert update(held, unrelated).state == held
  assert update(held, l.Accepted).state == held
  let done = l.ToolSettled("call-1", "messenger", l.Done)
  let seen = update(held, done).state
  let assert l.Updated(read, [l.Publish("unread", sources.Text("0")), _]) =
    update(seen, l.Accepted)
  let send = l.Send("alice", "Reviewed", False, "m1")
  let reject = l.Reject("messenger: no message m1 from bob")
  assert update(read, reply("alice")) == l.Updated(read, [send])
  assert update(read, reply("bob")) == l.Updated(read, [reject])
}

pub fn cancelled_tool_redelivers_unread_message_once_test() {
  let held = withheld_reply()
  let cancelled = l.ToolSettled("call-1", "messenger", l.Cancelled)
  let pending = update(held, cancelled).state
  assert update(pending, l.Accepted).state == held
  let finished = l.TurnFinished(l.Cancelled)
  let retry = update(pending, finished)
  let assert [l.Publish("unread", sources.Text("1")), _, l.Submit(body)] =
    retry.effects
  assert body == message
  let submitted = retry.state
  let assert [l.Publish("unread", sources.Text("1")), l.Report("status", _)] =
    update(submitted, finished).effects
  assert update(submitted, l.Submitted("other")).state == submitted
  let seen = update(submitted, l.Submitted(body)).state
  let assert [l.Publish("unread", sources.Text("0")), _] =
    update(seen, l.Accepted).effects
}
