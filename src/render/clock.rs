//! 昼夜时钟：可设置、可加减、可冻结。
//!
//! 一整天 24 小时（86,400 秒）。游戏模式从启动时刻开始走；截图默认停在同一太阳高度。
//! 指令只改这个时钟，渲染、天空动画和太阳方向都共用同一个时间。

use std::time::Instant;

pub use nature_core::DAY_CYCLE_SECONDS;

/// 实时画面的太阳、天空色、天气与云层周转每 60 秒取一次新状态。
/// 水面和植被动画仍使用连续时钟，不随天空一起跳步。
pub const VISUAL_UPDATE_SECONDS: f32 = 60.0;

/// 截图的默认时刻：太阳约 48°，和以前的默认光照一致。
/// 0 秒本身是日出，需要明亮基线时不要用 0。
pub const CAPTURE_TIME_SECONDS: f32 = DAY_CYCLE_SECONDS * 0.09;

#[derive(Clone, Copy, Debug)]
pub struct DayClock {
    start: Option<Instant>,
    offset: f32,
    frozen: Option<f32>,
}

impl DayClock {
    pub fn new(start: Option<Instant>) -> Self {
        Self {
            start,
            offset: 0.0,
            frozen: None,
        }
    }

    pub fn now(&self) -> f32 {
        self.elapsed().rem_euclid(DAY_CYCLE_SECONDS)
    }

    pub fn elapsed(&self) -> f32 {
        self.frozen
            .unwrap_or_else(|| self.offset + self.start.map_or(0.0, |s| s.elapsed().as_secs_f32()))
    }

    /// 实时画面按分钟取整；冻结和显式设置的时间保持精确，便于截图复现。
    pub fn visual_elapsed(&self) -> f32 {
        let elapsed = self.elapsed();
        if self.frozen.is_some() {
            elapsed
        } else {
            (elapsed / VISUAL_UPDATE_SECONDS).floor() * VISUAL_UPDATE_SECONDS
        }
    }

    pub fn frozen(&self) -> bool {
        self.frozen.is_some()
    }

    /// 加载期间暂停累计时间，仍沿用实时画面的整分钟天空采样。
    pub(super) fn set_running(&mut self, running: bool) {
        self.offset = self.elapsed();
        self.start = running.then(Instant::now);
    }

    pub fn set(&mut self, seconds: f32) {
        let day = self.elapsed().div_euclid(DAY_CYCLE_SECONDS);
        self.set_elapsed(day * DAY_CYCLE_SECONDS + seconds);
    }

    /// 从存档恢复累计运行时间。与 set 不同，这里保留完整天数供季节和天气继续演化。
    pub fn restore_elapsed(&mut self, seconds: f32) {
        self.set_elapsed(seconds.max(0.0));
    }

    fn set_elapsed(&mut self, seconds: f32) {
        if self.frozen.is_some() {
            self.frozen = Some(seconds);
        } else {
            self.offset = seconds - self.start.map_or(0.0, |s| s.elapsed().as_secs_f32());
        }
    }

    pub fn add(&mut self, seconds: f32) {
        self.set_elapsed(self.elapsed() + seconds);
    }

    pub fn freeze(&mut self, frozen: bool) {
        if frozen {
            if self.frozen.is_none() {
                self.frozen = Some(self.elapsed());
            }
        } else if let Some(seconds) = self.frozen.take() {
            self.offset = seconds - self.start.map_or(0.0, |s| s.elapsed().as_secs_f32());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_add_and_freeze_keep_the_same_time_source() {
        let mut clock = DayClock::new(None);
        assert_eq!(clock.now(), 0.0);
        clock.set(123.0);
        assert_eq!(clock.now(), 123.0);
        clock.add(10.0);
        assert_eq!(clock.now(), 133.0);
        clock.set(DAY_CYCLE_SECONDS + 100.0);
        assert_eq!(clock.now(), 100.0);
        clock.freeze(true);
        assert!(clock.frozen());
        clock.set(50.0);
        assert_eq!(clock.now(), 50.0);
        clock.add(5.0);
        assert_eq!(clock.now(), 55.0);
        assert_eq!(clock.elapsed(), DAY_CYCLE_SECONDS + 55.0);
        clock.add(DAY_CYCLE_SECONDS);
        assert_eq!(clock.elapsed(), 2.0 * DAY_CYCLE_SECONDS + 55.0);
        clock.freeze(false);
        assert!(!clock.frozen());
        assert_eq!(clock.now(), 55.0);
        clock.restore_elapsed(86_500.0);
        assert_eq!(clock.now(), 100.0);
        assert_eq!(clock.elapsed(), 86_500.0);
        clock.add(5.0);
        assert_eq!(clock.now(), 105.0);
    }

    #[test]
    fn paused_loading_preserves_saved_time_and_live_sky_sampling() {
        let mut clock = DayClock::new(Some(Instant::now()));
        clock.set_running(false);
        clock.restore_elapsed(DAY_CYCLE_SECONDS + 123.5);
        assert_eq!(clock.elapsed(), DAY_CYCLE_SECONDS + 123.5);
        assert_eq!(clock.visual_elapsed(), DAY_CYCLE_SECONDS + 120.0);
        clock.set_running(true);
        assert_eq!(clock.visual_elapsed(), DAY_CYCLE_SECONDS + 120.0);
    }

    #[test]
    fn live_visual_time_steps_once_per_minute_while_frozen_time_is_exact() {
        assert_eq!(DAY_CYCLE_SECONDS, 86_400.0);
        let mut clock = DayClock::new(None);
        clock.set(59.9);
        assert_eq!(clock.visual_elapsed(), 0.0);
        clock.set(60.0);
        assert_eq!(clock.visual_elapsed(), 60.0);
        clock.set(125.5);
        assert_eq!(clock.visual_elapsed(), 120.0);
        clock.freeze(true);
        clock.set(59.9);
        assert_eq!(clock.visual_elapsed(), 59.9);
    }
}
