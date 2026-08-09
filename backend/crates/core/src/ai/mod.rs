//! KI-Diagnose-Assistent: reines Prompt-rein/Text-raus über CLI-
//! Subprozesse der drei vom Nutzer abonnierten KI-Anbieter (Claude Code,
//! Codex, Antigravity/Gemini) — bewusst KEIN API-Key-basierter Zugriff
//! (der Nutzer hat nur Abos, keine nutzungsbasierte Abrechnung gewollt)
//! und bewusst KEIN Tool-/Shell-/Dateizugriff für die CLIs selbst (siehe
//! `prompt.rs`-Doc-Kommentar für die Sicherheitsbegründung). Das Backend
//! sammelt alle Kontextdaten selbst (aus bereits vorhandenen
//! `dns_check`/`rbl_check`/`fail2ban`/Audit-Log-Lesern) und schickt sie als
//! einen einzigen, längenbegrenzten Text-Prompt.
//!
//! Kein `dyn Trait`/`async_trait` — wie der Rest dieser Crate
//! (`fail2ban.rs`, `mail_queue.rs`) sind das freie Funktionen pro Modul,
//! hier per `match` in `explain()` verdrahtet.

pub mod antigravity;
pub mod claude;
pub mod codex;
pub mod prompt;

use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Claude,
    Codex,
    Antigravity,
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Codex => "codex",
            Provider::Antigravity => "antigravity",
        }
    }

    /// Für `provider_priority`-Einträge aus der DB/API — bewusst strikt
    /// (kein Fallback auf einen Default), damit ein Tippfehler beim
    /// Speichern in `routes/ai_settings.rs` sofort als `BadRequest`
    /// auffällt statt still ignoriert zu werden.
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "claude" => Some(Provider::Claude),
            "codex" => Some(Provider::Codex),
            "antigravity" => Some(Provider::Antigravity),
            _ => None,
        }
    }
}

#[derive(Debug, thiserror::Error, Clone)]
pub enum AiError {
    #[error("Anbieter ist deaktiviert")]
    Disabled,
    #[error("Zeitüberschreitung nach {0}s")]
    Timeout(u64),
    #[error("Anbieter-CLI konnte nicht gestartet werden: {0}")]
    Spawn(String),
    #[error("Anbieter meldete einen Fehler (Auth/Kontingent/…): {0}")]
    Provider(String),
    #[error("Antwort des Anbieters konnte nicht gelesen werden: {0}")]
    Parse(String),
}

/// Installationsweite Infra-Config (Binärpfade, Timeout) — kommt aus
/// Env-Variablen (`HAVENMAIL_AI_*`, siehe `crates/api/src/main.rs`), NICHT
/// aus `ai_settings`: sie ändert sich nur bei einer Neuinstallation/
/// Provider-CLI-Migration, nicht zur Laufzeit über das Admin-Panel (das
/// steuert nur enabled/disabled + Reihenfolge, siehe
/// `routes/ai_settings.rs`).
#[derive(Debug, Clone)]
pub struct AiRuntimeConfig {
    pub claude_bin: String,
    pub codex_bin: String,
    pub antigravity_bin: String,
    pub timeout: Duration,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExplainOutcome {
    pub answered_by: Provider,
    pub text: String,
    /// Provider, die vor dem Erfolg fehlgeschlagen sind — für einen
    /// dezenten Hinweis im UI ("Claude nicht verfügbar, mit Codex
    /// beantwortet"), siehe `routes/ai_assistant.rs`.
    pub fallback_from: Vec<Provider>,
}

/// Versucht die Provider in `priority`-Reihenfolge (vom Aufrufer bereits
/// auf `*_enabled = true` gefiltert), bricht beim ersten Erfolg ab. Jeder
/// einzelne Aufruf läuft in `tokio::time::timeout` — anders als
/// `fail2ban.rs`/`mail_queue.rs`/`backup_run` (die keinen Subprozess-
/// Timeout kennen), weil diese CLIs bei Netzwerk-/Auth-/Rate-Limit-
/// Problemen unbegrenzt hängen können, statt (wie `postqueue`/
/// `fail2ban-client`) lokal und schnell zu antworten oder klar
/// fehlzuschlagen.
pub async fn explain(
    prompt: &str,
    priority: &[Provider],
    cfg: &AiRuntimeConfig,
) -> Result<ExplainOutcome, Vec<(Provider, AiError)>> {
    let mut failed = Vec::new();
    for &provider in priority {
        let result = match provider {
            Provider::Claude => claude::ask(&cfg.claude_bin, prompt, cfg.timeout).await,
            Provider::Codex => codex::ask(&cfg.codex_bin, prompt, cfg.timeout).await,
            Provider::Antigravity => {
                antigravity::ask(&cfg.antigravity_bin, prompt, cfg.timeout).await
            }
        };
        match result {
            Ok(text) => {
                return Ok(ExplainOutcome {
                    answered_by: provider,
                    text,
                    fallback_from: failed.into_iter().map(|(p, _)| p).collect(),
                })
            }
            Err(e) => {
                tracing::warn!(
                    provider = provider.as_str(),
                    error = %e,
                    "KI-Anbieter fehlgeschlagen, versuche nächsten"
                );
                failed.push((provider, e));
            }
        }
    }
    Err(failed)
}

/// Letzte Zeilen von stderr für eine Fehlermeldung — begrenzt, damit ein
/// unerwartet gesprächiger CLI-Fehlerausgabe nicht als Wall-of-Text im
/// Frontend/Audit-Log landet. Gemeinsam von allen drei Provider-Modulen
/// genutzt.
pub(crate) fn stderr_tail(stderr: &[u8]) -> String {
    const MAX_CHARS: usize = 500;
    let text = String::from_utf8_lossy(stderr);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return "(keine Fehlerausgabe)".to_string();
    }
    if trimmed.chars().count() > MAX_CHARS {
        let truncated: String = trimmed.chars().take(MAX_CHARS).collect();
        format!("{truncated}…")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_round_trips_through_as_str_and_parse() {
        for p in [Provider::Claude, Provider::Codex, Provider::Antigravity] {
            assert_eq!(Provider::parse(p.as_str()), Some(p));
        }
    }

    #[test]
    fn provider_parse_rejects_unknown_strings() {
        assert_eq!(Provider::parse("gemini"), None);
        assert_eq!(Provider::parse(""), None);
        assert_eq!(Provider::parse("Claude"), None); // Groß-/Kleinschreibung ist relevant
    }

    #[test]
    fn stderr_tail_reports_placeholder_for_empty_output() {
        assert_eq!(stderr_tail(b"   \n  "), "(keine Fehlerausgabe)");
    }

    #[test]
    fn stderr_tail_truncates_long_output() {
        let long = "x".repeat(1000);
        let result = stderr_tail(long.as_bytes());
        assert!(result.ends_with('…'));
        assert!(result.chars().count() < 600);
    }
}
