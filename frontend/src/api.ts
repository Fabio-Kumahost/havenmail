/**
 * Havenmail Admin-Oberfläche — API-Client.
 *
 * Tokens liegen in sessionStorage (nicht localStorage): übersteht einen
 * Seiten-Reload, wird aber beim Schließen des Tabs/Browsers gelöscht.
 * Ursprünglich rein In-Memory gehalten ("um XSS-Exfiltration zu
 * erschweren") — das bedeutete aber, dass jeder Reload sofort ausgeloggt
 * hat, da die Modul-Variablen beim Neuladen der Seite verloren gehen und
 * RequireAuth ohne Tokens sofort zu /login umleitet. sessionStorage ist
 * derselbe Kompromiss, den die meisten SPAs eingehen (XSS könnte die
 * Tokens theoretisch auslesen, dasselbe Risiko wie bei localStorage) —
 * ein echtes HttpOnly-Cookie für den Refresh-Token wäre sicherer, bräuchte
 * aber Backend-/Reverse-Proxy-Änderungen und ist hier bewusst nicht
 * mitgemacht worden, um den Scope dieses Fixes klein zu halten.
 */

const API_BASE = import.meta.env.VITE_HAVENMAIL_API_URL ?? 'http://127.0.0.1:8080'

const ACCESS_TOKEN_KEY = 'havenmail_access_token'
const REFRESH_TOKEN_KEY = 'havenmail_refresh_token'

let accessToken: string | null = sessionStorage.getItem(ACCESS_TOKEN_KEY)
let refreshToken: string | null = sessionStorage.getItem(REFRESH_TOKEN_KEY)

export function setTokens(access: string, refresh: string) {
  accessToken = access
  refreshToken = refresh
  sessionStorage.setItem(ACCESS_TOKEN_KEY, access)
  sessionStorage.setItem(REFRESH_TOKEN_KEY, refresh)
}

export function clearTokens() {
  accessToken = null
  refreshToken = null
  sessionStorage.removeItem(ACCESS_TOKEN_KEY)
  sessionStorage.removeItem(REFRESH_TOKEN_KEY)
}

export function isAuthenticated() {
  return accessToken !== null
}

class ApiError extends Error {
  status: number
  constructor(status: number, message: string) {
    super(message)
    this.status = status
  }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { 'content-type': 'application/json' }
  if (accessToken) headers.authorization = `Bearer ${accessToken}`

  let res = await fetch(`${API_BASE}${path}`, {
    method,
    headers,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  })

  if (res.status === 401 && refreshToken && path !== '/api/v1/auth/refresh') {
    const refreshed = await tryRefresh()
    if (refreshed) {
      headers.authorization = `Bearer ${accessToken}`
      res = await fetch(`${API_BASE}${path}`, {
        method,
        headers,
        body: body !== undefined ? JSON.stringify(body) : undefined,
      })
    }
  }

  const data = await res.json().catch(() => null)
  if (!res.ok) {
    throw new ApiError(res.status, data?.error ?? `HTTP ${res.status}`)
  }
  return data as T
}

/** Vom Login-Formular ungenutzt — signalisiert AuthContext, dass die
 *  Sitzung serverseitig für tot erklärt wurde (abgelaufener/widerrufener
 *  Refresh-Token), damit sie den React-`loggedIn`-State nachzieht und
 *  RequireAuth zu /login umleitet. api.ts selbst kennt AuthContext nicht
 *  (kein Hook, reines Modul) — ein DOM-Event ist die einfachste
 *  Entkopplung, ganz ohne Callback-Registrierung von außen. */
export const AUTH_EXPIRED_EVENT = 'havenmail:auth-expired'

// Mehrere Requests, deren Access-Token gleichzeitig abgelaufen ist (z. B.
// eine Seite, die beim Mount mehrere API-Aufrufe parallel feuert), würden
// sonst alle gleichzeitig tryRefresh() aufrufen. Der Refresh-Token wird
// serverseitig beim ersten erfolgreichen Refresh rotiert/invalidiert
// (routes/auth.rs) — jeder weitere parallele Refresh-Versuch mit dem alten
// Token schlägt dann fälschlich fehl, obwohl die Sitzung gerade erst
// erneuert wurde. Ein geteiltes In-Flight-Promise sorgt dafür, dass alle
// gleichzeitigen Aufrufer auf denselben (einzigen) Refresh warten.
let refreshInFlight: Promise<boolean> | null = null

function tryRefresh(): Promise<boolean> {
  if (!refreshInFlight) {
    refreshInFlight = doRefresh().finally(() => {
      refreshInFlight = null
    })
  }
  return refreshInFlight
}

async function doRefresh(): Promise<boolean> {
  try {
    const res = await fetch(`${API_BASE}/api/v1/auth/refresh`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ refresh_token: refreshToken }),
    })
    if (!res.ok) {
      // Server lehnt den Refresh-Token explizit ab (abgelaufen/widerrufen) —
      // anders als ein Netzwerkfehler unten (transient, könnte beim
      // nächsten Versuch klappen) ist die Sitzung damit endgültig tot.
      clearTokens()
      window.dispatchEvent(new Event(AUTH_EXPIRED_EVENT))
      return false
    }
    const data = await res.json()
    setTokens(data.access_token, data.refresh_token)
    return true
  } catch {
    return false
  }
}

/**
 * CSV-Export ist keine JSON-Antwort — request<T>() (JSON-Parsing) passt
 * hier nicht, daher ein eigener Fetch mit demselben Bearer-Header.
 */
async function fetchExportCsv(domainId: string): Promise<string> {
  const res = await fetch(`${API_BASE}/api/v1/domains/${domainId}/users/export`, {
    headers: accessToken ? { authorization: `Bearer ${accessToken}` } : {},
  })
  if (!res.ok) {
    const body = await res.json().catch(() => null)
    throw new ApiError(res.status, body?.error ?? `HTTP ${res.status}`)
  }
  return res.text()
}

export interface TokenResponse {
  access_token: string
  refresh_token: string
}

export interface Domain {
  id: string
  name: string
  is_active: boolean
  catch_all_enabled: boolean
  catch_all_target: string | null
  quota_bytes: number | null
  ratelimit_per_hour_override: number | null
  ratelimit_burst_override: number | null
  created_at: string
}

export type SearchResult =
  | { kind: 'domain'; domain_id: string; domain_name: string }
  | { kind: 'user'; user_id: string; domain_id: string; domain_name: string; local_part: string }

export interface DomainOverviewEntry {
  id: string
  name: string
  is_active: boolean
  user_count: number
  quota_bytes: number | null
  storage_bytes: number | null
}

export interface User {
  id: string
  domain_id: string
  local_part: string
  role: string
  quota_bytes: number | null
  is_active: boolean
  created_at: string
}

export interface UserStorage {
  id: string
  bytes: number | null
}

/** Domänenübergreifende Nutzerliste, siehe routes/users.rs::list_all_users
 *  (super_admin-only). */
export interface UserWithDomain extends User {
  domain_name: string
}

export interface ImportRowError {
  row: number
  local_part: string
  message: string
}

export interface ImportResponse {
  created: User[]
  errors: ImportRowError[]
}

export interface Alias {
  id: string
  domain_id: string
  source: string
  destinations: string[]
  is_active: boolean
}

/** Siehe routes/forwards.rs — Weiterleitung mit Mail-Loop-Schutz. */
export interface Forward {
  id: string
  user_id: string
  target_address: string
  keep_copy: boolean
  is_active: boolean
}

/** Siehe routes/distribution_lists.rs. */
export interface DistributionList {
  id: string
  domain_id: string
  address: string
  members: string[]
}

export interface DnsEntry {
  record_type: string
  name: string
  value: string
}

export interface DnsRecommendations {
  mx: DnsEntry
  spf: DnsEntry
  dkim: DnsEntry | null
  dmarc: DnsEntry
}

export interface DnsCheckResult {
  record_type: string
  expected: string
  actual: string | null
  status: 'ok' | 'missing' | 'mismatch'
}

export interface DkimKeyEntry {
  selector: string
  active: boolean
  created_at: string
}

export interface GeneratedDkimKey {
  selector: string
  dns_record_name: string
  dns_record_value: string
  active: boolean
}

export interface ServiceStatus {
  unit: string
  active: boolean
  detail: string
}

export interface TlsStatus {
  expires_at: string
  days_remaining: number | null
}

export interface RblStatusEntry {
  zone: string
  status: 'ok' | 'problem'
  message: string | null
  updated_at: string
}

export interface SystemStatus {
  database: boolean
  services: ServiceStatus[]
  tls: TlsStatus | null
  rbl: RblStatusEntry[]
}

export interface AuditLogEntry {
  id: string
  seq: number
  actor_id: string | null
  action: string
  target: string
  domain_id: string | null
  before: unknown
  after: unknown
  ip: string | null
  created_at: string
}

export interface BrandingSettings {
  product_name: string
  logo_url: string | null
  accent_color: string | null
}

export interface VacationResponder {
  enabled: boolean
  subject: string
  message: string
  start_date: string | null
  end_date: string | null
  updated_at: string
}

export interface SecuritySettings {
  spam_greylist_score: number
  spam_add_header_score: number
  spam_reject_score: number
  dmarc_enabled: boolean
  ratelimit_enabled: boolean
  ratelimit_per_hour: number
  ratelimit_burst: number
  antivirus_enabled: boolean
  antivirus_action: 'reject' | 'add_header' | 'no_action'
  antivirus_max_size_mb: number
  min_password_length: number
  webhook_url: string | null
  webhook_enabled: boolean
  updated_at: string
}

export interface MetricsPoint {
  captured_at: string
  spam_delta: number | null
  ham_delta: number | null
  scanned_delta: number | null
  reject_delta: number | null
  virus_detected: number | null
  mail_queue_size: number | null
  disk_used_percent: number | null
  mail_sent: number | null
  mail_received: number | null
}

export interface QueueRecipient {
  address: string
  delay_reason: string | null
}

export interface QueueEntry {
  queue_id: string
  queue_name: string
  arrival_time: string
  message_size: number
  sender: string
  recipients: QueueRecipient[]
}

export interface JailStatus {
  name: string
  banned: string[]
}

export interface Fail2banStatus {
  updated_at: string
  jails: JailStatus[]
}

export interface TotpRequired {
  totp_required: true
}

export type LoginResult = TokenResponse | TotpRequired

export function isTotpRequired(result: LoginResult): result is TotpRequired {
  return 'totp_required' in result
}

export interface TotpStatus {
  enabled: boolean
}

export interface TotpEnrollment {
  secret: string
  otpauth_uri: string
}

export interface SessionEntry {
  id: string
  ip: string | null
  user_agent: string | null
  created_at: string
  is_current: boolean
}

export interface ApiTokenEntry {
  id: string
  scopes: string[]
  expires_at: string | null
  created_at: string
}

export interface CreatedApiToken {
  id: string
  token: string
  scopes: string[]
  expires_at: string | null
}

export interface BackupHistoryEntry {
  filename: string
  size_bytes: number
  created_at: string
}

export interface BackupLastRun {
  status: 'success' | 'failed'
  ran_at: string
  archive?: string
  error?: string
}

export interface BackupStatus {
  last_run: BackupLastRun | null
  history: BackupHistoryEntry[]
}

export interface AiSettings {
  claude_enabled: boolean
  codex_enabled: boolean
  antigravity_enabled: boolean
  provider_priority: string[]
  timeout_seconds: number
  updated_at: string
}

/** Muss mit dem `#[serde(tag = "type")]`-Discriminator in
 * `routes/ai_assistant.rs::ExplainRequest` übereinstimmen. */
export type ExplainRequest =
  | { type: 'dns'; domain_id: string }
  | { type: 'rbl' }
  | { type: 'rspamd'; range?: '7d' | '30d' }
  | { type: 'fail2ban' }
  | { type: 'audit_entry'; entry_id: string }

export interface ExplainResponse {
  answered_by: string
  text: string
  fallback_from: string[]
}

export const api = {
  login: (email: string, password: string, totp_code?: string) =>
    request<LoginResult>('POST', '/api/v1/auth/login', { email, password, totp_code }),
  search: (q: string) =>
    request<SearchResult[]>('GET', `/api/v1/search?q=${encodeURIComponent(q)}`),
  domains: {
    list: () => request<Domain[]>('GET', '/api/v1/domains'),
    create: (name: string) => request<Domain>('POST', '/api/v1/domains', { name }),
    get: (id: string) => request<Domain>('GET', `/api/v1/domains/${id}`),
    update: (id: string, patch: Partial<Domain>) =>
      request<Domain>('PATCH', `/api/v1/domains/${id}`, patch),
    delete: (id: string) => request<void>('DELETE', `/api/v1/domains/${id}`),
    overview: () => request<DomainOverviewEntry[]>('GET', '/api/v1/domains/overview'),
    // Eigener Endpunkt statt `update()` — anders als die übrigen Domain-
    // Felder muss ein Rate-Limit-Override auch wieder auf "kein Override"
    // zurückgesetzt werden können (leeres Formularfeld = null), was das
    // allgemeine PATCH mit seiner "fehlt = unverändert"-Semantik nicht kann.
    // Beide Felder daher immer explizit mitschicken (Zahl oder null).
    // Eigener Endpunkt statt Teil von `update()` — aus demselben Grund wie
    // updateRatelimitOverride unten: `update()`s "fehlt = unverändert"-
    // Semantik kann ein explizit gesendetes `null` nicht von einem
    // weggelassenen Feld unterscheiden, ein einmal gesetztes Quota ließe
    // sich darüber also nie wieder auf "unbegrenzt" zurücksetzen (siehe
    // routes/domains.rs::update_domain_quota).
    updateQuota: (id: string, quotaBytes: number | null) =>
      request<Domain>('PATCH', `/api/v1/domains/${id}/quota`, { quota_bytes: quotaBytes }),
    updateRatelimitOverride: (
      id: string,
      perHour: number | null,
      burst: number | null,
    ) =>
      request<Domain>('PATCH', `/api/v1/domains/${id}/ratelimit-override`, {
        ratelimit_per_hour_override: perHour,
        ratelimit_burst_override: burst,
      }),
  },
  users: {
    list: (domainId: string) => request<User[]>('GET', `/api/v1/domains/${domainId}/users`),
    listAll: () => request<UserWithDomain[]>('GET', '/api/v1/users'),
    create: (domainId: string, local_part: string, password: string, role: string) =>
      request<User>('POST', `/api/v1/domains/${domainId}/users`, { local_part, password, role }),
    update: (
      id: string,
      patch: { is_active?: boolean; password?: string; quota_bytes?: number; role?: string },
    ) => request<User>('PATCH', `/api/v1/users/${id}`, patch),
    delete: (id: string) => request<void>('DELETE', `/api/v1/users/${id}`),
    storage: (domainId: string) =>
      request<UserStorage[]>('GET', `/api/v1/domains/${domainId}/users/storage`),
    import: (domainId: string, csv: string) =>
      request<ImportResponse>('POST', `/api/v1/domains/${domainId}/users/import`, { csv }),
    exportCsv: (domainId: string) => fetchExportCsv(domainId),
  },
  aliases: {
    list: (domainId: string) => request<Alias[]>('GET', `/api/v1/domains/${domainId}/aliases`),
    create: (domainId: string, source: string, destinations: string[]) =>
      request<Alias>('POST', `/api/v1/domains/${domainId}/aliases`, { source, destinations }),
    delete: (id: string) => request<void>('DELETE', `/api/v1/aliases/${id}`),
  },
  forwards: {
    list: (userId: string) => request<Forward[]>('GET', `/api/v1/users/${userId}/forwards`),
    create: (userId: string, targetAddress: string, keepCopy: boolean) =>
      request<Forward>('POST', `/api/v1/users/${userId}/forwards`, {
        target_address: targetAddress,
        keep_copy: keepCopy,
      }),
    delete: (id: string) => request<void>('DELETE', `/api/v1/forwards/${id}`),
  },
  distributionLists: {
    list: (domainId: string) =>
      request<DistributionList[]>('GET', `/api/v1/domains/${domainId}/distribution-lists`),
    create: (domainId: string, address: string, members: string[]) =>
      request<DistributionList>('POST', `/api/v1/domains/${domainId}/distribution-lists`, {
        address,
        members,
      }),
    delete: (id: string) => request<void>('DELETE', `/api/v1/distribution-lists/${id}`),
  },
  /** Admin-verwaltete Abwesenheitsnotiz (routes/vacation.rs) — Gegenstück zu
   *  `api.account.{get,update}Vacation`, aber über `:user_id` statt "me",
   *  für domain_admin/super_admin um im Namen eines anderen Postfachs
   *  (z. B. beim Offboarding) die Notiz zu setzen. */
  vacation: {
    get: (userId: string) => request<VacationResponder>('GET', `/api/v1/users/${userId}/vacation`),
    update: (
      userId: string,
      patch: {
        enabled: boolean
        subject: string
        message: string
        start_date: string | null
        end_date: string | null
      },
    ) => request<VacationResponder>('PUT', `/api/v1/users/${userId}/vacation`, patch),
  },
  dns: {
    recommendations: (domainId: string) =>
      request<DnsRecommendations>('GET', `/api/v1/domains/${domainId}/dns-recommendations`),
    generateDkim: (domainId: string) =>
      request<GeneratedDkimKey>('POST', `/api/v1/domains/${domainId}/dkim`),
    check: (domainId: string) =>
      request<{ results: DnsCheckResult[] }>('POST', `/api/v1/domains/${domainId}/dns-check`),
    listDkimKeys: (domainId: string) =>
      request<DkimKeyEntry[]>('GET', `/api/v1/domains/${domainId}/dkim-keys`),
    activateDkimKey: (domainId: string, selector: string) =>
      request<{ status: string }>(
        'POST',
        `/api/v1/domains/${domainId}/dkim-keys/${encodeURIComponent(selector)}/activate`,
      ),
  },
  health: {
    ready: () => request<{ status: string; checks: Record<string, boolean> }>('GET', '/readyz'),
  },
  system: {
    status: () => request<SystemStatus>('GET', '/api/v1/system/status'),
  },
  auditLog: {
    list: (filter?: {
      domainId?: string
      action?: string
      beforeSeq?: number
      limit?: number
      since?: string
      until?: string
    }) => {
      const params = new URLSearchParams()
      if (filter?.domainId) params.set('domain_id', filter.domainId)
      if (filter?.action) params.set('action', filter.action)
      if (filter?.beforeSeq !== undefined) params.set('before_seq', String(filter.beforeSeq))
      if (filter?.limit !== undefined) params.set('limit', String(filter.limit))
      if (filter?.since) params.set('since', filter.since)
      if (filter?.until) params.set('until', filter.until)
      const query = params.toString()
      return request<AuditLogEntry[]>('GET', `/api/v1/audit-log${query ? `?${query}` : ''}`)
    },
    actions: () => request<string[]>('GET', '/api/v1/audit-log/actions'),
  },
  account: {
    changePassword: (current_password: string, new_password: string) =>
      request<User>('PATCH', '/api/v1/users/me/password', { current_password, new_password }),
    getVacation: () => request<VacationResponder>('GET', '/api/v1/users/me/vacation'),
    updateVacation: (patch: {
      enabled: boolean
      subject: string
      message: string
      start_date: string | null
      end_date: string | null
    }) => request<VacationResponder>('PUT', '/api/v1/users/me/vacation', patch),
  },
  totp: {
    status: () => request<TotpStatus>('GET', '/api/v1/users/me/totp'),
    enroll: () => request<TotpEnrollment>('POST', '/api/v1/users/me/totp/enroll'),
    confirm: (secret: string, code: string) =>
      request<{ status: string }>('POST', '/api/v1/users/me/totp/confirm', { secret, code }),
    disable: (password: string) =>
      request<{ status: string }>('POST', '/api/v1/users/me/totp/disable', { password }),
  },
  sessions: {
    list: () => request<SessionEntry[]>('GET', '/api/v1/users/me/sessions'),
    revoke: (id: string) =>
      request<{ status: string; was_current: boolean }>(
        'DELETE',
        `/api/v1/users/me/sessions/${id}`,
      ),
  },
  apiTokens: {
    list: () => request<ApiTokenEntry[]>('GET', '/api/v1/users/me/api-tokens'),
    create: (scopes: string[], expires_in_days?: number) =>
      request<CreatedApiToken>('POST', '/api/v1/users/me/api-tokens', {
        scopes,
        expires_in_days,
      }),
    revoke: (id: string) =>
      request<{ status: string }>('DELETE', `/api/v1/users/me/api-tokens/${id}`),
  },
  branding: {
    get: () => request<BrandingSettings>('GET', '/api/v1/system/branding'),
    update: (settings: BrandingSettings) =>
      request<BrandingSettings>('PATCH', '/api/v1/system/branding', settings),
  },
  securitySettings: {
    get: () => request<SecuritySettings>('GET', '/api/v1/system/security-settings'),
    updateSpam: (patch: Partial<SecuritySettings>) =>
      request<SecuritySettings>('PATCH', '/api/v1/system/spam-settings', patch),
    updateVirus: (patch: Partial<SecuritySettings>) =>
      request<SecuritySettings>('PATCH', '/api/v1/system/virus-settings', patch),
    updatePasswordPolicy: (minPasswordLength: number) =>
      request<SecuritySettings>('PATCH', '/api/v1/system/password-policy', {
        min_password_length: minPasswordLength,
      }),
    // Für jede Rolle aufrufbar (kein ManageSystemSettings-Gate im Backend) —
    // liefert nur die Zahl, damit Passwort-Formulare (Account.tsx,
    // DomainDetail.tsx) die aktuelle Richtlinie clientseitig anzeigen
    // können, auch für Rollen, die securitySettings.get() nicht aufrufen
    // dürfen.
    passwordPolicy: () =>
      request<{ min_password_length: number }>('GET', '/api/v1/system/password-policy'),
    updateWebhook: (webhookUrl: string | null, webhookEnabled: boolean) =>
      request<SecuritySettings>('PATCH', '/api/v1/system/webhook-settings', {
        webhook_url: webhookUrl,
        webhook_enabled: webhookEnabled,
      }),
    testWebhook: (webhookUrl: string) =>
      request<{ status: string }>('POST', '/api/v1/system/webhook-settings/test', {
        webhook_url: webhookUrl,
      }),
  },
  metrics: {
    range: (range: '7d' | '30d' = '7d') =>
      request<MetricsPoint[]>('GET', `/api/v1/system/metrics?range=${range}`),
  },
  mailQueue: {
    list: () => request<QueueEntry[]>('GET', '/api/v1/system/mail-queue'),
    // Löschung läuft asynchron über ein root-eigenes systemd-Path-Unit
    // (siehe routes/mail_queue.rs) — "pending" heißt, die Löschanfrage
    // wurde entgegengenommen, aber die kurze serverseitige
    // Verifikationswartezeit hat den Eintrag noch nicht wirklich weg
    // gefunden, nicht "fehlgeschlagen".
    deleteOne: (queueId: string) =>
      request<{ status: 'deleted' | 'pending' }>('DELETE', `/api/v1/system/mail-queue/${queueId}`),
    deleteAll: () =>
      request<{ status: 'deleted' | 'pending' | 'already_empty'; removed?: number; remaining?: number }>(
        'DELETE',
        '/api/v1/system/mail-queue',
      ),
  },
  fail2ban: {
    status: () => request<Fail2banStatus>('GET', '/api/v1/system/fail2ban'),
    unban: (jail: string, ip: string) =>
      request<{ status: string }>('POST', '/api/v1/system/fail2ban/unban', { jail, ip }),
  },
  backup: {
    status: () => request<BackupStatus>('GET', '/api/v1/system/backup'),
    trigger: () => request<{ status: string }>('POST', '/api/v1/system/backup/trigger'),
    delete: (filename: string) =>
      request<{ status: string }>('DELETE', `/api/v1/system/backup/${encodeURIComponent(filename)}`),
  },
  aiSettings: {
    get: () => request<AiSettings>('GET', '/api/v1/system/ai-settings'),
    update: (patch: Partial<AiSettings>) =>
      request<AiSettings>('PATCH', '/api/v1/system/ai-settings', patch),
  },
  aiAssistant: {
    explain: (req: ExplainRequest) =>
      request<ExplainResponse>('POST', '/api/v1/ai-assistant/explain', req),
  },
}

export { ApiError }
