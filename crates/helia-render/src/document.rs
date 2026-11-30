//! The full HTML document shell.

use crate::escape::{self, push_attr};

/// What goes in `<head>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DocHead {
    /// Plain-text `<title>`.
    pub title: String,
    /// `<html lang>`; `en` when `None`.
    pub lang: Option<String>,
    /// Stylesheet URLs, in order (`<link rel="stylesheet">`).
    pub css: Vec<String>,
    /// Script URLs, in order (`<script src defer>`; `.mjs` URLs load as
    /// modules).
    pub scripts: Vec<String>,
    /// Script URLs run first, blocking, before the stylesheets
    /// (`<script src>`; `[theme] head-js`).
    pub head_scripts: Vec<String>,
    /// `<base href>`.
    pub base_url: Option<String>,
    /// `<meta>` tags as `(name, content)`; names starting with `og:` use the
    /// `property` attribute.
    pub meta: Vec<(String, String)>,
    /// No top bar on this page, whatever else is set (`[theme] topbar = false`).
    pub no_topbar: bool,
    /// URL of the home page: a top bar linking to it opens the body.
    pub home: Option<String>,
    /// This page is the home page (its link is marked `aria-current`).
    pub home_current: bool,
    /// Text of the home link; `⌂ Home` when `None`.
    pub site_name: Option<String>,
    /// Further top bar links, after the home link.
    pub nav: Vec<NavLink>,
    /// Search is on: the top bar ends with the search button (search.js
    /// opens the palette from it), written here so the bar never changes
    /// once the page has loaded.
    pub search: bool,
    /// The site's JSON Feed, advertised as `<link rel="alternate">`: (title,
    /// URL).
    pub feed: Option<(String, String)>,
}

/// A top bar link (`[theme] nav`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NavLink {
    pub label: String,
    pub url: String,
    /// The link points at this page (`aria-current="page"`).
    pub current: bool,
}

/// The favicon: a sunflower (Helianthus), as an inline SVG so no file is needed.
pub const FAVICON: &str = "data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 viewBox=%220 0 100 100%22%3E\
%3Ctext y=%22.9em%22 font-size=%2290%22%3E%F0%9F%8C%BB%3C/text%3E%3C/svg%3E";

/// The top bar's search button (the markup search.js would otherwise make).
pub const SEARCH_BUTTON: &str = "<button type=\"button\" class=\"helia-search-button\" aria-label=\"Search (/ or Ctrl+K)\" aria-haspopup=\"dialog\">\
<span class=\"helia-search-icon\">\u{2315}</span><span class=\"helia-search-label\">Search</span><kbd class=\"helia-search-key\">/</kbd></button>";

/// Wrap a rendered body in a complete HTML5 document.
pub fn render_document(head: &DocHead, body_html: &str) -> String {
    let mut s = String::with_capacity(body_html.len() + 1024);
    s.push_str("<!DOCTYPE html>\n<html");
    push_attr(&mut s, "lang", head.lang.as_deref().unwrap_or("en"));
    s.push_str(">\n<head>\n<meta charset=\"utf-8\">\n");
    s.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    s.push_str("<meta name=\"color-scheme\" content=\"light dark\">\n");
    s.push_str("<title>");
    escape::text(&mut s, &head.title);
    s.push_str("</title>\n");
    s.push_str("<link rel=\"icon\"");
    push_attr(&mut s, "href", FAVICON);
    s.push_str(">\n");
    if let Some(b) = &head.base_url {
        s.push_str("<base");
        push_attr(&mut s, "href", b);
        s.push_str(">\n");
    }
    for (k, v) in &head.meta {
        s.push_str("<meta");
        push_attr(&mut s, if k.starts_with("og:") { "property" } else { "name" }, k);
        push_attr(&mut s, "content", v);
        s.push_str(">\n");
    }
    // the feed: Atom (`feed.xml`) first, which every reader takes, then the same as JSON Feed
    if let Some((title, href)) = &head.feed {
        for (ty, h) in
            [("application/atom+xml", href.clone()), ("application/feed+json", href.replace("feed.xml", "feed.json"))]
        {
            s.push_str("<link rel=\"alternate\"");
            push_attr(&mut s, "type", ty);
            push_attr(&mut s, "title", title);
            push_attr(&mut s, "href", &h);
            s.push_str(">\n");
        }
    }
    for j in &head.head_scripts {
        s.push_str("<script");
        push_attr(&mut s, "src", j);
        s.push_str("></script>\n");
    }
    for c in &head.css {
        s.push_str("<link rel=\"stylesheet\"");
        push_attr(&mut s, "href", c);
        s.push_str(">\n");
    }
    for j in &head.scripts {
        s.push_str("<script");
        if j.ends_with(".mjs") {
            s.push_str(" type=\"module\"");
        } else {
            s.push_str(" defer");
        }
        push_attr(&mut s, "src", j);
        s.push_str("></script>\n");
    }
    s.push_str("</head>\n<body>\n");
    if !head.no_topbar && (head.home.is_some() || !head.nav.is_empty() || head.search) {
        s.push_str("<nav class=\"helia-topbar\">");
        if let Some(home) = &head.home {
            s.push_str("<a class=\"helia-home\"");
            push_attr(&mut s, "href", home);
            if head.home_current {
                s.push_str(" aria-current=\"page\"");
            }
            s.push('>');
            match &head.site_name {
                Some(name) => escape::text(&mut s, name),
                None => s.push_str("\u{2302} Home"),
            }
            s.push_str("</a>");
        }
        if !head.nav.is_empty() {
            s.push_str("<ul class=\"helia-nav-links\">");
            for l in &head.nav {
                s.push_str("<li><a");
                push_attr(&mut s, "href", &l.url);
                if l.current {
                    s.push_str(" aria-current=\"page\"");
                }
                s.push('>');
                escape::text(&mut s, &l.label);
                s.push_str("</a></li>");
            }
            s.push_str("</ul>");
        }
        if head.search {
            s.push_str(SEARCH_BUTTON);
        }
        s.push_str("</nav>\n");
    }
    s.push_str(body_html);
    if !body_html.ends_with('\n') {
        s.push('\n');
    }
    s.push_str("</body>\n</html>\n");
    s
}
