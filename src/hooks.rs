#[derive(Default)]
pub struct Reserve {
    activity: crate::hook_activity::Activity,
}

#[must_use]
pub const fn activity(reserve: &Reserve) -> &crate::hook_activity::Activity {
    &reserve.activity
}
