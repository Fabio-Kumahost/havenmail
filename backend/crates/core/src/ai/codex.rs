//! Codex CLI als Provider: `codex exec "<prompt>"`.
//!
//! Auth via einmaligem `codex login --device-auth` (funktioniert ganz
//! ohne Browser auf dem Server selbst — Login-Link wird auf einem
//! anderen Gerät geöffnet), nutzt das ChatGPT-Plus-Abo. Cache liegt unter
//! `~/.codex/auth.json` des Prozess-Users (`havenmail`, `$HOME=
//! /var/lib/havenmail`), Token refresht automatisch bei aktiver Nutzung.
//!
//! Anders als Claude Code gibt es (Stand der Doku zum Planungszeitpunkt)
//! kein dokumentiertes `--output-format json` für `codex exec` — stdout
//! wird daher als Klartext behandelt (getrimmt), analog zum
//! "letzte-Zeile-von-stdout"-Muster in `backup_run`
//! (`crates/cli/src/main.rs`). Das exakte Ausgabeformat MUSS live gegen
//! die installierte Version verifiziert werden, bevor darauf vertraut wird.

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
