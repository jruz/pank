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

#[cfg(test)]
mod tests {
    use super::{Credential, Grant, permits};
    use crate::transport::Authentication;

    const ENDPOINT: &str = "https://api.example.test/v1/messages";

    fn grant(credential: Credential) -> Grant {
        Grant {
            credential,
            endpoint_command: None,
            handler: None,
            origin: "https://api.example.test".to_string(),
            owner: "test".to_string(),
        }
    }

    #[test]
    fn authenticated_requests_require_the_granted_kind_and_variable() {
        let key = "TEST_KEY".to_string();
        let credential = Credential::Bearer(key);
        let scope = grant(credential);
        let bearer_key = "TEST_KEY".to_string();
        let bearer = Authentication::Bearer(bearer_key);
        let other_key = "OTHER_KEY".to_string();
        let other = Authentication::Bearer(other_key);
        let header = Authentication::Header {
            name: "X-Test".to_string(),
            variable: "TEST_KEY".to_string(),
        };
        let chat = Authentication::Chatgpt;
        assert!(permits(Some(&scope), "", &bearer, ENDPOINT));
        assert!(!permits(None, "", &bearer, ENDPOINT));
        assert!(!permits(Some(&scope), "", &other, ENDPOINT));
        assert!(!permits(Some(&scope), "", &header, ENDPOINT));
        assert!(!permits(Some(&scope), "", &chat, ENDPOINT));

        let account = grant(Credential::Chatgpt);
        assert!(permits(Some(&account), "", &chat, ENDPOINT));
        assert!(!permits(Some(&account), "", &bearer, ENDPOINT));
    }

    #[test]
    fn anonymous_requests_still_require_https_without_user_info() {
        let auth = Authentication::None;
        assert!(permits(None, "", &auth, ENDPOINT));
        for endpoint in [
            "not a URL",
            "http://api.example.test",
            "https://user@api.example.test",
            "https://:test@api.example.test",
        ] {
            assert!(!permits(None, "", &auth, endpoint), "{endpoint}");
        }
    }

    #[test]
    fn only_a_configurable_endpoint_can_replace_the_granted_origin() {
        let fixed = grant(Credential::Chatgpt);
        let auth = Authentication::Chatgpt;
        let saved = "https://custom.example.test/base";
        let custom = "https://custom.example.test/v1/messages";
        let port = "https://api.example.test:8443/v1/messages";
        assert!(!permits(Some(&fixed), saved, &auth, custom));
        assert!(!permits(Some(&fixed), "", &auth, port));

        let command = "fixture".to_string();
        let handler = "test".to_string();
        let configurable = Grant {
            endpoint_command: Some(command),
            handler: Some(handler),
            ..fixed
        };
        let scope = Some(&configurable);
        assert!(permits(scope, "", &auth, ENDPOINT));
        assert!(permits(scope, saved, &auth, custom));
        assert!(!permits(scope, saved, &auth, ENDPOINT));
        assert!(!permits(scope, "not a URL", &auth, ENDPOINT));
    }
}
