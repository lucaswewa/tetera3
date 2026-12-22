//! The built app, served on the API's own origin, as OpenFlexure's server serves its app on
//! its port (ADR-0015): `/` and `/index.html` answer its page, and `/assets/{*path}` the
//! files its build made. Vite puts every file but the page under `assets/`, so these three
//! routes are all the app needs. teta-wot answers none of them, and a Thing named `assets`
//! is refused ([`RESERVED`]), so none of them hides a Thing.
//!
//! GET and HEAD only; nothing lists a folder. A path that could leave the folder, or that
//! Windows would read as something other than a file in it, is refused before the disk is
//! asked: a part that is empty, begins with a dot, as `..` does, or ends with a dot or a
//! space, which Windows drops; a backslash, which Windows reads as a separator, or a colon,
//! which it reads as a drive or a stream; a name Windows keeps for a device, as `CON` or
//! `COM3`, with or without an extension; and anything percent-encoded or beyond ASCII, as
//! Vite's names never are. What is left is resolved, junctions and links and all, and must
//! still be inside the folder. Each refusal is a 404, as a file that isn't there is.
//!
//! The page is asked for again each time, so a new build is seen at once; the assets are
//! kept for a year, as each one's name holds a hash of what it holds.
//!
//! Without a build in its folder, the server serves the API alone, and says so in its log
//! ([`find`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use teta_wot::http::axum::Router;
use teta_wot::http::axum::extract::State;
use teta_wot::http::axum::http::{HeaderValue, StatusCode, Uri, header};
use teta_wot::http::axum::response::{IntoResponse, Response};
use teta_wot::http::axum::routing::get;
use tetera_api_core::ThingSet;
use tetera_ext_api::core::{Error, Result};

/// The app's page, in its folder.
pub const INDEX: &str = "index.html";

/// The folder of the build's other files, in the app's folder, and the path they are served
/// under.
pub const ASSETS: &str = "assets";

/// The names no Thing may take, as the app's routes would hide it.
pub const RESERVED: [&str; 1] = [ASSETS];

/// The page's caching: asked for again each time, so a new build is seen at once.
const NO_CACHE: &str = "no-cache";

/// The assets' caching: kept for a year, as each name holds a hash of what it holds.
const IMMUTABLE: &str = "max-age=31536000, immutable";

/// The built app's folder, checked: it exists, and holds `index.html`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebRoot {
    /// The folder, resolved: each file served must be inside it.
    resolved: PathBuf,
    /// The folder as it was named, made absolute, for people.
    shown: PathBuf,
}

impl WebRoot {
    /// The app in `folder`; refused, saying why, unless the folder holds `index.html`.
    pub fn new(folder: &Path) -> Result<Self> {
        let shown = std::path::absolute(folder).unwrap_or_else(|_| folder.to_path_buf());
        let resolved = folder.canonicalize().map_err(|e| {
            Error::not_found(format!(
                "the app's folder {} won't open: {e}",
                shown.display()
            ))
        })?;
        if !resolved.join(INDEX).is_file() {
            return Err(Error::not_found(format!(
                "the app's folder {} holds no {INDEX}: build the app with `npm run build` in web/",
                shown.display()
            )));
        }
        Ok(Self { resolved, shown })
    }

    /// The folder, resolved.
    pub fn path(&self) -> &Path {
        &self.resolved
    }

    /// The folder as it was named, made absolute.
    pub fn shown(&self) -> &Path {
        &self.shown
    }
}

/// The app built in `folder`, if one is: otherwise none, and the server serves the API
/// alone, saying so in its log, with why.
pub fn find(folder: &Path) -> Option<WebRoot> {
    match WebRoot::new(folder) {
        Ok(root) => {
            tracing::info!(folder = %root.shown().display(), "the app is served at /");
            Some(root)
        }
        Err(e) => {
            tracing::warn!(why = %e, "the app isn't served: the API is served alone");
            None
        }
    }
}

/// The app's routes as a [`ThingSet`] of no Things, served beside the API crates' sets.
pub fn set(root: WebRoot) -> ThingSet {
    ThingSet::new().routes(routes(root))
}

/// The app's routes: `/`, `/index.html` and `/assets/{*path}`, GET and HEAD alone.
pub fn routes(root: WebRoot) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/index.html", get(page))
        .route("/assets/{*path}", get(asset))
        .with_state(Arc::new(root))
}

async fn page(State(root): State<Arc<WebRoot>>) -> Response {
    serve(root.resolved.join(INDEX), NO_CACHE).await
}

/// The path is read from the request's own URI, not from axum's capture, which has decoded
/// it: an encoded slash or dot must be seen as it was sent.
async fn asset(State(root): State<Arc<WebRoot>>, uri: Uri) -> Response {
    let file = match uri.path().strip_prefix("/assets/") {
        Some(asked) => inside(&root, asked).await,
        None => None,
    };
    match file {
        Some(file) => serve(file, IMMUTABLE).await,
        None => not_found(),
    }
}

/// The file `asked` names under the assets' folder, if each of its parts is plain and it
/// resolves inside the app's folder.
async fn inside(root: &WebRoot, asked: &str) -> Option<PathBuf> {
    if !plain(asked) {
        return None;
    }
    let named = (asked.split('/')).fold(root.resolved.join(ASSETS), |path, part| path.join(part));
    let file = tokio::fs::canonicalize(&named).await.ok()?;
    file.starts_with(&root.resolved).then_some(file)
}

/// Whether `asked` is a path of plain parts, each a name that Windows reads as a file's:
/// none empty, none beginning with a dot or ending with a dot or a space, and none a
/// device's; and nothing escaped, encoded, or beyond ASCII.
fn plain(asked: &str) -> bool {
    asked.is_ascii()
        && !asked.contains(['%', '\\', ':'])
        && asked.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && !part.ends_with(['.', ' '])
                && !device(part)
        })
}

/// Whether `part` names a device that Windows keeps the name of, whatever its case and its
/// extension: `CON`, `PRN`, `AUX`, `NUL`, `CONIN$`, `CONOUT$` and `CLOCK$`, `COM0` to
/// `COM9`, and `LPT0` to `LPT9`.
fn device(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end();
    let stem = stem.to_ascii_uppercase();
    match stem.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" | "CLOCK$" => true,
        _ => {
            (stem.starts_with("COM") || stem.starts_with("LPT"))
                && stem.len() == 4
                && stem.as_bytes()[3].is_ascii_digit()
        }
    }
}

/// File `path`, with its type and `cache`; a 404 if it isn't a file.
async fn serve(path: PathBuf, cache: &'static str) -> Response {
    if !tokio::fs::metadata(&path).await.is_ok_and(|m| m.is_file()) {
        return not_found();
    }
    match tokio::fs::read(&path).await {
        Ok(body) => (
            [
                (
                    header::CONTENT_TYPE,
                    HeaderValue::from_static(type_of(&path)),
                ),
                (header::CACHE_CONTROL, HeaderValue::from_static(cache)),
                (
                    header::X_CONTENT_TYPE_OPTIONS,
                    HeaderValue::from_static("nosniff"),
                ),
            ],
            body,
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, "not found").into_response()
}

/// The content type of file `path`, by its extension.
fn type_of(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of the test's own in the temporary folder, removed when it drops.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("tetera-web-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_without_its_page_is_refused_and_says_why() {
        let scratch = Scratch::new("root");
        let dist = scratch.0.join("dist");
        let missing = WebRoot::new(&dist).unwrap_err().to_string();
        assert!(missing.contains("the app's folder"), "{missing}");
        assert!(missing.contains(&dist.display().to_string()), "{missing}");
        assert!(find(&dist).is_none());
        std::fs::create_dir_all(&dist).unwrap();
        let empty = WebRoot::new(&dist).unwrap_err().to_string();
        assert!(empty.contains("holds no index.html"), "{empty}");
        assert!(empty.contains("`npm run build` in web/"), "{empty}");
        std::fs::write(dist.join(INDEX), "<!doctype html>").unwrap();
        let built = WebRoot::new(&dist).unwrap();
        assert_eq!(built.path(), dist.canonicalize().unwrap());
        assert_eq!(built.shown(), dist);
        assert_eq!(find(&dist), Some(built));
    }

    #[test]
    fn a_plain_path_names_a_file_windows_reads_as_one() {
        for asked in [
            "index-abc123.js",
            "fonts/a-1.woff2",
            "a.b.c",
            "console.js",
            "com10.js",
            "lpt.css",
            "nul-1.js",
            "auxiliary.js",
        ] {
            assert!(plain(asked), "{asked:?}");
        }
        for asked in [
            // Empty, or reaching out by dots.
            "",
            "/",
            "a//b",
            "fonts/",
            "..",
            "../secret.txt",
            "fonts/../../secret.txt",
            "./index.js",
            ".hidden",
            "fonts/.hidden",
            // Escaped or encoded.
            "..\\secret.txt",
            "fonts\\a-1.woff2",
            "%2e%2e/secret.txt",
            "fonts%2Fa-1.woff2",
            "caf\u{e9}.js",
            // A drive or a stream.
            "C:/Windows/win.ini",
            "C:secret.txt",
            "index.js:hidden",
            "index.js::$DATA",
            // What Windows drops from a name's end.
            "index.js.",
            "index.js ",
            "fonts./a-1.woff2",
            // A device, by any case and extension.
            "CON",
            "con",
            "con.js",
            "NUL.tar.gz",
            "aux",
            "PRN.txt",
            "COM1",
            "com9.js",
            "LPT0",
            "lpt3.txt",
            "CONIN$",
            "conout$.js",
            "CLOCK$",
            "fonts/CON/a-1.woff2",
        ] {
            assert!(!plain(asked), "{asked:?}");
        }
    }

    #[test]
    fn each_type_comes_from_the_extension() {
        for (name, kind) in [
            ("a.html", "text/html; charset=utf-8"),
            ("a.js", "text/javascript; charset=utf-8"),
            ("a.mjs", "text/javascript; charset=utf-8"),
            ("a.css", "text/css; charset=utf-8"),
            ("a.json", "application/json"),
            ("a.js.map", "application/json"),
            ("a.svg", "image/svg+xml"),
            ("a.png", "image/png"),
            ("a.jpg", "image/jpeg"),
            ("a.jpeg", "image/jpeg"),
            ("a.webp", "image/webp"),
            ("a.ico", "image/x-icon"),
            ("a.woff2", "font/woff2"),
            ("a.woff", "font/woff"),
            ("a.wasm", "application/wasm"),
            ("a.txt", "text/plain; charset=utf-8"),
            ("a", "application/octet-stream"),
            ("a.unknown", "application/octet-stream"),
        ] {
            assert_eq!(type_of(Path::new(name)), kind, "{name}");
        }
    }
}
