use std::time::Duration;

use reqwest::{blocking::Client, StatusCode};
use serde_json::Value;

use super::OpenRouterError;

const CREDITS_URL: &str = "https://openrouter.ai/api/v1/credits";
const KEY_URL: &str = "https://openrouter.ai/api/v1/key";
const ACTIVITY_URL: &str = "https://openrouter.ai/api/v1/activity";
const ANALYTICS_META_URL: &str = "https://openrouter.ai/api/v1/analytics/meta";
const ANALYTICS_QUERY_URL: &str = "https://openrouter.ai/api/v1/analytics/query";
const GENERATION_URL: &str = "https://openrouter.ai/api/v1/generation";
const GENERATION_CONTENT_URL: &str = "https://openrouter.ai/api/v1/generation/content";
const MODELS_URL: &str = "https://openrouter.ai/api/v1/models";

#[derive(Debug)]
pub struct EndpointResponse {
    pub status: StatusCode,
    pub body: Value,
}

#[derive(Debug, Clone)]
pub(super) struct Endpoints {
    pub credits: String,
    pub key: String,
    pub activity: String,
    pub analytics_meta: String,
    pub analytics_query: String,
    pub generation: String,
    pub generation_content: String,
    pub models: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            credits: CREDITS_URL.to_owned(),
            key: KEY_URL.to_owned(),
            activity: ACTIVITY_URL.to_owned(),
            analytics_meta: ANALYTICS_META_URL.to_owned(),
            analytics_query: ANALYTICS_QUERY_URL.to_owned(),
            generation: GENERATION_URL.to_owned(),
            generation_content: GENERATION_CONTENT_URL.to_owned(),
            models: MODELS_URL.to_owned(),
        }
    }
}

#[derive(Clone)]
pub struct OpenRouterClient {
    client: Client,
    endpoints: Endpoints,
}

impl OpenRouterClient {
    pub fn new() -> Result<Self, OpenRouterError> {
        Self::with_endpoints(Endpoints::default(), Duration::from_secs(15))
    }

    fn with_endpoints(endpoints: Endpoints, timeout: Duration) -> Result<Self, OpenRouterError> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .timeout(timeout)
            .user_agent(concat!("OpenQuota/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| OpenRouterError::ConnectionFailed)?;
        Ok(Self { client, endpoints })
    }

    pub fn fetch_credits(&self, api_key: &str) -> Result<EndpointResponse, OpenRouterError> {
        self.get(&self.endpoints.credits, Some(api_key), "credits")
    }

    pub fn fetch_key(&self, api_key: &str) -> Result<EndpointResponse, OpenRouterError> {
        self.get(&self.endpoints.key, Some(api_key), "key")
    }

    pub fn fetch_activity(&self, api_key: &str) -> Result<EndpointResponse, OpenRouterError> {
        self.get(&self.endpoints.activity, Some(api_key), "activity")
    }

    pub fn fetch_analytics_meta(&self, api_key: &str) -> Result<EndpointResponse, OpenRouterError> {
        self.get(
            &self.endpoints.analytics_meta,
            Some(api_key),
            "analytics meta",
        )
    }

    pub fn query_analytics(
        &self,
        api_key: &str,
        body: &Value,
    ) -> Result<EndpointResponse, OpenRouterError> {
        self.post_json(
            &self.endpoints.analytics_query,
            Some(api_key),
            body,
            "analytics query",
        )
    }

    pub fn fetch_generation(
        &self,
        api_key: &str,
        id: &str,
    ) -> Result<EndpointResponse, OpenRouterError> {
        self.get_with_id(&self.endpoints.generation, api_key, id, "generation")
    }

    pub fn fetch_generation_content(
        &self,
        api_key: &str,
        id: &str,
    ) -> Result<EndpointResponse, OpenRouterError> {
        self.get_with_id(
            &self.endpoints.generation_content,
            api_key,
            id,
            "generation content",
        )
    }

    pub fn fetch_models(&self) -> Result<EndpointResponse, OpenRouterError> {
        self.get(&self.endpoints.models, None, "models")
    }

    fn get(
        &self,
        url: &str,
        api_key: Option<&str>,
        endpoint: &str,
    ) -> Result<EndpointResponse, OpenRouterError> {
        let mut request = self.client.get(url).header("Accept", "application/json");
        if let Some(api_key) = api_key {
            request = request.bearer_auth(api_key);
        }
        self.send(request, endpoint)
    }

    fn get_with_id(
        &self,
        url: &str,
        api_key: &str,
        id: &str,
        endpoint: &str,
    ) -> Result<EndpointResponse, OpenRouterError> {
        let request = self
            .client
            .get(format!("{url}?id={}", encode_query_value(id)))
            .bearer_auth(api_key)
            .header("Accept", "application/json");
        self.send(request, endpoint)
    }

    fn post_json(
        &self,
        url: &str,
        api_key: Option<&str>,
        body: &Value,
        endpoint: &str,
    ) -> Result<EndpointResponse, OpenRouterError> {
        let mut request = self
            .client
            .post(url)
            .header("Accept", "application/json")
            .json(body);
        if let Some(api_key) = api_key {
            request = request.bearer_auth(api_key);
        }
        self.send(request, endpoint)
    }

    fn send(
        &self,
        request: reqwest::blocking::RequestBuilder,
        endpoint: &str,
    ) -> Result<EndpointResponse, OpenRouterError> {
        let started = std::time::Instant::now();
        let response = request.send().map_err(|_| {
            crate::app_warn!("http", "openrouter {endpoint} request failed (transport)");
            OpenRouterError::ConnectionFailed
        })?;
        let status = response.status();
        crate::app_debug!(
            "http",
            "openrouter {endpoint} HTTP {} ({}ms)",
            status.as_u16(),
            started.elapsed().as_millis()
        );
        let text = response
            .text()
            .map_err(|_| OpenRouterError::InvalidResponse)?;
        let body = serde_json::from_str(&text).unwrap_or(Value::Null);
        Ok(EndpointResponse { status, body })
    }
}

fn encode_query_value(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
impl OpenRouterClient {
    pub fn for_test(credits_url: &str, key_url: &str, timeout: Duration) -> Self {
        let endpoints = Endpoints {
            credits: credits_url.to_owned(),
            key: key_url.to_owned(),
            ..Endpoints::default()
        };
        Self::with_endpoints(endpoints, timeout).unwrap()
    }

    pub fn for_test_endpoints(endpoints: Endpoints, timeout: Duration) -> Self {
        Self::with_endpoints(endpoints, timeout).unwrap()
    }
}
