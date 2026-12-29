import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import OpenRouterHistory from './OpenRouterHistory.svelte';
import type {
  OpenRouterHistory as OpenRouterHistoryData,
  OpenRouterModelEstimate,
  OpenRouterModelOption,
} from './types';

const mocks = vi.hoisted(() => ({
  getOpenRouterHistory: vi.fn(),
  refreshOpenRouterHistory: vi.fn(),
  getOpenRouterModels: vi.fn(),
  estimateOpenRouterCosts: vi.fn(),
  getOpenRouterGenerationContent: vi.fn(),
}));

vi.mock('./backend', () => mocks);

const modelA: OpenRouterModelOption = {
  id: 'anthropic/claude-sonnet-4.5',
  name: 'Anthropic: Claude Sonnet 4.5',
  contextLength: 200000,
  pricing: {
    promptPerMillion: 3,
    completionPerMillion: 15,
    inputCacheReadPerMillion: 0.3,
    requestUsd: 0,
  },
};

const modelB: OpenRouterModelOption = {
  id: 'openai/gpt-4.1-mini',
  name: 'OpenAI: GPT-4.1 Mini',
  contextLength: 1000000,
  pricing: {
    promptPerMillion: 0.4,
    completionPerMillion: 1.6,
    inputCacheReadPerMillion: 0.1,
    requestUsd: 0,
  },
};

const history: OpenRouterHistoryData = {
  activity: [
    {
      date: '2026-12-28',
      model: 'openai/gpt-4.1',
      modelPermaslug: 'openai/gpt-4.1-2025-04-14',
      endpointId: 'ep-1',
      providerName: 'OpenAI',
      requests: 2,
      promptTokens: 1000,
      completionTokens: 200,
      reasoningTokens: 50,
      cachedTokens: 400,
      costUsd: 0.25,
      byokCostUsd: 0,
    },
  ],
  generations: [
    {
      id: 'gen-1',
      createdAt: '2026-12-28T23:30:00Z',
      model: 'openai/gpt-4.1',
      providerName: 'OpenAI',
      promptTokens: 1000,
      completionTokens: 200,
      reasoningTokens: 50,
      cachedTokens: 400,
      costUsd: 0.25,
      byok: false,
      upstreamInferenceCostUsd: null,
      webSearchCount: 0,
    },
  ],
  warnings: [],
  lastSyncedAt: '2026-12-29T12:00:00Z',
};

const estimate: OpenRouterModelEstimate = {
  modelId: modelA.id,
  modelName: modelA.name,
  generationsTotalUsd: 0.00492,
  activityTotalUsd: 0.00492,
  generationCosts: [{ generationId: 'gen-1', costUsd: 0.00492 }],
  activityCosts: [
    {
      date: '2026-12-28',
      model: 'openai/gpt-4.1',
      endpointId: 'ep-1',
      providerName: 'OpenAI',
      costUsd: 0.00492,
    },
  ],
  unpricedGenerations: 0,
  unpricedActivityRows: 0,
};

describe('OpenRouterHistory', () => {
  beforeEach(() => {
    window.localStorage.clear();
    mocks.getOpenRouterHistory.mockReset().mockResolvedValue(history);
    mocks.refreshOpenRouterHistory.mockReset().mockResolvedValue(history);
    mocks.getOpenRouterModels.mockReset().mockResolvedValue([modelA, modelB]);
    mocks.estimateOpenRouterCosts.mockReset().mockResolvedValue([estimate]);
    mocks.getOpenRouterGenerationContent.mockReset().mockResolvedValue({
      id: 'gen-1',
      prompt: 'user: Hello',
      completion: 'Hi',
      reasoning: null,
      available: true,
    });
  });

  afterEach(cleanup);

  it('renders prompt history, compares a selected model, and loads prompt content on demand', async () => {
    render(OpenRouterHistory);
    expect(await screen.findByText('openai/gpt-4.1')).toBeInTheDocument();
    expect(screen.getAllByText('$0.2500').length).toBeGreaterThan(0);
    expect(screen.queryByText('gen-1')).not.toBeInTheDocument();

    await fireEvent.click(screen.getByRole('button', { name: 'Add Model' }));
    await fireEvent.input(screen.getByLabelText('Search OpenRouter models'), {
      target: { value: 'sonnet' },
    });
    await fireEvent.click(screen.getByRole('button', { name: /Anthropic: Claude Sonnet 4\.5/ }));
    await waitFor(() => expect(mocks.estimateOpenRouterCosts).toHaveBeenCalledWith([modelA.id]));
    expect((await screen.findAllByText('$0.004920')).length).toBeGreaterThan(0);
    expect(screen.getByText('−$0.2451 vs actual')).toBeInTheDocument();

    await fireEvent.click(screen.getByRole('button', { name: 'Toggle details for gen-1' }));
    expect(screen.getByText('Prompt tokens')).toBeInTheDocument();
    expect(screen.getByText('gen-1')).toBeInTheDocument();
    expect(screen.getAllByText('$0.004920').length).toBeGreaterThan(0);

    await fireEvent.click(screen.getByRole('button', { name: 'Load Prompt & Completion' }));
    expect(await screen.findByText('user: Hello')).toBeInTheDocument();
    expect(screen.getByText('Hi')).toBeInTheDocument();
    expect(mocks.getOpenRouterGenerationContent).toHaveBeenCalledWith('gen-1');
  });

  it('shows management-key guidance and opens Customize', async () => {
    mocks.refreshOpenRouterHistory.mockRejectedValue(
      'Add an OpenRouter Management key in Customize to load OpenRouter history.',
    );
    const onCustomize = vi.fn();
    render(OpenRouterHistory, { onCustomize });
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('Management key');
    await fireEvent.click(screen.getByRole('button', { name: 'Open Customize' }));
    expect(onCustomize).toHaveBeenCalledOnce();
  });

  it('falls back to Activity usage rows when generation history is unavailable', async () => {
    const activityOnly: OpenRouterHistoryData = {
      ...history,
      generations: [],
      warnings: ['Generation-level history is unavailable; showing Activity history only.'],
      lastSyncedAt: null,
    };
    mocks.getOpenRouterHistory.mockResolvedValue(activityOnly);
    mocks.refreshOpenRouterHistory.mockResolvedValue(activityOnly);
    render(OpenRouterHistory);
    expect(await screen.findByText('openai/gpt-4.1')).toBeInTheDocument();
    expect(screen.getByText(/2 requests/)).toBeInTheDocument();
    expect(screen.getByText(/Generation-level history is unavailable/)).toBeInTheDocument();
    expect(screen.queryByRole('tab')).not.toBeInTheDocument();
  });
});
