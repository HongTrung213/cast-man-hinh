#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    dtlm::win::main();
}

/// Trên Linux chỉ để thử: Bluetooth được thay bằng cổng TCP 8731 trên chính máy này.
#[cfg(not(windows))]
fn main() {
    use dtlm::{core, link, store, web};
    use std::path::{Path, PathBuf};

    struct Desk;
    impl core::Host for Desk {
        fn show(&self) {
            println!("show");
        }
        fn open(&self, p: &Path) {
            println!("open {}", p.display());
        }
        fn reveal(&self, p: &Path) {
            println!("reveal {}", p.display());
        }
        fn recycle(&self, p: &Path) -> bool {
            std::fs::remove_file(p).is_ok()
        }
        fn bluetooth_settings(&self) {
            println!("bluetooth");
        }
    }

    let dir = PathBuf::from(std::env::args().nth(1).expect("cần thư mục dữ liệu"));
    let c = core::Core::start(store::Store::load(dir.join("app")), dir.join("nhan"), "Máy tính thử".into(), Box::new(Desk));
    let (w, l) = web::Web::listen().unwrap();
    println!("{}", w.address());
    let fake = std::net::TcpListener::bind("127.0.0.1:8731").unwrap();
    c.set_bluetooth("on");
    let core = c.clone();
    std::thread::spawn(move || {
        for s in fake.incoming().flatten() {
            let core = core.clone();
            std::thread::spawn(move || core.bluetooth(link::Pipe::tcp(s).unwrap(), "thu".into()));
        }
    });
    web::serve(c, l, &w);
}
