use std::{collections::HashSet, sync::Arc};

use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use reqwest::StatusCode;
use serde_json::{json, Value};
use thiserror::Error;

use crate::{
    models::{
        OpenRouterGeneration, OpenRouterGenerationContent, OpenRouterHistory,
        OpenRouterModelEstimate, OpenRouterModelOption,
    },
    providers::api_key::{ApiKeyStore, SecretString},
    storage::Storage,
};

use super::{
    client::{EndpointResponse, OpenRouterClient},
    mapper::{map_activity, map_generation, map_generation_content, map_models},
    pricing::estimate_history_costs,
};

const ENVIRONMENT_NAMES: &[&str] = &["OPENROUTER_API_KEY", "OPENROUTER_KEY"];
const CONFIG_PATHS: &[&str] = &["~/.config/openrouter/key.json"];
const MANAGEMENT_ENVIRONMENT_NAMES: &[&str] = &["OPENROUTER_MANAGEMENT_KEY"];
const MAX_GENERATION_DETAIL_FETCHES: usize = 60;
const MODEL_REFRESH_INTERVAL: TimeDelta = TimeDelta::hours(24);

#[derive(Debug, Error)]
pub enum OpenRouterHistoryError {
    #[error("Add an OpenRouter API key in Customize to load OpenRouter history.")]
    MissingKey,
    #[error("Add an OpenRouter Management key in Customize to load OpenRouter history. Create one at openrouter.ai/settings/management-keys.")]
    ManagementKeyRequired,
    #[error("The OpenRouter Management key is invalid or lacks permission. Re-enter it in Customize or check its Activity/Analytics permissions.")]
    ManagementKeyInvalid,
    #[error("The OpenRouter API key is invalid. Check it at openrouter.ai/keys.")]
    InvalidKey,
    #[error("Could not reach OpenRouter. Check your internet connection.")]
    ConnectionFailed,
    #[error("OpenRouter history data is temporarily unavailable.")]
    InvalidResponse,
    #[error("OpenRouter history request failed (HTTP {0}).")]
    RequestFailed(u16),
    #[error("The OpenRouter API key could not be read or updated.")]
    CredentialStorage,
    #[error("OpenRouter history could not be stored.")]
    Storage,
}

struct HistoryCredentials {
    primary: SecretString,
    fallback: Option<SecretString>,
    management: bool,
}

pub struct OpenRouterHistoryService {
    auth: ApiKeyStore,
    management_auth: ApiKeyStore,
    client: Arc<OpenRouterClient>,
    storage: Arc<Storage>,
    now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}

impl OpenRouterHistoryService {
    pub fn new(storage: Arc<Storage>) -> Result<Self, OpenRouterHistoryError> {
        Ok(Self::with_dependencies(
            ApiKeyStore::new_with_sources("openrouter", ENVIRONMENT_NAMES, CONFIG_PATHS),
            ApiKeyStore::new_with_sources(
                super::MANAGEMENT_SECRET_ACCOUNT,
                MANAGEMENT_ENVIRONMENT_NAMES,
                &[],
            ),
            Arc::new(
                OpenRouterClient::new().map_err(|_| OpenRouterHistoryError::ConnectionFailed)?,
            ),
            storage,
            Arc::new(Utc::now),
        ))
    }

    fn with_dependencies(
        auth: ApiKeyStore,
        management_auth: ApiKeyStore,
        client: Arc<OpenRouterClient>,
        storage: Arc<Storage>,
        now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
    ) -> Self {
        Self {
            auth,
            management_auth,
            client,
            storage,
            now,
        }
    }

    pub fn load_history(&self) -> Result<OpenRouterHistory, OpenRouterHistoryError> {
        let activity = self
            .storage
            .load_openrouter_activity()
            .map_err(|_| OpenRouterHistoryError::Storage)?;
        let generations = self
            .storage
            .load_openrouter_generations()
            .map_err(|_| OpenRouterHistoryError::Storage)?;
        let last_synced_at = self
            .storage
            .openrouter_history_synced_at()
            .map_err(|_| OpenRouterHistoryError::Storage)?;
        Ok(OpenRouterHistory {
            activity,
            generations,
            warnings: Vec::new(),
            last_synced_at,
        })
    }

    pub fn refresh_history(&self) -> Result<OpenRouterHistory, OpenRouterHistoryError> {
        let credentials = self.credentials()?;
        let response = self.client.fetch_activity(credentials.primary.as_str());
        let response = match response {
            Ok(response) => response,
            Err(_) => return Err(OpenRouterHistoryError::ConnectionFailed),
        };
        ensure_success(&response, credentials.management)?;
        let rows = map_activity(&response.body).ok_or(OpenRouterHistoryError::InvalidResponse)?;
        self.storage
            .upsert_openrouter_activity(&rows)
            .map_err(|_| OpenRouterHistoryError::Storage)?;

        let mut warnings = Vec::new();
        self.sync_generations(&credentials, &mut warnings);

        let synced_at = (self.now)();
        self.storage
            .save_openrouter_history_synced_at(synced_at)
            .map_err(|_| OpenRouterHistoryError::Storage)?;
        let mut history = self.load_history()?;
        history.warnings = warnings;
        Ok(history)
    }

    pub fn load_or_refresh_models(
        &self,
    ) -> Result<Vec<OpenRouterModelOption>, OpenRouterHistoryError> {
        let cached = self
            .storage
            .load_openrouter_models()
            .map_err(|_| OpenRouterHistoryError::Storage)?;
        let updated_at = self
            .storage
            .openrouter_models_updated_at()
            .map_err(|_| OpenRouterHistoryError::Storage)?;
        let now = (self.now)();
        if !cached.is_empty()
            && updated_at.is_some_and(|updated| now - updated < MODEL_REFRESH_INTERVAL)
        {
            return Ok(cached);
        }
        match self.refresh_models() {
            Ok(models) => Ok(models),
            Err(error) if !cached.is_empty() => {
                crate::app_warn!(
                    "plugin:openrouter",
                    "model catalog refresh failed; using cached prices: {}",
                    error
                );
                Ok(cached)
            }
            Err(error) => Err(error),
        }
    }

    pub fn refresh_models(&self) -> Result<Vec<OpenRouterModelOption>, OpenRouterHistoryError> {
        let response = self
            .client
            .fetch_models()
            .map_err(|_| OpenRouterHistoryError::ConnectionFailed)?;
        ensure_public_success(&response)?;
        let models = map_models(&response.body).ok_or(OpenRouterHistoryError::InvalidResponse)?;
        self.storage
            .save_openrouter_models(&models, (self.now)())
            .map_err(|_| OpenRouterHistoryError::Storage)?;
        Ok(models)
    }

    pub fn estimate_costs(
        &self,
        model_ids: &[String],
    ) -> Result<Vec<OpenRouterModelEstimate>, OpenRouterHistoryError> {
        let models = self.load_or_refresh_models()?;
        let generations = self
            .storage
            .load_openrouter_generations()
            .map_err(|_| OpenRouterHistoryError::Storage)?;
        let activity = self
            .storage
            .load_openrouter_activity()
            .map_err(|_| OpenRouterHistoryError::Storage)?;
        Ok(estimate_history_costs(
            model_ids,
            &models,
            &generations,
            &activity,
        ))
    }

    pub fn generation_content(
        &self,
        id: &str,
    ) -> Result<OpenRouterGenerationContent, OpenRouterHistoryError> {
        let credentials = self.credentials()?;
        let mut response = self
            .client
            .fetch_generation_content(credentials.primary.as_str(), id);
        if let Ok(primary) = &response {
            if matches!(
                primary.status,
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
            ) {
                if let Some(fallback) = credentials.fallback.as_ref() {
                    response = self.client.fetch_generation_content(fallback.as_str(), id);
                }
            }
        }
        let response = response.map_err(|_| OpenRouterHistoryError::ConnectionFailed)?;
        if response.status == StatusCode::NOT_FOUND {
            return Ok(content_unavailable(
                id,
                "Prompt content is not stored for this generation. Enable Input & Output Logging in OpenRouter before making requests.",
            ));
        }
        if matches!(
            response.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Ok(content_unavailable(
                id,
                "Prompt content requires a Management key with access to stored request content.",
            ));
        }
        ensure_public_success(&response)?;
        let mut content = map_generation_content(&response.body);
        content.id = id.to_owned();
        if !content.available {
            content.message = Some(
                "OpenRouter has no stored prompt or completion content for this generation. Enable Input & Output Logging before making requests."
                    .into(),
            );
        }
        Ok(content)
    }

    fn credentials(&self) -> Result<HistoryCredentials, OpenRouterHistoryError> {
        let management = self
            .management_auth
            .load()
            .map_err(|_| OpenRouterHistoryError::CredentialStorage)?;
        let regular = self
            .auth
            .load()
            .map_err(|_| OpenRouterHistoryError::CredentialStorage)?;
        if let Some(management) = management {
            return Ok(HistoryCredentials {
                primary: management,
                fallback: regular,
                management: true,
            });
        }
        let regular = regular.ok_or(OpenRouterHistoryError::MissingKey)?;
        Ok(HistoryCredentials {
            primary: regular,
            fallback: None,
            management: false,
        })
    }

    fn sync_generations(&self, credentials: &HistoryCredentials, warnings: &mut Vec<String>) {
        let meta = self
            .client
            .fetch_analytics_meta(credentials.primary.as_str());
        let meta = match meta {
            Ok(response) if response.status.is_success() => response,
            Ok(response)
                if matches!(
                    response.status,
                    StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
                ) =>
            {
                warnings.push(
                    "Generation-level history requires Analytics access on the Management key; showing Activity history only."
                        .into(),
                );
                return;
            }
            Ok(_) | Err(_) => {
                warnings.push(
                    "OpenRouter generation-level history is temporarily unavailable; showing Activity history only."
                        .into(),
                );
                return;
            }
        };
        let Some(schema) = meta.body.get("data") else {
            warnings.push(
                "OpenRouter Analytics schema was invalid; showing Activity history only.".into(),
            );
            return;
        };
        let names = |field: &str| -> HashSet<String> {
            schema
                .get(field)
                .and_then(Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(|entry| entry.get("name").and_then(Value::as_str))
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        };
        let dimensions = names("dimensions");
        let metrics = names("metrics");
        if !dimensions.contains("generation_id") {
            warnings.push(
                "Generation-level history is not available for this account; showing Activity history only."
                    .into(),
            );
            return;
        }
        let metric = ["total_usage", "credits_usage", "tokens_total"]
            .into_iter()
            .find(|metric| metrics.contains(*metric));
        let Some(metric) = metric else {
            warnings.push(
                "Generation-level history metrics are unavailable; showing Activity history only."
                    .into(),
            );
            return;
        };
        let now = (self.now)();
        let end = Utc.from_utc_datetime(
            &now.date_naive()
                .and_hms_opt(0, 0, 0)
                .expect("midnight is valid"),
        );
        let start = end - TimeDelta::days(30);
        let query = json!({
            "metrics": [metric],
            "dimensions": ["generation_id"],
            "time_range": {
                "start": start.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
                "end": end.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            },
            "limit": 1000,
        });
        let response = match self
            .client
            .query_analytics(credentials.primary.as_str(), &query)
        {
            Ok(response) if response.status.is_success() => response,
            Ok(response)
                if matches!(
                    response.status,
                    StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
                ) =>
            {
                warnings.push(
                    "Generation-level history requires Analytics access; showing Activity history only."
                        .into(),
                );
                return;
            }
            Ok(_) | Err(_) => {
                warnings.push(
                    "OpenRouter generation-level history query failed; showing Activity history only."
                        .into(),
                );
                return;
            }
        };
        if response
            .body
            .pointer("/data/metadata/truncated")
            .and_then(Value::as_bool)
            == Some(true)
        {
            warnings.push(
                "OpenRouter returned a truncated generation list; refresh again to load more history."
                    .into(),
            );
        }
        let Some(rows) = response
            .body
            .pointer("/data/data")
            .and_then(Value::as_array)
        else {
            warnings.push(
                "OpenRouter generation list was invalid; showing Activity history only.".into(),
            );
            return;
        };
        let existing = self.storage.openrouter_generation_ids().unwrap_or_default();
        let mut seen = HashSet::new();
        let new_ids = rows
            .iter()
            .filter_map(|row| row.get("generation_id").and_then(Value::as_str))
            .map(str::trim)
            .filter(|id| !id.is_empty() && !existing.contains(*id) && seen.insert((*id).to_owned()))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if new_ids.is_empty() {
            return;
        }
        let total_new = new_ids.len();
        let ids = new_ids
            .into_iter()
            .take(MAX_GENERATION_DETAIL_FETCHES)
            .collect::<Vec<_>>();
        let mut fetched = Vec::new();
        for id in &ids {
            match self.fetch_generation(credentials, id) {
                Ok(Some(generation)) => fetched.push(generation),
                Ok(None) => {}
                Err(_) => {
                    warnings.push(
                        "Some OpenRouter generation details could not be loaded; showing available history."
                            .into(),
                    );
                    break;
                }
            }
        }
        if !fetched.is_empty() {
            let fetched_count = fetched.len();
            if self
                .storage
                .upsert_openrouter_generations(&fetched)
                .is_err()
            {
                warnings.push("OpenRouter generation details could not be stored locally.".into());
            } else if fetched_count < total_new {
                warnings.push(format!(
                    "Loaded {fetched_count} of {total_new} new OpenRouter generations; refresh again to load more."
                ));
            }
        }
    }

    fn fetch_generation(
        &self,
        credentials: &HistoryCredentials,
        id: &str,
    ) -> Result<Option<OpenRouterGeneration>, OpenRouterHistoryError> {
        let mut response = self
            .client
            .fetch_generation(credentials.primary.as_str(), id)
            .map_err(|_| OpenRouterHistoryError::ConnectionFailed)?;
        if matches!(
            response.status,
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            if let Some(fallback) = credentials.fallback.as_ref() {
                response = self
                    .client
                    .fetch_generation(fallback.as_str(), id)
                    .map_err(|_| OpenRouterHistoryError::ConnectionFailed)?;
            }
        }
        if response.status == StatusCode::NOT_FOUND {
            return Ok(None);
        }
        ensure_success(&response, credentials.management)?;
        Ok(map_generation(&response.body))
    }
}

fn content_unavailable(id: &str, message: &str) -> OpenRouterGenerationContent {
    OpenRouterGenerationContent {
        id: id.to_owned(),
        available: false,
        message: Some(message.to_owned()),
        ..OpenRouterGenerationContent::default()
    }
}

fn ensure_success(
    response: &EndpointResponse,
    management: bool,
) -> Result<(), OpenRouterHistoryError> {
    if response.status.is_success() {
        return Ok(());
    }
    Err(match response.status {
        StatusCode::UNAUTHORIZED if management => OpenRouterHistoryError::ManagementKeyInvalid,
        StatusCode::UNAUTHORIZED => OpenRouterHistoryError::InvalidKey,
        StatusCode::FORBIDDEN if management => OpenRouterHistoryError::ManagementKeyInvalid,
        StatusCode::FORBIDDEN => OpenRouterHistoryError::ManagementKeyRequired,
        status => OpenRouterHistoryError::RequestFailed(status.as_u16()),
    })
}

fn ensure_public_success(response: &EndpointResponse) -> Result<(), OpenRouterHistoryError> {
    if response.status.is_success() {
        return Ok(());
    }
    Err(match response.status {
        StatusCode::UNAUTHORIZED => OpenRouterHistoryError::InvalidKey,
        StatusCode::FORBIDDEN => OpenRouterHistoryError::ManagementKeyRequired,
        status => OpenRouterHistoryError::RequestFailed(status.as_u16()),
    })
}

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        io::{Read, Write},
        net::TcpListener,
        sync::{Arc, Mutex},
        thread,
        time::Duration,
    };

    use chrono::{TimeZone, Utc};
    use serde_json::json;
    use tempfile::tempdir;

    use crate::{
        models::OpenRouterHistory,
        providers::{
            api_key::{ApiKeyStore, EnvironmentReader, SecretBackend, SecretBytes},
            test_http,
        },
        storage::Storage,
    };

    use super::super::client::Endpoints;
    use super::{OpenRouterHistoryError, OpenRouterHistoryService};

    #[derive(Default)]
    struct MemorySecrets(Mutex<HashMap<String, Vec<u8>>>);

    impl SecretBackend for MemorySecrets {
        fn read(&self, account: &str) -> Result<Option<SecretBytes>, String> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(account)
                .cloned()
                .map(SecretBytes::new))
        }
        fn write(&self, account: &str, value: &[u8]) -> Result<(), String> {
            self.0
                .lock()
                .unwrap()
                .insert(account.into(), value.to_vec());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }

    struct Environment(HashMap<String, String>);

    impl EnvironmentReader for Environment {
        fn value(&self, name: &str) -> Option<String> {
            self.0.get(name).cloned()
        }
    }

    fn auth(
        account: &str,
        env_names: &[&str],
        environment: HashMap<String, String>,
    ) -> ApiKeyStore {
        let primary = env_names.first().copied().unwrap_or("");
        ApiKeyStore::with_backends(
            account,
            primary,
            Arc::new(MemorySecrets::default()),
            Arc::new(Environment(environment)),
        )
    }

    fn management_auth(key: Option<&str>) -> ApiKeyStore {
        auth(
            "openrouter-management",
            &["OPENROUTER_MANAGEMENT_KEY"],
            key.map(|value| [("OPENROUTER_MANAGEMENT_KEY".to_owned(), value.to_owned())].into())
                .unwrap_or_default(),
        )
    }

    fn regular_auth(key: Option<&str>) -> ApiKeyStore {
        auth(
            "openrouter",
            &["OPENROUTER_API_KEY"],
            key.map(|value| [("OPENROUTER_API_KEY".to_owned(), value.to_owned())].into())
                .unwrap_or_default(),
        )
    }

    fn make_service(
        regular: Option<&str>,
        management: Option<&str>,
        endpoints: Endpoints,
    ) -> (OpenRouterHistoryService, tempfile::TempDir) {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let client = Arc::new(super::super::client::OpenRouterClient::for_test_endpoints(
            endpoints,
            Duration::from_secs(2),
        ));
        (
            OpenRouterHistoryService::with_dependencies(
                regular_auth(regular),
                management_auth(management),
                client,
                storage,
                Arc::new(|| Utc.with_ymd_and_hms(2026, 12, 29, 12, 0, 0).unwrap()),
            ),
            directory,
        )
    }

    struct MockServer {
        base: String,
        requests: Arc<Mutex<Vec<(String, String, String)>>>,
    }

    impl MockServer {
        fn start(
            handler: impl Fn(&str, &str, &str) -> (u16, String) + Send + Sync + 'static,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let requests = Arc::new(Mutex::new(Vec::new()));
            let thread_requests = requests.clone();
            thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(mut stream) = stream else { return };
                    let mut buffer = [0_u8; 8192];
                    let Ok(read) = stream.read(&mut buffer) else {
                        continue;
                    };
                    let text = String::from_utf8_lossy(&buffer[..read]).to_string();
                    let mut lines = text.lines();
                    let request_line = lines.next().unwrap_or_default();
                    let mut parts = request_line.split_whitespace();
                    let method = parts.next().unwrap_or_default().to_owned();
                    let target = parts.next().unwrap_or_default().to_owned();
                    let path = target.split('?').next().unwrap_or_default().to_owned();
                    let body = text.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned();
                    thread_requests
                        .lock()
                        .unwrap()
                        .push((method, path.clone(), body));
                    let (status, response_body) = handler(&path, target.as_str(), &text);
                    let reason = if status == 200 { "OK" } else { "Error" };
                    let response = format!(
                        "HTTP/1.1 {status} {reason}\r\nContent-Length: {}\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{response_body}",
                        response_body.len()
                    );
                    let _ = stream.write_all(response.as_bytes());
                }
            });
            Self { base, requests }
        }

        fn endpoints(&self) -> Endpoints {
            let base = format!("{}/api/v1", self.base);
            Endpoints {
                credits: format!("{base}/credits"),
                key: format!("{base}/key"),
                activity: format!("{base}/activity"),
                analytics_meta: format!("{base}/analytics/meta"),
                analytics_query: format!("{base}/analytics/query"),
                generation: format!("{base}/generation"),
                generation_content: format!("{base}/generation/content"),
                models: format!("{base}/models"),
            }
        }
    }

    #[test]
    fn refresh_loads_activity_and_generation_history_and_persists_prices() {
        let server = MockServer::start(|path, target, _| {
            if path.ends_with("/activity") {
                (
                    200,
                    json!({"data": [{
                        "date": "2026-12-28",
                        "model": "openai/gpt-4.1",
                        "model_permaslug": "openai/gpt-4.1-2025-04-14",
                        "endpoint_id": "ep-1",
                        "provider_name": "OpenAI",
                        "usage": 0.25,
                        "byok_usage_inference": 0.0,
                        "requests": 2,
                        "prompt_tokens": 1000,
                        "completion_tokens": 200,
                        "reasoning_tokens": 50,
                        "cached_tokens": 400
                    }]})
                    .to_string(),
                )
            } else if path.ends_with("/analytics/meta") {
                (
                    200,
                    json!({"data": {
                        "dimensions": [{"name": "generation_id", "display_label": "Generation ID"}],
                        "metrics": [{"name": "total_usage", "display_label": "Total Usage"}],
                        "operators": [],
                        "granularities": []
                    }})
                    .to_string(),
                )
            } else if path.ends_with("/analytics/query") {
                (
                    200,
                    json!({"data": {"data": [{"generation_id": "gen-1", "total_usage": 0.25}], "metadata": {"truncated": false}}})
                        .to_string(),
                )
            } else if path.ends_with("/generation") && target.contains("gen-1") {
                (
                    200,
                    json!({"data": {
                        "id": "gen-1",
                        "created_at": "2026-12-28T23:30:00+00:00",
                        "model": "openai/gpt-4.1",
                        "provider_name": "OpenAI",
                        "native_tokens_prompt": 1000,
                        "native_tokens_completion": 200,
                        "native_tokens_reasoning": 50,
                        "native_tokens_cached": 400,
                        "total_cost": 0.25,
                        "is_byok": false
                    }})
                    .to_string(),
                )
            } else if path.ends_with("/models") {
                (
                    200,
                    json!({"data": [{
                        "id": "anthropic/claude-sonnet-4.5",
                        "name": "Anthropic: Claude Sonnet 4.5",
                        "context_length": 200000,
                        "pricing": {
                            "prompt": "0.000003",
                            "completion": "0.000015",
                            "input_cache_read": "0.0000003",
                            "overrides": [{
                                "min_prompt_tokens": 200000,
                                "prompt": "0.000006",
                                "completion": "0.0000225"
                            }]
                        }
                    }]})
                    .to_string(),
                )
            } else {
                (404, "{}".into())
            }
        });
        let (service, _dir) = make_service(
            Some("regular-key"),
            Some("management-key"),
            server.endpoints(),
        );
        let history = service.refresh_history().unwrap();
        assert_eq!(history.activity.len(), 1);
        assert_eq!(history.generations.len(), 1);
        assert_eq!(history.generations[0].prompt_tokens, 1000);
        assert_eq!(history.generations[0].cached_tokens, 400);
        assert_eq!(history.generations[0].reasoning_tokens, 50);
        assert_eq!(
            history.last_synced_at,
            Some(Utc.with_ymd_and_hms(2026, 12, 29, 12, 0, 0).unwrap())
        );
        assert!(history.warnings.is_empty());

        let loaded = service.load_history().unwrap();
        assert_eq!(loaded.activity.len(), 1);
        assert_eq!(loaded.generations.len(), 1);

        let models = service.load_or_refresh_models().unwrap();
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].pricing.prompt_per_million, 3.0);
        assert_eq!(models[0].pricing.overrides.len(), 1);

        let estimates = service
            .estimate_costs(&["anthropic/claude-sonnet-4.5".into()])
            .unwrap();
        assert_eq!(estimates.len(), 1);
        assert_eq!(estimates[0].generation_costs.len(), 1);
        // 600k uncached? 1000 prompt: 600 uncached @ $3/M + 400 cached @ $.3/M + completion 200 @ $15/M
        let expected = (600.0 * 3.0 + 400.0 * 0.3 + 200.0 * 15.0) / 1_000_000.0;
        assert!((estimates[0].generations_total_usd - expected).abs() < 1e-9);
        // The mock server serves activity, analytics meta/query, generation, and models.
        let requests = server.requests.lock().unwrap();
        for suffix in [
            "/activity",
            "/analytics/meta",
            "/analytics/query",
            "/generation",
            "/models",
        ] {
            assert!(
                requests.iter().any(|(_, path, _)| path.ends_with(suffix)),
                "missing request to {suffix}: {requests:?}"
            );
        }

        // Prompt content is fetched on demand and not persisted.
        let handler_server = MockServer::start(|path, _, _| {
            if path.ends_with("/generation/content") {
                (
                    200,
                    json!({"data": {
                        "input": {"messages": [{"role": "user", "content": "Hello"}]},
                        "output": {"completion": "Hi", "reasoning": null},
                        "error": null
                    }})
                    .to_string(),
                )
            } else {
                (404, "{}".into())
            }
        });
        let (content_service, _content_dir) = make_service(
            Some("regular-key"),
            Some("management-key"),
            handler_server.endpoints(),
        );
        let content = content_service.generation_content("gen-1").unwrap();
        assert!(content.available);
        assert_eq!(content.prompt.as_deref(), Some("user: Hello"));
        assert_eq!(content.completion.as_deref(), Some("Hi"));
    }

    #[test]
    fn regular_key_gets_management_key_guidance() {
        let server = MockServer::start(|path, _, _| {
            if path.ends_with("/activity") {
                (403, "{}".into())
            } else {
                (404, "{}".into())
            }
        });
        let (service, _dir) = make_service(Some("regular-key"), None, server.endpoints());
        let error = service.refresh_history().unwrap_err();
        assert!(matches!(
            error,
            OpenRouterHistoryError::ManagementKeyRequired
        ));
        assert!(error.to_string().contains("Management key"));
    }

    #[test]
    fn missing_keys_are_typed_and_cache_survives_errors() {
        let directory = tempdir().unwrap();
        let storage = Arc::new(Storage::open(&directory.path().join("openquota.db")).unwrap());
        let server = MockServer::start(|_, _, _| (500, "{}".into()));
        let service = OpenRouterHistoryService::with_dependencies(
            regular_auth(None),
            management_auth(None),
            Arc::new(super::super::client::OpenRouterClient::for_test_endpoints(
                server.endpoints(),
                Duration::from_secs(1),
            )),
            storage,
            Arc::new(|| Utc.with_ymd_and_hms(2026, 12, 29, 12, 0, 0).unwrap()),
        );
        assert!(matches!(
            service.refresh_history().unwrap_err(),
            OpenRouterHistoryError::MissingKey
        ));
        let empty = service.load_history().unwrap();
        assert_eq!(empty, OpenRouterHistory::default());
    }

    #[test]
    fn content_endpoint_maps_unavailable_and_reasoning_output() {
        let server = MockServer::start(|path, target, _| {
            if path.ends_with("/generation/content") && target.contains("missing") {
                (404, "{}".into())
            } else if path.ends_with("/generation/content") {
                (
                    200,
                    json!({"data": {
                        "input": {"prompt": "Complete this"},
                        "output": {"completion": null, "reasoning": "Thinking"},
                        "error": null
                    }})
                    .to_string(),
                )
            } else {
                (404, "{}".into())
            }
        });
        let (service, _dir) = make_service(None, Some("management-key"), server.endpoints());
        let unavailable = service.generation_content("missing").unwrap();
        assert!(!unavailable.available);
        assert!(unavailable
            .message
            .unwrap()
            .contains("Input & Output Logging"));
        let content = service.generation_content("gen-2").unwrap();
        assert!(content.available);
        assert_eq!(content.prompt.as_deref(), Some("Complete this"));
        assert_eq!(content.reasoning.as_deref(), Some("Thinking"));
        assert!(content.completion.is_none());
    }

    #[test]
    fn test_http_errors_map_to_connection_failed() {
        let url = test_http::serve_once(500, &[], "{}");
        let endpoints = Endpoints {
            activity: url,
            ..Endpoints::default()
        };
        let (service, _dir) = make_service(None, Some("management-key"), endpoints);
        assert!(matches!(
            service.refresh_history().unwrap_err(),
            OpenRouterHistoryError::RequestFailed(500)
        ));
    }
}
