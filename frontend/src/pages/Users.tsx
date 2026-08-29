import { useEffect, useMemo, useState } from 'react'
import { Link } from 'react-router-dom'
import { api, ApiError, type UserWithDomain } from '../api'

/**
 * Domänenübergreifende Benutzerverwaltung (nur `super_admin`, siehe
 * routes/users.rs::list_all_users) — anders als die Benutzer-Tabelle in
 * DomainDetail.tsx (dort pro Domain, für Domain-Verwalter) ist das hier
 * der Überblick "wer hat im gesamten System welche Rolle", inklusive der
 * Möglichkeit, jemanden direkt zum Admin zu machen, ohne vorher wissen zu
 * müssen, in welcher Domain die Adresse liegt.
 */
export default function Users() {
  const [users, setUsers] = useState<UserWithDomain[]>([])
  const [error, setError] = useState<string | null>(null)
  const [forbidden, setForbidden] = useState(false)
  const [loading, setLoading] = useState(true)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [domainFilter, setDomainFilter] = useState('')
  const [roleFilter, setRoleFilter] = useState('')

  function reload() {
    api.users
      .listAll()
      .then((u) => {
        setUsers(u)
        setForbidden(false)
      })
      .catch((err: unknown) => {
        if (err instanceof ApiError && err.status === 403) {
          setForbidden(true)
        } else {
          setError('Benutzerliste konnte nicht geladen werden.')
        }
      })
      .finally(() => setLoading(false))
  }

  useEffect(() => {
    reload()
  }, [])

  const domains = useMemo(
    () => Array.from(new Set(users.map((u) => u.domain_name))).sort(),
    [users],
  )

  const visible = users.filter(
    (u) => (domainFilter === '' || u.domain_name === domainFilter) && (roleFilter === '' || u.role === roleFilter),
  )

  async function onRoleChange(user: UserWithDomain, newRole: string) {
    if (newRole === user.role) return
    setBusyId(user.id)
    setError(null)
    try {
      await api.users.update(user.id, { role: newRole })
      reload()
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Rolle konnte nicht geändert werden')
    } finally {
      setBusyId(null)
    }
  }

  async function onToggleActive(user: UserWithDomain) {
    setBusyId(user.id)
    setError(null)
    try {
      await api.users.update(user.id, { is_active: !user.is_active })
      reload()
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Status konnte nicht geändert werden')
    } finally {
      setBusyId(null)
    }
  }

  async function onDelete(user: UserWithDomain) {
    if (!window.confirm(`Postfach ${user.local_part}@${user.domain_name} endgültig löschen?`)) return
    setBusyId(user.id)
    setError(null)
    try {
      await api.users.delete(user.id)
      reload()
    } catch (err) {
      setError(err instanceof ApiError ? err.message : 'Löschen fehlgeschlagen')
    } finally {
      setBusyId(null)
    }
  }

  const superAdminCount = users.filter((u) => u.role === 'super_admin').length

  return (
    <div>
      <h1>Benutzer</h1>
      {forbidden && (
        <div className="card">
          <p className="badge badge-not_ready">Nur für Administratoren mit vollem Systemzugriff sichtbar.</p>
        </div>
      )}
      {!forbidden && error && (
        <p className="error" role="alert">
          {error}
        </p>
      )}
      {!forbidden && !loading && (
        <div className="card">
          <p className="muted">
            {users.length} Postfächer über {domains.length} Domain(s) — {superAdminCount} mit Rolle
            super_admin. Rollenänderungen und Löschungen wirken sofort und werden im Audit-Log
            protokolliert.
          </p>
          <div className="inline-form" style={{ marginTop: '0.5rem' }}>
            <select value={domainFilter} onChange={(e) => setDomainFilter(e.target.value)}>
              <option value="">Alle Domains</option>
              {domains.map((d) => (
                <option key={d} value={d}>
                  {d}
                </option>
              ))}
            </select>
            <select value={roleFilter} onChange={(e) => setRoleFilter(e.target.value)}>
              <option value="">Alle Rollen</option>
              <option value="user">user</option>
              <option value="domain_admin">domain_admin</option>
              <option value="super_admin">super_admin</option>
            </select>
          </div>
        </div>
      )}
      {!forbidden && !loading && (
        <div className="card">
          <div className="table-wrap">
            <table className="data-table">
              <thead>
                <tr>
                  <th>Adresse</th>
                  <th>Domain</th>
                  <th>Rolle</th>
                  <th>Status</th>
                  <th></th>
                </tr>
              </thead>
              <tbody>
                {visible.map((u) => (
                  <tr key={u.id}>
                    <td>{u.local_part}</td>
                    <td>
                      <Link to={`/domains/${u.domain_id}`}>{u.domain_name}</Link>
                    </td>
                    <td>
                      <select
                        value={u.role}
                        onChange={(e) => onRoleChange(u, e.target.value)}
                        disabled={busyId === u.id}
                      >
                        <option value="user">user</option>
                        <option value="domain_admin">domain_admin</option>
                        <option value="super_admin">super_admin</option>
                      </select>
                    </td>
                    <td>
                      <button onClick={() => onToggleActive(u)} disabled={busyId === u.id}>
                        <span className={`badge badge-${u.is_active ? 'ready' : 'not_ready'}`}>
                          {u.is_active ? 'aktiv' : 'gesperrt'}
                        </span>
                      </button>
                    </td>
                    <td>
                      <button className="btn-danger" onClick={() => onDelete(u)} disabled={busyId === u.id}>
                        Löschen
                      </button>
                    </td>
                  </tr>
                ))}
                {visible.length === 0 && (
                  <tr>
                    <td colSpan={5} className="muted">
                      Keine Postfächer für diesen Filter.
                    </td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
        </div>
      )}
    </div>
  )
}
