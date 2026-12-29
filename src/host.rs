use crate::{
    capabilities::{
        api::{self, Behavior, Registrations, Server, Tool},
        render,
    },
    config::{self, Script},
    diagnostics, endpoint,
    events::{self, Action, Bus, Command, Delivery, Notice, Offer},
    logs, mcp,
    modules::{self, Extension},
    peers::Status,
    pending::{self, Fetch, Pending, Route},
    servers::{self, Connected, Servers},
    transport::{self, Authentication, Transport},
    watch::{self as files, Changes},
    watchdog,
};
use clap::ValueEnum as _;
use futures_util::future::BoxFuture;
use serde_json::Value;
use std::{collections::BTreeMap, io, path, time::Duration};
use steel::{rvals::SteelVal, steel_vm::engine::Engine};
use tokio::sync::{mpsc, oneshot, watch};

pub type Notices = mpsc::UnboundedReceiver<Notice>;
type Reply = oneshot::Sender<Result<String, String>>;
type Sources = BTreeMap<String, Result<Vec<Script>, String>>;

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("Expected #f, an action or a list of actions")]
    Action,
    #[error("Invalid request: {0}")]
    Arguments(#[from] serde_json::Error),
    #[error("Expected one definition per tool")]
    Definitions,
    #[error(transparent)]
    Endpoint(#[from] endpoint::Error),
    #[error("Expected text")]
    Output,
    #[error(transparent)]
    Pending(#[from] pending::Error),
    #[error("Remote tool output exceeds 65536 bytes")]
    RemoteOutput,
    #[error("Expected a tool-request")]
    Request,
    #[error("{0}")]
    Script(String),
    #[error("{server}: {reason}")]
    Server { reason: mcp::Error, server: String },
    #[error(transparent)]
    Watchdog(#[from] watchdog::Error),
}

struct Loaded {
    engine: Engine,
    registrations: Registrations,
    scripts: Vec<Script>,
}

struct Unit {
    loaded: Option<Loaded>,
    source: Result<Vec<Script>, String>,
}

enum Request {
    Close,
    Fetch(Fetch),
    Listen { directory: String, status: Status },
    Report(Status),
    Session(Action),
    Timer { delay: Duration, key: String },
}

enum Call {
    Finished(String),
    Sent(BoxFuture<'static, Result<Value, Error>>),
}

struct Resources {
    endpoint: Option<endpoint::Endpoint>,
    pending: Pending,
}

struct Host {
    bus: Bus,
    directory: path::PathBuf,
    resources: Resources,
    servers: Servers,
    units: BTreeMap<String, Unit>,
    waiting: Vec<oneshot::Sender<Vec<Offer>>>,
}

const fn failure(error: &Error) -> &'static str {
    match error {
        Error::Action => "invalid action",
        Error::Arguments(_) | Error::Request => "invalid request",
        Error::Definitions => "invalid tool definitions",
        Error::Endpoint(_) => "peer endpoint failed",
        Error::Output | Error::RemoteOutput => "invalid output",
        Error::Pending(_) => "request failed",
        Error::Script(_) => "script failed",
        Error::Server { .. } => "MCP server failed",
        Error::Watchdog(watchdog::Error::Timeout) => "extension timed out",
        Error::Watchdog(_) => "extension task failed",
    }
}

fn text(result: io::Result<Vec<Script>>) -> Result<Vec<Script>, String> {
    result.map_err(|error| error.to_string())
}

async fn discover(directory: &path::Path) -> io::Result<Sources> {
    let mut sources = Sources::new();
    for extension in Extension::value_variants() {
        if matches!(extension, Extension::Mcp) && config::options().no_mcp {
            continue;
        }
        if matches!(
            extension,
            Extension::Adapter
                | Extension::Claude
                | Extension::Block
                | Extension::Codex
                | Extension::Deepseek
                | Extension::Models
                | Extension::Openai
                | Extension::Providers
                | Extension::Statusline
        ) {
            continue;
        }
        if let Ok(scripts) = modules::scripts(*extension, directory).await
            && config::registers(&scripts)
            && (!matches!(extension, Extension::Mcp) || config::mentions(&scripts, "mcp-servers"))
        {
            let name = modules::file(*extension).to_owned();
            let source = Ok(scripts);
            sources.insert(name, source);
        }
    }
    for name in config::names(directory).await? {
        if modules::is_bundled(&name) {
            continue;
        }
        let file = directory.join(&name);
        let scripts = config::source(&file, &name).await;
        if scripts
            .as_ref()
            .is_ok_and(|loaded| !config::registers(loaded))
        {
            continue;
        }
        let source = text(scripts);
        sources.insert(name, source);
    }
    Ok(sources)
}

fn evaluate(mut engine: Engine, scripts: Vec<Script>) -> Result<Loaded, Error> {
    let failure = |error: io::Error| {
        let reason = error.to_string();
        Error::Script(reason)
    };
    let registered = api::prepare(&mut engine).map_err(failure)?;
    for script in scripts.clone() {
        config::evaluate(&mut engine, script).map_err(failure)?;
    }
    let registrations = registered.borrow().clone();
    Ok(Loaded {
        engine,
        registrations,
        scripts,
    })
}

async fn load(scripts: Vec<Script>) -> Result<Loaded, Error> {
    let engine = Engine::new();
    let control = engine.get_thread_state_controller();
    watchdog::run(control, move || evaluate(engine, scripts)).await?
}

fn report(bus: &Bus, name: &str, reason: &str) {
    let notice = Notice::Feedback(format!("{name}: {reason}"));
    events::notify(bus, notice);
}

fn declared(host: &Host) -> impl Iterator<Item = &Server> {
    host.units
        .values()
        .filter_map(|unit| unit.loaded.as_ref())
        .flat_map(|loaded| &loaded.registrations.servers)
}

async fn refresh(host: &mut Host) {
    let sources = match discover(&host.directory).await {
        Ok(sources) => sources,
        Err(error) => {
            let directory = host.directory.display().to_string();
            let reason = error.to_string();
            report(&host.bus, &directory, &reason);
            return;
        }
    };
    host.units.retain(|name, _| sources.contains_key(name));
    let changed = sources
        .into_iter()
        .filter(|(name, source)| {
            host.units
                .get(name)
                .is_none_or(|unit| unit.source != *source)
        })
        .map(async |(name, source)| {
            let outcome = match source.clone() {
                Ok(scripts) => load(scripts).await.map_err(|error| {
                    let cause = failure(&error);
                    diagnostics::extension(&name, "load", cause);
                    error.to_string()
                }),
                Err(reason) => {
                    diagnostics::extension(&name, "load", "cannot read extension");
                    Err(reason)
                }
            };
            (name, source, outcome)
        });
    let results = futures_util::future::join_all(changed).await;
    for (name, source, outcome) in results {
        let previous = host.units.remove(&name).and_then(|unit| unit.loaded);
        let loaded = match outcome {
            Ok(candidate) => Some(candidate),
            Err(reason) => {
                report(&host.bus, &name, &reason);
                previous
            }
        };
        host.units.insert(name, Unit { loaded, source });
    }
    let declared = declared(host)
        .map(|server| server.declaration.clone())
        .collect();
    servers::reconcile(&mut host.servers, declared);
}

async fn invoke(
    unit: &mut Unit,
    function: SteelVal,
    argument: SteelVal,
) -> Result<SteelVal, Error> {
    let stopped = || {
        let reason = "extension is not loaded".to_owned();
        Error::Script(reason)
    };
    let Loaded {
        mut engine,
        registrations,
        scripts,
    } = unit.loaded.take().ok_or_else(stopped)?;
    let control = engine.get_thread_state_controller();
    let work = move || {
        let result = engine
            .call_function_with_args(function, vec![argument])
            .map_err(|error| error.to_string());
        (engine, result)
    };
    match watchdog::run(control, work).await {
        Ok((settled, result)) => {
            unit.loaded = Some(Loaded {
                engine: settled,
                registrations,
                scripts,
            });
            result.map_err(Error::Script)
        }
        Err(error) => {
            let restarted = load(scripts).await?;
            unit.loaded = Some(restarted);
            let interrupted = Error::Watchdog(error);
            Err(interrupted)
        }
    }
}

fn presence(name: &str) -> Result<Status, Error> {
    clap::ValueEnum::from_str(name, false).map_err(|reason| {
        tracing::error!(%reason);
        Error::Action
    })
}

fn fields(value: &SteelVal) -> Option<Vec<&str>> {
    let SteelVal::ListV(items) = value else {
        return None;
    };
    items
        .iter()
        .map(|item| {
            let SteelVal::StringV(field) = item else {
                return None;
            };
            let text = field.as_str();
            Some(text)
        })
        .collect()
}

fn action(value: &SteelVal) -> Result<Request, Error> {
    let fields = fields(value).ok_or(Error::Action)?;
    let parsed = match *fields {
        ["cancel"] => Action::Cancel,
        ["peer-close"] => return Ok(Request::Close),
        ["peer-listen", directory, name] => {
            let status = presence(name)?;
            let directory = directory.to_owned();
            return Ok(Request::Listen { directory, status });
        }
        ["peer-status", name] => {
            let status = presence(name)?;
            let request = Request::Report(status);
            return Ok(request);
        }
        [name @ ("fetch" | "request"), key, raw] => {
            let route = if name == "request" {
                Route::Provider
            } else {
                Route::Direct
            };
            let transport = serde_json::from_str(raw).map_err(|error| {
                tracing::error!(%error);
                Error::Action
            })?;
            let key = key.to_owned();
            let request = Request::Fetch(Fetch {
                body: None,
                key,
                route,
                transport,
            });
            return Ok(request);
        }
        ["timer", key, milliseconds] => {
            let wait = milliseconds.parse().map_err(|error| {
                tracing::error!(%error);
                Error::Action
            })?;
            let delay = Duration::from_millis(wait);
            let key = key.to_owned();
            return Ok(Request::Timer { delay, key });
        }
        ["fact", name, raw] => {
            let fact = serde_json::from_str(raw).map_err(|error| {
                tracing::error!(%error);
                Error::Action
            })?;
            let key = name.to_owned();
            let notice = Notice::Fact(key, fact);
            Action::Notice(notice)
        }
        ["submit", content] if !content.trim().is_empty() => {
            let message = content.to_owned();
            let notice = Notice::Submit(message);
            Action::Notice(notice)
        }
        ["refresh-quotas", name] => {
            let provider = name.to_owned();
            let notice = Notice::Quotas(provider);
            Action::Notice(notice)
        }
        ["notice", content] => {
            let text = content.to_owned();
            let notice = Notice::Feedback(text);
            Action::Notice(notice)
        }
        ["tool-notice", content] => {
            let text = content.to_owned();
            let notice = Notice::Tool(text);
            Action::Notice(notice)
        }
        ["steer", content] if !content.trim().is_empty() => {
            let message = content.to_owned();
            Action::Steer(message)
        }
        ["steer-turn", content] if !content.trim().is_empty() => {
            let message = content.to_owned();
            Action::SteerTurn(message)
        }
        _ => return Err(Error::Action),
    };
    let request = Request::Session(parsed);
    Ok(request)
}

fn actions(value: &SteelVal) -> Result<Vec<Request>, Error> {
    if matches!(value, SteelVal::BoolV(false) | SteelVal::Void) {
        let none = Vec::new();
        return Ok(none);
    }
    let SteelVal::ListV(items) = value else {
        return Err(Error::Action);
    };
    if matches!(items.first(), Some(SteelVal::StringV(_))) {
        let single = action(value)?;
        return Ok(vec![single]);
    }
    items.iter().map(action).collect()
}

async fn perform(
    resources: &mut Resources,
    delivery: &Delivery,
    request: Request,
) -> Result<(), Error> {
    match request {
        Request::Close => {
            if let Some(current) = resources.endpoint.take() {
                endpoint::close(current)?;
            }
        }
        Request::Listen { directory, status } => {
            if let Some(previous) = resources.endpoint.take() {
                endpoint::close(previous)?;
            }
            let current = endpoint::listen(&delivery.source, directory, status).await?;
            resources.endpoint = Some(current);
        }
        Request::Fetch(fetch) => {
            pending::fetch(&mut resources.pending, &delivery.source, fetch)?;
        }
        Request::Timer { delay, key } => {
            pending::timer(&mut resources.pending, &delivery.source, key, delay);
        }
        Request::Report(status) => {
            if let Some(current) = &resources.endpoint {
                endpoint::report(current, status);
            }
        }
        Request::Session(action) => events::apply(delivery, action),
    }
    Ok(())
}

async fn handle(
    unit: &mut Unit,
    resources: &mut Resources,
    delivery: &Delivery,
    function: SteelVal,
) -> Result<(), Error> {
    let payload = render::data(&delivery.payload);
    let value = invoke(unit, function, payload).await?;
    for requested in actions(&value)? {
        perform(resources, delivery, requested).await?;
    }
    Ok(())
}

fn subscriptions(unit: &Unit, event: &str) -> Vec<usize> {
    unit.loaded
        .iter()
        .flat_map(|loaded| loaded.registrations.handlers.iter().enumerate())
        .filter(|(_, handler)| handler.event == event)
        .map(|(index, _)| index)
        .collect()
}

fn subscriber(unit: &Unit, index: usize) -> Option<SteelVal> {
    let loaded = unit.loaded.as_ref()?;
    let handler = loaded.registrations.handlers.get(index)?;
    let function = handler.function.clone();
    Some(function)
}

async fn deliver(host: &mut Host, delivery: &Delivery) {
    for (name, unit) in &mut host.units {
        for index in subscriptions(unit, &delivery.name) {
            let Some(function) = subscriber(unit, index) else {
                continue;
            };
            if let Err(error) = handle(unit, &mut host.resources, delivery, function).await {
                let cause = failure(&error);
                diagnostics::extension(name, &delivery.name, cause);
                let reason = format!("{}: {error}", delivery.name);
                report(&host.bus, name, &reason);
            }
        }
    }
}

fn registered(unit: &Unit) -> impl Iterator<Item = &Tool> {
    unit.loaded
        .iter()
        .flat_map(|loaded| &loaded.registrations.tools)
}

async fn offer(tool: &Tool) -> Result<Offer, transport::Error> {
    let available = match &tool.behavior {
        Behavior::Local(_) => true,
        Behavior::Remote { authentication, .. } => transport::available(authentication).await?,
    };
    let name = tool.name.clone();
    if !available {
        let hidden = Offer::Hidden(name);
        return Ok(hidden);
    }
    let definition = tool.definition.clone();
    Ok(Offer::Tool { definition, name })
}

async fn offers(host: &Host) -> Vec<Offer> {
    let mut offers = Vec::new();
    for (file, unit) in &host.units {
        for tool in registered(unit) {
            match offer(tool).await {
                Ok(offered) => offers.push(offered),
                Err(error) => {
                    diagnostics::extension(file, "tool", "cannot read key");
                    let reason = error.to_string();
                    report(&host.bus, file, &reason);
                    let name = tool.name.clone();
                    let hidden = Offer::Hidden(name);
                    offers.push(hidden);
                }
            }
        }
    }
    offers
}

fn json_text(value: &str) -> SteelVal {
    let text = value.to_owned().into();
    SteelVal::StringV(text)
}

fn named(definition: Value) -> Result<(String, Value), Error> {
    let name = definition
        .get("name")
        .and_then(Value::as_str)
        .ok_or(Error::Definitions)?
        .to_owned();
    Ok((name, definition))
}

async fn described(
    unit: &mut Unit,
    server: &Server,
    tools: &[rmcp::model::Tool],
) -> Result<Vec<(String, Value)>, Error> {
    let raw = serde_json::to_string(tools)?;
    let argument = json_text(&raw);
    let describe = server.describe.clone();
    let SteelVal::StringV(text) = invoke(unit, describe, argument).await? else {
        return Err(Error::Definitions);
    };
    let definitions: Vec<Value> = serde_json::from_str(&text)?;
    if definitions.len() != tools.len() {
        return Err(Error::Definitions);
    }
    definitions.into_iter().map(named).collect()
}

async fn served(
    unit: &mut Unit,
    servers: &mut Servers,
    server: &Server,
) -> Result<Vec<Offer>, Error> {
    let name = &server.declaration.name;
    let Some(tools) = servers::tools(servers, name).map(<[_]>::to_vec) else {
        let prefix = server.prefix.clone();
        let missing = Offer::Missing { prefix };
        return Ok(vec![missing]);
    };
    let definitions = described(unit, server, &tools).await?;
    let offers = definitions
        .into_iter()
        .zip(tools)
        .map(|((exposed, definition), tool)| {
            let original = tool.name.into_owned();
            let key = exposed.clone();
            servers::offer(servers, name, original, key);
            Offer::Tool {
                definition,
                name: exposed,
            }
        })
        .collect();
    Ok(offers)
}

async fn server_offers(host: &mut Host) -> Vec<Offer> {
    let mut offers = Vec::new();
    servers::withdraw(&mut host.servers);
    for (file, unit) in &mut host.units {
        let registered = unit
            .loaded
            .iter()
            .flat_map(|loaded| loaded.registrations.servers.clone())
            .collect::<Vec<_>>();
        for server in registered {
            match served(unit, &mut host.servers, &server).await {
                Ok(tools) => offers.extend(tools),
                Err(error) => {
                    let cause = failure(&error);
                    diagnostics::extension(file, "tool", cause);
                    let reason = format!("{}: {error}", server.declaration.name);
                    report(&host.bus, file, &reason);
                    let missing = Offer::Missing {
                        prefix: server.prefix,
                    };
                    offers.push(missing);
                }
            }
        }
    }
    offers
}

async fn answer_waiting(host: &mut Host) {
    if host.waiting.is_empty() || servers::connecting(&host.servers) {
        return;
    }
    for reply in std::mem::take(&mut host.waiting) {
        let mut tools = offers(host).await;
        let served = server_offers(host).await;
        tools.extend(served);
        answer(reply, tools);
    }
}

fn provided(unit: &Unit, name: &str) -> Option<Behavior> {
    registered(unit)
        .find(|tool| tool.name == name)
        .map(|tool| tool.behavior.clone())
}

fn provider<'host>(
    units: &'host mut BTreeMap<String, Unit>,
    name: &str,
) -> Result<(&'host mut Unit, Behavior), Error> {
    units
        .values_mut()
        .rev()
        .find_map(|unit| provided(unit, name).map(|behavior| (unit, behavior)))
        .ok_or_else(|| {
            let reason = format!("unknown tool {name}");
            Error::Script(reason)
        })
}

fn post(name: &str, authentication: Authentication, value: &SteelVal) -> Result<Fetch, Error> {
    let fields = fields(value).ok_or(Error::Request)?;
    let ["post", url, headers, body] = *fields else {
        return Err(Error::Request);
    };
    let transport = Transport {
        authentication,
        endpoint: url.to_owned(),
        headers: serde_json::from_str(headers)?,
        session_headers: Vec::new(),
    };
    let content = body.to_owned();
    Ok(Fetch {
        body: Some(content),
        key: name.to_owned(),
        route: Route::Direct,
        transport,
    })
}

fn served_call(host: &Host, name: &str, arguments: &Value) -> Result<Option<Call>, Error> {
    let Some(server) = servers::provider(&host.servers, name) else {
        return Ok(None);
    };
    let copy = arguments.clone();
    let fields = serde_json::from_value(copy)?;
    let stopped = || {
        let reason = format!("{server}: server is not connected");
        Error::Script(reason)
    };
    let request = servers::call(&host.servers, name, fields).ok_or_else(stopped)?;
    let label = server.to_owned();
    let response = Box::pin(async move {
        request.await.map_err(|reason| Error::Server {
            reason,
            server: label,
        })
    });
    let sent = Call::Sent(response);
    let request_sent = Some(sent);
    Ok(request_sent)
}

async fn call(host: &mut Host, name: &str, arguments: &str) -> Result<Call, Error> {
    let parsed = serde_json::from_str(arguments).map_err(|error| {
        let reason = format!("Invalid arguments: {error}");
        Error::Script(reason)
    })?;
    if let Some(sent) = served_call(host, name, &parsed)? {
        return Ok(sent);
    }
    let data = render::data(&parsed);
    let (unit, behavior) = provider(&mut host.units, name)?;
    match behavior {
        Behavior::Local(function) => {
            let value = invoke(unit, function, data).await?;
            let SteelVal::StringV(content) = value else {
                return Err(Error::Output);
            };
            let text = content.to_string();
            let finished = Call::Finished(text);
            Ok(finished)
        }
        Behavior::Remote {
            authentication,
            prepare,
            ..
        } => {
            let value = invoke(unit, prepare, data).await?;
            let request = post(name, authentication, &value)?;
            let response = pending::exchange(&mut host.resources.pending, request)?;
            let pending = Box::pin(async move {
                let event = response.await;
                let encoded = serde_json::to_value(event)?;
                Ok(encoded)
            });
            let sent = Call::Sent(pending);
            Ok(sent)
        }
    }
}

fn receiver<'host>(host: &'host mut Host, name: &str) -> Option<(&'host mut Unit, SteelVal)> {
    let server = servers::provider(&host.servers, name)?;
    host.units.values_mut().find_map(|unit| {
        let function = unit
            .loaded
            .as_ref()?
            .registrations
            .servers
            .iter()
            .find(|known| known.declaration.name == server)?
            .receive
            .clone();
        Some((unit, function))
    })
}

async fn receive(host: &mut Host, name: &str, response: &Value) -> Result<String, Error> {
    if let Some((unit, function)) = receiver(host, name) {
        let raw = response.to_string();
        let argument = json_text(&raw);
        let value = invoke(unit, function, argument).await?;
        return remote_output(value);
    }
    let data = render::data(response);
    let (unit, behavior) = provider(&mut host.units, name)?;
    let Behavior::Remote { receive, .. } = behavior else {
        return Err(Error::Request);
    };
    let value = invoke(unit, receive, data).await?;
    remote_output(value)
}

fn remote_output(value: SteelVal) -> Result<String, Error> {
    let SteelVal::StringV(content) = value else {
        return Err(Error::Output);
    };
    if !crate::bounded::fits(&content) {
        return Err(Error::RemoteOutput);
    }
    let text = content.to_string();
    Ok(text)
}

fn answer<T>(reply: oneshot::Sender<T>, value: T) {
    if let Err(_abandoned) = reply.send(value) {
        tracing::debug!("Extension request abandoned");
    }
}

fn explained(error: &Error) -> String {
    let cause = failure(error);
    diagnostics::handler("tool", cause);
    error.to_string()
}

async fn relay(
    commands: mpsc::UnboundedSender<Command>,
    name: String,
    response: BoxFuture<'static, Result<Value, Error>>,
    mut reply: Reply,
) {
    let outcome = tokio::select! {
        () = reply.closed() => return,
        outcome = response => outcome,
    };
    let received = match outcome {
        Ok(received) => received,
        Err(error) => {
            let reason = explained(&error);
            let failed = Err(reason);
            answer(reply, failed);
            return;
        }
    };
    let command = Command::Receive {
        name,
        reply,
        response: received,
    };
    if let Err(error) = commands.send(command) {
        tracing::error!(%error);
    }
}

async fn execute(host: &mut Host, command: Command) {
    match command {
        Command::Call {
            arguments,
            name,
            reply,
        } => match call(host, &name, &arguments).await {
            Ok(Call::Finished(text)) => {
                let result = Ok(text);
                answer(reply, result);
            }
            Ok(Call::Sent(response)) => {
                let commands = host.bus.commands.clone();
                let delivery = relay(commands, name, response, reply);
                tokio::spawn(delivery);
            }
            Err(error) => {
                let reason = explained(&error);
                let result = Err(reason);
                answer(reply, result);
            }
        },
        Command::Event(delivery) => deliver(host, &delivery).await,
        Command::Receive {
            name,
            reply,
            response,
        } => {
            let outcome = receive(host, &name, &response).await;
            let result = outcome.map_err(|error| explained(&error));
            answer(reply, result);
        }
        Command::Settle(reply) => {
            let settled = ();
            answer(reply, settled);
        }
        Command::Tools(reply) => host.waiting.push(reply),
    }
}

fn connected(host: &mut Host, settled: Connected) {
    let label = format!("MCP server {}", settled.declaration.name);
    if let Some(error) = servers::settle(&mut host.servers, settled) {
        diagnostics::handler("mcp", "MCP server failed");
        let reason = error.to_string();
        report(&host.bus, &label, &reason);
    }
}

async fn serve(
    mut host: Host,
    mut changes: Changes,
    mut commands: mpsc::UnboundedReceiver<Command>,
    mut connections: mpsc::UnboundedReceiver<Connected>,
    stopped: mpsc::UnboundedSender<Notice>,
) {
    loop {
        tokio::select! {
            biased;
            () = files::changed(&mut changes) => refresh(&mut host).await,
            () = stopped.closed() => return,
            Some(settled) = connections.recv() => connected(&mut host, settled),
            received = commands.recv() => match received {
                Some(command) => execute(&mut host, command).await,
                None => return,
            },
        }
        answer_waiting(&mut host).await;
    }
}

async fn report_logs(bus: Bus) {
    if let Some(reason) = logs::failure().await {
        report(&bus, "logs", &reason);
    }
}

#[must_use]
pub fn start(
    directory: &path::Path,
    changes: &Changes,
    local_port: Option<u16>,
    session: &pank_gleam::Session,
) -> (Bus, Notices) {
    let (commands, received) = mpsc::unbounded_channel();
    let (notices, reports) = mpsc::unbounded_channel();
    let stopped = notices.clone();
    let bus = Bus {
        commands,
        listeners: crate::listeners::registry::factory(directory, session),
        notices,
        renewals: watch::Sender::default(),
    };
    let mut updates = changes.clone();
    updates.mark_changed();
    let (servers, connections) = servers::new();
    let host = Host {
        bus: bus.clone(),
        directory: directory.to_owned(),
        resources: Resources {
            endpoint: None,
            pending: pending::new(local_port),
        },
        servers,
        units: BTreeMap::new(),
        waiting: Vec::new(),
    };
    let reporter = bus.clone();
    let unavailable = report_logs(reporter);
    tokio::spawn(unavailable);
    let service = serve(host, updates, received, connections, stopped);
    tokio::spawn(service);
    (bus, reports)
}
