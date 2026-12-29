use std::collections::HashSet;

use chrono::{DateTime, NaiveDate, Utc};
use serde_json::Value;

use crate::{
    models::{
        MetricValue, MetricValueKind, OpenRouterActivityRow, OpenRouterGeneration,
        OpenRouterGenerationContent, OpenRouterModelOption, OpenRouterModelPricing,
        OpenRouterPricingOverride, QuotaFormat, QuotaWindow, UsageHistory, UsagePeriod,
        ValueMetric,
    },
    providers::daily_usage::DailyUsageAccumulator,
};

pub const ACTIVITY_SOURCE_NOTE: &str =
    "From OpenRouter Activity API (UTC, last 30 completed days; excludes BYOK)";

#[derive(Debug, Default, PartialEq)]
pub struct CreditsMetrics {
    pub quota: Option<QuotaWindow>,
    pub balance: Option<ValueMetric>,
}

#[derive(Debug, Default, PartialEq)]
pub struct KeyMetrics {
    pub plan: Option<String>,
    pub quota: Option<QuotaWindow>,
    pub values: Vec<ValueMetric>,
}

pub fn data_object(body: &Value) -> Option<&serde_json::Map<String, Value>> {
    body.get("data")?.as_object()
}

pub fn map_credits(data: &serde_json::Map<String, Value>) -> CreditsMetrics {
    let Some(total_usage) = number(data.get("total_usage")) else {
        return CreditsMetrics::default();
    };
    let used = total_usage.max(0.0);
    let total = number(data.get("total_credits")).unwrap_or(0.0).max(0.0);
    CreditsMetrics {
        quota: (total > 0.0).then(|| dollars_quota("credits", "Credits", used, total)),
        balance: Some(dollars_value("balance", "Balance", (total - used).max(0.0))),
    }
}

pub fn map_key(data: &serde_json::Map<String, Value>) -> KeyMetrics {
    let values = [
        ("today", "Today", "usage_daily"),
        ("week", "This Week", "usage_weekly"),
        ("month", "This Month", "usage_monthly"),
    ]
    .into_iter()
    .filter_map(|(id, label, field)| {
        number(data.get(field)).map(|value| dollars_value(id, label, value.max(0.0)))
    })
    .collect();
    let quota = number(data.get("limit"))
        .filter(|limit| *limit > 0.0)
        .map(|limit| {
            dollars_quota(
                "keyLimit",
                "Key Limit",
                number(data.get("usage")).unwrap_or(0.0).max(0.0),
                limit,
            )
        });
    let plan = data
        .get("is_free_tier")
        .and_then(Value::as_bool)
        .map(|free| {
            if free {
                "Free tier".to_owned()
            } else {
                "Pay as you go".to_owned()
            }
        });
    KeyMetrics {
        plan,
        quota,
        values,
    }
}

fn dollars_quota(id: &str, label: &str, used: f64, limit: f64) -> QuotaWindow {
    QuotaWindow {
        id: id.into(),
        label: label.into(),
        used_percent: if limit > 0.0 {
            (used / limit * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        },
        resets_at: None,
        period_seconds: 0,
        format: QuotaFormat::Dollars,
        used_value: Some(used),
        limit_value: Some(limit),
        unit: None,
        estimated: false,
        source_note: None,
    }
}

fn dollars_value(id: &str, label: &str, number: f64) -> ValueMetric {
    ValueMetric {
        id: id.into(),
        label: label.into(),
        values: vec![MetricValue {
            number,
            kind: MetricValueKind::Dollars,
            label: None,
            estimated: false,
        }],
        expiries_at: Vec::new(),
    }
}

fn number(value: Option<&Value>) -> Option<f64> {
    value
        .and_then(|value| {
            value
                .as_f64()
                .or_else(|| value.as_str().and_then(|text| text.parse().ok()))
        })
        .filter(|value| value.is_finite())
}

fn count(value: Option<&Value>) -> u64 {
    number(value)
        .filter(|value| *value >= 0.0)
        .map(|value| value.trunc() as u64)
        .unwrap_or_default()
}

pub(super) fn map_activity(body: &Value) -> Option<Vec<OpenRouterActivityRow>> {
    let rows = body.get("data")?.as_array()?;
    Some(
        rows.iter()
            .filter_map(|row| {
                let row = row.as_object()?;
                let date = row.get("date")?.as_str()?.trim();
                let model = row.get("model")?.as_str()?.trim();
                if date.is_empty() || model.is_empty() {
                    return None;
                }
                Some(OpenRouterActivityRow {
                    date: date.to_owned(),
                    model: model.to_owned(),
                    model_permaslug: row
                        .get("model_permaslug")
                        .and_then(Value::as_str)
                        .unwrap_or(model)
                        .to_owned(),
                    endpoint_id: row
                        .get("endpoint_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    provider_name: row
                        .get("provider_name")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    requests: count(row.get("requests")),
                    prompt_tokens: count(row.get("prompt_tokens")),
                    completion_tokens: count(row.get("completion_tokens")),
                    reasoning_tokens: count(row.get("reasoning_tokens")),
                    cached_tokens: count(row.get("cached_tokens")),
                    cost_usd: number(row.get("usage")).unwrap_or_default().max(0.0),
                    byok_cost_usd: number(row.get("byok_usage_inference"))
                        .unwrap_or_default()
                        .max(0.0),
                })
            })
            .collect(),
    )
}

pub(super) fn map_generation(body: &Value) -> Option<OpenRouterGeneration> {
    let data = body.get("data")?.as_object()?;
    let id = data.get("id")?.as_str()?.trim();
    if id.is_empty() {
        return None;
    }
    let created_at = data
        .get("created_at")
        .and_then(Value::as_str)
        .and_then(|value| DateTime::parse_from_rfc3339(value).ok())
        .map(|value| value.with_timezone(&Utc))?;
    let model = data.get("model")?.as_str()?.trim().to_owned();
    if model.is_empty() {
        return None;
    }
    let provider_name = data
        .get("provider_name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    Some(OpenRouterGeneration {
        id: id.to_owned(),
        created_at,
        model,
        provider_name,
        prompt_tokens: count(
            data.get("native_tokens_prompt")
                .or_else(|| data.get("tokens_prompt"))
                .or_else(|| data.get("prompt_tokens")),
        ),
        completion_tokens: count(
            data.get("native_tokens_completion")
                .or_else(|| data.get("tokens_completion"))
                .or_else(|| data.get("completion_tokens")),
        ),
        reasoning_tokens: count(
            data.get("native_tokens_reasoning")
                .or_else(|| data.get("reasoning_tokens")),
        ),
        cached_tokens: count(
            data.get("native_tokens_cached")
                .or_else(|| data.get("cached_tokens")),
        ),
        cost_usd: number(data.get("total_cost"))
            .or_else(|| number(data.get("usage")))
            .unwrap_or_default()
            .max(0.0),
        byok: data
            .get("is_byok")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        upstream_inference_cost_usd: number(data.get("upstream_inference_cost"))
            .filter(|value| *value >= 0.0),
        web_search_count: count(data.get("num_search_results")),
    })
}

pub(super) fn map_generation_content(body: &Value) -> OpenRouterGenerationContent {
    let data = body.get("data").and_then(Value::as_object);
    let mut content = OpenRouterGenerationContent::default();
    let Some(data) = data else {
        return content;
    };
    content.prompt = data.get("input").and_then(prompt_text);
    content.completion = data
        .get("output")
        .and_then(|output| output.get("completion"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    content.reasoning = data
        .get("output")
        .and_then(|output| output.get("reasoning"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    content.error = data
        .get("error")
        .filter(|error| !error.is_null())
        .map(|error| {
            error
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| error.to_string())
        });
    content.available = content.prompt.is_some()
        || content.completion.is_some()
        || content.reasoning.is_some()
        || content.error.is_some();
    content
}

fn prompt_text(input: &Value) -> Option<String> {
    if let Some(prompt) = input.get("prompt").and_then(Value::as_str) {
        let prompt = prompt.trim();
        return (!prompt.is_empty()).then(|| prompt.to_owned());
    }
    let messages = input.get("messages")?.as_array()?;
    let mut lines = Vec::new();
    for message in messages {
        let Some(message) = message.as_object() else {
            continue;
        };
        let role = message
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or("message");
        let content = message.get("content").map(content_text).unwrap_or_default();
        if content.is_empty() {
            continue;
        }
        lines.push(format!("{role}: {content}"));
    }
    let text = lines.join("\n\n");
    (!text.trim().is_empty()).then_some(text)
}

fn content_text(content: &Value) -> String {
    match content {
        Value::String(value) => value.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| match part {
                Value::String(value) => Some(value.clone()),
                Value::Object(object) => {
                    if let Some(text) = object.get("text").and_then(Value::as_str) {
                        return Some(text.to_owned());
                    }
                    if object
                        .get("type")
                        .and_then(Value::as_str)
                        .is_some_and(|kind| kind.contains("image"))
                    {
                        return Some("[image]".to_owned());
                    }
                    Some(part.to_string())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(" "),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

pub(super) fn map_models(body: &Value) -> Option<Vec<OpenRouterModelOption>> {
    let rows = body.get("data")?.as_array()?;
    let mut models = rows
        .iter()
        .filter_map(|row| {
            let row = row.as_object()?;
            let id = row.get("id")?.as_str()?.trim();
            if id.is_empty() {
                return None;
            }
            let pricing = row.get("pricing")?.as_object()?;
            let prompt = number(pricing.get("prompt"))?;
            let completion = number(pricing.get("completion"))?;
            if prompt < 0.0 || completion < 0.0 {
                return None;
            }
            let per_million = |field: &str| {
                number(pricing.get(field))
                    .filter(|value| *value >= 0.0)
                    .map(|value| value * 1_000_000.0)
            };
            let overrides = pricing
                .get("overrides")
                .and_then(Value::as_array)
                .map(|entries| {
                    entries
                        .iter()
                        .filter_map(map_pricing_override)
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            Some(OpenRouterModelOption {
                id: id.to_owned(),
                name: row
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or(id)
                    .to_owned(),
                context_length: row.get("context_length").and_then(|value| {
                    number(Some(value))
                        .filter(|value| *value >= 0.0)
                        .map(|value| value as u64)
                }),
                pricing: OpenRouterModelPricing {
                    prompt_per_million: prompt * 1_000_000.0,
                    completion_per_million: completion * 1_000_000.0,
                    input_cache_read_per_million: per_million("input_cache_read"),
                    input_cache_write_per_million: per_million("input_cache_write"),
                    internal_reasoning_per_million: per_million("internal_reasoning"),
                    request_usd: number(pricing.get("request")).unwrap_or_default().max(0.0),
                    web_search_usd: number(pricing.get("web_search")).filter(|value| *value >= 0.0),
                    overrides,
                },
            })
        })
        .collect::<Vec<_>>();
    models.sort_by(|left, right| {
        right
            .context_length
            .cmp(&left.context_length)
            .then_with(|| left.name.to_lowercase().cmp(&right.name.to_lowercase()))
            .then_with(|| left.id.cmp(&right.id))
    });
    Some(models)
}

const PRICE_KEYS: &[&str] = &[
    "prompt",
    "completion",
    "request",
    "image",
    "image_token",
    "image_output",
    "audio",
    "audio_output",
    "input_audio_cache",
    "input_cache_read",
    "input_cache_write",
    "input_cache_write_1h",
    "web_search",
    "internal_reasoning",
];

const CONDITION_KEYS: &[&str] = &[
    "min_prompt_tokens",
    "min_unit_index",
    "utc_start",
    "utc_end",
    "utc_days",
];

const WEEKDAYS: &[&str] = &[
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

fn map_pricing_override(entry: &Value) -> Option<OpenRouterPricingOverride> {
    let entry = entry.as_object()?;
    let known =
        |key: &String| PRICE_KEYS.contains(&key.as_str()) || CONDITION_KEYS.contains(&key.as_str());
    if entry.keys().any(|key| !known(key)) {
        return None;
    }
    // A partial-unit override reprices only a suffix of a prompt. The current model catalog does
    // not use it; skip instead of silently applying it to every unit.
    if entry.contains_key("min_unit_index") {
        return None;
    }
    if let Some(days) = entry.get("utc_days") {
        let days = days.as_array()?;
        if days.is_empty()
            || days.iter().any(|day| {
                !day.as_str()
                    .is_some_and(|day| WEEKDAYS.contains(&day.to_ascii_lowercase().as_str()))
            })
        {
            return None;
        }
    }
    let parse_clock = |value: Option<&Value>| -> Option<Option<u32>> {
        match value {
            None => Some(None),
            Some(value) => number(Some(value))
                .filter(|value| (0.0..=2400.0).contains(value))
                .map(|value| Some(value as u32)),
        }
    };
    let utc_start = parse_clock(entry.get("utc_start"))?;
    let utc_end = parse_clock(entry.get("utc_end"))?;
    if utc_start.is_some() != utc_end.is_some() {
        return None;
    }
    let per_million = |field: &str| {
        number(entry.get(field))
            .filter(|value| *value >= 0.0)
            .map(|value| value * 1_000_000.0)
    };
    let min_prompt_tokens = entry
        .get("min_prompt_tokens")
        .and_then(|value| number(Some(value)))
        .filter(|value| *value >= 0.0)
        .map(|value| value as u64);
    if entry.contains_key("min_prompt_tokens") && min_prompt_tokens.is_none() {
        return None;
    }
    Some(OpenRouterPricingOverride {
        min_prompt_tokens,
        utc_start,
        utc_end,
        utc_days: entry
            .get("utc_days")
            .and_then(Value::as_array)
            .map(|days| {
                days.iter()
                    .filter_map(Value::as_str)
                    .map(|day| day.to_ascii_lowercase())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default(),
        prompt_per_million: per_million("prompt"),
        completion_per_million: per_million("completion"),
        input_cache_read_per_million: per_million("input_cache_read"),
        input_cache_write_per_million: per_million("input_cache_write"),
        internal_reasoning_per_million: per_million("internal_reasoning"),
    })
}

pub(super) fn with_today_cost(mut usage: UsageHistory, cost: Option<f64>) -> UsageHistory {
    if usage.today.is_none() {
        if let Some(cost) = cost.filter(|value| value.is_finite() && *value >= 0.0) {
            usage.today = Some(UsagePeriod {
                tokens: 0,
                estimated_cost_usd: Some(cost),
                cost_estimated: false,
                estimate_complete: true,
                model_breakdown: None,
                unknown_models: Vec::new(),
            });
        }
    }
    usage
}

pub(super) fn activity_usage_history(
    rows: &[OpenRouterActivityRow],
    now: DateTime<Utc>,
) -> UsageHistory {
    let mut accumulator = DailyUsageAccumulator::default();
    let mut seen = HashSet::new();
    for row in rows {
        let Ok(date) = NaiveDate::parse_from_str(&row.date, "%Y-%m-%d") else {
            continue;
        };
        if !seen.insert((
            row.date.clone(),
            row.model.clone(),
            row.endpoint_id.clone(),
            row.provider_name.clone(),
        )) {
            continue;
        }
        let tokens = row.prompt_tokens.saturating_add(row.completion_tokens);
        accumulator.add_exact(date, tokens, row.cost_usd, &row.model);
    }
    accumulator.build(now, ACTIVITY_SOURCE_NOTE)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{data_object, map_credits, map_key};

    #[test]
    fn credits_map_to_a_dollar_meter_and_measured_balance() {
        let body = json!({"data":{"total_credits":277.47,"total_usage":178.20}});
        let mapped = map_credits(data_object(&body).unwrap());
        let quota = mapped.quota.unwrap();
        assert_eq!(quota.id, "credits");
        assert_eq!(quota.used_value, Some(178.20));
        assert_eq!(quota.limit_value, Some(277.47));
        assert!((mapped.balance.unwrap().values[0].number - 99.27).abs() < 0.001);
    }

    #[test]
    fn zero_purchased_credits_keep_balance_without_a_fake_meter() {
        let body = json!({"data":{"total_credits":0,"total_usage":0}});
        let mapped = map_credits(data_object(&body).unwrap());
        assert!(mapped.quota.is_none());
        assert_eq!(mapped.balance.unwrap().values[0].number, 0.0);
    }

    #[test]
    fn key_metadata_maps_period_spend_plan_and_optional_cap() {
        let body = json!({"data":{
            "is_free_tier":false,
            "usage_daily":0,
            "usage_weekly":1.25,
            "usage_monthly":"4.5",
            "usage":2,
            "limit":5
        }});
        let mapped = map_key(data_object(&body).unwrap());
        assert_eq!(mapped.plan.as_deref(), Some("Pay as you go"));
        assert_eq!(
            mapped
                .values
                .iter()
                .map(|metric| (metric.id.as_str(), metric.values[0].number))
                .collect::<Vec<_>>(),
            [("today", 0.0), ("week", 1.25), ("month", 4.5)]
        );
        assert_eq!(mapped.quota.unwrap().used_value, Some(2.0));
    }
}
