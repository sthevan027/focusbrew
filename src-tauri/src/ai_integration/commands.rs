//! Os comandos que o front chama (brief da Fase 1b, seção 4).

use std::sync::atomic::Ordering;

use serde_json::Value;
use tauri::{AppHandle, Manager, State};

use super::client::AiClient;
use super::connect::{self, Env};
use super::keys::{self, Keyring, Vault};
use super::types::{AiOverview, ConnectPreview, IntegrationStatus, ServiceStatus, Target};
use super::{monitor, AiShared};
use crate::commands::ACTIVITY_PORT;

/// Fora da linha principal: mexe em disco, no cofre e chama o Git.
async fn blocking<T: Send + 'static>(
    app: AppHandle,
    work: impl FnOnce(&Env) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<AiShared>();
        let _one_at_a_time = shared.changing.lock().unwrap_or_else(|e| e.into_inner());
        work(&super::env(&Keyring)?)
    })
    .await
    .map_err(|_| "A operação foi interrompida.".to_string())?
}

#[tauri::command]
pub async fn get_ai_overview(shared: State<'_, AiShared>) -> Result<AiOverview, String> {
    let overview = monitor::current(&AiClient::new(ACTIVITY_PORT), &monitor::registry()).await;
    if overview.enabled {
        shared.announced_enabled.store(true, Ordering::SeqCst);
    }
    Ok(overview)
}

#[tauri::command]
pub async fn get_ai_report(from: Option<String>, to: Option<String>) -> Result<Value, String> {
    let (from, to) = crate::commands::report_period(from, to)?;
    let key = Keyring.get(keys::APP_KEY)?;
    AiClient::new(ACTIVITY_PORT)
        .report(key.as_deref(), &from.to_rfc3339(), &to.to_rfc3339())
        .await
        .map_err(|status| {
            match status {
                ServiceStatus::PortInUse => "Outro programa está usando a porta do serviço do focusbrew.",
                ServiceStatus::Unauthorized => "O serviço recusou a chave. Conecte o Claude Code em Configurações.",
                _ => "O serviço do focusbrew não está respondendo.",
            }
            .to_string()
        })
}

#[tauri::command]
pub async fn ai_integration_status(app: AppHandle) -> Result<IntegrationStatus, String> {
    blocking(app, |env| Ok(connect::status(env))).await
}

#[tauri::command]
pub async fn ai_preview_connect(target: Target, app: AppHandle) -> Result<ConnectPreview, String> {
    blocking(app, move |env| connect::preview(env, &target)).await
}

#[tauri::command]
pub async fn ai_connect(target: Target, label: Option<String>, app: AppHandle) -> Result<IntegrationStatus, String> {
    blocking(app, move |env| {
        connect::connect(env, &target, label)?;
        Ok(connect::status(env))
    })
    .await
}

#[tauri::command]
pub async fn ai_disconnect(target: Target, app: AppHandle) -> Result<IntegrationStatus, String> {
    blocking(app, move |env| {
        connect::disconnect(env, &target)?;
        Ok(connect::status(env))
    })
    .await
}
