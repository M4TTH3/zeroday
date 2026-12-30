//! How much work was done, no matter what else the computer is busy with.

use std::time::Duration;

/// How long this thread has been running on a processor. With a normal clock, a busy computer
/// would read fewer files than an idle one.
#[cfg(unix)]
pub fn thread_time() -> Duration {
    use rustix::time::{ClockId, clock_gettime};

    let now = clock_gettime(ClockId::ThreadCPUTime);
    Duration::new(now.tv_sec.unsigned_abs(), now.tv_nsec.unsigned_abs() as u32)
}

/// The time since this thread first asked. There is no better one here.
#[cfg(not(unix))]
pub fn thread_time() -> Duration {
    use std::time::Instant;

    thread_local!(static START: Instant = Instant::now());
    START.with(Instant::elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(unix)]
    fn waiting_takes_no_time() {
        let start = thread_time();
        std::thread::sleep(Duration::from_millis(200));
        assert!(thread_time() - start < Duration::from_millis(100));
        let mut number = 0_u64;
        while thread_time() - start < Duration::from_millis(100) {
            number = std::hint::black_box(number + 1);
        }
        assert!(number > 0);
    }
}
