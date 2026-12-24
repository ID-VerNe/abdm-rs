use parking_lot::Mutex;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Notify;

/// Async token-bucket speed limiter matching Kotlin `OkioCustomizedThrottler` semantics.
///
/// Multiple download workers can share one `SpeedLimiter`; their combined throughput
/// will not exceed `bytes_per_second`. Setting `bytes_per_second` to `0` disables throttling
/// and wakes waiting tasks immediately.
#[derive(Clone)]
pub struct SpeedLimiter {
    inner: Arc<Mutex<ThrottlerState>>,
    notify: Arc<Notify>,
}

struct ThrottlerState {
    epoch: Instant,
    allocated_until_ns: i128,
    bytes_per_second: u64,
    wait_byte_count: u64,
    max_byte_count: u64,
}

/// Result of querying the throttler for `byte_count` bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThrottleDecision {
    Allow(u64),
    WaitNanos(u64),
}

impl Default for SpeedLimiter {
    fn default() -> Self {
        Self::new(0)
    }
}

impl SpeedLimiter {
    pub const DEFAULT_WAIT_BYTE_COUNT: u64 = 8 * 1024; // 8 KiB
    pub const DEFAULT_MAX_BYTE_COUNT: u64 = 256 * 1024; // 256 KiB

    pub fn new(bytes_per_second: u64) -> Self {
        Self::with_tuning(
            bytes_per_second,
            Self::DEFAULT_WAIT_BYTE_COUNT,
            Self::DEFAULT_MAX_BYTE_COUNT,
        )
    }

    pub fn with_tuning(bytes_per_second: u64, wait_byte_count: u64, max_byte_count: u64) -> Self {
        assert!(wait_byte_count > 0, "wait_byte_count must be > 0");
        assert!(
            max_byte_count >= wait_byte_count,
            "max_byte_count must be >= wait_byte_count"
        );
        Self {
            inner: Arc::new(Mutex::new(ThrottlerState {
                epoch: Instant::now(),
                allocated_until_ns: 0,
                bytes_per_second,
                wait_byte_count,
                max_byte_count,
            })),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn bytes_per_second(&self) -> u64 {
        self.inner.lock().bytes_per_second
    }

    /// Updates the rate limit immediately (resets `allocated_until` and wakes waiters).
    pub fn set_bytes_per_second(&self, bytes_per_second: u64) {
        {
            let mut st = self.inner.lock();
            let now_ns = st.epoch.elapsed().as_nanos() as i128;
            st.allocated_until_ns = now_ns;
            st.bytes_per_second = bytes_per_second;
        }
        self.notify.notify_waiters();
    }

    /// Pure scheduling step suitable for deterministic unit tests.
    pub fn evaluate_at(&self, now_ns: i128, byte_count: u64) -> ThrottleDecision {
        let mut st = self.inner.lock();
        evaluate_state(&mut st, now_ns, byte_count)
    }

    /// Refunds previously acquired bytes at an explicit timestamp (for deterministic unit tests).
    pub fn refund_at(&self, now_ns: i128, byte_count: u64) {
        if byte_count == 0 {
            return;
        }
        let wake = {
            let mut st = self.inner.lock();
            if st.bytes_per_second == 0 {
                return;
            }
            let bps = st.bytes_per_second as i128;
            let refund_ns = (byte_count as i128) * 1_000_000_000 / bps;
            let before = st.allocated_until_ns;
            st.allocated_until_ns = (before - refund_ns).max(now_ns);
            st.allocated_until_ns < before
        };
        if wake {
            self.notify.notify_waiters();
        }
    }

    /// Refunds previously acquired bytes that were not actually consumed (e.g. a secondary
    /// limiter granted fewer bytes or the waiting future was cancelled).
    pub fn refund(&self, byte_count: usize) {
        if byte_count == 0 {
            return;
        }
        let wake = {
            let mut st = self.inner.lock();
            if st.bytes_per_second == 0 {
                return;
            }
            let now_ns = st.epoch.elapsed().as_nanos() as i128;
            let bps = st.bytes_per_second as i128;
            let refund_ns = (byte_count as i128) * 1_000_000_000 / bps;
            let before = st.allocated_until_ns;
            st.allocated_until_ns = (before - refund_ns).max(now_ns);
            st.allocated_until_ns < before
        };
        if wake {
            self.notify.notify_waiters();
        }
    }

    /// Acquires up to `byte_count` bytes, sleeping asynchronously if needed.
    pub async fn acquire(&self, byte_count: usize) -> usize {
        if byte_count == 0 {
            return 0;
        }
        let requested = byte_count as u64;
        loop {
            let notified = self.notify.notified();
            let decision = {
                let mut st = self.inner.lock();
                let now_ns = st.epoch.elapsed().as_nanos() as i128;
                evaluate_state(&mut st, now_ns, requested)
            };
            match decision {
                ThrottleDecision::Allow(n) => return n as usize,
                ThrottleDecision::WaitNanos(wait_ns) => {
                    let duration = Duration::from_nanos(wait_ns);
                    tokio::select! {
                        () = tokio::time::sleep(duration) => {}
                        () = notified => {}
                    }
                }
            }
        }
    }

    /// Consumes exactly `total_bytes`, waiting across chunks until all bytes are granted.
    pub async fn consume(&self, mut total_bytes: usize) {
        while total_bytes > 0 {
            let granted = self.acquire(total_bytes).await;
            if granted == 0 {
                break;
            }
            total_bytes -= granted;
        }
    }
}

fn evaluate_state(st: &mut ThrottlerState, now_ns: i128, byte_count: u64) -> ThrottleDecision {
    if st.bytes_per_second == 0 {
        return ThrottleDecision::Allow(byte_count);
    }

    let bps = st.bytes_per_second as i128;
    let max_bc = st.max_byte_count as i128;
    let wait_bc = st.wait_byte_count as i128;
    let req = byte_count as i128;

    let idle_ns = (st.allocated_until_ns - now_ns).max(0);
    let immediate_bytes = max_bc - (idle_ns * bps / 1_000_000_000);

    // Fulfill entire request immediately.
    if immediate_bytes >= req {
        st.allocated_until_ns = now_ns + idle_ns + (req * 1_000_000_000 / bps);
        return ThrottleDecision::Allow(byte_count);
    }

    // Fulfill a big-enough chunk immediately.
    if immediate_bytes >= wait_bc {
        st.allocated_until_ns = now_ns + (max_bc * 1_000_000_000 / bps);
        return ThrottleDecision::Allow(immediate_bytes as u64);
    }

    let min_bc = wait_bc.min(req);
    let min_wait_ns = idle_ns + ((min_bc - max_bc) * 1_000_000_000 / bps);
    if min_wait_ns <= 0 {
        st.allocated_until_ns = now_ns + (max_bc * 1_000_000_000 / bps);
        return ThrottleDecision::Allow(min_bc as u64);
    }

    ThrottleDecision::WaitNanos(min_wait_ns as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refund_restores_allocated_budget_without_going_before_now() {
        let limiter = SpeedLimiter::with_tuning(1000, 100, 1000);
        // Consume full burst (1000 bytes at 1000 B/s -> allocated_until_ns = 1s)
        assert_eq!(limiter.evaluate_at(0, 1000), ThrottleDecision::Allow(1000));
        // Immediate next request must wait
        assert!(matches!(
            limiter.evaluate_at(0, 200),
            ThrottleDecision::WaitNanos(_)
        ));
        // Refund 500 bytes -> should now allow 500 bytes immediately
        limiter.refund_at(0, 500);
        assert_eq!(limiter.evaluate_at(0, 500), ThrottleDecision::Allow(500));
        // Over-refunding must clamp to `now_ns` rather than banking negative time
        limiter.refund_at(0, 5000);
        assert_eq!(limiter.evaluate_at(0, 1000), ThrottleDecision::Allow(1000));
        assert!(matches!(
            limiter.evaluate_at(0, 100),
            ThrottleDecision::WaitNanos(_)
        ));
    }
}
