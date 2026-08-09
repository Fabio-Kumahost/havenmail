//! Claude Code CLI als Provider: `claude -p "<prompt>" --output-format json`.
//!
//! Bewusst OHNE `--bare` — Bare-Modus verlangt `ANTHROPIC_API_KEY` statt
//! der Abo-Anmeldung (siehe code.claude.com/docs/en/headless, Stand
//! 09.08.2026), genau das will der Nutzer nicht (nur Pro/Max-Abo, keine
//! nutzungsbasierte Abrechnung). Auth kommt entweder aus
//! `CLAUDE_CODE_OAUTH_TOKEN` (falls in `havenmail.env` gesetzt) oder aus
//! dem `~/.claude`-Cache des Prozess-Users — hier `havenmail`, dessen
//! `$HOME` bereits `/var/lib/havenmail` ist (siehe
//! `scripts/lib/common.sh`), ein einmaliges `claude login` als dieser User
//! genügt also (siehe docs/architecture.md, Runbook).
//!
//! Bewusst KEIN Tool-/Dateizugriff: kein `--dangerously-skip-permissions`,
//! keine `--mcp-config`. Der Prompt ist reiner Text, die Antwort ist reiner
//! Text — das ist die eigentliche Sicherheitsgrenze dieses Features (siehe
//! `ai/prompt.rs`).

use super::{stderr_tail, AiError};
use std::time::Duration;

pub async fn ask(binary: &str, prompt: &str, timeout: Duration) -> Result<String, AiError> {
    let fut = tokio::process::Command::new(binary)
        .arg("-p")
        .arg(prompt)
        .args(["--output-format", "json"])
        // Verhindert, dass eine versehentlich in der Umgebung gesetzte
        // ANTHROPIC_API_KEY-Variable den Abo-Login-Pfad umgeht und
        // stattdessen nutzungsbasiert gegen die Anthropic-API abrechnet.
        .env_remove("ANTHROPIC_API_KEY")
        .kill_on_drop(true)
        .output();

    let output = tokio::time::timeout(timeout, fut)
        .await
        .map_err(|_| AiError::Timeout(timeout.as_secs()))?
        .map_err(|e| AiError::Spawn(e.to_string()))?;

    if !output.status.success() {
        return Err(AiError::Provider(stderr_tail(&output.stderr)));
    }

    // Exaktes JSON-Antwortfeld muss live gegen die installierte
    // `claude`-Version verifiziert werden (siehe Testplan in
    // docs/architecture.md) — Stand der Doku zum Planungszeitpunkt ist
    // `result`, aber das ist NICHT ungeprüft zu übernehmen.
    let json: serde_json::Value =
        serde_json::from_slice(&output.stdout).map_err(|e| AiError::Parse(e.to_string()))?;
    json.get("result")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| AiError::Parse("kein 'result'-Feld in der Antwort".to_string()))
}
