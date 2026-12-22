//! Text with a little emphasis, and links: a list of [`Span`]s, never markup. The app draws
//! each span as an element of its own, so a panel's text can't become HTML (ADR-0011).
//!
//! ```
//! use tetera_ui_api::RichText;
//!
//! let text = RichText::from("Dark frames are ")
//!     .bold("subtracted")
//!     .and(". See ")
//!     .link("the guide", "https://example.org/darks")
//!     .link("nothing", "javascript:alert(1)");
//! assert_eq!(text.spans()[3].href.as_deref(), Some("https://example.org/darks"));
//! assert_eq!(text.spans()[4].href, None);
//! ```

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Text with a little emphasis, and links: a list of spans. `&str` converts to plain text,
/// and the methods add to it. Its builders drop control characters, and links that aren't
/// to the web; [`Panel::problems`](crate::Panel::problems) finds them in text read from JSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct RichText(Vec<Span>);

/// A run of text, and how it is shown.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[non_exhaustive]
pub struct Span {
    /// The text, without control characters.
    pub text: String,
    /// Shown bold.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub bold: bool,
    /// Shown in italics.
    #[serde(default, skip_serializing_if = "crate::is_false")]
    pub italic: bool,
    /// A link, opened outside the app: only an `http` or `https` URL with a host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub href: Option<String>,
}

impl RichText {
    /// Its spans, in order.
    pub fn spans(&self) -> &[Span] {
        &self.0
    }

    /// Adds plain text.
    pub fn and(self, text: &str) -> Self {
        self.span(text, Span::default())
    }

    /// Adds bold text.
    pub fn bold(self, text: &str) -> Self {
        let bold = Span {
            bold: true,
            ..Span::default()
        };
        self.span(text, bold)
    }

    /// Adds italic text.
    pub fn italic(self, text: &str) -> Self {
        let italic = Span {
            italic: true,
            ..Span::default()
        };
        self.span(text, italic)
    }

    /// Adds a link to `href`, opened outside the app. Unless `href` is an `http` or `https`
    /// URL with a host, the text is added as plain text.
    pub fn link(self, text: &str, href: &str) -> Self {
        let link = Span {
            href: is_web_link(href).then(|| href.to_owned()),
            ..Span::default()
        };
        self.span(text, link)
    }

    fn span(mut self, text: &str, span: Span) -> Self {
        let text = text.chars().filter(|c| !c.is_control()).collect();
        self.0.push(Span { text, ..span });
        self
    }

    /// What is wrong with it, if anything: a control character, or a link that isn't to the
    /// web. Its builders never make either; text read from JSON may hold them.
    pub(crate) fn problems(&self) -> Vec<String> {
        let mut found = Vec::new();
        for (n, span) in self.0.iter().enumerate() {
            if span.text.chars().any(char::is_control) {
                found.push(format!("span {n} holds a control character"));
            }
            if let Some(href) = span.href.as_deref().filter(|href| !is_web_link(href)) {
                found.push(format!(
                    "span {n} links to {href:?}, which isn't an http or https URL with a host"
                ));
            }
        }
        found
    }
}

impl From<&str> for RichText {
    fn from(text: &str) -> Self {
        RichText::default().and(text)
    }
}

/// Whether `href` is an `http` or `https` URL with a host, and no space or control
/// character.
fn is_web_link(href: &str) -> bool {
    let Some((scheme, rest)) = href.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
    let clean = !href.chars().any(|c| c.is_control() || c.is_whitespace());
    web && clean && !host.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_web_links_and_drops_control_characters() {
        let text = RichText::from("a\u{7}b")
            .link("web", "https://example.org/a?b#c")
            .link("plain", "HTTP://example.org")
            .link("script", "javascript:alert(1)")
            .link("files", "ftp://example.org")
            .link("hostless", "https:///path")
            .link("spaced", "https://example.org/a b");
        let hrefs: Vec<_> = text.0.iter().map(|span| span.href.as_deref()).collect();
        assert_eq!(text.0[0].text, "ab");
        assert_eq!(
            hrefs,
            [
                None,
                Some("https://example.org/a?b#c"),
                Some("HTTP://example.org"),
                None,
                None,
                None,
                None
            ]
        );
        assert_eq!(text.problems(), Vec::<String>::new());
    }

    #[test]
    fn text_read_from_json_is_checked_for_what_the_builders_drop() {
        let json = r#"[{"text": "a\u0007b"}, {"text": "x", "href": "javascript:alert(1)"}]"#;
        let text: RichText = serde_json::from_str(json).unwrap();
        assert_eq!(
            text.problems(),
            [
                "span 0 holds a control character",
                "span 1 links to \"javascript:alert(1)\", which isn't an http or https URL \
                 with a host"
            ]
        );
    }
}
