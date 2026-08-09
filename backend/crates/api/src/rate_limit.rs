//! Einfache In-Process-Rate-Limiter: `LoginRateLimiter` (Brute-Force-
//! Schutz für `/api/v1/auth/login`) und `AiRateLimiter` (Kontingent-Schutz
//! für `/api/v1/ai-assistant/explain`, siehe docs/architecture.md,
//! Bedrohungsanalyse).
//!
//! Bewusst kein verteilter Zustand (Redis o. Ä.) — für ein Single-Node-
//! Deployment (siehe MVP-Abgrenzung) genügt In-Memory-Tracking pro
//! Prozess; bei horizontaler Skalierung müsste dies durch einen geteilten
//! Store ersetzt werden (dokumentierte Skalierungsgrenze).

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use uuid::Uuid;

const MAX_ATTEMPTS: usize = 5;
const WINDOW: Duration = Duration::from_secs(15 * 60);

pub struct LoginRateLimiter {
    attempts: Mutex<HashMap<IpAddr, Vec<Instant>>>,
}

impl Default for LoginRateLimiter {
    fn default() -> Self {
        Self {
            attempts: Mutex::new(HashMap::new()),
        }
    }
}

impl LoginRateLimiter {
    /// Gibt `true` zurück, wenn `ip` das Limit fehlgeschlagener Versuche
    /// innerhalb des Zeitfensters bereits erreicht hat (Request sollte mit
    /// 429 abgelehnt werden, ohne das Passwort überhaupt zu prüfen).
    pub fn is_blocked(&self, ip: IpAddr) -> bool {
        let mut attempts = self.attempts.lock().expect("Mutex poisoned");
        let now = Instant::now();
        let entry = attempts.entry(ip).or_default();
        entry.retain(|t| now.duration_since(*t) < WINDOW);
        entry.len() >= MAX_ATTEMPTS
    }

    /// Vermerkt einen fehlgeschlagenen Login-Versuch von `ip`.
    pub fn record_failure(&self, ip: IpAddr) {
        let mut attempts = self.attempts.lock().expect("Mutex poisoned");
        let now = Instant::now();
        let entry = attempts.entry(ip).or_default();
        entry.retain(|t| now.duration_since(*t) < WINDOW);
        entry.push(now);
    }

    /// Setzt den Zähler nach erfolgreichem Login zurück.
    pub fn record_success(&self, ip: IpAddr) {
        self.attempts.lock().expect("Mutex poisoned").remove(&ip);
    }
}

/// Anders als `LoginRateLimiter` NICHT IP-basiert: hier geht es nicht um
/// Brute-Force-Schutz (ein Admin ist bereits authentifiziert), sondern um
/// Schutz des GETEILTEN Abo-Kontingents der drei KI-Anbieter — mehrere
/// Admins hinter derselben NAT/VPN-IP sollen sich nicht gegenseitig
/// blockieren, dafür gibt es zusätzlich zum Pro-Actor-Limit ein globales
/// Limit, das alle Actor gemeinsam teilen.
const AI_MAX_PER_ACTOR_PER_HOUR: usize = 20;
const AI_MAX_GLOBAL_PER_HOUR: usize = 60;
const AI_WINDOW: Duration = Duration::from_secs(60 * 60);

#[derive(Debug)]
pub struct AiRateLimitError;

pub struct AiRateLimiter {
    per_actor: Mutex<HashMap<Uuid, Vec<Instant>>>,
    global: Mutex<Vec<Instant>>,
}

impl Default for AiRateLimiter {
    fn default() -> Self {
        Self {
            per_actor: Mutex::new(HashMap::new()),
            global: Mutex::new(Vec::new()),
        }
    }
}

impl AiRateLimiter {
    /// Prüft UND vermerkt in einem Schritt (anders als beim Login gibt es
    /// hier kein "Erfolg setzt zurück" — jeder tatsächlich versuchte
    /// Aufruf zählt gegen das Kontingent, unabhängig davon, ob der
    /// jeweilige Provider am Ende erfolgreich geantwortet hat). Wird als
    /// Allererstes in `routes/ai_assistant.rs::explain` aufgerufen, vor
    /// jedem DB-Zugriff oder Subprozess-Start — günstigster möglicher
    /// Ablehnungspfad.
    pub fn check_and_record(&self, actor_id: Uuid) -> Result<(), AiRateLimitError> {
        let now = Instant::now();

        {
            let mut global = self.global.lock().expect("Mutex poisoned");
            global.retain(|t| now.duration_since(*t) < AI_WINDOW);
            if global.len() >= AI_MAX_GLOBAL_PER_HOUR {
                return Err(AiRateLimitError);
            }
        }

        {
            let mut per_actor = self.per_actor.lock().expect("Mutex poisoned");
            let entry = per_actor.entry(actor_id).or_default();
            entry.retain(|t| now.duration_since(*t) < AI_WINDOW);
            if entry.len() >= AI_MAX_PER_ACTOR_PER_HOUR {
                return Err(AiRateLimitError);
            }
            entry.push(now);
        }

        self.global.lock().expect("Mutex poisoned").push(now);
        Ok(())
    }
}

#[cfg(test)]
mod ai_rate_limiter_tests {
    use super::*;

    fn actor() -> Uuid {
        Uuid::from_u128(1)
    }

    #[test]
    fn allows_up_to_the_per_actor_limit() {
        let limiter = AiRateLimiter::default();
        for _ in 0..AI_MAX_PER_ACTOR_PER_HOUR {
            assert!(limiter.check_and_record(actor()).is_ok());
        }
        assert!(limiter.check_and_record(actor()).is_err());
    }

    #[test]
    fn different_actors_are_tracked_independently_up_to_the_global_limit() {
        let limiter = AiRateLimiter::default();
        let other = Uuid::from_u128(2);
        for _ in 0..AI_MAX_PER_ACTOR_PER_HOUR {
            assert!(limiter.check_and_record(actor()).is_ok());
        }
        // actor() ist am Limit, other ist unabhängig noch frei — solange
        // das globale Limit nicht ebenfalls schon erreicht ist.
        assert!(limiter.check_and_record(other).is_ok());
    }

    #[test]
    fn global_limit_blocks_even_a_fresh_actor() {
        let limiter = AiRateLimiter::default();
        for i in 0..AI_MAX_GLOBAL_PER_HOUR {
            let a = Uuid::from_u128(i as u128);
            assert!(limiter.check_and_record(a).is_ok());
        }
        let fresh_actor = Uuid::from_u128(9999);
        assert!(limiter.check_and_record(fresh_actor).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip() -> IpAddr {
        "203.0.113.7".parse().unwrap()
    }

    #[test]
    fn allows_up_to_the_configured_limit() {
        let limiter = LoginRateLimiter::default();
        for _ in 0..MAX_ATTEMPTS - 1 {
            assert!(!limiter.is_blocked(ip()));
            limiter.record_failure(ip());
        }
        assert!(!limiter.is_blocked(ip()));
    }

    #[test]
    fn blocks_after_limit_reached() {
        let limiter = LoginRateLimiter::default();
        for _ in 0..MAX_ATTEMPTS {
            limiter.record_failure(ip());
        }
        assert!(limiter.is_blocked(ip()));
    }

    #[test]
    fn success_resets_the_counter() {
        let limiter = LoginRateLimiter::default();
        for _ in 0..MAX_ATTEMPTS {
            limiter.record_failure(ip());
        }
        assert!(limiter.is_blocked(ip()));
        limiter.record_success(ip());
        assert!(!limiter.is_blocked(ip()));
    }

    #[test]
    fn different_ips_are_tracked_independently() {
        let limiter = LoginRateLimiter::default();
        let other_ip: IpAddr = "198.51.100.4".parse().unwrap();
        for _ in 0..MAX_ATTEMPTS {
            limiter.record_failure(ip());
        }
        assert!(limiter.is_blocked(ip()));
        assert!(!limiter.is_blocked(other_ip));
    }
}
