//! A stand-in for `tetera-server`, for the test kit's own tests of how a start fails. It
//! takes the server's command line, `--config <file> --port <port>`, and says on standard
//! error what it was given: its configuration, `TETERA_FORCE_CPU`, `TETERA_HOST_HEALTH` and
//! `RUST_LOG`. Then, as
//! its own options say:
//!
//! - `--exit <code>`: exits with `code`, before it listens;
//! - `--silent`: listens, but never says where, and waits to be killed;
//! - `--refuse <n>`: answers the first `n` requests 503, as a server still starting might;
//!
//! and otherwise listens on 127.0.0.1 at the port, says so as the server does, and answers
//! every request 200 `{}`, saying on standard error what it was asked and what it answered.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| {
        let at = args.iter().position(|a| a == name)?;
        args.get(at + 1).cloned()
    };
    let variable = |name: &str| std::env::var(name).unwrap_or_default();
    eprintln!("fake: config={}", value("--config").unwrap_or_default());
    eprintln!("fake: TETERA_FORCE_CPU={}", variable("TETERA_FORCE_CPU"));
    eprintln!(
        "fake: TETERA_HOST_HEALTH={}",
        variable("TETERA_HOST_HEALTH")
    );
    eprintln!("fake: RUST_LOG={}", variable("RUST_LOG"));
    if let Some(code) = value("--exit") {
        eprintln!("fake: exiting {code}");
        std::process::exit(code.parse().unwrap_or(1));
    }
    let port: u16 = value("--port").and_then(|p| p.parse().ok()).unwrap_or(0);
    let listener = TcpListener::bind(("127.0.0.1", port)).expect("a port to listen on");
    let address = listener.local_addr().expect("the address it listens at");
    if args.iter().any(|a| a == "--silent") {
        loop {
            std::thread::park();
        }
    }
    println!("tetera-server: listening on http://{address}");
    let mut refuse: u32 = value("--refuse").and_then(|n| n.parse().ok()).unwrap_or(0);
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else {
            continue;
        };
        let Ok(reading) = stream.try_clone() else {
            continue;
        };
        let mut reader = BufReader::new(reading);
        let mut asked = String::new();
        let _ = reader.read_line(&mut asked);
        let mut header = String::new();
        while reader.read_line(&mut header).unwrap_or(0) > 0 && header != "\r\n" {
            header.clear();
        }
        let (status, body) = if refuse > 0 {
            refuse -= 1;
            ("503 Service Unavailable", "starting")
        } else {
            ("200 OK", "{}")
        };
        eprintln!("fake: {} answered {status}", asked.trim_end());
        let length = body.len();
        let answer = format!(
            "HTTP/1.1 {status}\r\ncontent-length: {length}\r\nconnection: close\r\n\r\n{body}"
        );
        let _ = stream.write_all(answer.as_bytes());
    }
}
