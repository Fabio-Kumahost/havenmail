//! KI-Diagnose-Assistent — "Mit KI erklären"-Buttons neben bereits
//! vorhandenen Diagnosedaten (siehe `havenmail_core::ai`). Ein einziger
//! POST-Endpunkt mit einem `type`-Discriminator statt fünf separaten
//! Routen, weil der Ablauf für jeden Typ identisch ist: RBAC prüfen →
//! zugrunde liegende Daten SERVER-SEITIG neu ermitteln (nie einen vom
//! Client mitgeschickten Datenblob übernehmen — das hält RBAC-Scoping und
//! Prompt-Injection-Eindämmung konsistent, siehe `havenmail_core::ai::prompt`)
//! → Prompt bauen → `havenmail_core::ai::explain` mit Fallback über die
//! konfigurierten Provider.
//!
//! Bewusst KEIN Audit-Log-Eintrag pro Aufruf (anders als
//! `ai_settings::update_settings`) — das hier ist ein Lesevorgang auf
//! bereits vorhandenen, selbst schon einsehbaren Diagnosedaten, keine
//! administrative Aktion; relevant ist nur das Kontingent (siehe
//! `AiRateLimiter`), nicht eine lückenlose Historie einzelner Fragen.

use crate::auth_extractor::AuthUser;
use crate::error::{ApiError, ApiResult};
use crate::routes::ai_settings::enabled_priority;
use crate::state::AppState;
use axum::{extract::State, Json};
use havenmail_core::ai::prompt::{self, AuditEntryForPrompt, RblExplainEntry, RspamdExplainInput};
use havenmail_core::rbac::Action;
use serde::{Deserialize, Serialize};
use sqlx::FromRow;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ExplainRequest {
    Dns {
        domain_id: Uuid,
    },
    /// Systemweit (eigene Server-IP), nicht domainbezogen — RBL-Daten
    /// kommen aus `notification_state` (befüllt von
    /// `havenmail-cli notify-check`), genau wie bei `system::system_status`.
    Rbl,
    Rspamd {
        range: Option<String>,
    },
    Fail2ban,
    AuditEntry {
        entry_id: Uuid,
    },
}

#[derive(Debug, Serialize)]
pub struct ExplainResponse {
    pub answered_by: &'static str,
    pub text: String,
    pub fallback_from: Vec<&'static str>,
}

pub async fn explain(
    State(state): State<AppState>,
    AuthUser(actor): AuthUser,
    Json(req): Json<ExplainRequest>,
) -> ApiResult<Json<ExplainResponse>> {
    // Günstigster Ablehnungspfad zuerst — vor jedem DB-Zugriff oder
    // Subprozess-Start (siehe rate_limit::AiRateLimiter-Doc-Kommentar).
    if state
        .ai_rate_limiter
        .check_and_record(actor.user_id)
        .is_err()
    {
        return Err(ApiError::TooManyAiRequests);
    }

    let prompt = build_prompt(&state, &actor, &req).await?;

    let ai_settings = crate::routes::ai_settings::fetch_settings(&state.db).await?;
    let priority = enabled_priority(&ai_settings);
    if priority.is_empty() {
        return Err(ApiError::BadRequest(
            "Kein KI-Anbieter aktiviert — siehe Einstellungen unter \"KI-Assistent\"".to_string(),
        ));
    }

    let mut cfg = (*state.ai_runtime).clone();
    cfg.timeout = std::time::Duration::from_secs(ai_settings.timeout_seconds.max(5) as u64);

    match havenmail_core::ai::explain(&prompt, &priority, &cfg).await {
        Ok(outcome) => Ok(Json(ExplainResponse {
            answered_by: outcome.answered_by.as_str(),
            text: outcome.text,
            fallback_from: outcome.fallback_from.iter().map(|p| p.as_str()).collect(),
        })),
        Err(failures) => {
            let detail = failures
                .iter()
                .map(|(p, e)| format!("{}: {e}", p.as_str()))
                .collect::<Vec<_>>()
                .join("; ");
            Err(ApiError::BadRequest(format!(
                "Alle aktivierten KI-Anbieter sind derzeit nicht erreichbar: {detail}"
            )))
        }
    }
}

/// Prüft die zum jeweiligen `ExplainRequest`-Typ passende Berechtigung
/// (dieselbe, die auch der zugrunde liegende Lese-Endpunkt verlangt) und
/// baut daraus den Prompt.
async fn build_prompt(
    state: &AppState,
    actor: &havenmail_core::rbac::Actor,
    req: &ExplainRequest,
) -> ApiResult<String> {
    match req {
        ExplainRequest::Dns { domain_id } => {
            if !actor.can(Action::ManageDomain, Some(*domain_id)) {
                return Err(ApiError::NotFound);
            }
            build_dns_prompt(state, *domain_id).await
        }
        ExplainRequest::Rbl => {
            if !actor.can(Action::ManageSystemSettings, None) {
                return Err(ApiError::Forbidden);
            }
            build_rbl_prompt(state).await
        }
        ExplainRequest::Rspamd { range } => {
            if !actor.can(Action::ManageSystemSettings, None) {
                return Err(ApiError::Forbidden);
            }
            build_rspamd_prompt(state, range.as_deref().unwrap_or("7d")).await
        }
        ExplainRequest::Fail2ban => {
            if !actor.can(Action::ManageSystemSettings, None) {
                return Err(ApiError::Forbidden);
            }
            build_fail2ban_prompt()
        }
        ExplainRequest::AuditEntry { entry_id } => {
            build_audit_prompt(state, actor, *entry_id).await
        }
    }
}

#[derive(Debug, FromRow)]
struct DomainNameRow {
    name: String,
    dkim_selector: String,
}

/// Führt exakt dieselben Prüfungen wie `dns::run_dns_check` erneut aus
/// (nicht dessen `fetch_domain_or_404`, die ist modul-privat) — bewusst
/// dupliziert statt exportiert, um `dns.rs` nicht wegen dieses neuen
/// Features öffentlich zu machen; beide Stellen fragen dieselben DB-
/// Spalten ab, ein künftiges Auseinanderlaufen wäre über einen Test in
/// beiden Modulen erkennbar.
async fn build_dns_prompt(state: &AppState, domain_id: Uuid) -> ApiResult<String> {
    let domain: DomainNameRow =
        sqlx::query_as("SELECT name, dkim_selector FROM domains WHERE id = $1")
            .bind(domain_id)
            .fetch_optional(&state.db)
            .await?
            .ok_or(ApiError::NotFound)?;

    let mut results = Vec::new();
    results.push(havenmail_core::dns_check::check_mx(&domain.name, &state.mail_hostname).await);
    results
        .push(havenmail_core::dns_check::check_txt_contains("SPF", &domain.name, "v=spf1").await);
    results.push(
        havenmail_core::dns_check::check_txt_contains(
            "DMARC",
            &format!("_dmarc.{}", domain.name),
            "v=DMARC1",
        )
        .await,
    );
    let dkim_active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM dkim_keys WHERE domain_id = $1 AND active = true)",
    )
    .bind(domain_id)
    .fetch_one(&state.db)
    .await?;
    if dkim_active {
        results.push(
            havenmail_core::dns_check::check_txt_contains(
                "DKIM",
                &format!("{}._domainkey.{}", domain.dkim_selector, domain.name),
                "v=DKIM1",
            )
            .await,
        );
    }

    Ok(prompt::explain_dns(&domain.name, &results))
}

async fn build_rbl_prompt(state: &AppState) -> ApiResult<String> {
    let rows: Vec<(String, String, Option<String>)> = sqlx::query_as(
        r#"
        SELECT substring(check_key from 5) as zone, status, message
        FROM notification_state
        WHERE check_key LIKE 'rbl:%'
        ORDER BY zone
        "#,
    )
    .fetch_all(&state.db)
    .await?;

    let entries: Vec<RblExplainEntry> = rows
        .into_iter()
        .map(|(zone, status, message)| RblExplainEntry {
            zone,
            status,
            message,
        })
        .collect();

    Ok(prompt::explain_rbl(&entries))
}

async fn build_rspamd_prompt(state: &AppState, range: &str) -> ApiResult<String> {
    let days = if range == "30d" { 30 } else { 7 };

    #[derive(Debug, FromRow)]
    struct Bounds {
        first_scanned: Option<i64>,
        last_scanned: Option<i64>,
        first_spam: Option<i64>,
        last_spam: Option<i64>,
        first_ham: Option<i64>,
        last_ham: Option<i64>,
        first_reject: Option<i64>,
        last_reject: Option<i64>,
    }
    // Erste/letzte kumulative Zählerstände im Zeitfenster statt einer
    // Reihe von Einzelpunkten (wie `system_metrics` fürs Chart) — für eine
    // Erklärung genügt der Gesamttrend, kein 15-Minuten-Raster.
    let bounds: Bounds = sqlx::query_as(
        r#"
        WITH windowed AS (
            SELECT rspamd_scanned, rspamd_spam_count, rspamd_ham_count, rspamd_action_reject
            FROM metrics_snapshots
            WHERE captured_at > now() - make_interval(days => $1)
            ORDER BY captured_at
        )
        SELECT
            (SELECT rspamd_scanned FROM windowed WHERE rspamd_scanned IS NOT NULL ORDER BY 1 ASC LIMIT 1) as first_scanned,
            (SELECT rspamd_scanned FROM windowed WHERE rspamd_scanned IS NOT NULL ORDER BY 1 DESC LIMIT 1) as last_scanned,
            (SELECT rspamd_spam_count FROM windowed WHERE rspamd_spam_count IS NOT NULL ORDER BY 1 ASC LIMIT 1) as first_spam,
            (SELECT rspamd_spam_count FROM windowed WHERE rspamd_spam_count IS NOT NULL ORDER BY 1 DESC LIMIT 1) as last_spam,
            (SELECT rspamd_ham_count FROM windowed WHERE rspamd_ham_count IS NOT NULL ORDER BY 1 ASC LIMIT 1) as first_ham,
            (SELECT rspamd_ham_count FROM windowed WHERE rspamd_ham_count IS NOT NULL ORDER BY 1 DESC LIMIT 1) as last_ham,
            (SELECT rspamd_action_reject FROM windowed WHERE rspamd_action_reject IS NOT NULL ORDER BY 1 ASC LIMIT 1) as first_reject,
            (SELECT rspamd_action_reject FROM windowed WHERE rspamd_action_reject IS NOT NULL ORDER BY 1 DESC LIMIT 1) as last_reject
        "#,
    )
    .bind(days)
    .fetch_one(&state.db)
    .await?;

    let delta = |first: Option<i64>, last: Option<i64>| match (first, last) {
        (Some(f), Some(l)) if l >= f => Some(l - f),
        _ => None,
    };

    #[derive(Debug, FromRow)]
    struct Thresholds {
        spam_greylist_score: f32,
        spam_add_header_score: f32,
        spam_reject_score: f32,
    }
    let thresholds: Thresholds = sqlx::query_as(
        "SELECT spam_greylist_score, spam_add_header_score, spam_reject_score FROM security_settings WHERE id = 1",
    )
    .fetch_one(&state.db)
    .await?;

    let input = RspamdExplainInput {
        range_label: range.to_string(),
        scanned_delta: delta(bounds.first_scanned, bounds.last_scanned),
        spam_delta: delta(bounds.first_spam, bounds.last_spam),
        ham_delta: delta(bounds.first_ham, bounds.last_ham),
        reject_delta: delta(bounds.first_reject, bounds.last_reject),
        greylist_score: thresholds.spam_greylist_score,
        add_header_score: thresholds.spam_add_header_score,
        reject_score: thresholds.spam_reject_score,
    };
    Ok(prompt::explain_rspamd(&input))
}

fn build_fail2ban_prompt() -> ApiResult<String> {
    let state_dir =
        std::env::var("HAVENMAIL_STATE_DIR").unwrap_or_else(|_| "/var/lib/havenmail".to_string());
    let path = format!("{state_dir}/fail2ban-status.json");
    let content = std::fs::read_to_string(&path).map_err(|e| {
        ApiError::BadRequest(format!(
            "Fail2Ban-Status noch nicht verfügbar (Timer lief evtl. noch nicht): {e}"
        ))
    })?;
    let status: havenmail_core::fail2ban::Fail2banStatus = serde_json::from_str(&content)
        .map_err(|e| ApiError::BadRequest(format!("Status-Datei beschädigt: {e}")))?;
    Ok(prompt::explain_fail2ban(&status))
}

async fn build_audit_prompt(
    state: &AppState,
    actor: &havenmail_core::rbac::Actor,
    entry_id: Uuid,
) -> ApiResult<String> {
    #[derive(Debug, FromRow)]
    struct AuditRow {
        action: String,
        target: String,
        domain_id: Option<Uuid>,
        before: Option<serde_json::Value>,
        after: Option<serde_json::Value>,
        ip: Option<String>,
        created_at: chrono::DateTime<chrono::Utc>,
    }

    let row: AuditRow = sqlx::query_as(
        "SELECT action, target, domain_id, before, after, host(ip) as ip, created_at \
         FROM audit_log WHERE id = $1",
    )
    .bind(entry_id)
    .fetch_optional(&state.db)
    .await?
    .ok_or(ApiError::NotFound)?;

    // Dieselbe Scope-Regel wie `audit::list_audit_log`: `can()` liefert für
    // SuperAdmin immer `true`, für DomainAdmin nur bei Übereinstimmung mit
    // der eigenen Domain, für User nie (siehe `rbac.rs`).
    if !actor.can(Action::ViewAuditLog, row.domain_id) {
        return Err(ApiError::NotFound);
    }

    let entry = AuditEntryForPrompt {
        action: row.action,
        target: row.target,
        ip: row.ip,
        before: row.before.map(|v| v.to_string()),
        after: row.after.map(|v| v.to_string()),
        created_at: row.created_at.to_rfc3339(),
    };
    Ok(prompt::explain_audit_entry(&entry))
}
