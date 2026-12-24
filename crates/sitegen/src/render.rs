//! Route rendering, Markdown filters, and sitemap generation.
use crate::{assets, calendar::CalendarDate, content::SiteData};
use anyhow::{Context as AnyhowContext, Result};
use pulldown_cmark::{Options, Parser, html};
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
    tera.register_filter("math", math_filter);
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
    if current_route == "home" {
        ctx.insert("structured_data", &script_json(&data.structured_data()));
    }
    let rendered = tera
        .render(&template, &ctx)
        .with_context(|| format!("rendering {template}"))?;
    fs::write(out_path, rendered).with_context(|| format!("writing {}", out_path.display()))
}

/// JSON for an inline data block, where a raw `<` could close the script element early.
fn script_json(value: &serde_json::Value) -> String {
    value.to_string().replace('<', "\\u003c")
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

fn math_filter(value: &str, _: Kwargs, _: &State) -> String {
    math_to_html(value)
}

/// Escapes a plain title and sets words with raised or lowered digits, such as
/// "AC⁰", as MathML, so that the browser lays them out with the math font.
fn math_to_html(input: &str) -> String {
    const SUPERSCRIPTS: &str = "⁰¹²³⁴⁵⁶⁷⁸⁹";
    const SUBSCRIPTS: &str = "₀₁₂₃₄₅₆₇₈₉";
    let position = |digits: &str, c: char| digits.chars().position(|digit| digit == c);
    let mut out = String::new();
    let mut word = String::new();
    let mut rest = input.chars().peekable();
    while let Some(c) = rest.next() {
        let script = [("msup", SUPERSCRIPTS), ("msub", SUBSCRIPTS)]
            .into_iter()
            .find_map(|(tag, digits)| Some((tag, digits, position(digits, c)?)));
        match script {
            Some((tag, digits, first)) if !word.is_empty() => {
                let mut number = first.to_string();
                while let Some(digit) = rest.peek().and_then(|&next| position(digits, next)) {
                    number.push_str(&digit.to_string());
                    rest.next();
                }
                out.push_str(&format!(
                    "<math><{tag}><mi mathvariant=\"normal\">{word}</mi><mn>{number}</mn></{tag}></math>"
                ));
                word.clear();
            }
            _ if c.is_alphanumeric() && script.is_none() => word.push(c),
            _ => {
                out.push_str(&word);
                word.clear();
                match c {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    _ => out.push(c),
                }
            }
        }
    }
    out + &word
}

fn markdown_to_html(input: &str) -> String {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_SMART_PUNCTUATION
        | Options::ENABLE_STRIKETHROUGH;
    let parser = Parser::new_ext(input, options);
    let mut out = String::new();
    html::push_html(&mut out, parser);
    out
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
    use super::{inline_markdown_to_html, math_to_html, script_json};

    #[test]
    fn raised_and_lowered_digits_become_mathml() {
        assert_eq!(
            math_to_html("Hardness of AC⁰"),
            "Hardness of <math><msup><mi mathvariant=\"normal\">AC</mi><mn>0</mn></msup></math>"
        );
        assert_eq!(
            math_to_html("QMA₁₂-Hard"),
            "<math><msub><mi mathvariant=\"normal\">QMA</mi><mn>12</mn></msub></math>-Hard"
        );
        assert_eq!(math_to_html("P < NP & ⁰"), "P &lt; NP &amp; ⁰");
    }

    #[test]
    fn script_json_cannot_close_its_script_element() {
        let value = serde_json::json!({ "name": "A </script><b>title</b>" });
        let text = script_json(&value);
        assert!(!text.contains('<'));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&text).unwrap(),
            value
        );
    }

    #[test]
    fn inline_markdown_removes_only_the_wrapper_paragraph() {
        assert_eq!(
            inline_markdown_to_html("A [link](https://example.test)."),
            "A <a href=\"https://example.test\">link</a>."
        );
    }
}
