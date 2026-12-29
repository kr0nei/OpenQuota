use chrono::{DateTime, Datelike, Timelike, Utc};

use crate::models::{
    OpenRouterActivityCost, OpenRouterActivityRow, OpenRouterGeneration, OpenRouterGenerationCost,
    OpenRouterModelEstimate, OpenRouterModelOption, OpenRouterModelPricing,
    OpenRouterPricingOverride,
};

#[derive(Debug, Clone, Copy)]
struct Rates {
    prompt: f64,
    completion: f64,
    cache_read: f64,
    internal_reasoning: Option<f64>,
}

impl Rates {
    fn base(pricing: &OpenRouterModelPricing) -> Self {
        Self {
            prompt: pricing.prompt_per_million,
            completion: pricing.completion_per_million,
            cache_read: pricing
                .input_cache_read_per_million
                .unwrap_or(pricing.prompt_per_million),
            internal_reasoning: pricing.internal_reasoning_per_million,
        }
    }

    fn apply(&mut self, pricing: &OpenRouterModelPricing, entry: &OpenRouterPricingOverride) {
        if let Some(value) = entry.prompt_per_million {
            self.prompt = value;
        }
        if let Some(value) = entry.completion_per_million {
            self.completion = value;
        }
        if let Some(value) = entry.input_cache_read_per_million {
            self.cache_read = value;
        }
        if let Some(value) = entry.internal_reasoning_per_million {
            self.internal_reasoning = Some(value);
        } else if entry.completion_per_million.is_some() {
            // A completion override without a reasoning override leaves the base reasoning rate.
            self.internal_reasoning = pricing.internal_reasoning_per_million;
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct TokenUsage {
    prompt: u64,
    completion: u64,
    cached: u64,
    reasoning: u64,
}

pub(super) fn estimate_generation_cost(
    pricing: &OpenRouterModelPricing,
    generation: &OpenRouterGeneration,
) -> f64 {
    let tokens = TokenUsage {
        prompt: generation.prompt_tokens,
        completion: generation.completion_tokens,
        cached: generation.cached_tokens,
        reasoning: generation.reasoning_tokens,
    };
    let rates = effective_rates(pricing, tokens.prompt, Some(generation.created_at));
    let mut cost = token_cost(&rates, tokens);
    cost += pricing.request_usd;
    if let Some(web_search) = pricing.web_search_usd {
        cost += web_search * generation.web_search_count as f64;
    }
    cost.max(0.0)
}

pub(super) fn estimate_activity_cost(
    pricing: &OpenRouterModelPricing,
    row: &OpenRouterActivityRow,
) -> f64 {
    let tokens = TokenUsage {
        prompt: row.prompt_tokens,
        completion: row.completion_tokens,
        cached: row.cached_tokens,
        reasoning: row.reasoning_tokens,
    };
    let rates = effective_rates(pricing, tokens.prompt, None);
    let mut cost = token_cost(&rates, tokens);
    cost += pricing.request_usd * row.requests as f64;
    cost.max(0.0)
}

fn token_cost(rates: &Rates, tokens: TokenUsage) -> f64 {
    let (uncached_prompt, cached_prompt) = if tokens.cached > tokens.prompt {
        // Replayed response-cache hits can report prompt and cached counters over disjoint sets.
        (tokens.prompt, tokens.cached)
    } else {
        (tokens.prompt.saturating_sub(tokens.cached), tokens.cached)
    };
    let reasoning = tokens.reasoning.min(tokens.completion);
    let visible_completion = tokens.completion.saturating_sub(reasoning);
    let prompt_cost =
        uncached_prompt as f64 * rates.prompt + cached_prompt as f64 * rates.cache_read;
    let completion_cost = match rates.internal_reasoning {
        Some(reasoning_rate) => {
            visible_completion as f64 * rates.completion + reasoning as f64 * reasoning_rate
        }
        None => tokens.completion as f64 * rates.completion,
    };
    (prompt_cost + completion_cost) / 1_000_000.0
}

fn effective_rates(
    pricing: &OpenRouterModelPricing,
    prompt_tokens: u64,
    created_at: Option<DateTime<Utc>>,
) -> Rates {
    let mut rates = Rates::base(pricing);
    let mut threshold: Option<&OpenRouterPricingOverride> = None;
    for entry in &pricing.overrides {
        if !conditions_match(entry, prompt_tokens, created_at) {
            continue;
        }
        if let Some(limit) = entry.min_prompt_tokens {
            if threshold
                .is_none_or(|current| current.min_prompt_tokens.unwrap_or_default() <= limit)
            {
                threshold = Some(entry);
            }
        } else {
            rates.apply(pricing, entry);
        }
    }
    if let Some(entry) = threshold {
        rates.apply(pricing, entry);
    }
    rates
}

fn conditions_match(
    entry: &OpenRouterPricingOverride,
    prompt_tokens: u64,
    created_at: Option<DateTime<Utc>>,
) -> bool {
    if entry
        .min_prompt_tokens
        .is_some_and(|limit| prompt_tokens <= limit)
    {
        return false;
    }
    let has_time_conditions =
        entry.utc_start.is_some() || entry.utc_end.is_some() || !entry.utc_days.is_empty();
    if !has_time_conditions {
        return true;
    }
    let Some(created_at) = created_at else {
        return false;
    };
    if !entry.utc_days.is_empty() {
        let weekday = weekday_name(created_at.weekday());
        if !entry
            .utc_days
            .iter()
            .any(|day| day.eq_ignore_ascii_case(weekday))
        {
            return false;
        }
    }
    let (Some(start), Some(end)) = (entry.utc_start, entry.utc_end) else {
        return true;
    };
    let minutes = created_at.hour() * 60 + created_at.minute();
    let start = clock_minutes(start);
    let end = clock_minutes(end);
    if start <= end {
        minutes >= start && minutes < end
    } else {
        minutes >= start || minutes < end
    }
}

fn clock_minutes(value: u32) -> u32 {
    (value / 100) * 60 + (value % 100)
}

fn weekday_name(weekday: chrono::Weekday) -> &'static str {
    match weekday {
        chrono::Weekday::Mon => "monday",
        chrono::Weekday::Tue => "tuesday",
        chrono::Weekday::Wed => "wednesday",
        chrono::Weekday::Thu => "thursday",
        chrono::Weekday::Fri => "friday",
        chrono::Weekday::Sat => "saturday",
        chrono::Weekday::Sun => "sunday",
    }
}

pub(super) fn estimate_history_costs(
    selected_model_ids: &[String],
    models: &[OpenRouterModelOption],
    generations: &[OpenRouterGeneration],
    activity: &[OpenRouterActivityRow],
) -> Vec<OpenRouterModelEstimate> {
    selected_model_ids
        .iter()
        .map(|model_id| {
            let Some(model) = models.iter().find(|model| &model.id == model_id) else {
                return OpenRouterModelEstimate {
                    model_id: model_id.clone(),
                    model_name: model_id.clone(),
                    generations_total_usd: 0.0,
                    activity_total_usd: 0.0,
                    generation_costs: Vec::new(),
                    activity_costs: Vec::new(),
                    unpriced_generations: generations.len() as u64,
                    unpriced_activity_rows: activity.len() as u64,
                };
            };
            let mut generations_total_usd = 0.0;
            let generation_costs = generations
                .iter()
                .map(|generation| {
                    let cost = estimate_generation_cost(&model.pricing, generation);
                    generations_total_usd += cost;
                    OpenRouterGenerationCost {
                        generation_id: generation.id.clone(),
                        cost_usd: cost,
                    }
                })
                .collect();
            let mut activity_total_usd = 0.0;
            let activity_costs = activity
                .iter()
                .map(|row| {
                    let cost = estimate_activity_cost(&model.pricing, row);
                    activity_total_usd += cost;
                    OpenRouterActivityCost {
                        date: row.date.clone(),
                        model: row.model.clone(),
                        endpoint_id: row.endpoint_id.clone(),
                        provider_name: row.provider_name.clone(),
                        cost_usd: cost,
                    }
                })
                .collect();
            OpenRouterModelEstimate {
                model_id: model.id.clone(),
                model_name: model.name.clone(),
                generations_total_usd,
                activity_total_usd,
                generation_costs,
                activity_costs,
                unpriced_generations: 0,
                unpriced_activity_rows: 0,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;

    fn model(pricing: OpenRouterModelPricing) -> OpenRouterModelOption {
        OpenRouterModelOption {
            id: "test/model".into(),
            name: "Test Model".into(),
            context_length: Some(128_000),
            pricing,
        }
    }

    fn generation(
        prompt: u64,
        completion: u64,
        cached: u64,
        reasoning: u64,
    ) -> OpenRouterGeneration {
        OpenRouterGeneration {
            id: "gen-1".into(),
            created_at: Utc.with_ymd_and_hms(2026, 12, 29, 12, 0, 0).unwrap(),
            model: "source/model".into(),
            provider_name: Some("Provider".into()),
            prompt_tokens: prompt,
            completion_tokens: completion,
            reasoning_tokens: reasoning,
            cached_tokens: cached,
            cost_usd: 0.1,
            byok: false,
            upstream_inference_cost_usd: None,
            web_search_count: 0,
        }
    }

    #[test]
    fn prices_uncached_cached_output_and_reasoning_tokens() {
        let pricing = OpenRouterModelPricing {
            prompt_per_million: 2.0,
            completion_per_million: 10.0,
            input_cache_read_per_million: Some(0.5),
            input_cache_write_per_million: None,
            internal_reasoning_per_million: None,
            request_usd: 0.0,
            web_search_usd: None,
            overrides: Vec::new(),
        };
        let cost =
            estimate_generation_cost(&pricing, &generation(1_000_000, 500_000, 400_000, 100_000));
        // 600k uncached input @ $2 + 400k cached @ $0.5 + 500k output @ $10
        assert!((cost - (1.2 + 0.2 + 5.0)).abs() < 1e-9);
    }

    #[test]
    fn missing_cache_rate_defaults_to_prompt_rate() {
        let pricing = OpenRouterModelPricing {
            prompt_per_million: 3.0,
            completion_per_million: 15.0,
            input_cache_read_per_million: None,
            input_cache_write_per_million: None,
            internal_reasoning_per_million: None,
            request_usd: 0.0,
            web_search_usd: None,
            overrides: Vec::new(),
        };
        let cost = estimate_generation_cost(&pricing, &generation(1_000_000, 0, 500_000, 0));
        assert!((cost - 3.0).abs() < 1e-9);
    }

    #[test]
    fn handles_disjoint_cached_counts_and_separate_reasoning_rate() {
        let pricing = OpenRouterModelPricing {
            prompt_per_million: 1.0,
            completion_per_million: 8.0,
            input_cache_read_per_million: Some(0.25),
            input_cache_write_per_million: None,
            internal_reasoning_per_million: Some(3.0),
            request_usd: 0.01,
            web_search_usd: Some(0.02),
            overrides: Vec::new(),
        };
        let mut gen = generation(100, 100, 200, 40);
        gen.web_search_count = 2;
        let cost = estimate_generation_cost(&pricing, &gen);
        // prompt 100 @ $1 + cached 200 @ $0.25 + visible output 60 @ $8 + reasoning 40 @ $3
        // plus $0.01 request and 2 * $0.02 web search, all per million for tokens
        let expected =
            (100.0 * 1.0 + 200.0 * 0.25 + 60.0 * 8.0 + 40.0 * 3.0) / 1_000_000.0 + 0.01 + 0.04;
        assert!((cost - expected).abs() < 1e-9);
    }

    #[test]
    fn applies_long_context_override_only_above_threshold() {
        let pricing = OpenRouterModelPricing {
            prompt_per_million: 2.0,
            completion_per_million: 10.0,
            input_cache_read_per_million: Some(0.5),
            input_cache_write_per_million: None,
            internal_reasoning_per_million: None,
            request_usd: 0.0,
            web_search_usd: None,
            overrides: vec![OpenRouterPricingOverride {
                min_prompt_tokens: Some(200_000),
                prompt_per_million: Some(4.0),
                completion_per_million: Some(20.0),
                ..OpenRouterPricingOverride::default()
            }],
        };
        let below = estimate_generation_cost(&pricing, &generation(200_000, 100, 0, 0));
        let above = estimate_generation_cost(&pricing, &generation(200_001, 100, 0, 0));
        assert!((below - (0.4 + 0.001)).abs() < 1e-9);
        assert!((above - (0.800004 + 0.002)).abs() < 1e-9);
    }

    #[test]
    fn applies_time_window_override_for_generations_only() {
        let pricing = OpenRouterModelPricing {
            prompt_per_million: 1.0,
            completion_per_million: 2.0,
            input_cache_read_per_million: None,
            input_cache_write_per_million: None,
            internal_reasoning_per_million: None,
            request_usd: 0.0,
            web_search_usd: None,
            overrides: vec![OpenRouterPricingOverride {
                utc_start: Some(2300),
                utc_end: Some(100),
                prompt_per_million: Some(0.5),
                completion_per_million: Some(1.0),
                ..OpenRouterPricingOverride::default()
            }],
        };
        let peak = Utc.with_ymd_and_hms(2026, 12, 29, 23, 30, 0).unwrap();
        let mut generation = generation(1_000_000, 1_000_000, 0, 0);
        generation.created_at = peak;
        assert!((estimate_generation_cost(&pricing, &generation) - 0.5 - 1.0).abs() < 1e-9);
        let row = OpenRouterActivityRow {
            date: "2026-12-29".into(),
            model: "source/model".into(),
            model_permaslug: "source/model".into(),
            endpoint_id: "e".into(),
            provider_name: "P".into(),
            requests: 1,
            prompt_tokens: 1_000_000,
            completion_tokens: 1_000_000,
            reasoning_tokens: 0,
            cached_tokens: 0,
            cost_usd: 0.0,
            byok_cost_usd: 0.0,
        };
        // Activity rows do not carry a clock time, so time-of-day overrides are skipped.
        assert!((estimate_activity_cost(&pricing, &row) - 3.0).abs() < 1e-9);
        let estimate = estimate_history_costs(
            &["test/model".to_owned(), "missing".to_owned()],
            &[model(pricing)],
            &[generation],
            &[row],
        );
        assert_eq!(estimate.len(), 2);
        assert!(estimate[0].generations_total_usd > 0.0);
        assert_eq!(estimate[1].unpriced_generations, 1);
    }
}
