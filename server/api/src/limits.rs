//! Límite de intentos (rate limiting) contra ataques de fuerza bruta.
//!
//! Ventana deslizante en memoria: cada clave (una IP, un correo) puede hacer
//! como mucho `max` intentos en `window`. Es por instancia de la API: con
//! varias réplicas, cada una cuenta por su lado (sigue frenando la fuerza bruta,
//! aunque con un límite efectivo mayor).

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub struct RateLimiter {
    max: usize,
    window: Duration,
    hits: Mutex<HashMap<String, VecDeque<Instant>>>,
}

impl RateLimiter {
    pub fn new(max: usize, window: Duration) -> Self {
        Self {
            max,
            window,
            hits: Mutex::new(HashMap::new()),
        }
    }

    fn prune(&self, queue: &mut VecDeque<Instant>, now: Instant) {
        while queue
            .front()
            .is_some_and(|t| now.duration_since(*t) >= self.window)
        {
            queue.pop_front();
        }
    }

    /// Segundos a esperar si `key` ya agotó sus intentos (sin registrar uno nuevo).
    pub fn blocked(&self, key: &str) -> Option<u64> {
        let now = Instant::now();
        let mut hits = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        let queue = hits.get_mut(key)?;
        self.prune(queue, now);
        (queue.len() >= self.max).then(|| {
            let oldest = *queue.front().expect("non-empty");
            (self.window - now.duration_since(oldest)).as_secs().max(1)
        })
    }

    /// Registra un intento de `key`.
    pub fn record(&self, key: &str) {
        let now = Instant::now();
        let mut hits = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        let queue = hits.entry(key.to_string()).or_default();
        self.prune(queue, now);
        queue.push_back(now);
    }

    /// Comprueba y registra a la vez: `Err(segundos)` si ya no le quedan intentos.
    pub fn hit(&self, key: &str) -> Result<(), u64> {
        if let Some(wait) = self.blocked(key) {
            return Err(wait);
        }
        self.record(key);
        Ok(())
    }

    /// Olvida los intentos de `key` (p. ej. tras un login correcto).
    pub fn reset(&self, key: &str) {
        self.hits
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
    }

    /// Libera las claves sin intentos recientes (se llama periódicamente).
    pub fn purge(&self) {
        let now = Instant::now();
        let mut hits = self.hits.lock().unwrap_or_else(|e| e.into_inner());
        hits.retain(|_, queue| {
            self.prune(queue, now);
            !queue.is_empty()
        });
    }
}

/// Los límites de la API.
pub struct Limits {
    /// Intentos de login por IP.
    pub login_ip: RateLimiter,
    /// Intentos de login *fallidos* por correo.
    pub login_email: RateLimiter,
    /// Registro con invitación y configuración inicial, por IP.
    pub signup_ip: RateLimiter,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            login_ip: RateLimiter::new(20, Duration::from_secs(10 * 60)),
            login_email: RateLimiter::new(10, Duration::from_secs(15 * 60)),
            signup_ip: RateLimiter::new(20, Duration::from_secs(10 * 60)),
        }
    }
}

impl Limits {
    pub fn purge(&self) {
        self.login_ip.purge();
        self.login_email.purge();
        self.signup_ip.purge();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_after_max_attempts_per_key() {
        let l = RateLimiter::new(3, Duration::from_secs(60));
        assert!(l.hit("a").is_ok());
        assert!(l.hit("a").is_ok());
        assert!(l.hit("a").is_ok());
        let wait = l.hit("a").unwrap_err();
        assert!((1..=60).contains(&wait));
        // Otra clave no se ve afectada.
        assert!(l.hit("b").is_ok());
    }

    #[test]
    fn window_slides_and_reset_clears() {
        let l = RateLimiter::new(2, Duration::from_millis(50));
        l.record("a");
        l.record("a");
        assert!(l.blocked("a").is_some());
        std::thread::sleep(Duration::from_millis(60));
        assert!(l.blocked("a").is_none(), "los intentos viejos vencen");
        l.record("a");
        l.record("a");
        l.reset("a");
        assert!(l.blocked("a").is_none());
        l.purge();
        assert!(l.hits.lock().unwrap().is_empty());
    }
}
