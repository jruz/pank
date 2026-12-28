use rquickjs::{Ctx, Exception, Function};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
};

const CAPACITY: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, Default)]
pub struct Store(Arc<Mutex<Snapshots>>);

#[derive(Debug, Default)]
struct Snapshots {
    bytes: usize,
    values: HashMap<String, String>,
}

fn lock<'store>(
    ctx: &Ctx<'_>,
    store: &'store Store,
) -> rquickjs::Result<MutexGuard<'store, Snapshots>> {
    store.0.lock().map_err(|error| {
        tracing::error!(%error, "JavaScript storage lock failed");
        Exception::throw_message(ctx, "Session storage unavailable")
    })
}

fn save(ctx: &Ctx<'_>, store: &Store, key: String, json: String) -> rquickjs::Result<()> {
    let mut snapshots = lock(ctx, store)?;
    let bytes = match snapshots.values.get(&key) {
        Some(previous) => snapshots.bytes - previous.len(),
        None => snapshots.bytes + key.len() + size_of::<(String, String)>(),
    } + json.len();
    if bytes > CAPACITY {
        drop(snapshots);
        let error = Exception::throw_message(ctx, "Session storage exceeds 16 MiB");
        return Err(error);
    }
    snapshots.values.insert(key, json);
    snapshots.bytes = bytes;
    drop(snapshots);
    Ok(())
}

pub fn install(engine: &Ctx<'_>, store: Store) -> rquickjs::Result<()> {
    let reader = store.clone();
    let read = move |ctx: Ctx<'_>, key: String| {
        let json = lock(&ctx, &reader)?.values.get(&key).cloned();
        Ok::<_, rquickjs::Error>(json)
    };
    let write = move |ctx: Ctx<'_>, key: String, json: String| save(&ctx, &store, key, json);
    let reading = engine.clone();
    let writing = engine.clone();
    let get = Function::new(reading, read)?;
    let set = Function::new(writing, write)?;
    let init: Function<'_> = engine.eval(include_str!("javascript_store.js"))?;
    init.call((get, set))
}
