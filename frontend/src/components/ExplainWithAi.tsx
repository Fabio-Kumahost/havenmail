/**
 * Wiederverwendbarer "Mit KI erklären"-Button + Modal für den
 * KI-Diagnose-Assistenten (siehe backend/crates/core/src/ai). Bewusst
 * KEIN Streaming — Phase 1, passend zum Rest der Oberfläche, die
 * durchweg auf blockierende REST-Calls setzt (siehe SpamSettings.tsx,
 * Fail2Ban.tsx).
 *
 * Die Antwort wird ausschließlich als React-Text-Kind gerendert (React
 * escaped das standardmäßig, niemals `dangerouslySetInnerHTML`) — das ist
 * Teil der Prompt-Injection-Eindämmung des Features, siehe
 * `havenmail_core::ai::prompt`-Doc-Kommentar: die Antwort der KI darf nie
 * mehr als reiner, angezeigter Text sein.
 */
import { useState } from 'react'
import { api, ApiError, type ExplainRequest, type ExplainResponse } from '../api'

const PROVIDER_LABELS: Record<string, string> = {
  claude: 'Claude',
  codex: 'Codex',
  antigravity: 'Antigravity (Gemini)',
}

function providerLabel(name: string): string {
  return PROVIDER_LABELS[name] ?? name
}

export function ExplainWithAiButton({ request }: { request: ExplainRequest }) {
  const [open, setOpen] = useState(false)
  const [loading, setLoading] = useState(false)
  const [result, setResult] = useState<ExplainResponse | null>(null)
  const [error, setError] = useState<string | null>(null)

  async function onClick() {
    setOpen(true)
    setLoading(true)
    setError(null)
    setResult(null)
    try {
      setResult(await api.aiAssistant.explain(request))
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Anfrage fehlgeschlagen')
    } finally {
      setLoading(false)
    }
  }

  return (
    <>
      <button type="button" onClick={onClick}>
        Mit KI erklären
      </button>
      {open && (
        <div
          role="presentation"
          onClick={() => setOpen(false)}
          style={{
            position: 'fixed',
            inset: 0,
            background: 'rgba(0, 0, 0, 0.45)',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            zIndex: 100,
          }}
        >
          <div
            className="card"
            role="dialog"
            aria-modal="true"
            onClick={(e) => e.stopPropagation()}
            style={{ maxWidth: '32rem', width: '90%', maxHeight: '80vh', overflowY: 'auto' }}
          >
            <h2>KI-Erklärung</h2>
            {loading && <p className="muted">Frage läuft…</p>}
            {error && <p className="error">{error}</p>}
            {result && (
              <>
                <p style={{ whiteSpace: 'pre-wrap' }}>{result.text}</p>
                <p className="muted" style={{ fontSize: '0.85rem' }}>
                  Beantwortet von {providerLabel(result.answered_by)}
                  {result.fallback_from.length > 0 && (
                    <>
                      {' '}
                      (nach Fallback von{' '}
                      {result.fallback_from.map(providerLabel).join(', ')})
                    </>
                  )}
                </p>
              </>
            )}
            <button type="button" onClick={() => setOpen(false)} style={{ marginTop: '0.75rem' }}>
              Schließen
            </button>
          </div>
        </div>
      )}
    </>
  )
}
