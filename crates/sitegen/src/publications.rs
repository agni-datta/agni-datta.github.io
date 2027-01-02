//! Publication cards derived from the shared BibTeX file.

use crate::{
    bibliography,
    content::{Author, Link, load_toml},
};
use anyhow::{Context, Result, ensure};
use biblatex::{ChunksExt, Entry, EntryType};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{cmp::Reverse, collections::BTreeMap, fs, path::Path};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    heading: String,
    /// The statement behind the star of every paper marked with `ai = true`.
    ai_statement: Option<String>,
    #[serde(default)]
    author_links: BTreeMap<String, String>,
    #[serde(default)]
    overrides: BTreeMap<String, DisplayOverride>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct DisplayOverride {
    title: Option<String>,
    venue: Option<String>,
    year: Option<u16>,
    note: Option<String>,
    eprint: Option<String>,
    eccc: Option<String>,
    arxiv: Option<String>,
    #[serde(default)]
    ai: bool,
}

/// The servers whose papers count as preprints, by host and by the label of their links.
const PREPRINT_SERVERS: [(&str, &str); 3] = [
    ("eprint.iacr.org", "ePrint"),
    ("eccc.weizmann.ac.il", "ECCC"),
    ("hexagonmath.org", "Hexagon"),
];

#[derive(Debug, Serialize)]
pub(crate) struct Publications {
    heading: String,
    entries: Vec<Publication>,
}

#[derive(Debug, Serialize)]
struct Publication {
    key: String,
    title: String,
    authors: Vec<Author>,
    status: String,
    year: String,
    note: Option<String>,
    /// A paper on a preprint server without a venue, listed above the published papers.
    preprint: bool,
    ai_statement: Option<String>,
    links: Vec<Link>,
    citation: Citation,
}

#[derive(Debug, Serialize)]
struct Citation {
    version: String,
    /// The original entry, split into highlighted tokens that join back to the exact text.
    tokens: Vec<bibliography::Token>,
}

impl Publications {
    /// One schema.org article per paper, linking the owner's name to their own record.
    pub(crate) fn structured_data(&self, owner: &str, owner_id: &str) -> Vec<Value> {
        self.entries
            .iter()
            .map(|paper| {
                let authors: Vec<_> = paper
                    .authors
                    .iter()
                    .map(|author| match &author.url {
                        _ if author.name == owner => json!({ "@id": owner_id }),
                        Some(url) => json!({ "@type": "Person", "name": author.name, "url": url }),
                        None => json!({ "@type": "Person", "name": author.name }),
                    })
                    .collect();
                let mut article = json!({
                    "@type": "ScholarlyArticle",
                    "name": paper.title,
                    "headline": paper.title,
                    "author": authors,
                    "datePublished": paper.year,
                });
                if paper.preprint {
                    article["creativeWorkStatus"] = json!("Preprint");
                } else {
                    article["isPartOf"] =
                        json!({ "@type": "PublicationVolume", "name": paper.status });
                }
                if let Some((first, rest)) = paper.links.split_first() {
                    article["url"] = json!(first.url);
                    if !rest.is_empty() {
                        article["sameAs"] =
                            json!(rest.iter().map(|link| &link.url).collect::<Vec<_>>());
                    }
                }
                article
            })
            .collect()
    }
}

pub(crate) fn load(root: &Path) -> Result<Publications> {
    let config = load_toml(&root.join("content/publications.toml"))?;
    let path = root.join("static/assets/bib/references.bib");
    let source =
        fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?;
    from_bibtex(&source, &config)
        .with_context(|| format!("generating publications from {}", path.display()))
}

fn from_bibtex(source: &str, config: &Config) -> Result<Publications> {
    let bibliography = bibliography::parse(source)?;
    let mut records = Vec::new();
    for entry in bibliography.entries.iter() {
        let display = config.overrides.get(&entry.key);
        let bib_year: u16 = required_field(entry, "year")?
            .parse()
            .with_context(|| format!("{}: year must be a number", entry.key))?;
        let year = display.and_then(|value| value.year).unwrap_or(bib_year);
        ensure!(
            bib_year > 0 && year > 0,
            "{}: year must be positive",
            entry.key
        );
        let title = display
            .and_then(|value| value.title.clone())
            .unwrap_or(required_field(entry, "title")?);
        ensure!(
            !title.trim().is_empty(),
            "{}: title must not be empty",
            entry.key
        );
        let people = entry
            .author()
            .with_context(|| format!("{}: invalid or missing author", entry.key))?;
        ensure!(
            !people.is_empty(),
            "{}: author must not be empty",
            entry.key
        );
        ensure!(
            people.iter().all(|person| !person.name.is_empty()),
            "{}: author names must not be empty",
            entry.key
        );
        let authors = people
            .into_iter()
            .map(|person| {
                let name = person.to_string();
                Author {
                    url: config.author_links.get(&name).cloned(),
                    name,
                }
            })
            .collect();
        let mut links = paper_links(entry)?;
        // The citation's own url decides whether it is the version on a preprint server.
        let server = field(entry, "url").as_deref().and_then(preprint_server);
        let is_eprint = server == Some("ePrint");
        if let Some(url) = display.and_then(|value| value.eprint.as_ref()) {
            ensure!(
                url.strip_prefix("https://eprint.iacr.org/")
                    .is_some_and(|id| !id.is_empty()),
                "{}: eprint must be an https://eprint.iacr.org/ URL with a paper identifier",
                entry.key
            );
            ensure!(
                !is_eprint,
                "{}: eprint is for a citation without its own ePrint url",
                entry.key
            );
            // The free version comes before the publisher's DOI.
            links.insert(
                0,
                Link {
                    label: "ePrint".into(),
                    url: url.clone(),
                },
            );
        }
        if let Some(url) = display.and_then(|value| value.eccc.as_ref()) {
            ensure!(
                is_eccc_report(url),
                "{}: eccc must be an https://eccc.weizmann.ac.il/report/ URL with a year and a number",
                entry.key
            );
            ensure!(
                server != Some("ECCC"),
                "{}: eccc is for a citation without its own ECCC url",
                entry.key
            );
            links.push(Link {
                label: "ECCC".into(),
                url: url.clone(),
            });
        }
        if let Some(url) = display.and_then(|value| value.arxiv.as_ref()) {
            ensure!(
                url.strip_prefix("https://arxiv.org/abs/")
                    .is_some_and(|id| !id.is_empty()),
                "{}: arxiv must be an https://arxiv.org/abs/ URL with a paper identifier",
                entry.key
            );
            links.push(Link {
                label: "arXiv".into(),
                url: url.clone(),
            });
        }
        let note = display
            .and_then(|value| value.note.clone())
            .or_else(|| field(entry, "note").filter(|note| note == "To appear"));
        ensure!(
            note.as_ref().is_none_or(|text| !text.trim().is_empty()),
            "{}: note must not be empty",
            entry.key
        );
        let venue = display.and_then(|value| value.venue.clone()).or_else(|| {
            ["booktitle", "journal", "journaltitle"]
                .into_iter()
                .find_map(|name| field(entry, name))
        });
        let preprint = server.is_some() && venue.is_none();
        let status =
            venue.unwrap_or_else(|| if preprint { "Preprint" } else { "Publication" }.into());
        let version = format!(
            "{} · {bib_year}",
            server.map_or("Citation".into(), |name| format!("{name} version"))
        );
        let ai_statement = if display.is_some_and(|value| value.ai) {
            let statement = config.ai_statement.as_deref().map(str::trim);
            Some(
                statement
                    .filter(|text| !text.is_empty())
                    .with_context(|| format!("{}: ai needs an ai_statement", entry.key))?
                    .to_owned(),
            )
        } else {
            None
        };
        let citation = Citation {
            version,
            tokens: bibliography::highlight(bibliography.source_entries[entry.key.as_str()]),
        };
        records.push((
            year,
            Publication {
                key: entry.key.clone(),
                title,
                authors,
                status,
                year: year.to_string(),
                note,
                preprint,
                ai_statement,
                links,
                citation,
            },
        ));
    }
    // Preprints come first, then published papers. In each group the newest year comes
    // first, and the later ePrint number comes first within a year. Stable sorting
    // retains BibTeX order among the remaining ties.
    records.sort_by_key(|(year, paper)| {
        (
            !paper.preprint,
            Reverse(*year),
            Reverse(eprint_number(&paper.links)),
        )
    });
    Ok(Publications {
        heading: config.heading.clone(),
        entries: records
            .into_iter()
            .map(|(_, publication)| publication)
            .collect(),
    })
}

/// The year and number of the paper's ePrint link, which order papers by posting.
fn eprint_number(links: &[Link]) -> Option<(u16, u32)> {
    let link = links.iter().find(|link| link.label == "ePrint")?;
    let (_, id) = link.url.split_once("://eprint.iacr.org/")?;
    let (year, number) = id.trim_end_matches(".pdf").split_once('/')?;
    Some((year.parse().ok()?, number.parse().ok()?))
}

/// Whether the address is a report page such as https://eccc.weizmann.ac.il/report/2027/001/.
fn is_eccc_report(url: &str) -> bool {
    let number = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    url.strip_prefix("https://eccc.weizmann.ac.il/report/")
        .and_then(|id| id.trim_end_matches('/').split_once('/'))
        .is_some_and(|(year, report)| year.len() == 4 && number(year) && number(report))
}

fn field(entry: &Entry, name: &str) -> Option<String> {
    entry
        .get(name)
        .map(ChunksExt::format_verbatim)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn required_field(entry: &Entry, name: &str) -> Result<String> {
    field(entry, name).with_context(|| format!("{}: missing or empty {name}", entry.key))
}

fn preprint_server(url: &str) -> Option<&'static str> {
    let (_, address) = url.split_once("://")?;
    let (host, _) = address.split_once('/')?;
    PREPRINT_SERVERS
        .iter()
        .find(|(server, _)| *server == host)
        .map(|(_, label)| *label)
}

fn paper_links(entry: &Entry) -> Result<Vec<Link>> {
    let mut links = Vec::new();
    if let Some(url) = field(entry, "url") {
        ensure!(
            url.starts_with("https://") || url.starts_with("http://"),
            "{}: url must use http or https",
            entry.key
        );
        let label = if let Some(server) = preprint_server(&url) {
            server
        } else if url
            .split(['?', '#'])
            .next()
            .is_some_and(|path| path.ends_with(".pdf"))
        {
            "PDF"
        } else {
            "Paper"
        };
        links.push(Link {
            label: label.into(),
            url,
        });
    }
    if let Some(doi) = field(entry, "doi") {
        let doi = doi
            .strip_prefix("https://doi.org/")
            .or_else(|| doi.strip_prefix("http://doi.org/"))
            .unwrap_or(&doi);
        ensure!(
            doi.starts_with("10.") && doi.contains('/'),
            "{}: invalid DOI",
            entry.key
        );
        let url = format!("https://doi.org/{doi}");
        if !links.iter().any(|link| link.url == url) {
            links.push(Link {
                label: "DOI".into(),
                url,
            });
        }
    }
    let forthcoming_conference_paper = entry.entry_type == EntryType::InProceedings
        && field(entry, "note").as_deref() == Some("To appear");
    ensure!(
        !links.is_empty() || forthcoming_conference_paper,
        "{}: add a url or doi for the online paper",
        entry.key
    );
    Ok(links)
}

#[cfg(test)]
mod tests {
    use super::{Config, Publication, from_bibtex};
    use std::path::Path;

    fn config() -> Config {
        toml::from_str("heading = 'Publications'").unwrap()
    }

    fn templates() -> tera::Tera {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../templates");
        crate::render::load_templates(&root).unwrap()
    }

    /// The text that the card shows and copies for the citation.
    fn citation_text(paper: &Publication) -> String {
        paper
            .citation
            .tokens
            .iter()
            .map(|token| token.text.as_str())
            .collect()
    }

    fn render_card(paper: &Publication) -> String {
        let mut context = tera::Context::new();
        context.insert("paper", paper);
        templates()
            .render("components/paper.html", &context)
            .unwrap()
    }

    const OLDER: &str = "@misc{older, title={{Fiat}-{Shamir} Goes Rational}, author={Campanelli, Matteo and Datta, Agni}, year=2024, url={https://eprint.iacr.org/2024/1645}}";
    const NEWER: &str = "@misc{newer, title={A new paper}, author={Agni Datta}, year={2026}, url={https://eprint.iacr.org/2026/2227}}";

    #[test]
    fn adding_editing_and_removing_bibtex_changes_the_list_without_toml_entries() {
        let config = config();
        let one = from_bibtex(OLDER, &config).unwrap();
        assert_eq!(one.entries.len(), 1);
        let two = from_bibtex(&format!("{OLDER}\n{NEWER}"), &config).unwrap();
        assert_eq!(two.entries.len(), 2);
        assert_eq!(two.entries[0].title, "A new paper");
        assert_eq!(two.entries[0].year, "2026");
        assert_eq!(
            two.entries[0].links[0].url,
            "https://eprint.iacr.org/2026/2227"
        );
        let edited =
            from_bibtex(&NEWER.replace("A new paper", "A revised title"), &config).unwrap();
        assert_eq!(edited.entries[0].title, "A revised title");
        assert!(
            from_bibtex("% No papers yet", &config)
                .unwrap()
                .entries
                .is_empty()
        );
    }

    #[test]
    fn reads_tex_names_and_preserves_the_original_citation() {
        let source = r#"@article{names, title={G{\"o}del and {NP}}, author={B{\"o}hm, Clara and Datta, Agni}, year="2025", journal={A journal}, doi={10.1000/example}}"#;
        let config: Config =
            toml::from_str("heading = 'Publications'\n[author_links]\n'Agni Datta' = '/'").unwrap();
        let result = from_bibtex(source, &config).unwrap();
        let paper = &result.entries[0];
        assert_eq!(paper.title, "Gödel and NP");
        assert_eq!(paper.authors[0].name, "Clara Böhm");
        assert_eq!(paper.authors[0].url, None);
        assert_eq!(paper.authors[1].url.as_deref(), Some("/"));
        assert_eq!(paper.status, "A journal");
        assert_eq!(paper.links[0].label, "DOI");
        assert_eq!(paper.links[0].url, "https://doi.org/10.1000/example");
        assert_eq!(citation_text(paper), source);
    }

    #[test]
    fn display_overrides_do_not_change_preprint_citations_or_same_year_order() {
        let config: Config = toml::from_str("heading = 'Publications'\n[overrides.older]\ntitle = 'Full conference title'\nvenue = 'ASIACRYPT'\nyear = 2026").unwrap();
        let result = from_bibtex(&format!("{NEWER}\n{OLDER}"), &config).unwrap();
        let paper = &result.entries[1];
        assert_eq!(paper.title, "Full conference title");
        assert_eq!(paper.status, "ASIACRYPT");
        assert_eq!(paper.year, "2026");
        assert_eq!(paper.citation.version, "ePrint version · 2024");
        assert_eq!(citation_text(paper), OLDER);
        // An old override cannot keep a removed paper on the site.
        assert_eq!(from_bibtex(NEWER, &config).unwrap().entries.len(), 1);
    }

    #[test]
    fn preprints_come_before_published_papers_of_any_year() {
        let config: Config = toml::from_str(
            "heading = 'Publications'\n[overrides.accepted]\nvenue = 'PKC'\nyear = 2027\nnote = 'To appear'",
        )
        .unwrap();
        let accepted = NEWER.replace("newer", "accepted");
        let result = from_bibtex(&format!("{accepted}\n{OLDER}\n{NEWER}"), &config).unwrap();
        let order: Vec<_> = result
            .entries
            .iter()
            .map(|paper| (paper.preprint, paper.status.as_str(), paper.year.as_str()))
            .collect();
        assert_eq!(
            order,
            [
                (true, "Preprint", "2026"),
                (true, "Preprint", "2024"),
                (false, "PKC", "2027"),
            ]
        );
        assert!(render_card(&result.entries[0]).contains("data-preprint"));
        assert!(!render_card(&result.entries[2]).contains("data-preprint"));
    }

    #[test]
    fn later_eprint_numbers_come_first_within_a_year_in_both_groups() {
        let paper = |key: &str, number: u32| {
            NEWER
                .replace("newer", key)
                .replace("A new paper", key)
                .replace("2026/2227", &format!("2026/{number}"))
        };
        let source = [
            paper("early", 987),
            paper("late", 3554),
            paper("early-pkc", 2367),
            paper("late-pkc", 3457),
        ]
        .join("\n");
        let config: Config = toml::from_str(
            "heading = 'Publications'\n[overrides.early-pkc]\nvenue = 'PKC'\n[overrides.late-pkc]\nvenue = 'PKC'",
        )
        .unwrap();
        let result = from_bibtex(&source, &config).unwrap();
        let order: Vec<_> = result
            .entries
            .iter()
            .map(|paper| paper.title.as_str())
            .collect();
        assert_eq!(order, ["late", "early", "late-pkc", "early-pkc"]);
    }

    #[test]
    fn structured_data_describes_each_paper_and_its_owner() {
        let config: Config = toml::from_str(
            "heading = 'Publications'\n[author_links]\n'Agni Datta' = '/'\n[overrides.older]\nvenue = 'ASIACRYPT'\narxiv = 'https://arxiv.org/abs/2610.07351'",
        )
        .unwrap();
        let papers = from_bibtex(&format!("{OLDER}\n{NEWER}"), &config)
            .unwrap()
            .structured_data("Agni Datta", "https://example.test/#person");
        assert_eq!(papers.len(), 2);
        assert_eq!(papers[0]["name"], "A new paper");
        assert_eq!(papers[0]["creativeWorkStatus"], "Preprint");
        assert_eq!(papers[0]["url"], "https://eprint.iacr.org/2026/2227");
        assert_eq!(
            papers[0]["author"][0]["@id"],
            "https://example.test/#person"
        );
        assert!(papers[0].get("isPartOf").is_none());
        assert_eq!(papers[1]["author"][0]["name"], "Matteo Campanelli");
        assert_eq!(papers[1]["isPartOf"]["name"], "ASIACRYPT");
        assert_eq!(papers[1]["sameAs"][0], "https://arxiv.org/abs/2610.07351");
        assert!(papers[1].get("creativeWorkStatus").is_none());
    }

    #[test]
    fn arxiv_links_preserve_the_eprint_citation() {
        let config: Config = toml::from_str(
            "heading = 'Publications'\n[overrides.newer]\narxiv = 'https://arxiv.org/abs/2610.07351'",
        )
        .unwrap();
        let result = from_bibtex(NEWER, &config).unwrap();
        let paper = &result.entries[0];
        assert_eq!(paper.links.len(), 2);
        assert_eq!(paper.links[0].label, "ePrint");
        assert_eq!(paper.links[0].url, "https://eprint.iacr.org/2026/2227");
        assert_eq!(paper.links[1].label, "arXiv");
        assert_eq!(paper.links[1].url, "https://arxiv.org/abs/2610.07351");
        assert_eq!(paper.status, "Preprint");
        assert_eq!(paper.citation.version, "ePrint version · 2026");
        assert_eq!(citation_text(paper), NEWER);
    }

    #[test]
    fn eccc_links_follow_the_eprint_link_and_keep_its_citation() {
        let config: Config = toml::from_str(
            "heading = 'Publications'\n[overrides.newer]\neccc = 'https://eccc.weizmann.ac.il/report/2027/001/'\narxiv = 'https://arxiv.org/abs/2610.07351'",
        )
        .unwrap();
        let result = from_bibtex(NEWER, &config).unwrap();
        let paper = &result.entries[0];
        let labels: Vec<_> = paper.links.iter().map(|link| link.label.as_str()).collect();
        assert_eq!(labels, ["ePrint", "ECCC", "arXiv"]);
        assert_eq!(
            paper.links[1].url,
            "https://eccc.weizmann.ac.il/report/2027/001/"
        );
        assert_eq!(paper.status, "Preprint");
        assert_eq!(paper.citation.version, "ePrint version · 2026");
        assert_eq!(citation_text(paper), NEWER);
        assert!(
            render_card(paper)
                .contains("href=\"https://eccc.weizmann.ac.il/report/2027/001/\">ECCC</a>")
        );
    }

    #[test]
    fn eccc_papers_are_preprints_and_take_no_second_eccc_link() {
        let source = "@misc{eccc, title={An ECCC paper}, author={Agni Datta}, year={2026}, url={https://eccc.weizmann.ac.il/report/2026/001/}}";
        let result = from_bibtex(source, &config()).unwrap();
        let paper = &result.entries[0];
        assert!(paper.preprint);
        assert_eq!(paper.links[0].label, "ECCC");
        assert_eq!(paper.citation.version, "ECCC version · 2026");

        let duplicate: Config = toml::from_str(
            "heading = 'Publications'\n[overrides.eccc]\neccc = 'https://eccc.weizmann.ac.il/report/2026/001/'",
        )
        .unwrap();
        let error = from_bibtex(source, &duplicate).unwrap_err().to_string();
        assert!(error.contains("its own ECCC url"), "{error}");
    }

    #[test]
    fn rejects_eccc_links_without_a_report_number() {
        for url in [
            "https://eccc.weizmann.ac.il/report/2027/",
            "https://eccc.weizmann.ac.il/report/2027/001/download/",
            "http://eccc.weizmann.ac.il/report/2027/001/",
            "https://example.test/report/2027/001/",
        ] {
            let config: Config = toml::from_str(&format!(
                "heading = 'Publications'\n[overrides.newer]\neccc = '{url}'"
            ))
            .unwrap();
            let error = from_bibtex(NEWER, &config).unwrap_err().to_string();
            assert!(error.contains("newer") && error.contains("eccc"), "{error}");
        }
    }

    const HEXAGON: &str = "@misc{hexagon, title={A Hexagon paper}, author={Agni Datta}, year={2026}, url={https://hexagonmath.org/2612.08451v2}}";

    #[test]
    fn hexagon_papers_are_preprints_after_the_eprint_papers_of_their_year() {
        let result = from_bibtex(&format!("{HEXAGON}\n{OLDER}\n{NEWER}"), &config()).unwrap();
        let order: Vec<_> = result
            .entries
            .iter()
            .map(|paper| paper.key.as_str())
            .collect();
        assert_eq!(order, ["newer", "hexagon", "older"]);
        let paper = &result.entries[1];
        assert!(paper.preprint);
        assert_eq!(paper.status, "Preprint");
        assert_eq!(paper.links[0].label, "Hexagon");
        assert_eq!(paper.citation.version, "Hexagon version · 2026");
    }

    #[test]
    fn only_marked_papers_open_the_ai_statement() {
        let config: Config = toml::from_str(
            "heading = 'Publications'\nai_statement = 'We used AI.'\n[overrides.hexagon]\nai = true",
        )
        .unwrap();
        let result = from_bibtex(&format!("{HEXAGON}\n{NEWER}"), &config).unwrap();
        let marked = render_card(&result.entries[1]);
        assert!(marked.contains("popovertarget=\"ai-hexagon\""));
        assert!(marked.contains("id=\"ai-hexagon\""));
        assert!(marked.contains("We used AI."));
        assert!(!render_card(&result.entries[0]).contains("popover"));

        let missing: Config =
            toml::from_str("heading = 'Publications'\n[overrides.hexagon]\nai = true").unwrap();
        assert!(from_bibtex(HEXAGON, &missing).is_err());
    }

    #[test]
    fn proceedings_citations_keep_an_eprint_link_and_note() {
        let source = "@inproceedings{published, title={A published paper}, author={Agni Datta}, booktitle={Advances in Cryptology -- ASIACRYPT 2026}, year={2026}, doi={10.1007/978-3-032-45159-0_16}}";
        let config: Config = toml::from_str(
            "heading = 'Publications'\n[overrides.published]\nvenue = 'ASIACRYPT'\neprint = 'https://eprint.iacr.org/2024/1645'\nnote = 'Full version on ePrint'",
        )
        .unwrap();
        let result = from_bibtex(source, &config).unwrap();
        let paper = &result.entries[0];
        assert_eq!(paper.links[0].label, "ePrint");
        assert_eq!(paper.links[0].url, "https://eprint.iacr.org/2024/1645");
        assert_eq!(paper.links[1].label, "DOI");
        assert_eq!(paper.citation.version, "Citation · 2026");
        assert_eq!(citation_text(paper), source);
        assert!(render_card(paper).contains("ASIACRYPT · 2026 · Full version on ePrint"));

        // Only a citation without its own ePrint url takes an eprint link.
        let duplicate: Config = toml::from_str(
            "heading = 'Publications'\n[overrides.newer]\neprint = 'https://eprint.iacr.org/2026/2227'",
        )
        .unwrap();
        let error = from_bibtex(NEWER, &duplicate).unwrap_err().to_string();
        assert!(
            error.contains("newer") && error.contains("eprint"),
            "{error}"
        );
        for url in ["https://eprint.iacr.org/", "https://example.test/2024/1645"] {
            let config: Config = toml::from_str(&format!(
                "heading = 'Publications'\n[overrides.published]\neprint = '{url}'"
            ))
            .unwrap();
            let error = from_bibtex(source, &config).unwrap_err().to_string();
            assert!(
                error.contains("published") && error.contains("eprint"),
                "{error}"
            );
        }
        let empty: Config =
            toml::from_str("heading = 'Publications'\n[overrides.published]\nnote = ' '").unwrap();
        let error = from_bibtex(source, &empty).unwrap_err().to_string();
        assert!(error.contains("note"), "{error}");
    }

    #[test]
    fn rejects_incomplete_or_non_arxiv_secondary_links() {
        for url in [
            "https://arxiv.org/abs/",
            "http://arxiv.org/abs/2610.07351",
            "https://example.test/abs/2610.07351",
        ] {
            let config: Config = toml::from_str(&format!(
                "heading = 'Publications'\n[overrides.newer]\narxiv = '{url}'"
            ))
            .unwrap();
            let error = from_bibtex(NEWER, &config).unwrap_err().to_string();
            assert!(error.contains("newer"), "{error}");
            assert!(error.contains("arxiv"), "{error}");
        }
    }

    #[test]
    fn bibtex_additions_update_rendered_cards_and_publication_count() {
        let tera = templates();
        let source = format!("{OLDER}\n{NEWER}");
        let publications = from_bibtex(&source, &config()).unwrap();
        let mut context = tera::Context::new();
        context.insert(
            "data",
            &std::collections::BTreeMap::from([("publications", publications)]),
        );
        let html = tera.render("sections/publications.html", &context).unwrap();
        assert!(html.contains("2 publications"));
        assert_eq!(html.matches("class=\"entry paper\"").count(), 2);
        assert!(
            html.find("<h3>A new paper</h3>").unwrap()
                < html.find("<h3>Fiat-Shamir Goes Rational</h3>").unwrap()
        );
        assert!(!html.contains("href=\"\""));
        assert!(html.contains("Agni Datta"));

        let publications = from_bibtex(
            &NEWER.replace("A new paper", "A <b>new</b> title"),
            &config(),
        )
        .unwrap();
        context.insert(
            "data",
            &std::collections::BTreeMap::from([("publications", publications)]),
        );
        let html = tera.render("sections/publications.html", &context).unwrap();
        assert!(html.contains("1 publication"));
        assert_eq!(html.matches("class=\"entry paper\"").count(), 1);
        assert!(html.contains("A &lt;b&gt;new&lt;/b&gt; title"));
    }

    #[test]
    fn missing_publication_fields_fail_with_the_citation_key() {
        for (field, source) in [
            ("title", NEWER.replace("title={A new paper}, ", "")),
            ("author", NEWER.replace("author={Agni Datta}, ", "")),
            ("year", NEWER.replace("year={2026}, ", "")),
            (
                "url or doi",
                NEWER.replace(", url={https://eprint.iacr.org/2026/2227}", ""),
            ),
        ] {
            let error = from_bibtex(&source, &config()).unwrap_err().to_string();
            assert!(error.contains("newer"), "{error}");
            assert!(error.contains(field), "{error}");
        }
        assert!(toml::from_str::<Config>("heading = 'Publications'\nentries = []").is_err());
    }

    #[test]
    fn renders_bibtex_without_links_for_a_forthcoming_conference_paper() {
        let source = "@inproceedings{forthcoming, title={A forthcoming paper}, author={Agni Datta}, booktitle={PKC}, year=2027, note={To appear}}";
        let publications = from_bibtex(source, &config()).unwrap();
        let paper = &publications.entries[0];
        assert_eq!(paper.status, "PKC");
        assert_eq!(paper.note.as_deref(), Some("To appear"));
        assert!(paper.links.is_empty());
        assert_eq!(citation_text(paper), source);

        let html = render_card(paper);
        assert!(html.contains("data-copy-citation"));
        assert!(!html.contains("class=\"entry-links\""));
        assert!(html.contains("PKC · 2027 · To appear"));
        assert!(html.contains("<span class=\"bib-type\">@inproceedings</span>"));
        assert!(html.contains("<span class=\"bib-key\">forthcoming</span>"));
        assert!(html.contains("<span class=\"bib-number\">2027</span>"));
    }

    #[test]
    fn highlighted_citations_show_and_copy_the_original_text() {
        let source = "@misc{escaped, title={A <b>bold</b> & \"quoted\" title}, author={Agni Datta}, year={2026}, url={https://eprint.iacr.org/2026/2227}}";
        let publications = from_bibtex(source, &config()).unwrap();
        let html = render_card(&publications.entries[0]);
        let code = html
            .split_once("<code>")
            .and_then(|(_, rest)| rest.split_once("</code>"))
            .unwrap()
            .0;
        assert!(code.contains("<span class=\"bib-field\">title</span>"));
        assert!(!code.contains("<b>"));
        // The copy button reads the text content, which is the entry with its tags removed.
        let mut text = String::new();
        let mut in_tag = false;
        for ch in code.chars() {
            match ch {
                '<' => in_tag = true,
                '>' => in_tag = false,
                _ if !in_tag => text.push(ch),
                _ => {}
            }
        }
        let text = text
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'")
            .replace("&amp;", "&");
        assert_eq!(text, source);
    }
}
