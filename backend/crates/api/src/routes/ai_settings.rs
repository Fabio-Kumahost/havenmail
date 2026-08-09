//! KI-Diagnose-Assistent-Einstellungen (Admin-Panel "KI-Assistent"-Seite)
//! — nur `super_admin` (`Action::ManageSystemSettings`, wie
//! `security_settings.rs`). Postgres (`ai_settings`, Singleton-Zeile) ist
//! die Quelle der Wahrheit. Anders als `security_settings` gibt es hier
//! keine Konfigurationsdatei zu rendern/prüfen — reines DB-Feld, gelesen
//! von `routes/ai_assistant.rs` bei jedem "Mit KI erklären"-Aufruf.

use crate::auth_extractor::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use axum::{extract::State, http::HeaderMap, Json};
use havenmail_core::ai::Provider;
use havenmail_core::rbac::Action;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;

#[derive(Debug, Clone, FromRow, Serialize)]
pub struct AiSettings {
    pub claude_enabled: bool,
    pub codex_enabled: bool,
    pub antigravity_enabled: bool,
    pub provider_priority: Vec<String>,
    pub timeout_seconds: i32,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

const SELECT_COLUMNS: &str =
    "claude_enabled, codex_enabled, antigravity_enabled, provider_priority, timeout_seconds, updated_at";

/// `pub(crate)` statt privat — `routes/ai_assistant.rs::explain` liest
/// dieselbe Zeile, ohne das RBAC-Gate von `get_settings` (das Gate dort
/// gilt dem gesamten Endpunkt schon über den jeweils passenden
/// `Action`-Check pro Explain-Typ, nicht nochmal separat den Einstellungen).
pub(crate) async fn fetch_settings(pool: &sqlx::PgPool) -> ApiResult<AiSettings> {
    Ok(sqlx::query_as(&format!(
        "SELECT {SELECT_COLUMNS} FROM ai_settings WHERE id = 1"
    ))
    .fetch_one(pool)
    .await?)
}

/// Liest die aktiven, tatsächlich aufrufbaren Provider in konfigurierter
/// Fallback-Reihenfolge — gefiltert auf `*_enabled = true` und auf
/// gültige, bekannte Provider-Namen (ein ungültiger Eintrag kann hier
/// eigentlich nicht mehr vorkommen, da `update_settings` das beim
/// Schreiben bereits verhindert, wird hier defensiv trotzdem übersprungen
/// statt den ganzen Aufruf scheitern zu lassen). Von
/// `routes/ai_assistant.rs` genutzt.
pub(crate) fn enabled_priority(settings: &AiSettings) -> Vec<Provider> {
    settings
        .provider_priority
        .iter()
        .filter_map(|s| Provider::parse(s))
        .filter(|p| match p {
            Provider::Claude => settings.claude_enabled,
            Provider::Codex => settings.codex_enabled,
            Provider::Antigravity => settings.antigravity_enabled,
        })
        .collect()
}

pub async fn get_settings(
    State(state): State<AppState>,
    AuthUser(actor): AuthUser,
) -> ApiResult<Json<AiSettings>> {
    if !actor.can(Action::ManageSystemSettings, None) {
        return Err(ApiError::Forbidden);
    }
    Ok(Json(fetch_settings(&state.db).await?))
}

#[derive(Debug, Deserialize)]
pub struct UpdateAiSettingsRequest {
    pub claude_enabled: Option<bool>,
    pub codex_enabled: Option<bool>,
    pub antigravity_enabled: Option<bool>,
    pub provider_priority: Option<Vec<String>>,
    pub timeout_seconds: Option<i32>,
}

pub async fn update_settings(
    State(state): State<AppState>,
    AuthUser(actor): AuthUser,
    headers: HeaderMap,
    Json(req): Json<UpdateAiSettingsRequest>,
) -> ApiResult<Json<AiSettings>> {
    if !actor.can(Action::ManageSystemSettings, None) {
        return Err(ApiError::Forbidden);
    }
    let current = fetch_settings(&state.db).await?;

    let priority = req
        .provider_priority
        .unwrap_or_else(|| current.provider_priority.clone());
    validate_priority(&priority)?;

    if let Some(timeout) = req.timeout_seconds {
        if !(5..=180).contains(&timeout) {
            return Err(ApiError::BadRequest(
                "timeout_seconds muss zwischen 5 und 180 liegen".to_string(),
            ));
        }
    }

    let updated: AiSettings = sqlx::query_as(&format!(
        r#"
        UPDATE ai_settings SET
            claude_enabled = $1, codex_enabled = $2, antigravity_enabled = $3,
            provider_priority = $4, timeout_seconds = $5,
            updated_at = now(), updated_by = $6
        WHERE id = 1
        RETURNING {SELECT_COLUMNS}
        "#
    ))
    .bind(req.claude_enabled.unwrap_or(current.claude_enabled))
    .bind(req.codex_enabled.unwrap_or(current.codex_enabled))
    .bind(
        req.antigravity_enabled
            .unwrap_or(current.antigravity_enabled),
    )
    .bind(&priority)
    .bind(req.timeout_seconds.unwrap_or(current.timeout_seconds))
    .bind(actor.user_id)
    .fetch_one(&state.db)
    .await?;

    crate::audit_log::log(
        &state,
        &actor,
        &headers,
        "ai_settings.update",
        "ai_settings",
        None,
        serde_json::to_value(&current).ok(),
        serde_json::to_value(&updated).ok(),
    )
    .await;

    Ok(Json(updated))
}

/// Postgres' `check`-Constraint kann keine Array-Werte gegen eine feste
/// Namensliste validieren — passiert daher hier: jeder Eintrag muss ein
/// bekannter Provider-Name sein (`Provider::parse`), keine Duplikate.
fn validate_priority(priority: &[String]) -> ApiResult<()> {
    if priority.is_empty() {
        return Err(ApiError::BadRequest(
            "provider_priority darf nicht leer sein".to_string(),
        ));
    }
    let mut seen = std::collections::HashSet::new();
    for name in priority {
        if Provider::parse(name).is_none() {
            return Err(ApiError::BadRequest(format!(
                "unbekannter Provider in provider_priority: {name}"
            )));
        }
        if !seen.insert(name.as_str()) {
            return Err(ApiError::BadRequest(format!(
                "provider_priority enthält {name} mehrfach"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_priority_accepts_known_providers_without_duplicates() {
        assert!(validate_priority(&[
            "claude".to_string(),
            "codex".to_string(),
            "antigravity".to_string()
        ])
        .is_ok());
    }

    #[test]
    fn validate_priority_rejects_unknown_provider() {
        assert!(validate_priority(&["gemini".to_string()]).is_err());
    }

    #[test]
    fn validate_priority_rejects_duplicates() {
        assert!(validate_priority(&["claude".to_string(), "claude".to_string()]).is_err());
    }

    #[test]
    fn validate_priority_rejects_empty() {
        assert!(validate_priority(&[]).is_err());
    }

    #[test]
    fn enabled_priority_filters_out_disabled_and_unknown_providers() {
        let settings = AiSettings {
            claude_enabled: true,
            codex_enabled: false,
            antigravity_enabled: true,
            provider_priority: vec![
                "claude".to_string(),
                "codex".to_string(),
                "antigravity".to_string(),
            ],
            timeout_seconds: 45,
            updated_at: chrono::Utc::now(),
        };
        let result = enabled_priority(&settings);
        assert_eq!(result, vec![Provider::Claude, Provider::Antigravity]);
    }
}
