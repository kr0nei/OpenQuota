export interface QuotaWindow {
  id: string;
  label: string;
  usedPercent: number;
  resetsAt: string | null;
  periodSeconds: number;
  format: 'percent' | 'dollars' | 'count';
  usedValue: number | null;
  limitValue: number | null;
  unit?: string | null;
  estimated: boolean;
  sourceNote?: string | null;
}

export interface MetricValue {
  number: number;
  kind: 'count' | 'dollars';
  label?: string | null;
  estimated: boolean;
}

export interface ValueMetric {
  id: string;
  label: string;
  values: MetricValue[];
  expiriesAt: string[];
}

export interface StatusMetric {
  id: string;
  label: string;
  text: string;
  tone: 'neutral' | 'positive' | 'warning' | 'danger';
  subtitle?: string | null;
}

export type ResetClaimOutcome = 'success' | 'nothingToReset' | 'noCredit' | 'failed';

export interface ProviderNotice {
  id: string;
  title: string;
  message: string;
  tone: 'info' | 'warning';
}

export interface UsagePeriod {
  tokens: number;
  estimatedCostUsd: number | null;
  costEstimated: boolean;
  estimateComplete: boolean;
  modelBreakdown?: ModelUsageBreakdown | null;
  unknownModels?: string[];
}

export interface ModelUsageEntry {
  model: string;
  totalTokens: number;
  costUsd: number | null;
  variants?: ModelUsageVariant[] | null;
}

export interface ModelUsageVariant {
  model: string;
  totalTokens: number;
  costUsd: number | null;
}

export interface ModelUsageBreakdown {
  models: ModelUsageEntry[];
  sourceNote: string;
}

export interface DailyUsage {
  date: string;
  tokens: number;
  estimatedCostUsd: number | null;
  estimateComplete: boolean;
}

export interface UsageHistory {
  today: UsagePeriod | null;
  yesterday: UsagePeriod | null;
  last30Days: UsagePeriod | null;
  daily: DailyUsage[];
  unknownModels: string[];
}

export interface ProviderSnapshot {
  providerId: string;
  plan: string | null;
  quotas: QuotaWindow[];
  valueMetrics: ValueMetric[];
  statusMetrics: StatusMetric[];
  notices: ProviderNotice[];
  usage: UsageHistory;
  warnings: string[];
  refreshedAt: string;
}

export type ProviderErrorKind =
  | 'authentication'
  | 'permission'
  | 'rateLimited'
  | 'network'
  | 'invalidResponse'
  | 'credentialStorage'
  | 'localData'
  | 'storage'
  | 'internal';

export interface ProviderViewState {
  snapshot: ProviderSnapshot | null;
  source: 'none' | 'cache' | 'live';
  refreshing: boolean;
  stale: boolean;
  error: string | null;
  errorKind: ProviderErrorKind | null;
  lastAttemptAt: string | null;
}

export interface UsageViewState {
  providers: Record<string, ProviderViewState>;
  lastFullRefreshAt?: string | null;
}

export type MetricSection = 'alwaysVisible' | 'onDemand';

export type MetricSource =
  | { kind: 'quota'; sourceId: string; sessionWindow: boolean }
  | { kind: 'quotaOrValue'; sourceId: string; sessionWindow: boolean }
  | { kind: 'value'; sourceId: string }
  | { kind: 'status'; sourceId: string }
  | { kind: 'usage'; period: 'today' | 'yesterday' | 'last30Days' }
  | { kind: 'trend' };

export interface TrayMetricDefinition {
  shortLabel: string;
  suffix: string | null;
}

export interface MetricDefinition {
  id: string;
  label: string;
  source: MetricSource;
  pinnable: boolean;
  defaultEnabled: boolean;
  defaultSection: MetricSection;
  defaultPinned: boolean;
  tray: TrayMetricDefinition | null;
}

export interface ProviderLink {
  label: string;
  url: string;
}

export type ApiKeyStatus = 'notSet' | 'fromEnvironment' | 'fromConfig' | 'saved' | 'overrideActive';

export interface ProviderApiKeyState {
  providerId: string;
  status: ApiKeyStatus;
}

export interface ApiKeyMutationOutcome extends ProviderApiKeyState {
  warning?: string;
}

export interface ProviderDefinition {
  id: string;
  displayName: string;
  shortName: string;
  fallbackEnabled: boolean;
  localUsageSourceNote: string | null;
  links: ProviderLink[];
  metrics: MetricDefinition[];
}

export interface ProviderSecondaryApiKey {
  providerId: string;
  label: string;
  description: string;
}

export interface ProviderCatalog {
  providers: ProviderDefinition[];
  apiKeyProviderIds?: string[];
  secondaryApiKeys?: ProviderSecondaryApiKey[];
}

export interface OpenRouterActivityRow {
  date: string;
  model: string;
  modelPermaslug: string;
  endpointId: string;
  providerName: string;
  requests: number;
  promptTokens: number;
  completionTokens: number;
  reasoningTokens: number;
  cachedTokens: number;
  costUsd: number;
  byokCostUsd: number;
}

export interface OpenRouterGeneration {
  id: string;
  createdAt: string;
  model: string;
  providerName?: string | null;
  promptTokens: number;
  completionTokens: number;
  reasoningTokens: number;
  cachedTokens: number;
  costUsd: number;
  byok: boolean;
  upstreamInferenceCostUsd?: number | null;
  webSearchCount: number;
}

export interface OpenRouterHistory {
  activity: OpenRouterActivityRow[];
  generations: OpenRouterGeneration[];
  warnings: string[];
  lastSyncedAt?: string | null;
}

export interface OpenRouterGenerationContent {
  id: string;
  prompt?: string | null;
  completion?: string | null;
  reasoning?: string | null;
  error?: string | null;
  available: boolean;
  message?: string | null;
}

export interface OpenRouterPricingOverride {
  minPromptTokens?: number | null;
  utcStart?: number | null;
  utcEnd?: number | null;
  utcDays?: string[];
  promptPerMillion?: number | null;
  completionPerMillion?: number | null;
  inputCacheReadPerMillion?: number | null;
  inputCacheWritePerMillion?: number | null;
  internalReasoningPerMillion?: number | null;
}

export interface OpenRouterModelPricing {
  promptPerMillion: number;
  completionPerMillion: number;
  inputCacheReadPerMillion?: number | null;
  inputCacheWritePerMillion?: number | null;
  internalReasoningPerMillion?: number | null;
  requestUsd: number;
  webSearchUsd?: number | null;
  overrides?: OpenRouterPricingOverride[];
}

export interface OpenRouterModelOption {
  id: string;
  name: string;
  contextLength?: number | null;
  pricing: OpenRouterModelPricing;
}

export interface OpenRouterGenerationCost {
  generationId: string;
  costUsd: number;
}

export interface OpenRouterActivityCost {
  date: string;
  model: string;
  endpointId: string;
  providerName: string;
  costUsd: number;
}

export interface OpenRouterModelEstimate {
  modelId: string;
  modelName: string;
  generationsTotalUsd: number;
  activityTotalUsd: number;
  generationCosts: OpenRouterGenerationCost[];
  activityCosts: OpenRouterActivityCost[];
  unpricedGenerations: number;
  unpricedActivityRows: number;
}

export interface MetricLayout {
  id: string;
  enabled: boolean;
  section: MetricSection;
  pinned: boolean;
}

export interface ProviderLayout {
  id: string;
  enabled: boolean;
  detected: boolean;
  expanded: boolean;
  metrics: MetricLayout[];
}

export interface NotificationPreferences {
  almostOut: boolean;
  cuttingItClose: boolean;
  willRunOut: boolean;
}

export interface AppSettings {
  schemaVersion: number;
  providers: ProviderLayout[];
  knownProviderIds: string[];
  providerNames: Record<string, string>;
  showTotalSpend: boolean;
  theme: 'system' | 'light' | 'dark';
  density: 'default' | 'compact';
  reduceAnimations: boolean;
  windowMode: 'popup' | 'floating';
  menuBarStyle: 'text' | 'bars';
  usageDisplay: 'used' | 'left';
  resetDisplay: 'countdown' | 'exact';
  timeFormat: 'system' | 'twelveHour' | 'twentyFourHour';
  alwaysShowPacing: boolean;
  launchAtLogin: boolean;
  autoCheckUpdates: boolean;
  dismissedUpdateVersion: string | null;
  lastUpdateCheckAt: string | null;
  globalShortcut: string | null;
  logLevel: 'error' | 'warn' | 'info' | 'debug';
  notifications: NotificationPreferences;
  totalSpendMetric: 'cost' | 'costPerMillion' | 'tokens';
  totalSpendPeriod: 'today' | 'yesterday' | 'last30Days';
  detectionNoticeDismissed: boolean;
}

export interface UpdateStatus {
  available: boolean;
  currentVersion: string;
  version: string | null;
  body: string | null;
  installable: boolean;
  releaseUrl: string;
}

export interface UpdateProgress {
  phase: 'downloading' | 'retrying' | 'installing';
  downloaded: number;
  total: number | null;
  percent: number | null;
}

export interface UpdateFailure {
  code: string;
  message: string;
  action: string;
  retryable: boolean;
}

export interface SettingsViewState {
  settings: AppSettings;
  settingsRevision: number;
  accountRevision: number;
  renamableProviderIds: string[];
  notificationPermission: 'granted' | 'denied' | 'prompt' | 'unavailable';
  integrationError: string | null;
  trayAvailable: boolean;
  platformSummary: string | null;
}

export interface BootstrapState {
  usage: UsageViewState;
  settings: SettingsViewState;
  catalog: ProviderCatalog;
}
