use crate::{
    primitives::{Entry, Error, Module, Output, Profile},
    protocol::{Call, ImageId, Message},
    transport::{self, Executable, Launch, Role, Worker},
};
use std::{
    collections::HashSet,
    os::unix::fs::MetadataExt,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex, oneshot},
    time::timeout,
};

pub struct Program {
    pool: Arc<Pool>,
    id: ImageId,
    image: Vec<u8>,
    _lease: oneshot::Receiver<()>,
}

struct Evaluator {
    worker: Worker,
    loaded: HashSet<ImageId>,
}

type Slot = Mutex<Option<Evaluator>>;

struct Pool {
    next_id: AtomicU64,
    executable: Executable,
    primary: Slot,
    spare: Slot,
}

#[derive(PartialEq, Eq)]
struct Revision {
    device: u64,
    inode: u64,
    changed: i64,
    nanos: i64,
}

fn revision(path: &Path) -> std::io::Result<Revision> {
    let file = path.metadata()?;
    Ok(Revision {
        device: file.dev(),
        inode: file.ino(),
        changed: file.ctime(),
        nanos: file.ctime_nsec(),
    })
}

#[derive(Clone)]
pub struct Session {
    pool: Arc<Pool>,
    compiler: Arc<Mutex<Option<(Revision, Worker)>>>,
}

pub fn session(worker: &Path, launch: Launch) -> Session {
    let executable = Executable {
        path: worker.to_owned(),
        launch,
    };
    let pool = Pool {
        next_id: AtomicU64::new(0),
        executable,
        primary: Mutex::new(None),
        spare: Mutex::new(None),
    };
    let compiler = Mutex::new(None);
    Session {
        pool: Arc::new(pool),
        compiler: Arc::new(compiler),
    }
}

pub async fn compile(
    session: &mut Session,
    modules: Vec<Module>,
) -> Result<(Program, Profile), Error> {
    let mut compiler = session.compiler.lock().await;
    let limit = Duration::from_secs(5);
    let build = build_image(&session.pool.executable, &mut compiler, modules);
    let (profile, image) = timeout(limit, build).await??;
    let next = session.pool.next_id.fetch_add(1, Ordering::Relaxed);
    let id = ImageId(next);
    let (mut owner, lease) = oneshot::channel();
    let pool = Arc::downgrade(&session.pool);
    tokio::spawn(async move {
        owner.closed().await;
        if let Some(pool) = pool.upgrade() {
            tokio::join!(release(&pool.primary, id), release(&pool.spare, id));
        }
    });
    let program = Program {
        pool: session.pool.clone(),
        id,
        image,
        _lease: lease,
    };
    Ok((program, profile))
}

async fn build_image(
    executable: &Executable,
    cached: &mut Option<(Revision, Worker)>,
    modules: Vec<Module>,
) -> Result<(Profile, Vec<u8>), Error> {
    let path = executable.path.clone();
    let (version, request) = tokio::task::spawn_blocking(move || -> Result<_, Error> {
        let version = revision(&path)?;
        let size = modules
            .iter()
            .map(|module| module.name.len() + module.source.len())
            .sum::<usize>();
        let bytes = transport::encode(&modules, size)?;
        Ok((version, bytes))
    })
    .await??;
    let mut compiler = match cached.take() {
        Some((cached, worker)) if version == cached => worker,
        _ => transport::start(executable, Role::Compiler).await?,
    };
    let result = transport::exchange(&mut compiler, &request).await?;
    let result = match result {
        Ok(profile) => Ok((profile, transport::receive(&mut compiler).await?)),
        Err(error) => Err(error),
    };
    *cached = Some((version, compiler));
    result.map_err(Error::Diagnostic)
}

pub async fn evaluate(program: &mut Program, entry: &Entry) -> Result<(Output, Duration), Error> {
    let entry = entry.clone();
    let size = entry.module.len() + entry.function.len();
    let call = Call::Evaluate(entry);
    invoke(program, call, size).await
}

async fn release(slot: &Slot, id: ImageId) {
    let mut slot = slot.lock().await;
    let Some(evaluator) = slot.as_mut() else {
        return;
    };
    if !evaluator.loaded.remove(&id) {
        return;
    }
    let deadline = Duration::from_secs(1);
    let release = Message::Release(id);
    let unload = transport::send(&mut evaluator.worker, release);
    if !matches!(timeout(deadline, unload).await, Ok(Ok(()))) {
        *slot = None;
    }
}

async fn prepare(cached: Option<Evaluator>, program: &Program) -> Result<Evaluator, Error> {
    let mut evaluator = match cached {
        Some(existing) => existing,
        None => Evaluator {
            worker: transport::start(&program.pool.executable, Role::Evaluator).await?,
            loaded: HashSet::new(),
        },
    };
    if evaluator.loaded.insert(program.id) {
        let load = Message::Load(program.id);
        transport::send(&mut evaluator.worker, load).await?;
        transport::exchange::<()>(&mut evaluator.worker, &program.image)
            .await?
            .map_err(Error::Diagnostic)?;
    }
    Ok(evaluator)
}

pub(crate) async fn invoke<T: serde::de::DeserializeOwned>(
    program: &mut Program,
    call: Call,
    size: usize,
) -> Result<T, Error> {
    let request = transport::encode_call(program.id, call, size)?;
    let pool = &program.pool;
    let mut slot = tokio::select! {
        biased;
        slot = pool.primary.lock() => slot,
        slot = pool.spare.lock() => slot,
    };
    let cached = slot.take();
    let acquire = prepare(cached, program);
    let limit = Duration::from_secs(5);
    let mut evaluator = timeout(limit, acquire).await??;
    let call = transport::invoke(&mut evaluator.worker, &request);
    let limit = Duration::from_secs(1);
    let result = timeout(limit, call).await??;
    *slot = Some(evaluator);
    result.map_err(Error::Diagnostic)
}
