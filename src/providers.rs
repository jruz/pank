use crate::{config, provider_endpoints, provider_grants as grants, transport};
use pank_gleam::{
    self as gleam,
    contracts::{
        self,
        provider::{self, Authentication, Event, Profile, Reply},
    },
};
use std::{collections::BTreeMap, io, path::Path, sync::OnceLock};

const BUNDLED: [(&str, &str); 5] = [
    (
        "codex",
        include_str!("../extensions/src/providers/codex.gleam"),
    ),
    (
        "openai",
        include_str!("../extensions/src/providers/openai.gleam"),
    ),
    (
        "deepseek",
        include_str!("../extensions/src/providers/deepseek.gleam"),
    ),
    ("agy", include_str!("../extensions/src/providers/agy.gleam")),
    (
        "claude",
        include_str!("../extensions/src/providers/claude.gleam"),
    ),
];
static SESSION: OnceLock<gleam::Session> = OnceLock::new();
type Policy = contracts::Feature<Event, Reply>;
pub type Revisions = BTreeMap<String, std::sync::Arc<str>>;
struct Loaded {
    policy: Policy,
    profile: Box<Profile>,
}
pub struct Adapter {
    loaded: BTreeMap<String, io::Result<Loaded>>,
    records: Policy,
    state: Option<Box<provider::State>>,
}
pub fn state(adapter: &Adapter) -> Option<Box<provider::State>> {
    adapter.state.clone()
}
pub fn advance(adapter: &mut Adapter, next: Box<provider::State>) {
    adapter.state = Some(next);
}
pub fn initialize<Create>(create: Create)
where
    Create: FnOnce() -> gleam::Session,
{
    SESSION.get_or_init(create);
}
pub fn session() -> io::Result<gleam::Session> {
    SESSION
        .get()
        .cloned()
        .ok_or_else(|| io::Error::other("Provider worker not initialized"))
}

async fn load(pool: &mut gleam::Session, name: &str, source: &str) -> io::Result<Loaded> {
    let failure =
        |error: gleam::Error| io::Error::other(format!("providers/{name}.gleam: {error}"));
    let mut policy = contracts::load(pool, &provider::POLICY, source)
        .await
        .map_err(failure)?;
    let base = provider_endpoints::read(name).map_err(io::Error::other)?;
    let url = base
        .as_deref()
        .map_or("", |saved| saved.trim_end_matches('/'));
    let address = url.to_owned();
    let event = Event::Describe(address);
    let Reply::Profile(profile) = contracts::request(&mut policy, event)
        .await
        .map_err(failure)?
    else {
        let reason = format!("providers/{name}.gleam: expected a provider profile");
        let error = io::Error::other(reason);
        return Err(error);
    };
    if let provider::Interface::Http {
        endpoint,
        auth,
        status,
        ..
    } = &profile.interface
    {
        let grant = grants::for_owner(name);
        let credential = authentication(auth);
        let permits = |target: &str| grants::permits(grant, url, &credential, target);
        if !permits(endpoint) || (!status.is_empty() && !permits(status)) {
            let reason = format!("providers/{name}.gleam: endpoint or credential not permitted");
            let error = io::Error::other(reason);
            return Err(error);
        }
    }
    Ok(Loaded { policy, profile })
}

pub async fn adapter(selected: Option<&crate::provider::Provider>) -> io::Result<Adapter> {
    let mut pool = session()?;
    let mut loaded = BTreeMap::new();
    if let Some(provider) = selected
        && let Some(source) = &provider.revision
    {
        let feature = load(&mut pool, &provider.name, source).await;
        let id = provider.name.clone();
        loaded.insert(id, feature);
    }
    for (name, code) in BUNDLED {
        if !loaded.contains_key(name) {
            let feature = load(&mut pool, name, code).await;
            let id = name.to_owned();
            loaded.insert(id, feature);
        }
    }
    let source = include_str!("../extensions/src/providers/session.gleam");
    let records = contracts::load(&mut pool, &provider::POLICY, source)
        .await
        .map_err(io::Error::other)?;
    Ok(Adapter {
        loaded,
        records,
        state: None,
    })
}

pub fn profile<'adapter>(adapter: &'adapter Adapter, name: &str) -> io::Result<&'adapter Profile> {
    adapter
        .loaded
        .get(name)
        .ok_or_else(|| io::Error::other(format!("Unknown provider {name}")))?
        .as_ref()
        .map(|loaded| loaded.profile.as_ref())
        .map_err(|error| {
            let reason = error.to_string();
            io::Error::other(reason)
        })
}

fn invoke(policy: &mut Policy, event: Event) -> io::Result<Reply> {
    let handle = tokio::runtime::Handle::current();
    let result = tokio::task::block_in_place(|| {
        let call = contracts::request(policy, event);
        handle.block_on(call)
    });
    result.map_err(io::Error::other)
}
pub fn request(adapter: &mut Adapter, name: &str, event: Event) -> io::Result<Reply> {
    let loaded = adapter
        .loaded
        .get_mut(name)
        .ok_or_else(|| io::Error::other(format!("Unknown provider {name}")))?
        .as_mut()
        .map_err(|error| {
            let reason = error.to_string();
            io::Error::other(reason)
        })?;
    invoke(&mut loaded.policy, event)
}
pub fn record(adapter: &mut Adapter, event: Event) -> io::Result<Reply> {
    invoke(&mut adapter.records, event)
}

pub fn authentication(auth: &Authentication) -> transport::Authentication {
    match auth {
        Authentication::Anonymous => transport::Authentication::None,
        Authentication::Chatgpt => transport::Authentication::Chatgpt,
        Authentication::Bearer(key) => {
            let variable = key.clone();
            transport::Authentication::Bearer(variable)
        }
        Authentication::Key(name, variable) => transport::Authentication::Header {
            name: name.clone(),
            variable: variable.clone(),
        },
    }
}

fn provider_name(key: &str) -> io::Result<&str> {
    key.strip_prefix(config::PROVIDERS)
        .and_then(|name| name.strip_suffix(".gleam"))
        .ok_or_else(|| io::Error::other(format!("Invalid provider path {key}")))
}

pub async fn revisions(directory: &Path) -> io::Result<Revisions> {
    let mut sources = Revisions::new();
    for key in config::providers(directory).await? {
        let name = provider_name(&key)?.to_owned();
        let path = config::provider_path(directory, &key);
        let code = crate::local_text::read(&path).await?;
        let source = code.into();
        sources.insert(name, source);
    }
    Ok(sources)
}

pub async fn declarations(
    pool: &mut gleam::Session,
    sources: &Revisions,
) -> io::Result<Vec<contracts::config::ProviderCatalog>> {
    use contracts::config::{ModelSpec, ProviderCatalog};
    let mut entries = Vec::new();
    for (name, source) in sources {
        let profile = load(pool, name, source).await?.profile;
        let models = profile
            .models
            .into_iter()
            .map(|model| ModelSpec {
                name: model.name,
                context: Some(model.context),
                levels: model.levels,
                maximum: None,
                default_effort: None,
                default_summary: None,
                summaries: Vec::new(),
                default_verbosity: None,
                verbosities: Vec::new(),
                default_tier: None,
                tiers: Vec::new(),
                fast: None,
            })
            .collect();
        let id = name.clone();
        let cache_seconds = std::num::NonZeroU32::new(profile.cache).map(std::num::NonZeroU32::get);
        let entry = ProviderCatalog {
            id,
            label: profile.label,
            cache_seconds,
            models,
        };
        entries.push(entry);
    }
    Ok(entries)
}
