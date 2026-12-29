use crate::transport::Authentication;
use reqwest::Url;

#[derive(serde::Deserialize)]
pub enum Credential {
    Bearer(String),
    Chatgpt,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub credential: Credential,
    pub endpoint_command: Option<String>,
    pub handler: Option<String>,
    pub origin: String,
    pub owner: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Permissions {
    pub acp: Vec<String>,
    pub http: Vec<Grant>,
    pub process: Vec<String>,
}

pub fn read() -> std::io::Result<Permissions> {
    let source = include_str!("../extensions/provider-grants.json");
    let grants: Permissions = serde_json::from_str(source)?;
    let mut owners = std::collections::BTreeSet::new();
    for scope in &grants.http {
        let origin = Url::parse(&scope.origin).map_err(std::io::Error::other)?;
        if !owners.insert(&scope.owner)
            || origin.scheme() != "https"
            || origin.origin().ascii_serialization() != scope.origin
            || scope
                .endpoint_command
                .as_ref()
                .is_some_and(|prefix| prefix.trim().is_empty() || scope.handler.is_none())
        {
            let reason = format!("Invalid grant for {}", scope.owner);
            let error = std::io::Error::other(reason);
            return Err(error);
        }
    }
    Ok(grants)
}

fn matches_credential(grant: &Grant, auth: &Authentication) -> bool {
    match (&grant.credential, auth) {
        (Credential::Chatgpt, Authentication::Chatgpt) => true,
        (Credential::Bearer(key), Authentication::Bearer(variable)) => variable == key,
        _ => false,
    }
}

pub fn permits(grant: Option<&Grant>, saved: &str, auth: &Authentication, endpoint: &str) -> bool {
    let Ok(url) = Url::parse(endpoint) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() || url.scheme() != "https" {
        return false;
    }
    if matches!(auth, Authentication::None) {
        return true;
    }
    let Some(scope) = grant else {
        return false;
    };
    let base = if scope.endpoint_command.is_some() && !saved.is_empty() {
        saved
    } else {
        &scope.origin
    };
    matches_credential(scope, auth)
        && Url::parse(base).is_ok_and(|trusted| trusted.origin() == url.origin())
}
