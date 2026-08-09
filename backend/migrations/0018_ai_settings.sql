-- KI-Diagnose-Assistent (Admin-Panel "KI-Assistent"-Seite): welche
-- CLI-Anbieter (Claude Code, Codex, Antigravity) sind aktiv, in welcher
-- Fallback-Reihenfolge, mit welchem Timeout. Singleton-Zeile wie
-- security_settings (0005_security_settings.sql) — Postgres ist die
-- Quelle der Wahrheit, gelesen von routes/ai_assistant.rs bei jedem
-- "Mit KI erklären"-Aufruf.
--
-- Alle drei *_enabled-Spalten starten bewusst auf false: ein Provider darf
-- erst aktiviert werden, nachdem der einmalige interaktive CLI-Login
-- (`claude login` / `codex login --device-auth` / `agy login`) als
-- Systembenutzer `havenmail` erfolgt ist (siehe docs/architecture.md,
-- Abschnitt "KI-Anbieter einrichten") — ohne das schlägt jeder Aufruf mit
-- einem Auth-Fehler fehl, ist aber sonst harmlos (kein API-Key, keine
-- Abrechnung, bis ein Provider aktiv geschaltet wird).
create table ai_settings (
    id smallint primary key default 1 check (id = 1),

    claude_enabled boolean not null default false,
    codex_enabled boolean not null default false,
    antigravity_enabled boolean not null default false,

    -- Fallback-Reihenfolge beim Beantworten einer "Erklären"-Anfrage; nur
    -- Provider, die HIER enthalten UND per *_enabled=true aktiv sind,
    -- werden tatsächlich versucht (siehe crates/core/src/ai/mod.rs::explain).
    -- Gültigkeit der Einträge (bekannter Provider-Name, keine Duplikate)
    -- wird beim Schreiben in routes/ai_settings.rs geprüft, nicht per
    -- Postgres-CHECK, da ein CHECK keine Array-Werte gegen die drei
    -- *_enabled-Spalten validieren kann.
    provider_priority text[] not null default array['claude', 'codex', 'antigravity'],

    timeout_seconds integer not null default 45
        check (timeout_seconds between 5 and 180),

    updated_at timestamptz not null default now(),
    updated_by uuid references users(id) on delete set null
);

insert into ai_settings (id) values (1);
