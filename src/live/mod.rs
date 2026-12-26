//! Phát trực tiếp lên YouTube, Facebook, Twitch. Phần ở đây không phụ thuộc Windows nên thử được trên Linux.

pub mod feed;
pub mod flv;
pub mod net;
pub mod rtmp;
pub mod settings;
pub mod view;

use std::fmt;
use std::time::Duration;

/// Vì sao một lượt phát dừng lại.
#[derive(Clone, Debug, PartialEq)]
pub enum Fault {
    /// Lỗi mạng: thử lại thì có thể được.
    Net(String),
    /// Nền tảng từ chối: thường do khóa stream sai hoặc kênh chưa được phép phát.
    Refused(String),
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (Fault::Net(s) | Fault::Refused(s)) = self;
        f.write_str(s)
    }
}

impl From<std::io::Error> for Fault {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind::*;
        Fault::Net(match e.kind() {
            TimedOut | WouldBlock => "Mạng không phản hồi.".into(),
            ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof => "Kết nối bị ngắt.".into(),
            ConnectionRefused => "Máy chủ không nhận kết nối.".into(),
            _ => format!("Lỗi mạng: {e}."),
        })
    }
}

/// Lượt phát kéo dài quá mức này thì coi là đã phát được thật. Có nền tảng nhận khóa sai rồi mới ngắt.
pub const SOLID: Duration = Duration::from_secs(10);

/// Chờ bao lâu rồi thử lại; None nghĩa là thôi. `failures`: số lần hỏng liên tiếp, tính cả lần này.
/// `was_live`: từ lúc bấm phát đã có lượt nào phát được thật chưa.
pub fn retry_after(fault: &Fault, failures: u32, was_live: bool) -> Option<Duration> {
    let tries = match (was_live, fault) {
        (false, Fault::Refused(_)) => 0,
        (false, Fault::Net(_)) => 2,
        // Nền tảng có thể còn giữ phiên cũ một lúc sau khi rớt mạng.
        (true, Fault::Refused(_)) => 6,
        (true, Fault::Net(_)) => 24,
    };
    (failures <= tries).then(|| Duration::from_secs((1 << failures.min(4)).min(15)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_up_quickly_only_before_going_live() {
        let (net, refused) = (Fault::Net("x".into()), Fault::Refused("x".into()));
        assert_eq!(retry_after(&refused, 1, false), None);
        assert_eq!(retry_after(&net, 1, false), Some(Duration::from_secs(2)));
        assert_eq!(retry_after(&net, 3, false), None);
        let total: Duration = (1..).map_while(|n| retry_after(&net, n, true)).sum();
        assert!(total > Duration::from_secs(300) && total < Duration::from_secs(400), "{total:?}");
    }
}
