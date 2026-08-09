import { useEffect, useState, type FormEvent } from 'react'
import { api, ApiError, type AiSettings } from '../api'

const PROVIDER_ORDER = ['claude', 'codex', 'antigravity'] as const
type ProviderName = (typeof PROVIDER_ORDER)[number]

const PROVIDER_INFO: Record<ProviderName, { label: string; hint: string; badge?: string }> = {
  claude: {
    label: 'Claude Code',
    hint: 'Nutzt dein Claude-Pro/Max-Abo (claude login als Systembenutzer havenmail).',
  },
  codex: {
    label: 'Codex',
    hint: 'Nutzt dein ChatGPT-Plus-Abo (codex login --device-auth als Systembenutzer havenmail).',
  },
  antigravity: {
    label: 'Antigravity (Gemini-Ersatz)',
    hint: 'Nutzt deinen Google-Kontologin (agy login als Systembenutzer havenmail).',
    badge: 'Kontingent begrenzt',
  },
}

export default function AiSettingsPage() {
  const [settings, setSettings] = useState<AiSettings | null>(null)
  const [enabled, setEnabled] = useState<Record<ProviderName, boolean>>({
    claude: false,
    codex: false,
    antigravity: false,
  })
  const [priority, setPriority] = useState<ProviderName[]>([...PROVIDER_ORDER])
  const [timeoutSeconds, setTimeoutSeconds] = useState(45)
  const [error, setError] = useState<string | null>(null)
  const [forbidden, setForbidden] = useState(false)
  const [success, setSuccess] = useState(false)
  const [submitting, setSubmitting] = useState(false)

  useEffect(() => {
    api.aiSettings
      .get()
      .then((s) => {
        setSettings(s)
        setEnabled({
          claude: s.claude_enabled,
          codex: s.codex_enabled,
          antigravity: s.antigravity_enabled,
        })
        setPriority(s.provider_priority.filter((p): p is ProviderName => PROVIDER_ORDER.includes(p as ProviderName)))
        setTimeoutSeconds(s.timeout_seconds)
      })
      .catch((err: unknown) => {
        if (err instanceof ApiError && err.status === 403) {
          setForbidden(true)
        } else {
          setError('Einstellungen konnten nicht geladen werden.')
        }
      })
  }, [])

  function moveUp(index: number) {
    if (index === 0) return
    const next = [...priority]
    ;[next[index - 1], next[index]] = [next[index], next[index - 1]]
    setPriority(next)
  }

  function moveDown(index: number) {
    if (index === priority.length - 1) return
    const next = [...priority]
    ;[next[index], next[index + 1]] = [next[index + 1], next[index]]
    setPriority(next)
  }

  async function onSubmit(e: FormEvent) {
    e.preventDefault()
    setError(null)
    setSuccess(false)
    setSubmitting(true)
    try {
      const updated = await api.aiSettings.update({
        claude_enabled: enabled.claude,
        codex_enabled: enabled.codex,
        antigravity_enabled: enabled.antigravity,
        provider_priority: priority,
        timeout_seconds: timeoutSeconds,
      })
      setSettings(updated)
      setSuccess(true)
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Speichern fehlgeschlagen')
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <div>
      <h1>KI-Assistent</h1>
      {forbidden && (
        <div className="card">
          <p className="badge badge-not_ready">Nur für Administratoren mit vollem Systemzugriff sichtbar.</p>
        </div>
      )}
      {!forbidden && !settings && !error && (
        <div className="card">
          <p className="muted">Lädt…</p>
        </div>
      )}
      {!forbidden && settings && (
        <div className="card">
          <h2>Anbieter</h2>
          <p className="muted">
            Jeder Anbieter nutzt dein bestehendes Abo (kein API-Key, keine nutzungsbasierte
            Abrechnung) — dafür braucht jeder Anbieter vor dem Aktivieren einen einmaligen,
            interaktiven Login auf dem Server als Systembenutzer <code>havenmail</code> (siehe
            docs/architecture.md).
          </p>
          <form onSubmit={onSubmit}>
            {PROVIDER_ORDER.map((p) => (
              <label className="checkbox-field" key={p}>
                <input
                  type="checkbox"
                  checked={enabled[p]}
                  onChange={(e) => setEnabled({ ...enabled, [p]: e.target.checked })}
                />
                {PROVIDER_INFO[p].label}
                {PROVIDER_INFO[p].badge && (
                  <span className="badge badge-checking" style={{ marginLeft: '0.5rem' }}>
                    {PROVIDER_INFO[p].badge}
                  </span>
                )}
                <small style={{ display: 'block' }}>{PROVIDER_INFO[p].hint}</small>
              </label>
            ))}

            <h2>Fallback-Reihenfolge</h2>
            <p className="muted">
              Schlägt ein Anbieter fehl (nicht erreichbar, Kontingent erschöpft), wird
              automatisch der nächste versucht.
            </p>
            <ol style={{ paddingLeft: '1.25rem' }}>
              {priority.map((p, i) => (
                <li key={p} style={{ marginBottom: '0.4rem' }}>
                  {PROVIDER_INFO[p].label}
                  <button
                    type="button"
                    onClick={() => moveUp(i)}
                    disabled={i === 0}
                    style={{ marginLeft: '0.5rem' }}
                  >
                    ↑
                  </button>
                  <button
                    type="button"
                    onClick={() => moveDown(i)}
                    disabled={i === priority.length - 1}
                    style={{ marginLeft: '0.25rem' }}
                  >
                    ↓
                  </button>
                </li>
              ))}
            </ol>

            <h2>Timeout</h2>
            <label>
              Sekunden pro Anfrage
              <input
                type="number"
                min={5}
                max={180}
                value={timeoutSeconds}
                onChange={(e) => setTimeoutSeconds(Number(e.target.value))}
                required
              />
              <small>Zwischen 5 und 180 Sekunden.</small>
            </label>

            {error && (
              <p className="error" role="alert">
                {error}
              </p>
            )}
            {success && <p className="badge badge-ready">Gespeichert</p>}
            <button type="submit" disabled={submitting}>
              {submitting ? 'Speichere…' : 'Speichern'}
            </button>
          </form>
        </div>
      )}
    </div>
  )
}
