//! `rustash-fakecloud [ADDR]`: run the fake Microsoft/Google services until
//! killed (used by `tools/gui-shots/run.sh`). Prints `FAKECLOUD <base url>`.

fn main() {
    let addr = std::env::args().nth(1).unwrap_or_else(|| "127.0.0.1:0".into());
    let cloud = rustash_fakecloud::FakeCloud::start_on(&addr);
    println!("FAKECLOUD {}", cloud.base());
    use std::io::Write;
    let _ = std::io::stdout().flush();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}
