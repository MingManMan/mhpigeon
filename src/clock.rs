use std::time::{SystemTime, UNIX_EPOCH};

pub trait Clock: Send + Sync {
    fn now_ms(&self) -> u64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
    }
}

#[cfg(any(test, feature = "test-util"))]
pub struct MockClock(std::sync::atomic::AtomicU64);

#[cfg(any(test, feature = "test-util"))]
impl MockClock {
    pub fn new(ms: u64) -> Self { Self(ms.into()) }
    pub fn set(&self, ms: u64) { self.0.store(ms, std::sync::atomic::Ordering::SeqCst); }
    pub fn advance(&self, d: u64) { self.0.fetch_add(d, std::sync::atomic::Ordering::SeqCst); }
}

#[cfg(any(test, feature = "test-util"))]
impl Clock for MockClock {
    fn now_ms(&self) -> u64 { self.0.load(std::sync::atomic::Ordering::SeqCst) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mock_clock_starts_at_epoch_ms_and_advances() {
        let c = MockClock::new(1000);
        assert_eq!(c.now_ms(), 1000);
        c.set(2500);
        assert_eq!(c.now_ms(), 2500);
        c.advance(500);
        assert_eq!(c.now_ms(), 3000);
    }
    #[test]
    fn system_clock_monotonic_nonzero() {
        let c = SystemClock;
        assert!(c.now_ms() > 0);
        let a = c.now_ms();
        assert!(c.now_ms() >= a);
    }
}
