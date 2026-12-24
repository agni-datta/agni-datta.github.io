//! Build audits for source files, styles, generated pages, and visitor privacy.

use anyhow::{Result, bail};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) fn run(root: &Path, output: &Path) -> Result<()> {
    audit_source_files(root)?;
    audit_browser_privacy(root)?;
    audit_styles(root)?;
    audit_html(output)?;
    Ok(())
}

fn audit_browser_privacy(root: &Path) -> Result<()> {
    let mut files = Vec::new();
    collect_files(&root.join("crates/webapp/src"), &mut files, &[])?;
    for path in files
        .into_iter()
        .filter(|path| path.extension() == Some(OsStr::new("rs")))
    {
        audit_browser_source(&path, &fs::read_to_string(&path)?)?;
    }
    Ok(())
}

fn audit_browser_source(path: &Path, source: &str) -> Result<()> {
    for forbidden in [
        "local_storage",
        "session_storage",
        "indexed_db",
        "send_beacon",
        "fetch_with",
        "WebSocket",
        "XmlHttpRequest",
        "user_agent",
        "geolocation",
        "hardware_concurrency",
        "device_memory",
        ".languages()",
        ".platform()",
        ".read_text(",
        ".read()",
    ] {
        if source.contains(forbidden) {
            bail!(
                "browser data storage or network API `{forbidden}` is not permitted in {}",
                path.display()
            );
        }
    }
    Ok(())
}

fn audit_source_files(root: &Path) -> Result<()> {
    let mut files = Vec::new();
    collect_files(root, &mut files, &[".git", "build", "public", "target"])?;
    let forbidden: Vec<_> = files
        .into_iter()
        .filter(|path| {
            matches!(
                path.extension().and_then(OsStr::to_str),
                Some("js" | "jsx" | "ts" | "tsx")
            )
        })
        .collect();
    if !forbidden.is_empty() {
        bail!("handwritten JavaScript or TypeScript is forbidden: {forbidden:?}");
    }
    Ok(())
}

fn audit_styles(root: &Path) -> Result<()> {
    let styles = root.join("styles");
    let mut files = Vec::new();
    collect_files(&styles, &mut files, &[])?;
    let actual: BTreeSet<_> = files
        .into_iter()
        .filter(|path| path.extension() == Some(OsStr::new("css")))
        .map(|path| {
            path.strip_prefix(&styles)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/")
        })
        .collect();
    let expected: BTreeSet<_> = sitegen::STYLE_MODULES
        .iter()
        .map(|name| name.to_string())
        .collect();
    if actual != expected {
        let missing: Vec<_> = expected.difference(&actual).collect();
        let unbundled: Vec<_> = actual.difference(&expected).collect();
        bail!("CSS manifest mismatch: missing {missing:?}; unbundled {unbundled:?}");
    }
    for name in sitegen::STYLE_MODULES {
        let path = root.join("styles").join(name);
        let css = fs::read_to_string(&path)?;
        if css.matches('{').count() != css.matches('}').count() {
            bail!("unbalanced CSS blocks in {}", path.display());
        }
        for declaration in css.split([';', '{', '}']) {
            if let Some((property, value)) = declaration.split_once(':')
                && property.trim().starts_with("text-decoration")
                && value.contains("underline")
            {
                bail!("link underlines are forbidden in {}", path.display());
            }
            if let Some((_, value)) = declaration.split_once(':')
                && !uses_only_palette(value)
            {
                bail!(
                    "color outside the palette in {}: {}",
                    path.display(),
                    value.trim()
                );
            }
        }
        for remote in [
            "@import",
            "url(http",
            "url(\"http",
            "url('http",
            "url(//",
            "url(\"//",
            "url('//",
        ] {
            if css.contains(remote) {
                bail!(
                    "remote stylesheet resources are forbidden in {}",
                    path.display()
                );
            }
        }
    }
    Ok(())
}

fn audit_html(public: &Path) -> Result<()> {
    let mut files = Vec::new();
    collect_files(public, &mut files, &[])?;
    for path in files
        .into_iter()
        .filter(|path| path.extension() == Some(OsStr::new("html")))
    {
        let html = fs::read_to_string(&path)?;
        if !html.to_ascii_lowercase().starts_with("<!doctype html>")
            || !html.contains("<main id=\"content\"")
        {
            bail!("malformed generated document {}", path.display());
        }
        if !html.contains("data-route=\"") {
            bail!("missing route metadata in {}", path.display());
        }
        for attribute in [
            "onclick=",
            "onchange=",
            "oninput=",
            "onkeydown=",
            "onkeyup=",
            "onload=",
        ] {
            if html.to_ascii_lowercase().contains(attribute) {
                bail!("inline event attribute in {}", path.display());
            }
        }
        // Browsers never run the JSON-LD block; the homepage has one for search engines.
        let data_blocks = html
            .matches("<script type=\"application/ld+json\">")
            .count();
        let scripts = html.matches("<script").count();
        if data_blocks > 1
            || scripts - data_blocks != 1
            || !html.contains("<script type=\"module\" src=\"/assets/wasm/bootstrap.js?v=")
        {
            bail!("unexpected script entry point in {}", path.display());
        }
        audit_ids_and_fragments(&path, &html)?;
        audit_local_assets(public, &path, &html)?;
        if html.contains("<iframe") || html.contains("<embed") || html.contains("<object") {
            bail!(
                "embedded third-party content is forbidden in {}",
                path.display()
            );
        }
        for source in attribute_values(&html, "src=\"") {
            if !source.starts_with("/assets/") {
                bail!("subresources must be served locally in {}", path.display());
            }
        }
        for tag in html.split('<').filter(|tag| tag.starts_with("link ")) {
            if !tag.contains("rel=\"canonical\"") && !loads_only_local_files(tag) {
                bail!("linked files must be served locally in {}", path.display());
            }
        }
    }
    Ok(())
}

/// The sixteen colors of https://www.nordtheme.com, from nord0 to nord15, and
/// their darkened shades: two backgrounds and two greys for the dark mode, and the
/// teal, blue and line colors of the light mode.
const PALETTE: [&str; 23] = [
    "2e3440", "3b4252", "434c5e", "4c566a", "d8dee9", "e5e9f0", "eceff4", "8fbcbb", "88c0d0",
    "81a1c1", "5e81ac", "bf616a", "d08770", "ebcb8b", "a3be8c", "b48ead", "20252f", "272d38",
    "b4bdce", "8f9ab0", "2b6b62", "375d8c", "adbad1",
];

fn uses_only_palette(value: &str) -> bool {
    let mixes_colors = ["rgb(", "rgba(", "hsl(", "hsla(", "oklch(", "color-mix("]
        .iter()
        .any(|function| value.contains(function));
    !mixes_colors
        && value.split('#').skip(1).all(|rest| {
            let end = rest
                .find(|c: char| !c.is_ascii_hexdigit())
                .unwrap_or(rest.len());
            PALETTE.contains(&rest[..end].to_ascii_lowercase().as_str())
        })
}

fn loads_only_local_files(link_tag: &str) -> bool {
    attribute_values(link_tag, "href=\"")
        .iter()
        .all(|href| href.starts_with("/assets/"))
}

fn audit_ids_and_fragments(path: &Path, html: &str) -> Result<()> {
    let ids: BTreeSet<String> = attribute_values(html, "id=\"").into_iter().collect();
    let id_count = attribute_values(html, "id=\"").len();
    if ids.len() != id_count {
        bail!("duplicate HTML id in {}", path.display());
    }
    for fragment in attribute_values(html, "href=\"#") {
        if !fragment.is_empty() && !ids.contains(&fragment) {
            bail!("broken fragment #{fragment} in {}", path.display());
        }
    }
    Ok(())
}

fn audit_local_assets(public: &Path, path: &Path, html: &str) -> Result<()> {
    for marker in ["src=\"/assets/", "href=\"/assets/"] {
        for value in attribute_values(html, marker) {
            let relative = format!("assets/{}", value.split('?').next().unwrap_or_default());
            if !public.join(relative).is_file() {
                bail!("missing local asset referenced by {}", path.display());
            }
        }
    }
    Ok(())
}

fn attribute_values(input: &str, marker: &str) -> Vec<String> {
    input
        .split(marker)
        .skip(1)
        .filter_map(|rest| rest.split('"').next().map(str::to_owned))
        .collect()
}

fn collect_files(
    path: &Path,
    output: &mut Vec<PathBuf>,
    ignored_directories: &[&str],
) -> Result<()> {
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            if entry.file_type()?.is_dir()
                && ignored_directories.contains(&entry.file_name().to_string_lossy().as_ref())
            {
                continue;
            }
            collect_files(&entry.path(), output, ignored_directories)?;
        }
    } else if path.is_file() {
        output.push(path.to_path_buf());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{audit_browser_privacy, audit_styles, loads_only_local_files, uses_only_palette};
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    fn temporary_root(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "agni-site-audit-{name}-{}-{nonce}",
            std::process::id()
        ))
    }

    #[test]
    fn checks_privacy_in_nested_browser_modules() {
        let root = temporary_root("privacy");
        let directory = root.join("crates/webapp/src/browser");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("contact.rs"), "window.local_storage()").unwrap();
        let result = audit_browser_privacy(&root);
        fs::remove_dir_all(&root).unwrap();
        let error = result.unwrap_err().to_string();
        assert!(error.contains("local_storage"));
        assert!(error.contains("contact.rs"));
    }

    #[test]
    fn rejects_stylesheets_that_are_not_in_the_bundle() {
        let root = temporary_root("styles");
        for name in sitegen::STYLE_MODULES {
            let path = root.join("styles").join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        fs::write(root.join("styles/orphan.css"), ".orphan {}").unwrap();
        let result = audit_styles(&root);
        fs::remove_dir_all(&root).unwrap();
        assert!(result.unwrap_err().to_string().contains("orphan.css"));
    }

    #[test]
    fn styles_use_only_the_palette() {
        assert!(uses_only_palette("var(--nord8)"));
        assert!(uses_only_palette("1px solid #88C0D0"));
        for value in ["#fff", "#20252e", "1px solid #88c0d1", "rgb(46 52 64)"] {
            assert!(!uses_only_palette(value), "accepted {value}");
        }
    }

    #[test]
    fn linked_files_must_be_local() {
        assert!(loads_only_local_files(
            "link rel=\"stylesheet\" href=\"/assets/css/site.css\""
        ));
        for href in [
            "https://fonts.googleapis.com/css2?family=X",
            "//example.test/style.css",
            "http://example.test/font.woff2",
        ] {
            let tag = format!("link rel=\"stylesheet\" href=\"{href}\"");
            assert!(!loads_only_local_files(&tag), "accepted {href}");
        }
    }
}
