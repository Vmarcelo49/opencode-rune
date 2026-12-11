//! The APIs a custom provider can speak, each one an OpenCode provider package, and the models a
//! provider's endpoint lists: `GET {baseURL}/models`, asked directly of the provider (not through
//! the OpenCode server) with the key the user typed.

use std::time::Duration;

use serde_json::Value;

/// The API a custom provider's endpoint speaks. Each is one of OpenCode's generic provider packages
/// (`packages/ai/src/providers/*` in the official repo), which take any `baseURL`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProviderApi {
    #[default]
    ChatCompletions,
    Responses,
    Anthropic,
}

impl ProviderApi {
    pub const ALL: [ProviderApi; 3] = [Self::ChatCompletions, Self::Responses, Self::Anthropic];

    /// The provider's `package` in OpenCode's config.
    pub fn package(self) -> &'static str {
        match self {
            Self::ChatCompletions => "@opencode/ai/providers/openai-compatible",
            Self::Responses => "@opencode/ai/providers/openai-compatible-responses",
            Self::Anthropic => "@opencode/ai/providers/anthropic-compatible",
        }
    }

    pub fn from_package(package: &str) -> Option<ProviderApi> {
        Self::ALL.into_iter().find(|api| api.package() == package)
    }
}

/// A model the endpoint lists, with its display name, token limits and whether it takes images,
/// where the answer says.
#[derive(Clone, Debug, PartialEq)]
pub struct ListedModel {
    pub id: String,
    pub name: Option<String>,
    pub context: Option<u64>,
    pub output: Option<u64>,
    pub images: Option<bool>,
}

/// Largest model list accepted (OpenRouter's, the longest known, is about 2 MB).
const MAX_LIST_BYTES: u64 = 16 << 20;

/// `GET {base_url}/models`, authenticated the way `api` expects when `key` isn't empty. A failure
/// reads as `HTTP <status>: <the provider's message>`, or says why the endpoint couldn't be reached.
pub fn list_models(api: ProviderApi, base_url: &str, key: &str) -> Result<Vec<ListedModel>, String> {
    let base = base_url.trim().trim_end_matches('/');
    let config = net_trust::agent_config_for(base).timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false);
    let agent = net_trust::build_agent(if crate::client::http::loopback(base) { config.proxy(None) } else { config }.build());
    let mut request = agent.get(format!("{base}/models")).header("Accept", "application/json");
    if !key.is_empty() {
        request = match api {
            ProviderApi::ChatCompletions | ProviderApi::Responses => request.header("Authorization", format!("Bearer {key}")),
            ProviderApi::Anthropic => request.header("x-api-key", key).header("anthropic-version", "2023-06-01"),
        };
    }
    let mut response = request.call().map_err(|e| format!("Can't reach {base}: {e}"))?;
    let status = response.status().as_u16();
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_LIST_BYTES)
        .read_to_string()
        .map_err(|e| format!("Can't read {base}'s answer: {e}"))?;
    let body: Option<Value> = serde_json::from_str(&text).ok();
    if !(200..300).contains(&status) {
        return Err(format!("HTTP {status}: {}", error_message(body.as_ref(), &text)));
    }
    let body = body.ok_or_else(|| format!("{base} answered with something other than JSON"))?;
    let listed = body["data"].as_array().map(|models| models.iter().filter_map(openai_model).collect());
    listed.ok_or_else(|| format!("{base} answered without a model list"))
}

/// OpenAI's `{ id }`, with what other servers add where present: Anthropic's `display_name`;
/// OpenRouter's `name`, `context_length`, `top_provider.max_completion_tokens` and
/// `architecture.input_modalities`; vLLM's `max_model_len`; and an OpenCode-style
/// `limit: { context, output }`, as llama.cpp-based servers such as Strata send.
fn openai_model(model: &Value) -> Option<ListedModel> {
    let id = model["id"].as_str().filter(|id| !id.is_empty())?.to_owned();
    let name = model["display_name"].as_str().or_else(|| model["name"].as_str()).filter(|name| *name != id).map(str::to_owned);
    let images = model["architecture"]["input_modalities"].as_array().map(|inputs| inputs.iter().any(|input| input == "image"));
    Some(ListedModel {
        name,
        context: model["context_length"].as_u64().or_else(|| model["max_model_len"].as_u64()).or_else(|| model["limit"]["context"].as_u64()),
        output: model["top_provider"]["max_completion_tokens"].as_u64().or_else(|| model["limit"]["output"].as_u64()),
        images,
        id,
    })
}

/// The provider's own words for a failed request: `error.message` (OpenAI, Anthropic),
/// a bare `error` or `message`, else the start of the body.
fn error_message(body: Option<&Value>, text: &str) -> String {
    let found = body.and_then(|b| b["error"]["message"].as_str().or_else(|| b["error"].as_str()).or_else(|| b["message"].as_str()));
    match found {
        Some(message) => message.to_owned(),
        None if text.trim().is_empty() => "no details".to_owned(),
        None => text.trim().chars().take(200).collect(),
    }
}
