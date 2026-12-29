use std::sync::Arc;

use tauri::State;

use crate::{
    models::{
        OpenRouterGenerationContent, OpenRouterHistory, OpenRouterModelEstimate,
        OpenRouterModelOption,
    },
    providers::openrouter::OpenRouterHistoryService,
};

fn history_error(error: crate::providers::openrouter::OpenRouterHistoryError) -> String {
    error.to_string()
}

#[tauri::command]
pub fn get_openrouter_history(
    service: State<'_, Arc<OpenRouterHistoryService>>,
) -> Result<OpenRouterHistory, String> {
    service.load_history().map_err(history_error)
}

#[tauri::command]
pub async fn refresh_openrouter_history(
    service: State<'_, Arc<OpenRouterHistoryService>>,
) -> Result<OpenRouterHistory, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || service.refresh_history().map_err(history_error))
        .await
        .map_err(|_| "OpenRouter history refresh stopped unexpectedly.".to_owned())?
}

#[tauri::command]
pub async fn get_openrouter_models(
    service: State<'_, Arc<OpenRouterHistoryService>>,
) -> Result<Vec<OpenRouterModelOption>, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.load_or_refresh_models().map_err(history_error)
    })
    .await
    .map_err(|_| "OpenRouter model pricing could not be loaded.".to_owned())?
}

#[tauri::command]
pub async fn estimate_openrouter_costs(
    service: State<'_, Arc<OpenRouterHistoryService>>,
    model_ids: Vec<String>,
) -> Result<Vec<OpenRouterModelEstimate>, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service.estimate_costs(&model_ids).map_err(history_error)
    })
    .await
    .map_err(|_| "OpenRouter pricing estimates could not be calculated.".to_owned())?
}

#[tauri::command]
pub async fn get_openrouter_generation_content(
    service: State<'_, Arc<OpenRouterHistoryService>>,
    generation_id: String,
) -> Result<OpenRouterGenerationContent, String> {
    let service = service.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        service
            .generation_content(&generation_id)
            .map_err(history_error)
    })
    .await
    .map_err(|_| "OpenRouter prompt content could not be loaded.".to_owned())?
}
