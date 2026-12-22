//! The built app, served by the routes the server adds beside its Things: its page and its
//! assets, each with its type and its caching; GET and HEAD alone; and every path that
//! could leave its folder refused, through a junction too.

mod common;

use common::{Scratch, Served, request};
use std::path::{Path, PathBuf};
use tetera_server::web::{self, WebRoot};

/// The page of the app in [`app`].
const PAGE: &str = "<!doctype html><title>Tetera</title>";

/// An app's folder in `scratch`: its page, a script, a font and a hidden file; and beside
/// the folder, a secret that no path may reach, in a folder of its own.
fn app(scratch: &Scratch) -> PathBuf {
    let dist = scratch.0.join("dist");
    let assets = dist.join("assets");
    std::fs::create_dir_all(assets.join("fonts")).unwrap();
    std::fs::write(dist.join("index.html"), PAGE).unwrap();
    std::fs::write(assets.join("index-abc123.js"), "export {}").unwrap();
    std::fs::write(assets.join("fonts").join("a-1.woff2"), [0u8, 1, 2]).unwrap();
    std::fs::write(assets.join(".hidden"), "hidden").unwrap();
    std::fs::write(dist.join(".packages.json"), "[]").unwrap();
    std::fs::create_dir_all(scratch.0.join("outside")).unwrap();
    std::fs::write(scratch.0.join("outside").join("secret.txt"), "secret").unwrap();
    std::fs::write(scratch.0.join("secret.txt"), "secret").unwrap();
    dist
}

/// The app in `dist`, served alone.
fn serve(dist: &Path) -> Served {
    let root = WebRoot::new(dist).unwrap();
    Served::new(move || vec![("the app", web::set(root))])
}

/// A junction at `link` to the folder `target`. Windows makes one without an
/// administrator's rights, where a symbolic link needs them.
fn junction(link: &Path, target: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .expect("cmd runs");
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
}

#[test]
fn the_page_and_an_asset_are_served_with_their_types_and_caching() {
    let scratch = Scratch::new("web-served");
    let served = serve(&app(&scratch));
    for path in ["/", "/index.html"] {
        let page = served.get(path);
        assert!(page.status.ends_with("200 OK"), "{path}: {}", page.status);
        assert_eq!(page.text(), PAGE);
        assert_eq!(
            page.header("content-type"),
            Some("text/html; charset=utf-8")
        );
        assert_eq!(page.header("cache-control"), Some("no-cache"));
    }
    let script = served.get("/assets/index-abc123.js");
    assert!(script.status.ends_with("200 OK"), "{}", script.status);
    assert_eq!(script.text(), "export {}");
    assert_eq!(
        script.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    assert_eq!(
        script.header("cache-control"),
        Some("max-age=31536000, immutable")
    );
    assert_eq!(script.header("x-content-type-options"), Some("nosniff"));
    let font = served.get("/assets/fonts/a-1.woff2");
    assert_eq!(font.header("content-type"), Some("font/woff2"));
    assert_eq!(font.body, [0, 1, 2]);
}

#[test]
fn head_answers_the_headers_without_the_body_and_nothing_else_is_allowed() {
    let scratch = Scratch::new("web-methods");
    let served = serve(&app(&scratch));
    let head = request(&served.address, "HEAD", "/assets/index-abc123.js");
    assert!(head.status.ends_with("200 OK"), "{}", head.status);
    assert!(head.body.is_empty());
    assert_eq!(
        head.header("cache-control"),
        Some("max-age=31536000, immutable")
    );
    assert_eq!(
        head.header("content-type"),
        Some("text/javascript; charset=utf-8")
    );
    for method in ["POST", "PUT", "DELETE"] {
        for path in ["/", "/assets/index-abc123.js"] {
            let refused = request(&served.address, method, path);
            assert!(
                refused.status.ends_with("405 Method Not Allowed"),
                "{method} {path}: {}",
                refused.status
            );
        }
    }
}

#[test]
fn each_path_that_could_leave_the_folder_is_refused() {
    let scratch = Scratch::new("web-refused");
    let dist = app(&scratch);
    // A junction out of the folder, to the secret beside it; and one inside it, followed.
    junction(&dist.join("assets").join("out"), &scratch.0.join("outside"));
    junction(
        &dist.join("assets").join("in"),
        &dist.join("assets").join("fonts"),
    );
    let served = serve(&dist);
    for path in [
        "/assets/../../secret.txt",
        "/assets/../index.html",
        "/assets/./index-abc123.js",
        "/assets/%2e%2e/%2e%2e/secret.txt",
        "/assets/%2E%2E%2F%2E%2E%2Fsecret.txt",
        "/assets/..%2f..%2fsecret.txt",
        "/assets/..%5c..%5csecret.txt",
        "/assets/fonts%2Fa-1.woff2",
        "/assets//secret.txt",
        "/assets/fonts//a-1.woff2",
        "/assets/out/secret.txt",
        "/assets/.hidden",
        "/assets/fonts",
        "/assets/missing.js",
        "/assets/index-abc123.js.",
        "/assets/index-abc123.js::$DATA",
        "/assets/C:/Windows/win.ini",
        "/assets/C:secret.txt",
        "/.packages.json",
        "/secret.txt",
    ] {
        let refused = served.get(path);
        assert!(
            refused.status.ends_with("404 Not Found"),
            "{path}: {}",
            refused.status
        );
        assert_ne!(refused.text(), "secret", "{path}");
        assert_ne!(refused.text(), "hidden", "{path}");
    }
    assert_eq!(served.get("/assets/in/a-1.woff2").body, [0, 1, 2]);
}
