<script lang="ts">
  import { onMount } from 'svelte';
  import {
    estimateOpenRouterCosts,
    getOpenRouterGenerationContent,
    getOpenRouterHistory,
    getOpenRouterModels,
    refreshOpenRouterHistory,
  } from './backend';
  import Icon from './Icon.svelte';
  import ProviderIcon from './ProviderIcon.svelte';
  import { formatMetricNumber } from './metricFormat';
  import type {
    OpenRouterGeneration,
    OpenRouterGenerationContent,
    OpenRouterHistory,
    OpenRouterModelEstimate,
    OpenRouterModelOption,
  } from './types';

  interface Props {
    onCustomize?: () => void;
  }
  let { onCustomize }: Props = $props();

  const STORAGE_KEY = 'openquota.openrouter.comparisonModels';
  const MAX_COMPARISON_MODELS = 3;

  let history = $state<OpenRouterHistory>({
    activity: [],
    generations: [],
    warnings: [],
    lastSyncedAt: null,
  });
  let models = $state<OpenRouterModelOption[]>([]);
  let selectedModelIds = $state<string[]>([]);
  let estimates = $state<OpenRouterModelEstimate[]>([]);
  let loading = $state(true);
  let refreshing = $state(false);
  let estimating = $state(false);
  let error = $state<string | null>(null);
  let modelError = $state<string | null>(null);
  let selectionNotice = $state<string | null>(null);
  let pickerOpen = $state(false);
  let modelQuery = $state('');
  let view = $state<'prompts' | 'usage'>('prompts');
  let expandedGenerationId = $state<string | null>(null);
  let contentCache = $state<Record<string, OpenRouterGenerationContent>>({});
  let contentLoadingId = $state<string | null>(null);
  let storageLoaded = false;

  const generations = $derived(history.generations);
  const activity = $derived(history.activity);
  const selectedModels = $derived(
    selectedModelIds
      .map((id) => models.find((model) => model.id === id))
      .filter((model): model is OpenRouterModelOption => model !== undefined),
  );
  const filteredModels = $derived.by(() => {
    const query = modelQuery.trim().toLowerCase();
    const matches = query
      ? models.filter(
          (model) =>
            model.id.toLowerCase().includes(query) || model.name.toLowerCase().includes(query),
        )
      : models;
    return matches.slice(0, 40);
  });
  const estimateByModel = $derived.by(() => {
    const map: Record<string, OpenRouterModelEstimate> = {};
    for (const estimate of estimates) map[estimate.modelId] = estimate;
    return map;
  });
  const generationEstimateByModel = $derived.by(() => {
    const map: Record<string, Record<string, number>> = {};
    for (const estimate of estimates) {
      const costs: Record<string, number> = {};
      for (const cost of estimate.generationCosts) costs[cost.generationId] = cost.costUsd;
      map[estimate.modelId] = costs;
    }
    return map;
  });
  const activityEstimateByModel = $derived.by(() => {
    const map: Record<string, Record<string, number>> = {};
    for (const estimate of estimates) {
      const costs: Record<string, number> = {};
      for (const cost of estimate.activityCosts) {
        costs[activityKey(cost.date, cost.model, cost.endpointId, cost.providerName)] =
          cost.costUsd;
      }
      map[estimate.modelId] = costs;
    }
    return map;
  });
  const activitySummary = $derived.by(() => {
    const credits = activity.reduce((sum, row) => sum + row.costUsd, 0);
    const byok = activity.reduce((sum, row) => sum + row.byokCostUsd, 0);
    const tokens = activity.reduce((sum, row) => sum + row.promptTokens + row.completionTokens, 0);
    const requests = activity.reduce((sum, row) => sum + row.requests, 0);
    const promptCredits = generations.reduce((sum, generation) => sum + generation.costUsd, 0);
    return { credits, byok, tokens, requests, promptCredits };
  });
  const activeView = $derived(generations.length === 0 ? 'usage' : view);
  const actualVisibleCost = $derived(
    activeView === 'prompts'
      ? activitySummary.promptCredits
      : activitySummary.credits + activitySummary.byok,
  );

  onMount(() => {
    void initialize();
  });

  function activityKey(date: string, model: string, endpointId: string, providerName: string) {
    return `${date}|${model}|${endpointId}|${providerName}`;
  }

  function errorMessage(cause: unknown, fallback: string) {
    if (typeof cause === 'string' && cause.trim()) return cause;
    if (cause instanceof Error && cause.message) return cause.message;
    return fallback;
  }

  function loadStoredSelection() {
    storageLoaded = true;
    try {
      const raw = window.localStorage.getItem(STORAGE_KEY);
      if (!raw) return;
      const parsed: unknown = JSON.parse(raw);
      if (!Array.isArray(parsed)) return;
      const ids = parsed.filter((value): value is string => typeof value === 'string');
      selectedModelIds = ids
        .filter((id) => models.some((model) => model.id === id))
        .slice(0, MAX_COMPARISON_MODELS);
    } catch {
      // Ignore local storage failures; selection still works for the session.
    }
  }

  function persistSelection() {
    if (!storageLoaded) return;
    try {
      window.localStorage.setItem(STORAGE_KEY, JSON.stringify(selectedModelIds));
    } catch {
      // Local storage is optional.
    }
  }

  async function initialize() {
    loading = true;
    try {
      history = await getOpenRouterHistory();
    } catch {
      // Cached history is optional; refresh below will surface errors.
    }
    loading = false;
    await Promise.allSettled([refreshHistory(), loadModels()]);
    if (!storageLoaded) loadStoredSelection();
    await updateEstimates();
  }

  async function refreshHistory() {
    if (refreshing) return;
    refreshing = true;
    error = null;
    try {
      const next = await refreshOpenRouterHistory();
      history = next;
      if (next.generations.length > 0) view = 'prompts';
      await updateEstimates();
    } catch (cause) {
      error = errorMessage(cause, 'OpenRouter history could not be refreshed.');
    } finally {
      refreshing = false;
    }
  }

  async function loadModels() {
    if (models.length > 0) return;
    modelError = null;
    try {
      models = await getOpenRouterModels();
      if (!storageLoaded) loadStoredSelection();
    } catch (cause) {
      modelError = errorMessage(cause, 'OpenRouter model pricing could not be loaded.');
    }
  }

  async function updateEstimates() {
    if (selectedModelIds.length === 0) {
      estimates = [];
      return;
    }
    estimating = true;
    try {
      estimates = await estimateOpenRouterCosts(selectedModelIds);
    } catch (cause) {
      modelError = errorMessage(cause, 'OpenRouter pricing estimates could not be calculated.');
    } finally {
      estimating = false;
    }
  }

  async function toggleModel(modelId: string) {
    selectionNotice = null;
    if (selectedModelIds.includes(modelId)) {
      selectedModelIds = selectedModelIds.filter((id) => id !== modelId);
    } else if (selectedModelIds.length >= MAX_COMPARISON_MODELS) {
      selectionNotice = `Compare up to ${MAX_COMPARISON_MODELS} models at once.`;
      return;
    } else {
      selectedModelIds = [...selectedModelIds, modelId];
    }
    persistSelection();
    pickerOpen = false;
    modelQuery = '';
    await updateEstimates();
  }

  function removeModel(modelId: string) {
    selectedModelIds = selectedModelIds.filter((id) => id !== modelId);
    selectionNotice = null;
    persistSelection();
    void updateEstimates();
  }

  function toggleGeneration(generationId: string) {
    expandedGenerationId = expandedGenerationId === generationId ? null : generationId;
  }

  async function loadContent(generationId: string) {
    if (contentLoadingId) return;
    contentLoadingId = generationId;
    try {
      const content = await getOpenRouterGenerationContent(generationId);
      contentCache = { ...contentCache, [generationId]: content };
    } catch (cause) {
      contentCache = {
        ...contentCache,
        [generationId]: {
          id: generationId,
          available: false,
          message: errorMessage(cause, 'Prompt content could not be loaded.'),
        },
      };
    } finally {
      contentLoadingId = null;
    }
  }

  function formatDate(value: string | null | undefined) {
    if (!value) return '';
    const date = new Date(value);
    if (Number.isNaN(date.getTime())) return value;
    return new Intl.DateTimeFormat('en-US', {
      month: 'short',
      day: 'numeric',
      hour: 'numeric',
      minute: '2-digit',
    }).format(date);
  }

  function formatTokens(value: number) {
    return formatMetricNumber(value, 'count', 'row');
  }

  function formatDollars(value: number) {
    if (!Number.isFinite(value)) return '—';
    if (value > 0 && value < 0.01) return `$${value.toFixed(6)}`;
    if (value < 1) return `$${value.toFixed(4)}`;
    return formatMetricNumber(value, 'dollars', 'row');
  }

  function generationEstimate(generationId: string, modelId: string) {
    return generationEstimateByModel[modelId]?.[generationId];
  }

  function activityEstimate(rowKey: string, modelId: string) {
    return activityEstimateByModel[modelId]?.[rowKey];
  }

  function selectedCostTotal(modelId: string) {
    const estimate = estimateByModel[modelId];
    if (!estimate) return null;
    return activeView === 'prompts' ? estimate.generationsTotalUsd : estimate.activityTotalUsd;
  }

  function costDelta(estimated: number) {
    const delta = estimated - actualVisibleCost;
    if (Math.abs(delta) < 0.0005) return 'same as actual';
    return `${delta < 0 ? '−' : '+'}${formatDollars(Math.abs(delta))} vs actual`;
  }

  function priceLabel(model: OpenRouterModelOption) {
    return `${formatDollars(model.pricing.promptPerMillion)} / ${formatDollars(model.pricing.completionPerMillion)} per M`;
  }

  function modelDisplayName(modelId: string) {
    return models.find((model) => model.id === modelId)?.name ?? modelId;
  }

  function generationModelName(generation: OpenRouterGeneration) {
    return generation.model;
  }
</script>

<section class="or-history" aria-label="OpenRouter History">
  <section class="or-summary" aria-label="OpenRouter usage summary">
    <div class="or-summary__head">
      <span class="or-summary__mark"><ProviderIcon providerId="openrouter" size={18} /></span>
      <div>
        <strong>Last 30 Days</strong>
        <small
          >{history.lastSyncedAt
            ? `Synced ${formatDate(history.lastSyncedAt)}`
            : 'OpenRouter Activity API'}</small
        >
      </div>
      <button
        class="or-icon-button"
        type="button"
        aria-label="Refresh OpenRouter history"
        title="Refresh OpenRouter history"
        disabled={refreshing}
        onclick={() => void refreshHistory()}
      >
        <Icon name="refresh" size={14} strokeWidth={2} />
      </button>
    </div>
    <div class="or-summary__grid">
      <div>
        <span>Spend</span>
        <strong>{formatDollars(activitySummary.credits + activitySummary.byok)}</strong>
      </div>
      <div>
        <span>Tokens</span>
        <strong>{formatTokens(activitySummary.tokens)}</strong>
      </div>
      <div>
        <span>Requests</span>
        <strong>{formatTokens(activitySummary.requests)}</strong>
      </div>
    </div>
    {#if activitySummary.byok > 0}
      <small class="or-summary__byok">
        Includes {formatDollars(activitySummary.byok)} BYOK inference
      </small>
    {/if}
  </section>

  {#if error}
    <div class="or-banner or-banner--error" role="alert">
      <span><Icon name="warning" size={13} strokeWidth={2} /> {error}</span>
      {#if onCustomize && (error.toLowerCase().includes('management key') || error
            .toLowerCase()
            .includes('api key'))}
        <button type="button" onclick={onCustomize}>Open Customize</button>
      {/if}
    </div>
  {/if}

  {#each history.warnings as warning, index (index)}
    <div class="or-banner or-banner--warning" role="status">
      <Icon name="warning" size={13} strokeWidth={2} />
      <span>{warning}</span>
    </div>
  {/each}

  <section class="or-compare" aria-label="Compare model pricing">
    <div class="or-section-head">
      <div>
        <h2>Model Pricing</h2>
        <small>Estimate the same token usage on another OpenRouter model</small>
      </div>
      <button
        class="or-add-button"
        type="button"
        aria-expanded={pickerOpen}
        onclick={() => {
          pickerOpen = !pickerOpen;
          selectionNotice = null;
        }}
      >
        {pickerOpen ? 'Close' : 'Add Model'}
      </button>
    </div>

    {#if selectedModels.length > 0}
      <div class="or-selected-list">
        {#each selectedModels as model (model.id)}
          {@const total = selectedCostTotal(model.id)}
          <div class="or-selected-row">
            <div class="or-selected-name">
              <strong title={model.name}>{model.name}</strong>
              <small>{model.id}</small>
            </div>
            <div class="or-selected-cost">
              {#if estimating}
                <span>Calculating…</span>
              {:else if total === null}
                <span>—</span>
              {:else}
                <strong>{formatDollars(total)}</strong>
                <small>{costDelta(total)}</small>
              {/if}
            </div>
            <button
              class="or-remove-button"
              type="button"
              aria-label={`Remove ${model.name}`}
              onclick={() => removeModel(model.id)}
            >
              <Icon name="close" size={11} strokeWidth={2.2} />
            </button>
          </div>
        {/each}
      </div>
    {:else}
      <p class="or-hint">
        Add one or more OpenRouter models to compare their cost against your actual spend.
      </p>
    {/if}

    {#if selectionNotice}
      <p class="or-selection-notice" role="status">{selectionNotice}</p>
    {/if}

    {#if pickerOpen}
      <div class="or-model-picker">
        {#if modelError}
          <div class="or-banner or-banner--warning" role="alert">{modelError}</div>
        {:else if models.length === 0}
          <p class="or-hint">Loading OpenRouter model prices…</p>
        {:else}
          <input
            class="or-model-search"
            type="search"
            bind:value={modelQuery}
            placeholder="Search models…"
            aria-label="Search OpenRouter models"
          />
          <div class="or-model-list">
            {#each filteredModels as model (model.id)}
              <button
                class="or-model-option"
                class:selected={selectedModelIds.includes(model.id)}
                type="button"
                onclick={() => void toggleModel(model.id)}
              >
                <span>
                  <strong>{model.name}</strong>
                  <small>{model.id}</small>
                </span>
                <small class="or-model-price">{priceLabel(model)}</small>
              </button>
            {/each}
            {#if filteredModels.length === 0}
              <p class="or-hint">No models match “{modelQuery}”.</p>
            {/if}
          </div>
        {/if}
      </div>
    {/if}

    {#if modelError && !pickerOpen}
      <div class="or-banner or-banner--warning" role="alert">{modelError}</div>
    {/if}
  </section>

  {#if generations.length > 0}
    <div class="or-tabs" role="tablist" aria-label="OpenRouter history view">
      <button
        type="button"
        role="tab"
        aria-selected={activeView === 'prompts'}
        class:active={activeView === 'prompts'}
        onclick={() => (view = 'prompts')}>Prompts ({generations.length})</button
      >
      <button
        type="button"
        role="tab"
        aria-selected={activeView === 'usage'}
        class:active={activeView === 'usage'}
        onclick={() => (view = 'usage')}>Usage ({activity.length})</button
      >
    </div>
  {/if}

  {#if loading && generations.length === 0 && activity.length === 0}
    <p class="or-empty">Loading OpenRouter history…</p>
  {:else if activeView === 'prompts'}
    {#if generations.length === 0}
      <p class="or-empty">
        No generation-level prompt history is available yet. Usage history is shown below when
        OpenRouter returns Activity rows.
      </p>
    {:else}
      <section class="or-list" aria-label="Prompt history">
        {#each generations as generation (generation.id)}
          {@const expanded = expandedGenerationId === generation.id}
          {@const content = contentCache[generation.id]}
          <article class="or-generation" class:expanded>
            <button
              class="or-generation__summary"
              type="button"
              aria-expanded={expanded}
              aria-label={`Toggle details for ${generation.id}`}
              onclick={() => toggleGeneration(generation.id)}
            >
              <span class="or-generation__model">
                <strong title={generationModelName(generation)}
                  >{generationModelName(generation)}</strong
                >
                <small>
                  {formatDate(generation.createdAt)}{#if generation.providerName}
                    · {generation.providerName}{/if}
                </small>
              </span>
              <span class="or-generation__tokens">
                <span>{formatTokens(generation.promptTokens)} in</span>
                <span>{formatTokens(generation.completionTokens)} out</span>
                {#if generation.cachedTokens > 0}
                  <span>{formatTokens(generation.cachedTokens)} cached</span>
                {/if}
                {#if generation.reasoningTokens > 0}
                  <span>{formatTokens(generation.reasoningTokens)} reasoning</span>
                {/if}
              </span>
              <span class="or-generation__cost">
                <strong>{formatDollars(generation.costUsd)}</strong>
                <small>actual</small>
              </span>
              <span class="or-chevron">
                <Icon name={expanded ? 'chevron-up' : 'chevron-down'} size={12} strokeWidth={2.2} />
              </span>
            </button>
            {#if expanded}
              <div class="or-generation__detail">
                <dl class="or-detail-grid">
                  <div>
                    <dt>Generation</dt>
                    <dd>{generation.id}</dd>
                  </div>
                  <div>
                    <dt>Prompt tokens</dt>
                    <dd>{generation.promptTokens}</dd>
                  </div>
                  <div>
                    <dt>Cached tokens</dt>
                    <dd>{generation.cachedTokens}</dd>
                  </div>
                  <div>
                    <dt>Completion tokens</dt>
                    <dd>{generation.completionTokens}</dd>
                  </div>
                  <div>
                    <dt>Reasoning tokens</dt>
                    <dd>{generation.reasoningTokens}</dd>
                  </div>
                  <div>
                    <dt>BYOK</dt>
                    <dd>{generation.byok ? 'Yes' : 'No'}</dd>
                  </div>
                </dl>

                {#if selectedModels.length > 0}
                  <div class="or-estimate-table" aria-label="Estimated prompt costs">
                    {#each selectedModels as model (model.id)}
                      {@const estimate = generationEstimate(generation.id, model.id)}
                      <div class="or-estimate-row">
                        <span title={modelDisplayName(model.id)}>{modelDisplayName(model.id)}</span>
                        <strong>{estimate === undefined ? '—' : formatDollars(estimate)}</strong>
                      </div>
                    {/each}
                  </div>
                {/if}

                <div class="or-content">
                  {#if content}
                    {#if content.available}
                      {#if content.prompt}
                        <div class="or-content-block">
                          <span>Prompt</span>
                          <pre>{content.prompt}</pre>
                        </div>
                      {/if}
                      {#if content.reasoning}
                        <div class="or-content-block">
                          <span>Reasoning</span>
                          <pre>{content.reasoning}</pre>
                        </div>
                      {/if}
                      {#if content.completion}
                        <div class="or-content-block">
                          <span>Completion</span>
                          <pre>{content.completion}</pre>
                        </div>
                      {/if}
                      {#if content.error}
                        <div class="or-banner or-banner--warning" role="status">
                          {content.error}
                        </div>
                      {/if}
                    {:else}
                      <p class="or-hint">{content.message ?? 'Prompt content is unavailable.'}</p>
                    {/if}
                  {:else}
                    <button
                      class="or-load-content"
                      type="button"
                      disabled={contentLoadingId === generation.id}
                      onclick={() => void loadContent(generation.id)}
                    >
                      {contentLoadingId === generation.id ? 'Loading…' : 'Load Prompt & Completion'}
                    </button>
                    <p class="or-hint">
                      Prompt text is only available when OpenRouter Input & Output Logging was
                      enabled before the request.
                    </p>
                  {/if}
                </div>
              </div>
            {/if}
          </article>
        {/each}
      </section>
    {/if}
  {:else}
    <section class="or-list" aria-label="Usage history">
      {#if activity.length === 0}
        <p class="or-empty">
          No OpenRouter usage history yet. Send requests through OpenRouter and refresh.
        </p>
      {:else}
        {#each activity as row (activityKey(row.date, row.model, row.endpointId, row.providerName))}
          {@const rowKey = activityKey(row.date, row.model, row.endpointId, row.providerName)}
          <article class="or-usage-row">
            <div class="or-usage-row__head">
              <div class="or-usage-row__model">
                <strong title={row.model}>{row.model}</strong>
                <small>{row.date} · {row.providerName || 'OpenRouter'}</small>
              </div>
              <div class="or-usage-row__cost">
                <strong>{formatDollars(row.costUsd)}</strong>
                {#if row.byokCostUsd > 0}
                  <small>+{formatDollars(row.byokCostUsd)} BYOK</small>
                {/if}
              </div>
            </div>
            <div class="or-usage-row__meta">
              <span>{formatTokens(row.requests)} requests</span>
              <span>{formatTokens(row.promptTokens)} in</span>
              <span>{formatTokens(row.completionTokens)} out</span>
              {#if row.cachedTokens > 0}
                <span>{formatTokens(row.cachedTokens)} cached</span>
              {/if}
            </div>
            {#if selectedModels.length > 0}
              <div class="or-usage-row__estimates">
                {#each selectedModels as model (model.id)}
                  {@const estimate = activityEstimate(rowKey, model.id)}
                  {#if estimate !== undefined}
                    <span title={modelDisplayName(model.id)}
                      >{modelDisplayName(model.id)}: {formatDollars(estimate)}</span
                    >
                  {/if}
                {/each}
              </div>
            {/if}
          </article>
        {/each}
      {/if}
    </section>
  {/if}
</section>

<style>
  :global {
    .or-history {
      display: grid;
      min-width: 0;
      max-width: 100%;
      grid-template-columns: minmax(0, 1fr);
      gap: 10px;
    }

    .or-history > * {
      min-width: 0;
      max-width: 100%;
      box-sizing: border-box;
    }

    .or-summary,
    .or-compare {
      min-width: 0;
      padding: 11px 12px;
      border-radius: 12px;
      background: var(--card);
    }

    .or-summary__head,
    .or-section-head,
    .or-usage-row__head {
      display: flex;
      align-items: center;
      gap: 9px;
    }

    .or-summary__head > div,
    .or-section-head > div,
    .or-usage-row__model,
    .or-selected-name,
    .or-generation__model {
      min-width: 0;
      flex: 1;
    }

    .or-summary__mark {
      display: grid;
      width: 28px;
      height: 28px;
      flex: 0 0 28px;
      border-radius: 8px;
      background: var(--button-hover);
      place-items: center;
    }

    .or-summary__head strong,
    .or-section-head h2 {
      display: block;
      margin: 0;
      font-size: 12px;
      font-weight: 650;
    }

    .or-summary__head small,
    .or-section-head small,
    .or-usage-row__model small,
    .or-selected-name small,
    .or-generation__model small {
      display: block;
      overflow: hidden;
      color: var(--secondary);
      font-size: 9px;
      line-height: 12px;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .or-icon-button,
    .or-add-button,
    .or-remove-button {
      display: grid;
      border: 0;
      color: var(--secondary);
      background: var(--button-hover);
      cursor: pointer;
      place-items: center;
    }

    .or-icon-button {
      width: 26px;
      height: 26px;
      flex: 0 0 26px;
      border-radius: 8px;
    }

    .or-icon-button:hover:not(:disabled) {
      color: var(--text);
    }

    .or-icon-button:disabled {
      opacity: 0.5;
      cursor: default;
    }

    .or-summary__grid {
      display: grid;
      grid-template-columns: repeat(3, minmax(0, 1fr));
      gap: 6px;
      margin-top: 10px;
    }

    .or-summary__grid > div {
      padding: 7px 8px;
      border-radius: 8px;
      background: color-mix(in srgb, var(--tray) 65%, transparent);
    }

    .or-summary__grid span {
      display: block;
      color: var(--secondary);
      font-size: 9px;
      line-height: 12px;
    }

    .or-summary__grid strong {
      display: block;
      margin-top: 1px;
      font-size: 12px;
      font-variant-numeric: tabular-nums;
    }

    .or-summary__byok {
      display: block;
      margin-top: 6px;
      color: var(--tertiary);
      font-size: 9px;
    }

    .or-banner {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
      padding: 8px 10px;
      border-radius: 9px;
      font-size: 10px;
      line-height: 14px;
    }

    .or-banner span {
      display: flex;
      align-items: flex-start;
      gap: 6px;
      min-width: 0;
    }

    .or-banner--error {
      color: var(--error);
      background: var(--error-bg);
    }

    .or-banner--warning {
      color: var(--secondary);
      background: var(--button-hover);
    }

    .or-banner button {
      flex: 0 0 auto;
      padding: 4px 7px;
      border: 0;
      border-radius: 6px;
      color: var(--text);
      background: var(--card);
      font-size: 9px;
      cursor: pointer;
    }

    .or-add-button {
      width: auto;
      height: 24px;
      flex: 0 0 auto;
      padding: 0 8px;
      border-radius: 7px;
      color: var(--text);
      font-size: 9px;
      font-weight: 600;
    }

    .or-hint {
      margin: 8px 0 0;
      color: var(--secondary);
      font-size: 10px;
      line-height: 14px;
    }

    .or-selected-list {
      display: grid;
      gap: 2px;
      margin-top: 9px;
    }

    .or-selected-row {
      display: grid;
      grid-template-columns: minmax(0, 1fr) auto 22px;
      align-items: center;
      gap: 7px;
      padding: 6px 0;
      border-top: 1px solid var(--separator);
    }

    .or-selected-name strong,
    .or-usage-row__model strong,
    .or-generation__model strong {
      display: block;
      overflow: hidden;
      font-size: 11px;
      font-weight: 600;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .or-selected-cost {
      text-align: right;
      font-variant-numeric: tabular-nums;
    }

    .or-selected-cost strong {
      display: block;
      font-size: 11px;
    }

    .or-selected-cost small {
      display: block;
      color: var(--secondary);
      font-size: 9px;
      white-space: nowrap;
    }

    .or-remove-button {
      width: 22px;
      height: 22px;
      border-radius: 50%;
      background: transparent;
    }

    .or-remove-button:hover {
      color: var(--text);
      background: var(--button-hover);
    }

    .or-selection-notice {
      margin: 6px 0 0;
      color: var(--meter-critical);
      font-size: 9px;
    }

    .or-model-picker {
      display: grid;
      gap: 7px;
      margin-top: 9px;
      padding-top: 9px;
      border-top: 1px solid var(--separator);
    }

    .or-model-search {
      width: 100%;
      height: 28px;
      padding: 4px 8px;
      border: 1px solid var(--separator);
      border-radius: 7px;
      color: var(--text);
      background: var(--tray);
      font: inherit;
      font-size: 10px;
      outline: none;
    }

    .or-model-search:focus {
      border-color: var(--meter-fill);
      box-shadow: 0 0 0 2px color-mix(in srgb, var(--meter-fill) 20%, transparent);
    }

    .or-model-list {
      display: grid;
      max-height: 180px;
      gap: 1px;
      overflow-y: auto;
    }

    .or-model-option {
      display: flex;
      width: 100%;
      align-items: center;
      justify-content: space-between;
      gap: 8px;
      padding: 6px 7px;
      border: 0;
      border-radius: 6px;
      color: var(--text);
      background: transparent;
      text-align: left;
      cursor: pointer;
    }

    .or-model-option:hover,
    .or-model-option.selected {
      background: var(--button-hover);
    }

    .or-model-option > span {
      min-width: 0;
    }

    .or-model-option strong {
      display: block;
      overflow: hidden;
      font-size: 10px;
      font-weight: 600;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .or-model-option small {
      display: block;
      overflow: hidden;
      color: var(--secondary);
      font-size: 9px;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .or-model-price {
      flex: 0 0 auto;
      text-align: right;
    }

    .or-tabs {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 4px;
      padding: 3px;
      border-radius: 9px;
      background: var(--card);
    }

    .or-tabs button {
      min-height: 25px;
      padding: 4px 6px;
      border: 0;
      border-radius: 7px;
      color: var(--secondary);
      background: transparent;
      font-size: 10px;
      cursor: pointer;
    }

    .or-tabs button.active {
      color: var(--text);
      background: var(--button-hover);
      font-weight: 600;
    }

    .or-list {
      display: grid;
      gap: 6px;
    }

    .or-generation,
    .or-usage-row {
      overflow: hidden;
      border-radius: 10px;
      background: var(--card);
    }

    .or-generation__summary {
      display: grid;
      width: 100%;
      grid-template-columns: minmax(0, 1fr) auto 18px;
      align-items: center;
      gap: 8px;
      padding: 9px 10px;
      border: 0;
      color: var(--text);
      background: transparent;
      text-align: left;
      cursor: pointer;
    }

    .or-generation__summary:hover {
      background: var(--button-hover);
    }

    .or-generation__model {
      grid-column: 1;
    }

    .or-generation__tokens {
      display: flex;
      grid-column: 1;
      flex-wrap: wrap;
      gap: 3px 6px;
      color: var(--secondary);
      font-size: 9px;
      font-variant-numeric: tabular-nums;
    }

    .or-generation__cost {
      grid-row: 1 / span 2;
      grid-column: 2;
      text-align: right;
      font-variant-numeric: tabular-nums;
    }

    .or-generation__cost strong {
      display: block;
      font-size: 11px;
    }

    .or-generation__cost small {
      display: block;
      color: var(--secondary);
      font-size: 9px;
    }

    .or-chevron {
      display: grid;
      grid-row: 1 / span 2;
      grid-column: 3;
      color: var(--secondary);
      place-items: center;
    }

    .or-generation__detail {
      display: grid;
      gap: 8px;
      padding: 10px;
      border-top: 1px solid var(--separator);
      background: color-mix(in srgb, var(--tray) 55%, transparent);
    }

    .or-detail-grid {
      display: grid;
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 5px 8px;
      margin: 0;
    }

    .or-detail-grid div {
      min-width: 0;
    }

    .or-detail-grid dt {
      color: var(--secondary);
      font-size: 8px;
      line-height: 11px;
    }

    .or-detail-grid dd {
      margin: 0;
      overflow: hidden;
      font-size: 9px;
      font-variant-numeric: tabular-nums;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .or-estimate-table {
      display: grid;
      gap: 3px;
      padding: 7px 8px;
      border-radius: 8px;
      background: color-mix(in srgb, var(--card) 75%, transparent);
    }

    .or-estimate-row {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: 8px;
      font-size: 10px;
    }

    .or-estimate-row span {
      overflow: hidden;
      color: var(--secondary);
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .or-estimate-row strong {
      flex: 0 0 auto;
      font-variant-numeric: tabular-nums;
    }

    .or-content {
      display: grid;
      gap: 6px;
    }

    .or-load-content {
      justify-self: start;
      min-height: 25px;
      padding: 5px 9px;
      border: 0;
      border-radius: 7px;
      color: var(--text);
      background: var(--button-hover);
      font-size: 9px;
      font-weight: 600;
      cursor: pointer;
    }

    .or-load-content:disabled {
      opacity: 0.55;
      cursor: default;
    }

    .or-content-block span {
      display: block;
      margin-bottom: 3px;
      color: var(--secondary);
      font-size: 8px;
      font-weight: 600;
      text-transform: uppercase;
      letter-spacing: 0.04em;
    }

    .or-content-block pre {
      max-height: 150px;
      margin: 0;
      padding: 7px 8px;
      overflow: auto;
      border-radius: 7px;
      color: var(--text);
      background: color-mix(in srgb, var(--card) 82%, transparent);
      font:
        9px/14px ui-monospace,
        SFMono-Regular,
        Menlo,
        monospace;
      white-space: pre-wrap;
      word-break: break-word;
      user-select: text;
    }

    .or-usage-row {
      display: grid;
      gap: 5px;
      padding: 9px 10px;
    }

    .or-usage-row__cost {
      flex: 0 0 auto;
      text-align: right;
      font-variant-numeric: tabular-nums;
    }

    .or-usage-row__cost strong {
      display: block;
      font-size: 11px;
    }

    .or-usage-row__cost small {
      display: block;
      color: var(--secondary);
      font-size: 8px;
    }

    .or-usage-row__meta {
      display: flex;
      flex-wrap: wrap;
      gap: 3px 7px;
      color: var(--secondary);
      font-size: 9px;
      font-variant-numeric: tabular-nums;
    }

    .or-usage-row__estimates {
      display: grid;
      gap: 2px;
      padding-top: 4px;
      border-top: 1px solid var(--separator);
      color: var(--secondary);
      font-size: 9px;
    }

    .or-usage-row__estimates span {
      overflow: hidden;
      text-overflow: ellipsis;
      white-space: nowrap;
    }

    .or-empty {
      margin: 16px 0;
      color: var(--secondary);
      font-size: 11px;
      line-height: 16px;
      text-align: center;
    }
  }
</style>
