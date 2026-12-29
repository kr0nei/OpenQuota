# OpenRouter

OpenQuota tracks account credits, balance, spending, Activity history, and prompt-level pricing
comparisons through OpenRouter API keys.

## What it tracks

| Metric       | Meaning                                                               |
| ------------ | --------------------------------------------------------------------- |
| Credits      | Lifetime spend against the total credits purchased                    |
| Balance      | Remaining OpenRouter balance                                          |
| Today        | Spend reported for the current day                                    |
| This Week    | Spend reported for the current week                                   |
| This Month   | Spend reported for the current month                                  |
| Key Limit    | Limit assigned to the active API key, when present                    |
| Last 30 Days | Activity spend and token history (Management key; UTC, excludes BYOK) |
| Usage Trend  | Recent Activity history over time (Management key)                    |

## Prompt history and model pricing

Open **OpenRouter History…** from the tray menu to inspect OpenRouter’s Activity and generation
history and compare costs across models.

- Activity history comes from `GET /api/v1/activity` and covers the last 30 completed UTC days,
  grouped by date, model, endpoint, and provider.
- Prompt-level history comes from `POST /api/v1/analytics/query` using the `generation_id`
  dimension, enriched with `GET /api/v1/generation?id=...` for exact native token counts and cost.
- Prompt and completion content is fetched on demand from `GET /api/v1/generation/content?id=...`
  and is not stored locally by OpenQuota. It is only available when OpenRouter Input & Output
  Logging was enabled before the request was made.
- Model price comparisons use OpenRouter’s public `/api/v1/models` catalog, including cache-read,
  reasoning, request fees, and long-context or time-based pricing overrides. Costs calculated for
  other models are estimates; actual spend reported by OpenRouter is shown next to them.

Activity, Analytics, and stored content endpoints require an OpenRouter **Management key**. Add one
under **Management Key** in Customize for OpenRouter. Management keys are read-only for these
history endpoints. When a Management key is not configured, OpenQuota tries the regular API key
and shows guidance if the endpoint denies access.

## Setup

Add an OpenRouter API key from **Customize** in OpenQuota. Saved keys are kept in the operating
system's credential store. OpenQuota can also use `OPENROUTER_API_KEY` or
`OPENROUTER_KEY`, or read `~/.config/openrouter/key.json`; a key saved in the app takes priority.

For history and pricing comparisons, add a Management key in Customize or provide
`OPENROUTER_MANAGEMENT_KEY`. A management key can be created at
[OpenRouter Management Keys](https://openrouter.ai/settings/management-keys).

## Troubleshooting

- **Add an API key** — add a key in Customize or provide one through a supported external source.
- **API key invalid** — create or verify the key at [OpenRouter Keys](https://openrouter.ai/keys).
- **History requires a Management key** — create a management key and add it under **Management
  Key** in Customize for OpenRouter.
- **Generation history unavailable** — the Account/API key may lack Analytics access; OpenQuota
  falls back to Activity history.
- **Prompt content unavailable** — enable Input & Output Logging in OpenRouter before making
  requests; enabling it later does not backfill older generations.
- **Key limit missing** — OpenRouter does not report a limit for every key.
- **Usage unavailable** — check the connection and refresh again.
