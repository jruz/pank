use crate::transport::Authentication;
use reqwest::Url;

pub const CODEX: Grant = Grant {
    owner: "codex",
    credential: Credential::Chatgpt,
    origin: "https://chatgpt.com",
    endpoint_command: None,
};

pub const DEEPSEEK: Grant = Grant {
    owner: "deepseek",
    credential: Credential::Bearer("DEEPSEEK_API_KEY"),
    origin: "https://api.deepseek.com",
    endpoint_command: Some("endpoint "),
};

const OPENAI: Grant = Grant {
    owner: "openai",
    credential: Credential::Bearer("OPENAI_API_KEY"),
    origin: "https://api.openai.com",
    endpoint_command: None,
};

pub enum Credential {
    Bearer(&'static str),
    Chatgpt,
}

pub struct Grant {
    pub credential: Credential,
    pub endpoint_command: Option<&'static str>,
    pub origin: &'static str,
    pub owner: &'static str,
}

pub fn for_owner(owner: &str) -> Option<&'static Grant> {
    [&CODEX, &DEEPSEEK, &OPENAI]
        .into_iter()
        .find(|grant| grant.owner == owner)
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
        scope.origin
    };
    matches_credential(scope, auth)
        && Url::parse(base).is_ok_and(|trusted| trusted.origin() == url.origin())
}
