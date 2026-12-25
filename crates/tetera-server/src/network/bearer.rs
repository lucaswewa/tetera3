//! Who may call, once the server asks for the token (ADR-0033): teta-wot's bearer
//! [`Security`], as an [`Authenticator`], for every request it checks but those for the app's
//! files.
//!
//! teta-wot checks every Thing's affordance itself, and every route merged into the server
//! through a layer, whichever was merged first: so the app's routes, merged after the API's,
//! would need the token too, and a browser could never load the app that asks for it. This
//! authenticator lets the app's files through as anyone's, and asks the token of everything
//! else it is asked about: every affordance, and every route the API crates merge under
//! `/api/v1`. What teta-wot keeps public, the Thing Descriptions, discovery, the OpenAPI
//! document and the docs, it never asks about.

use super::Token;
use crate::web;
use teta_wot::http::axum::http::request::Parts;
use teta_wot::server::{Authenticator, Rejection, Security};
use teta_wot::td::SecurityScheme;
use teta_wot::{BoxFuture, Principal};

/// teta-wot's bearer security, for every request but the app's files.
pub(super) struct Bearer {
    /// The token, as teta-wot checks it: in the `Authorization` header or a WebSocket's first
    /// message, compared without stopping at the first difference.
    security: Security,
}

impl Bearer {
    /// The check of `token`.
    pub(super) fn new(token: &Token) -> Self {
        Self {
            security: Security::bearer(token.secret()),
        }
    }
}

impl Authenticator for Bearer {
    fn authenticate<'a>(
        &'a self,
        request: &'a Parts,
    ) -> BoxFuture<'a, Result<Principal, Rejection>> {
        if is_the_apps(request.uri.path()) {
            return Box::pin(async { Ok(Principal::anonymous()) });
        }
        self.security.authenticate(request)
    }

    /// The bearer scheme, in the `Authorization` header, which the Thing Descriptions and the
    /// OpenAPI document describe.
    fn security_scheme(&self) -> Option<(String, SecurityScheme)> {
        self.security.security_scheme()
    }
}

/// Whether `path` is one of the app's files, which anyone may load: its page, at `/` and
/// `/index.html`, and its assets, under `/assets/` ([`web::routes`]).
pub fn is_the_apps(path: &str) -> bool {
    let Some(path) = path.strip_prefix('/') else {
        return false;
    };
    path.is_empty()
        || path == web::INDEX
        || (path.strip_prefix(web::ASSETS)).is_some_and(|rest| rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use teta_wot::http::axum::http::Request;
    use teta_wot::http::axum::http::header::AUTHORIZATION;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    /// The `401` teta-wot's bearer security refuses a request with: its challenge names the
    /// scheme.
    fn refused() -> Rejection {
        Rejection::unauthorized(Some("Bearer realm=\"teta-wot\"".to_owned()))
    }

    /// Who the bearer of [`TOKEN`] says sent `GET path` with `authorization`, if anyone:
    /// `bearer` for the token's, and none for anyone's.
    fn says(path: &str, authorization: Option<&str>) -> Result<Option<String>, Rejection> {
        let mut request = Request::get(path);
        if let Some(value) = authorization {
            request = request.header(AUTHORIZATION, value);
        }
        let parts = request.body(()).unwrap().into_parts().0;
        let bearer = Bearer::new(&Token::parse(TOKEN).unwrap());
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let principal = runtime.block_on(bearer.authenticate(&parts))?;
        Ok(principal.id().map(str::to_owned))
    }

    #[test]
    fn the_api_takes_the_token_and_refuses_anything_else_with_401() {
        let token = Some("bearer".to_owned());
        for path in [
            "/api/v1/stage/position",
            "/api/v1/captures/7/zip",
            "/api/v1/action_invocations/1",
            "/api/v1",
        ] {
            assert_eq!(
                says(path, Some(&format!("Bearer {TOKEN}"))),
                Ok(token.clone())
            );
            // The scheme's name in any case, as RFC 7235 has it, and spaces around the token.
            assert_eq!(
                says(path, Some(&format!("bearer  {TOKEN} "))),
                Ok(token.clone())
            );
            for wrong in [
                None,
                Some(""),
                Some("Bearer"),
                Some("Bearer "),
                Some("Bearer 0123456789abcdef0123456789abcdee"),
                Some("Bearer 0123456789abcdef0123456789abcde"),
                Some("Bearer 0123456789abcdef0123456789abcdef0"),
                Some("Bearer 0123456789ABCDEF0123456789ABCDEF"),
                Some("Basic 0123456789abcdef0123456789abcdef"),
                Some("0123456789abcdef0123456789abcdef"),
            ] {
                assert_eq!(says(path, wrong), Err(refused()), "{path}: {wrong:?}");
            }
        }
    }

    #[test]
    fn the_apps_files_are_anyones_and_nothing_else_is() {
        for path in ["/", "/index.html", "/assets/index-1.js", "/assets/a/b.css"] {
            assert_eq!(says(path, None), Ok(None), "{path}");
            // A wrong token is no matter there.
            assert_eq!(says(path, Some("Bearer wrong")), Ok(None), "{path}");
        }
        for path in [
            "/api/v1/",
            "/api/v1/assets/level",
            "/api/v1/index.html",
            "/assets",
            "/assetsx/a.js",
            "/index.htm",
            "/index.html/x",
            "//",
            "",
            "/openapi.json",
        ] {
            assert!(!is_the_apps(path), "{path}");
        }
        assert_eq!(says("/api/v1/assets/level", None), Err(refused()));
    }

    #[test]
    fn it_describes_the_bearer_scheme_in_the_header() {
        let (name, scheme) = Bearer::new(&Token::parse(TOKEN).unwrap())
            .security_scheme()
            .expect("a scheme");
        assert_eq!(name, "bearer_sc");
        let scheme = serde_json::to_value(scheme).unwrap();
        assert_eq!(scheme["scheme"], "bearer", "{scheme}");
        assert_eq!(scheme["in"], "header", "{scheme}");
        assert_eq!(scheme["name"], "Authorization", "{scheme}");
    }
}
