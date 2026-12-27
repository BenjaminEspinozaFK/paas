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
///
/// Por IP solo cuentan los intentos **fallidos**: en una sala de clases (o
/// detrás de un balanceador) muchas personas comparten la misma IP, y contar
/// también los logins correctos bloquearía a quien escribe bien su contraseña.
pub struct Limits {
    /// Logins fallidos por IP.
    login_ip: RateLimiter,
    /// Logins fallidos por correo (frena probar contraseñas contra una cuenta).
    login_email: RateLimiter,
    /// Registros fallidos por IP (con invitación o la configuración inicial).
    signup_ip: RateLimiter,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            login_ip: RateLimiter::new(50, Duration::from_secs(10 * 60)),
            login_email: RateLimiter::new(10, Duration::from_secs(15 * 60)),
            signup_ip: RateLimiter::new(50, Duration::from_secs(10 * 60)),
        }
    }
}

impl Limits {
    /// `Err(segundos)` si esta IP o este correo ya no pueden intentar entrar.
    pub fn check_login(&self, ip: &str, email: &str) -> Result<(), u64> {
        match self
            .login_ip
            .blocked(ip)
            .or(self.login_email.blocked(email))
        {
            Some(wait) => Err(wait),
            None => Ok(()),
        }
    }

    pub fn login_failed(&self, ip: &str, email: &str) {
        self.login_ip.record(ip);
        self.login_email.record(email);
    }

    /// Un login correcto perdona los fallos de esa cuenta (no los de la IP, que
    /// pueden ser de otras personas).
    pub fn login_succeeded(&self, email: &str) {
        self.login_email.reset(email);
    }

    pub fn check_signup(&self, ip: &str) -> Result<(), u64> {
        self.signup_ip.blocked(ip).map_or(Ok(()), Err)
    }

    pub fn signup_failed(&self, ip: &str) {
        self.signup_ip.record(ip);
    }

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
        for _ in 0..3 {
            assert!(l.blocked("a").is_none());
            l.record("a");
        }
        let wait = l.blocked("a").unwrap();
        assert!((1..=60).contains(&wait));
        // Otra clave no se ve afectada.
        assert!(l.blocked("b").is_none());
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

    #[test]
    fn a_whole_class_can_log_in_from_the_same_ip() {
        let limits = Limits::default();
        // 200 estudiantes que escriben bien su contraseña, desde la misma red.
        for i in 0..200 {
            let email = format!("alumno{i}@uct.cl");
            assert!(limits.check_login("10.0.0.1", &email).is_ok(), "alumno {i}");
            limits.login_succeeded(&email);
        }
        // Algunos se equivocan una vez: nadie queda bloqueado.
        for i in 0..20 {
            limits.login_failed("10.0.0.1", &format!("alumno{i}@uct.cl"));
        }
        assert!(limits.check_login("10.0.0.1", "alumno199@uct.cl").is_ok());
    }

    #[test]
    fn guessing_passwords_gets_blocked() {
        let limits = Limits::default();
        // Contra una cuenta: 10 fallos bloquean esa cuenta desde cualquier IP.
        for i in 0..10 {
            limits.login_failed(&format!("10.0.0.{i}"), "admin@x.com");
        }
        assert!(limits.check_login("10.9.9.9", "admin@x.com").is_err());
        // Desde una IP contra muchas cuentas: 50 fallos bloquean esa IP.
        for i in 0..50 {
            limits.login_failed("10.0.0.99", &format!("u{i}@x.com"));
        }
        assert!(limits.check_login("10.0.0.99", "otra@x.com").is_err());
        // Un login correcto no borra los fallos de la IP (pueden ser de otros).
        limits.login_succeeded("otra@x.com");
        assert!(limits.check_login("10.0.0.99", "otra@x.com").is_err());
    }
}
