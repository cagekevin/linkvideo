//! 时钟端口。落盘一律用墙钟毫秒，进程内耗时用单调钟。

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

pub trait Clock: Send + Sync {
    fn wall_ms(&self) -> u64;
    fn mono_ms(&self) -> u64;
}

#[derive(Debug, Default, Clone, Copy)]
pub struct RealClock;

static MONO_START: OnceLock<Instant> = OnceLock::new();

impl Clock for RealClock {
    fn wall_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    fn mono_ms(&self) -> u64 {
        let start = MONO_START.get_or_init(Instant::now);
        start.elapsed().as_millis() as u64
    }
}

#[derive(Debug)]
pub struct FakeClock {
    wall: AtomicU64,
    mono: AtomicU64,
}

impl FakeClock {
    pub fn new(wall_ms: u64, mono_ms: u64) -> Self {
        Self {
            wall: AtomicU64::new(wall_ms),
            mono: AtomicU64::new(mono_ms),
        }
    }

    pub fn set_wall_ms(&self, value: u64) {
        self.wall.store(value, Ordering::SeqCst);
    }

    pub fn set_mono_ms(&self, value: u64) {
        self.mono.store(value, Ordering::SeqCst);
    }

    pub fn advance_mono_ms(&self, delta: u64) {
        self.mono.fetch_add(delta, Ordering::SeqCst);
    }
}

impl Clock for FakeClock {
    fn wall_ms(&self) -> u64 {
        self.wall.load(Ordering::SeqCst)
    }

    fn mono_ms(&self) -> u64 {
        self.mono.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn now_ms_and_mono_ms() {
        let clock = FakeClock::new(1_000, 2_000);
        assert_eq!(clock.wall_ms(), 1_000);
        assert_eq!(clock.mono_ms(), 2_000);

        clock.set_wall_ms(3_000);
        clock.advance_mono_ms(500);
        assert_eq!(clock.wall_ms(), 3_000);
        assert_eq!(clock.mono_ms(), 2_500);
    }
}
