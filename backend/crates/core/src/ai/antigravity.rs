//! Antigravity CLI (`agy`) als Provider — Googles Ersatz für die klassische
//! Gemini CLI, deren abo-basierter Zugang am 18.06.2026 eingestellt wurde.
//! Funktioniert mit normalem Google-Kontologin (kostenlos, kein API-Key),
//! aber mit spürbar kleinerem Kontingent als die frühere Gemini CLI — wird
//! daher bewusst als dritter, "best effort"-Provider eingeplant (im
//! Admin-Panel entsprechend markiert, siehe `AiSettings.tsx`).
//!
//! Implementierung analog `codex.rs` (Klartext-stdout, kein
//! `--output-format`-Äquivalent dokumentiert). Jeder Kontingent-/Rate-
//! Limit-Fehler wird zu `AiError::Provider(...)` gemappt, damit
//! `ai::explain`s Fallback-Schleife sauber zum nächsten Provider
//! weiterspringt — dieser Provider soll routinemäßig mal fehlschlagen
//! dürfen, ohne dass das als Bug behandelt wird.

use super::{stderr_tail, AiError};
use std::time::Duration;

pub async fn ask(binary: &str, prompt: &str, timeout: Duration) -> Result<String, AiError> {
    let fut = tokio::process::Command::new(binary)
        .arg("exec")
        .arg(prompt)
        .kill_on_drop(true)
        .output();

    let output = tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| AiError::Timeout(timeout.as_secs()))?
        .map_err(|e| AiError::Spawn(e.to_string()))?;

    if !output.status.success() {
        return Err(AiError::Provider(stderr_tail(&output.stderr)));
    }

    let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if text.is_empty() {
        return Err(AiError::Parse("leere Antwort".to_string()));
    }
    Ok(text)
}
