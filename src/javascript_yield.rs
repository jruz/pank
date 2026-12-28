use crate::images::Report;
use rquickjs::{Ctx, Exception, Function};
use std::{cell::RefCell, rc::Rc};
use tokio::sync::{mpsc, oneshot};

pub struct Pause {
    pub output: Report,
    pub resume: oneshot::Sender<()>,
}

#[derive(Default)]
pub struct Checkpoint<'js> {
    pub output: Rc<RefCell<Report>>,
    pub resolve: RefCell<Option<Function<'js>>>,
}

pub fn install<'js>(ctx: &Ctx<'js>, checkpoint: &Rc<Checkpoint<'js>>) -> rquickjs::Result<()> {
    let target = Rc::downgrade(checkpoint);
    let request = move |engine: Ctx<'js>| {
        let state = target.upgrade().ok_or(rquickjs::Error::WouldBlock)?;
        let mut pending = state.resolve.borrow_mut();
        if pending.is_some() {
            let error = Exception::throw_message(&engine, "Already yielding");
            return Err(error);
        }
        let (promise, resolve, _) = engine.promise()?;
        *pending = Some(resolve);
        Ok(promise)
    };
    let context = ctx.clone();
    let pause = Function::new(context, request)?;
    ctx.globals().set("yieldNow", pause)
}

pub fn suspend(sender: &mpsc::Sender<Pause>, output: Report) -> rquickjs::Result<()> {
    let (resume, wait) = oneshot::channel();
    let pause = Pause { output, resume };
    sender.blocking_send(pause).map_err(|error| {
        tracing::debug!(%error, "JavaScript caller cancelled");
        rquickjs::Error::WouldBlock
    })?;
    wait.blocking_recv().map_err(|error| {
        tracing::debug!(%error, "Paused JavaScript stopped");
        rquickjs::Error::WouldBlock
    })
}
