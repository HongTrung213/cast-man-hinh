//! Chọn tốc độ nén: không vượt trần người dùng đặt, và tự hạ khi mạng nghẽn.

use std::time::{Duration, Instant};

/// Tiếng và phần đóng gói, kbps mỗi máy thu.
const SOUND: u32 = 130;
const LEAST: u32 = 400;
const SLOW: Duration = Duration::from_millis(200);
const CALM: Duration = Duration::from_secs(4);

/// kbps cho phần hình. `cap` là trần tính bằng Mbps cho mọi máy thu cộng lại, 0 là không đặt.
pub fn ceiling(quality: u32, cap: u32, viewers: usize) -> u32 {
    let share = if cap == 0 { u32::MAX } else { (cap * 1000 / viewers.max(1) as u32).saturating_sub(SOUND) };
    quality.min(share).max(LEAST)
}

pub struct Throttle {
    pub now: u32,
    max: u32,
    since: Instant,
}

impl Throttle {
    pub fn new(max: u32) -> Self {
        Throttle { now: max, max, since: Instant::now() }
    }

    pub fn set_max(&mut self, max: u32) {
        // Đang bị nghẽn thì vẫn giữ mức thấp, trừ khi trần mới còn thấp hơn.
        self.now = if self.now == self.max { max } else { self.now.min(max) };
        self.max = max;
    }

    /// Gọi đều đặn với độ trễ của hàng đợi. Trả về true nếu tốc độ vừa đổi.
    pub fn update(&mut self, lag: Duration, now: Instant) -> bool {
        let before = self.now;
        let waited = now.saturating_duration_since(self.since);
        if lag > SLOW {
            // Vừa hạ xong thì chờ xem có đỡ không, đừng hạ dồn dập.
            if waited > Duration::from_millis(700) || self.now == self.max {
                self.now = (self.now * 6 / 10).max(LEAST);
            }
            self.since = now;
        } else if self.now < self.max && waited > CALM {
            self.now = (self.now + (self.max / 8).max(100)).min(self.max);
            self.since = now;
        }
        self.now != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cap_is_shared_by_viewers() {
        assert_eq!(ceiling(3000, 0, 4), 3000);
        assert_eq!(ceiling(3000, 4, 1), 3000);
        assert_eq!(ceiling(6000, 4, 1), 3870);
        assert_eq!(ceiling(6000, 4, 2), 1870);
        assert_eq!(ceiling(6000, 2, 4), LEAST);
    }

    #[test]
    fn backs_off_quickly_and_recovers_slowly() {
        let mut t = Throttle::new(6000);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(!t.update(Duration::ZERO, at(10_000)));
        assert!(t.update(SLOW * 2, at(10_100)) && t.now == 3600);
        assert!(!t.update(SLOW * 2, at(10_200)));
        assert!(!t.update(Duration::ZERO, at(12_000)));
        assert!(t.update(Duration::ZERO, at(14_300)) && t.now == 4350);
        t.set_max(2000);
        assert_eq!(t.now, 2000);
    }
}
