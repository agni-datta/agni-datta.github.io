//! Route rendering, Markdown filters, and sitemap generation.
use crate::{assets, calendar::CalendarDate, content::SiteData};
use anyhow::{Context as AnyhowContext, Result, anyhow};
use math_core::{LatexToMathML, MathCoreConfig, MathDisplay};
use pulldown_cmark::{CowStr, Event, Options, Parser, html};
use serde::Serialize;
use std::fs;
use std::path::Path;
use tera::{Context, Kwargs, State, Tera};

// Route names match their templates; the error page is excluded from the sitemap.
pub(crate) const PAGES: &[(&str, &str)] = &[
    ("home", "/"),
    ("privacy", "/privacy/"),
    ("not-found", "/404.html"),
];

#[derive(Debug, Serialize)]
pub(crate) struct BuildInfo {
    pub(crate) year: i32,
    pub(crate) updated: CalendarDate,
    pub(crate) cache_key: String,
}

pub(crate) fn load_templates(root: &Path) -> Result<Tera> {
    let mut files = Vec::new();
    assets::collect_files(root, &mut files)?;
    files.sort();
    let mut sources = Vec::new();
    for path in files
        .into_iter()
        .filter(|path| path.extension().is_some_and(|ext| ext == "html"))
    {
        let name = path
            .strip_prefix(root)?
            .to_string_lossy()
            .replace('\\', "/");
        let source = fs::read_to_string(&path)
            .with_context(|| format!("reading template {}", path.display()))?;
        sources.push((name, source));
    }
    let mut tera = Tera::new();
    tera.register_filter("markdown", markdown_filter);
    tera.register_filter("inline_markdown", inline_markdown_filter);
    tera.add_raw_templates(sources)?;
    Ok(tera)
}

pub(crate) fn render_page(
    tera: &Tera,
    data: &SiteData,
    build: &BuildInfo,
    current_route: &str,
    canonical_path: &str,
    out_path: &Path,
) -> Result<()> {
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut ctx = Context::new();
    ctx.insert("data", data);
    ctx.insert("build", build);
    let template = format!("pages/{current_route}.html");
    ctx.insert("canonical_path", canonical_path);
    ctx.insert("current_route", current_route);
    let rendered = tera
        .render(&template, &ctx)
        .with_context(|| format!("rendering {template}"))?;
    fs::write(out_path, rendered).with_context(|| format!("writing {}", out_path.display()))
}

pub(crate) fn write_sitemap(public_dir: &Path, base_url: &str) -> Result<()> {
    let base = base_url.trim_end_matches('/');
    let mut body = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for &(_, page) in PAGES.iter().filter(|(_, path)| path.ends_with('/')) {
        body.push_str(&format!("  <url><loc>{base}{page}</loc></url>\n"));
    }
    body.push_str("</urlset>\n");
    fs::write(public_dir.join("sitemap.xml"), body).context("writing sitemap.xml")
}

fn markdown_filter(value: &str, _: Kwargs, _: &State) -> String {
    markdown_to_html(value)
}

fn inline_markdown_filter(value: &str, _: Kwargs, _: &State) -> String {
    inline_markdown_to_html(value)
}

const MARKDOWN_OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_FOOTNOTES)
    .union(Options::ENABLE_SMART_PUNCTUATION)
    .union(Options::ENABLE_STRIKETHROUGH);

fn markdown_to_html(input: &str) -> String {
    let parser = Parser::new_ext(input, MARKDOWN_OPTIONS);
    let mut out = String::new();
    html::push_html(&mut out, parser);
    out
}

/// Renders Markdown whose `$...$` and `$$...$$` spans hold TeX math, which becomes MathML Core.
/// Math that the converter cannot read fails the build instead of reaching the page.
pub(crate) fn math_markdown_to_html(input: &str) -> Result<String> {
    let converter = LatexToMathML::new(MathCoreConfig::default(), Vec::new())
        .map_err(|(error, ..)| anyhow!("setting up the TeX converter: {error}"))?;
    let mut events = Vec::new();
    for event in Parser::new_ext(input, MARKDOWN_OPTIONS | Options::ENABLE_MATH) {
        events.push(match event {
            Event::InlineMath(tex) => math_event(&converter, &tex, MathDisplay::Inline)?,
            Event::DisplayMath(tex) => math_event(&converter, &tex, MathDisplay::Block)?,
            other => other,
        });
    }
    let mut out = String::new();
    html::push_html(&mut out, events.into_iter());
    Ok(out)
}

fn math_event(
    converter: &LatexToMathML,
    tex: &str,
    display: MathDisplay,
) -> Result<Event<'static>> {
    let result = converter
        .convert_with_local_state(tex, display)
        .map_err(|error| anyhow!("cannot render the TeX math `{tex}`: {error}"))?;
    Ok(Event::InlineHtml(CowStr::from(result.mathml)))
}

fn inline_markdown_to_html(input: &str) -> String {
    let rendered = markdown_to_html(input);
    let trimmed = rendered.trim();
    trimmed
        .strip_prefix("<p>")
        .and_then(|s| s.strip_suffix("</p>"))
        .unwrap_or(trimmed)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::{inline_markdown_to_html, math_markdown_to_html};

    #[test]
    fn inline_markdown_removes_only_the_wrapper_paragraph() {
        assert_eq!(
            inline_markdown_to_html("A [link](https://example.test)."),
            "A <a href=\"https://example.test\">link</a>."
        );
    }

    #[test]
    fn math_markdown_renders_tex_as_mathml_and_rejects_bad_tex() {
        let html =
            math_markdown_to_html("DDH (or $k$-Lin) modulo $N^2$, with *emphasis*.").unwrap();
        assert!(
            html.starts_with("<p>DDH (or <math><mi>k</mi></math>-Lin) modulo <math>"),
            "{html}"
        );
        assert!(html.contains("<msup><mi>N</mi><mn>2</mn></msup>"), "{html}");
        assert!(html.contains("<em>emphasis</em>"), "{html}");
        assert!(!html.contains('$'), "{html}");
        let display = math_markdown_to_html("Block:\n\n$$\\sum_{i=1}^n x_i < y$$").unwrap();
        assert!(display.contains("<math display=\"block\">"), "{display}");
        assert!(display.contains("&lt;"), "{display}");
        let error = math_markdown_to_html("Broken $\\frac{1}$ math.").unwrap_err();
        assert!(error.to_string().contains("\\frac{1}"), "{error}");
    }
}
