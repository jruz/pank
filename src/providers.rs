use crate::{config, provider_endpoints, provider_grants as grants, transport};
use pank_gleam::{
    self as gleam,
    contracts::{
        self,
        provider::{self, Authentication, Event, Profile, Reply},
    },
};
use std::{collections::BTreeMap, io, path::Path, sync::OnceLock};

static REGISTRY: std::sync::LazyLock<io::Result<Registry>> = std::sync::LazyLock::new(registry);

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

struct Registry {
    grants: grants::Permissions,
    handlers: Vec<Registration>,
    profiles: BTreeMap<&'static str, &'static str>,
}

pub struct Registration {
    pub file: &'static str,
    pub owner: &'static str,
    pub source: &'static str,
}

fn registry() -> io::Result<Registry> {
    let data = include_str!(concat!(env!("OUT_DIR"), "/providers.bundle"));
    let mut modules = data.split('\0');
    let mut profiles = BTreeMap::new();
    let mut handlers = Vec::new();
    while let Some(file) = modules.next() {
        let source = modules
            .next()
            .ok_or_else(|| io::Error::other("Missing provider source"))?;
        let name = provider_name(file)?;
        if let Some((owner, _)) = name.split_once('/') {
            handlers.push(Registration {
                file,
                owner,
                source,
            });
        } else {
            profiles.insert(name, source);
        }
    }
    let grants = grants::read()?;
    for owner in grants.process.iter().chain(&grants.acp) {
        let name = owner.as_str();
        if !profiles.contains_key(name) {
            let reason = format!("Unknown provider launch target for {owner}");
            let error = io::Error::other(reason);
            return Err(error);
        }
    }
    for grant in &grants.http {
        let owner = grant.owner.as_str();
        if !profiles.contains_key(owner)
            || grant.handler.as_ref().is_some_and(|file| {
                !handlers
                    .iter()
                    .any(|reg| reg.owner == owner && reg.file == file)
            })
        {
            let reason = format!("Unknown provider grant target for {owner}");
            let error = io::Error::other(reason);
            return Err(error);
        }
    }
    Ok(Registry {
        grants,
        handlers,
        profiles,
    })
}

fn bundled() -> io::Result<&'static Registry> {
    REGISTRY.as_ref().map_err(|error| {
        let reason = error.to_string();
        io::Error::other(reason)
    })
}

pub fn handlers() -> io::Result<&'static [Registration]> {
    let registry = bundled()?;
    Ok(&registry.handlers)
}

pub fn grant_for(owner: &str) -> io::Result<Option<&'static grants::Grant>> {
    let registry = bundled()?;
    let scope = registry
        .grants
        .http
        .iter()
        .find(|grant| grant.owner == owner);
    Ok(scope)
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
    let permissions = &bundled()?.grants;
    let permitted = match &profile.interface {
        provider::Interface::Process => permissions.process.iter().any(|owner| owner == name),
        provider::Interface::Acp => permissions.acp.iter().any(|owner| owner == name),
        provider::Interface::Http {
            endpoint,
            auth,
            status,
            ..
        } => {
            let grant = grant_for(name)?;
            let credential = authentication(auth);
            let permits = |target: &str| grants::permits(grant, url, &credential, target);
            permits(endpoint) && (status.is_empty() || permits(status))
        }
    };
    if !permitted {
        let reason =
            format!("providers/{name}.gleam: interface, endpoint or credential not permitted");
        let error = io::Error::other(reason);
        return Err(error);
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
    for (&name, &code) in &bundled()?.profiles {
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
