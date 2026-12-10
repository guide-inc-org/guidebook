use super::renderer::has_url_scheme;
use crate::builder::TocItem;
use crate::parser::{BookConfig, FrontMatter, Summary, SummaryItem};
use anyhow::Result;
use tera::{Context, Tera};

pub struct Templates {
    tera: Tera,
}

impl Templates {
    pub fn new(_config: &BookConfig) -> Result<Self> {
        let mut tera = Tera::default();

        // Register the main page template
        tera.add_raw_template("page.html", PAGE_TEMPLATE)?;

        Ok(Self { tera })
    }

    /// Render a page with front matter metadata support
    #[allow(clippy::too_many_arguments)]
    pub fn render_page_with_meta(
        &self,
        title: &str,
        content: &str,
        root_path: &str,
        config: &BookConfig,
        summary: &Summary,
        current_path: Option<&str>,
        toc_items: &[TocItem],
        front_matter: Option<&FrontMatter>,
        lang_prefix: Option<&str>,
    ) -> Result<String> {
        let mut context = Context::new();

        context.insert("title", title);
        context.insert("book_title", &config.title);
        context.insert("content", content);
        context.insert("root_path", root_path);

        // Check plugin features
        let collapsible = config.is_plugin_enabled("collapsible-chapters");
        context.insert("collapsible", &collapsible);
        let chapters_expanded = config.chapters_expanded();

        // Generate sidebar HTML - links need root_path prefix
        // The root of the site is above the directory of the language
        let site_root = lang_prefix.map(|_| format!("../{root_path}"));
        let sidebar = generate_sidebar(
            &summary.items,
            current_path,
            root_path,
            collapsible,
            chapters_expanded,
            site_root.as_deref(),
        );
        context.insert("sidebar", &sidebar);

        // Generate prev/next navigation
        let (prev_page, next_page) = get_prev_next_pages(&summary.items, current_path);
        context.insert("prev_url", &prev_page.as_ref().map(|(url, _)| url.clone()));
        context.insert("prev_title", &prev_page.map(|(_, title)| title));
        context.insert("next_url", &next_page.as_ref().map(|(url, _)| url.clone()));
        context.insert("next_title", &next_page.map(|(_, title)| title));

        // Check plugin features
        context.insert(
            "back_to_top",
            &config.is_plugin_enabled("back-to-top-button"),
        );
        context.insert("mermaid", &config.is_plugin_enabled("mermaid-md-adoc"));
        context.insert("fontsettings", &config.is_plugin_enabled("fontsettings"));
        context.insert("math", &config.math);

        // Generate TOC HTML
        let toc_html = generate_toc_html(toc_items);
        context.insert("toc", &toc_html);
        context.insert("has_toc", &!toc_items.is_empty());

        // Custom styles
        let has_custom_style = config.get_website_style().is_some();
        context.insert("has_custom_style", &has_custom_style);

        // Add book variables to context (accessible as {{ book.xxx }} in templates)
        if !config.variables.is_empty() {
            context.insert("book", &config.variables);
        }

        // Add front matter metadata
        if let Some(fm) = front_matter {
            if let Some(ref desc) = fm.description {
                context.insert("description", desc);
                context.insert("has_description", &true);
            } else {
                context.insert("description", &"");
                context.insert("has_description", &false);
            }
        } else {
            context.insert("description", &"");
            context.insert("has_description", &false);
        }

        let html = self.tera.render("page.html", &context)?;
        Ok(html)
    }
}

/// Get the previous and next pages based on the summary order
#[allow(clippy::type_complexity)]
fn get_prev_next_pages(
    items: &[SummaryItem],
    current_path: Option<&str>,
) -> (Option<(String, String)>, Option<(String, String)>) {
    // Flatten all pages into a list
    let pages = flatten_pages(items);

    if let Some(current) = current_path {
        // Find current page index
        let current_idx = pages.iter().position(|(path, _)| path == current);

        if let Some(idx) = current_idx {
            let prev = if idx > 0 {
                pages.get(idx - 1).cloned()
            } else {
                None
            };
            let next = pages.get(idx + 1).cloned();
            return (prev, next);
        }
    }

    (None, None)
}

/// Convert a source page path (.md / .adoc / .asciidoc) to its .html output
/// path. Only a trailing extension is converted — a blanket .replace() would
/// also rewrite mid-path occurrences (e.g. "v1.md.backup/notes.md").
/// A trailing "#anchor" fragment is preserved.
pub(crate) fn source_path_to_html(path: &str) -> String {
    let (file_part, fragment) = match path.find('#') {
        Some(pos) => (&path[..pos], &path[pos..]),
        None => (path, ""),
    };

    for ext in [".md", ".adoc", ".asciidoc"] {
        if let Some(stem) = file_part.strip_suffix(ext) {
            return format!("{}.html{}", stem, fragment);
        }
    }

    path.to_string()
}

/// Whether a path in a summary leads to another site
pub(crate) fn is_external_link(path: &str) -> bool {
    has_url_scheme(path) || path.starts_with("//")
}

/// Whether a path in a summary leads to a source file that is built into a page
pub(crate) fn is_page_source(path: &str) -> bool {
    let file = path.split('#').next().unwrap_or(path);
    !is_external_link(path)
        && [".md", ".adoc", ".asciidoc"]
            .iter()
            .any(|extension| file.ends_with(extension))
}

/// Flatten summary items into a list of (html_path, title)
fn flatten_pages(items: &[SummaryItem]) -> Vec<(String, String)> {
    let mut pages = Vec::new();

    for item in items {
        if let SummaryItem::Link {
            title,
            path,
            children,
        } = item
        {
            if let Some(md_path) = path {
                // Remove leading slash and convert extension to .html
                // Not to another site or to a directory that is not a page of this language
                let is_page_of_book = is_page_source(md_path) || !md_path.starts_with('/');
                if !is_external_link(md_path) && is_page_of_book {
                    let html_path = source_path_to_html(md_path.trim_start_matches('/'));
                    pages.push((html_path, title.clone()));
                }
            }
            // Recursively add children
            pages.extend(flatten_pages(children));
        }
    }

    pages
}

/// Whether a summary link points at the page being built.
fn path_is_active(path: &Option<String>, current: &str) -> bool {
    let Some(path) = path else {
        return false;
    };
    !is_external_link(path) && source_path_to_html(path.trim_start_matches('/')) == current
}

/// Whether `item` or one of its descendants links to the page being built.
fn subtree_active(item: &SummaryItem, current_path: Option<&str>) -> bool {
    let Some(current) = current_path else {
        return false;
    };
    match item {
        SummaryItem::Link { path, children, .. } => {
            path_is_active(path, current)
                || children
                    .iter()
                    .any(|child| subtree_active(child, current_path))
        }
        _ => false,
    }
}

fn generate_sidebar(
    items: &[SummaryItem],
    current_path: Option<&str>,
    prefix: &str,
    collapsible: bool,
    chapters_expanded: bool,
    site_root: Option<&str>,
) -> String {
    let mut html = String::new();

    for item in items {
        match item {
            SummaryItem::Link {
                title,
                path,
                children,
            } => {
                // Check if this is a book-root-relative path (starts with /)
                let is_book_root_relative =
                    path.as_ref().map(|p| p.starts_with('/')).unwrap_or(false);

                let is_external = path.as_deref().is_some_and(is_external_link);

                // Remove leading slash and convert extension to .html
                let html_path = path.as_ref().map(|p| {
                    if is_external {
                        p.clone()
                    } else {
                        source_path_to_html(p.trim_start_matches('/'))
                    }
                });
                let is_active = current_path
                    .map(|cp| path_is_active(path, cp))
                    .unwrap_or(false);

                let has_children = !children.is_empty();
                // Open by default, or only on the path to the current page when
                // the book asks for collapsed chapters.
                let should_expand =
                    has_children && (chapters_expanded || subtree_active(item, current_path));

                let active_class = if is_active { " active" } else { "" };
                // Only add expandable class if collapsible plugin is enabled
                let expandable_class = if has_children && collapsible {
                    " expandable"
                } else {
                    ""
                };
                let expanded_class = if has_children && should_expand {
                    " expanded"
                } else {
                    ""
                };

                html.push_str(&format!(
                    r#"<li class="chapter{}{}{}">"#,
                    active_class, expandable_class, expanded_class
                ));

                if let Some(ref hp) = html_path {
                    // For multi-language books, root-relative paths go to the root of the site.
                    // Not the ones to a page: a page is always built in the language's directory.
                    let is_page = path.as_deref().is_some_and(is_page_source);
                    let href_prefix = match site_root {
                        _ if is_external => "",
                        Some(site_root) if is_book_root_relative && !is_page => site_root,
                        _ => prefix,
                    };
                    let target = if is_external {
                        r#" target="_blank""#
                    } else {
                        ""
                    };
                    // Escape the href value too — the path comes from
                    // SUMMARY.md and a raw quote would break out of the
                    // attribute (title on the same line was already escaped)
                    html.push_str(&format!(
                        r#"<a href="{}{}"{}>{}</a>"#,
                        href_prefix,
                        html_escape(hp),
                        target,
                        html_escape(title)
                    ));
                } else {
                    html.push_str(&format!(
                        r#"<span class="chapter-title">{}</span>"#,
                        html_escape(title)
                    ));
                }

                if has_children {
                    html.push_str("<ul class=\"articles\">");
                    html.push_str(&generate_sidebar(
                        children,
                        current_path,
                        prefix,
                        collapsible,
                        chapters_expanded,
                        site_root,
                    ));
                    html.push_str("</ul>");
                }

                html.push_str("</li>");
            }
            SummaryItem::Separator => {
                html.push_str(r#"<li class="divider"></li>"#);
            }
            SummaryItem::PartTitle(part_title) => {
                html.push_str(&format!(
                    r#"<li class="part-title"><span>{}</span></li>"#,
                    html_escape(part_title)
                ));
            }
        }
    }

    html
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Generate TOC HTML from heading items
fn generate_toc_html(items: &[TocItem]) -> String {
    if items.is_empty() {
        return String::new();
    }

    let mut html = String::from("<ul class=\"toc-list\">");

    for item in items {
        let indent_class = match item.level {
            2 => "toc-h2",
            3 => "toc-h3",
            4 => "toc-h4",
            _ => "toc-h2",
        };
        html.push_str(&format!(
            "<li class=\"{}\"><a href=\"#{}\">{}</a></li>",
            indent_class,
            html_escape(&item.id),
            html_escape(&item.text)
        ));
    }

    html.push_str("</ul>");
    html
}

const PAGE_TEMPLATE: &str = r##"<!DOCTYPE html>
<html lang="ja" data-guidebook>
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>{{ title }} | {{ book_title }}</title>
    {% if has_description %}
    <meta name="description" content="{{ description }}">
    {% endif %}
    <link rel="stylesheet" href="{{ root_path }}gitbook/gitbook.css">
    {% if has_custom_style %}
    <link rel="stylesheet" href="{{ root_path }}gitbook/style.css">
    {% endif %}
    <link rel="apple-touch-icon-precomposed" sizes="152x152" href="{{ root_path }}gitbook/images/apple-touch-icon-precomposed-152.png">
    <link rel="shortcut icon" href="{{ root_path }}gitbook/images/favicon.ico" type="image/x-icon">
    <link rel="stylesheet" href="https://cdnjs.cloudflare.com/ajax/libs/highlight.js/11.9.0/styles/github.min.css">
    <script src="https://cdnjs.cloudflare.com/ajax/libs/highlight.js/11.9.0/highlight.min.js"></script>
    {% if mermaid %}
    <script src="https://cdn.jsdelivr.net/npm/mermaid/dist/mermaid.min.js"></script>
    <script>mermaid.initialize({startOnLoad:true});</script>
    {% endif %}
    {% if math %}
    <link rel="stylesheet" href="https://cdn.jsdelivr.net/npm/katex@0.16.9/dist/katex.min.css">
    <script defer src="https://cdn.jsdelivr.net/npm/katex@0.16.9/dist/katex.min.js"></script>
    <script defer src="https://cdn.jsdelivr.net/npm/katex@0.16.9/dist/contrib/auto-render.min.js"
            onload="renderMathInElement(document.body, {
                delimiters: [
                    {left: '$$', right: '$$', display: true},
                    {left: '$', right: '$', display: false}
                ]
            });"></script>
    {% endif %}
</head>
<body class="book font-family-1" data-root-path="{{ root_path }}">
    <div class="book-summary">
        <div class="search-wrapper">
            <input type="text" class="search-input" placeholder="Search..." aria-label="Search">
            <div class="search-results"></div>
        </div>
        <nav role="navigation">
            <ul class="summary">
                {{ sidebar | safe }}
            </ul>
        </nav>
    </div>

    <div class="book-body">
        <div class="sidebar-toggle" title="Toggle Sidebar">
            <svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                <line x1="3" y1="6" x2="21" y2="6"></line>
                <line x1="3" y1="12" x2="21" y2="12"></line>
                <line x1="3" y1="18" x2="21" y2="18"></line>
            </svg>
        </div>
        {% if fontsettings %}
        <div class="fontsettings-toolbar" title="Font Settings">
            <button class="fontsettings-decrease" title="Decrease font size">A-</button>
            <button class="fontsettings-increase" title="Increase font size">A+</button>
            <span class="fontsettings-separator"></span>
            <button class="fontsettings-theme" data-theme="white" title="White theme"></button>
            <button class="fontsettings-theme" data-theme="sepia" title="Sepia theme"></button>
            <button class="fontsettings-theme" data-theme="night" title="Night theme"></button>
        </div>
        {% endif %}
        {% if has_toc %}
        <div class="toc-toggle" title="Toggle Table of Contents">
            <svg xmlns="http://www.w3.org/2000/svg" width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                <line x1="3" y1="6" x2="15" y2="6"></line>
                <line x1="3" y1="12" x2="21" y2="12"></line>
                <line x1="3" y1="18" x2="18" y2="18"></line>
                <polyline points="17 4 21 6 17 8"></polyline>
            </svg>
        </div>
        <nav class="page-toc">
            <div class="toc-header">On This Page</div>
            {{ toc | safe }}
        </nav>
        {% endif %}
        <div class="body-inner">
            {% if prev_url %}
            <a class="page-nav prev" href="{{ root_path }}{{ prev_url | safe }}" title="{{ prev_title }}">
                <svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                    <polyline points="15 18 9 12 15 6"></polyline>
                </svg>
            </a>
            {% endif %}
            {% if next_url %}
            <a class="page-nav next" href="{{ root_path }}{{ next_url | safe }}" title="{{ next_title }}">
                <svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                    <polyline points="9 18 15 12 9 6"></polyline>
                </svg>
            </a>
            {% endif %}
            <div class="page-wrapper">
                <div class="page-inner">
                    <section class="markdown-section">
                        {{ content | safe }}
                    </section>
                </div>
            </div>
        </div>
    </div>

    {% if back_to_top %}
    <a href="#" class="back-to-top" title="Back to top">
        <svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
            <path d="M18 15l-6-6-6 6"/>
        </svg>
    </a>
    {% endif %}

    <script src="{{ root_path }}gitbook/gitbook.js"></script>
    {% if collapsible %}
    <script src="{{ root_path }}gitbook/collapsible.js"></script>
    {% endif %}
    {% if fontsettings %}
    <script src="{{ root_path }}gitbook/fontsettings.js"></script>
    {% endif %}
    <script src="{{ root_path }}gitbook/search.js"></script>
</body>
</html>
"##;
