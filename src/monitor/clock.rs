//! スリープ中も進む時計。
//!
//! `Instant` は macOS でも Linux でもスリープ中に止まる。負荷の履歴やディスク容量の経過時間を
//! `Instant` だけで測ると、復帰の直後に、何時間も前の計測を「直近 5 分」の続きとして描いてしまう
//! （[`super::history`] が欠測にするのは、点の時刻の間隔が空いたときだけ）。

use std::time::{Duration, Instant};

/// 現在時刻。`Instant::now()` に、OS の起動からスリープしていた時間を足したもの。
pub fn now() -> Instant {
    Instant::now() + asleep()
}

/// OS の起動からスリープしていた時間の合計。
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn asleep() -> Duration {
    // スリープ中も進む時計と、`Instant` が使う止まる時計の差。
    #[cfg(target_os = "macos")]
    let (running, stopping) = (libc::CLOCK_MONOTONIC_RAW, libc::CLOCK_UPTIME_RAW);
    #[cfg(target_os = "linux")]
    let (running, stopping) = (libc::CLOCK_BOOTTIME, libc::CLOCK_MONOTONIC);
    read(running).saturating_sub(read(stopping))
}

/// Windows の `Instant`（QueryPerformanceCounter）はスリープ中も進む。
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn asleep() -> Duration {
    Duration::ZERO
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn read(clock: libc::clockid_t) -> Duration {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` は書き込める timespec で、呼び出しの間だけ参照される。
    if unsafe { libc::clock_gettime(clock, &mut time) } != 0 {
        return Duration::ZERO;
    }
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_only_the_time_spent_asleep() {
        let before = Instant::now();
        let slept = asleep();
        let ahead = now().duration_since(before);
        assert!(ahead >= slept, "{ahead:?} < {slept:?}");
        assert!(ahead < slept + Duration::from_secs(10), "{ahead:?}");
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        assert_ne!(read(libc::CLOCK_MONOTONIC), Duration::ZERO);
    }
}
