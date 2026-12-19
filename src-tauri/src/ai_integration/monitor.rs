//! Consulta o serviço uma vez por segundo enquanto houver algo conectado. Só
//! este laço emite `ai-overview-changed`, para os eventos saírem em ordem.

use std::sync::atomic::Ordering;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

use super::client::AiClient;
use super::connect::{self, Registry};
use super::keys::{self, Keyring, Vault};
use super::overview::{self, Notifier};
use super::types::{AiOverview, ServiceStatus};
use super::AiShared;
use crate::commands::ACTIVITY_PORT;
use crate::Shared;

const EVENT: &str = "ai-overview-changed";

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

/// O estado atual. Sem nada conectado, o serviço nem é chamado.
pub(super) async fn current(client: &AiClient, registry: &Registry) -> AiOverview {
    let fetched = if registry.targets.is_empty() {
        Err(ServiceStatus::Offline)
    } else {
        let key = Keyring.get(keys::APP_KEY).ok().flatten();
        client.state(key.as_deref()).await
    };
    overview::build(registry, fetched, now())
}

/// Com a lista estragada, o widget fica desligado; o erro aparece em Configurações.
pub(super) fn registry() -> Registry {
    super::env(&Keyring)
        .and_then(|env| connect::load_registry(&env.registry))
        .unwrap_or_default()
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let client = AiClient::new(ACTIVITY_PORT);
        let mut notifier = Notifier::default();
        let mut last: Option<AiOverview> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let shared = app.state::<AiShared>();
            let registry = registry();
            if registry.targets.is_empty() {
                // Um último evento, para o widget não ficar com o estado antigo.
                if shared.announced_enabled.swap(false, Ordering::SeqCst) {
                    let _ = app.emit(EVENT, overview::build(&registry, Err(ServiceStatus::Offline), now()));
                }
                notifier = Notifier::default();
                last = None;
                continue;
            }
            let overview = current(&client, &registry).await;
            shared.announced_enabled.store(true, Ordering::SeqCst);
            let comparable = overview::comparable(&overview);
            if last.as_ref() != Some(&comparable) {
                let _ = app.emit(EVENT, overview.clone());
                last = Some(comparable);
            }
            let (needs_you, done) = {
                let state = app.state::<Shared>();
                let config = &state.lock().config;
                (config.ai_notify_needs_you, config.ai_notify_done)
            };
            for notice in notifier.observe(&overview, needs_you, done) {
                crate::notify(&app, &notice.title, &notice.body);
            }
        }
    });
}
