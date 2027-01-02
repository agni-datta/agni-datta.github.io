# [Agni Datta](https://agnidatta.com)

This repository holds the source of my academic website, which a small Rust generator turns into plain HTML pages, while a little Rust/Wasm runtime adds the theme switch, the publication search and the citation buttons. Everything on the homepage lives in typed TOML files and one shared BibTeX file, so most updates never touch any code.

## Running it locally

You need rustup and the dprint version named in `.dprint-version`, and `rust-toolchain.toml` pins the rest (Rust 1.97.1, rustfmt, Clippy and the Wasm target).

```bash
rustup toolchain install 1.97.1 --profile minimal --component clippy,rustfmt --target wasm32-unknown-unknown
cargo site serve
```

The server rebuilds on every save and serves the last good build at [localhost:8000](http://localhost:8000) (add `--port 8001` for another port), so a refresh shows your edit. When you change the Rust generator or the build tooling, though, restart the command.

| Command             | What it does                                                                            |
| ------------------- | --------------------------------------------------------------------------------------- |
| `cargo site serve`  | Serves the site locally and rebuilds on change                                          |
| `cargo site build`  | Builds the site into `public/`                                                          |
| `cargo site check`  | Runs formatting, Clippy (native and Wasm), the tests, the audits and a production build |
| `cargo site format` | Formats Rust with rustfmt and everything else with the pinned dprint plugins            |

Run `cargo site check` before every push, since the deployment runs the same check and refuses to publish a site that fails it. The optional browser tests need a running site and a local WebDriver, and you start them with `WEBDRIVER_URL=http://localhost:4444 cargo test -p browser-tests --test webdriver -- --ignored --test-threads=1`.

## Updating the content

| To change                                                                       | Edit                                                                                                    |
| ------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| A paper                                                                         | `static/assets/bib/references.bib`                                                                      |
| How a paper appears (author links, an extra arXiv, ECCC or ePrint link, a note) | `content/publications.toml`                                                                             |
| Teaching, service, talks or expository notes                                    | the `[[entries]]` in `teaching.toml`, `service.toml`, `talks.toml` or `notes.toml`                      |
| Reading references                                                              | the nested `[[groups]]`, `[[groups.topics]]` and `[[groups.topics.items]]` in `content/references.toml` |
| The profile, the about text or the contact address                              | `content/profile.toml` and `content/about.toml`                                                         |
| The site title, description and base URL                                        | `content/site.toml`                                                                                     |

**Papers.** Every entry in the BibTeX file becomes a publication card with its title, authors, year, links and a BibTeX disclosure, so you never keep a second list in TOML. Each entry needs a `title`, an `author` and a `year`, plus a `url` or `doi` when the paper is online, and you should write it with literal braced values (no string macros or cross-references). Missing fields, duplicate keys and malformed entries stop the build with a message that says what went wrong. Authors appear in the order of the BibTeX file, which for these papers is surname order, and the card takes its venue from `booktitle` or `journal` (an ePrint, ECCC or Hexagon entry shows as a preprint), while the preprints come first and a dotted line separates them from the published papers (forthcoming ones included), with the newest year first in each group and the later ePrint number first within a year (ECCC and Hexagon papers follow the ePrint ones). A Hexagon number looks like an arXiv number but belongs to a different paper, so never turn it into an arXiv link. Leave out private submissions and work in preparation, while a forthcoming paper can appear as an `@inproceedings` entry with `note = {To appear}`.

**Display overrides.** In `content/publications.toml`, an `[overrides."KEY"]` table can change the card's title, venue, year or note, or add an `arxiv`, `eccc` or `eprint` link, while the copied citation keeps the original record. With `ai = true`, which means extensive intellectual assistance from AI and nothing else, the title gets a red star that opens the `ai_statement` at the top of the file, which all such papers share. An override never creates a paper that the bibliography lacks, and `[author_links]` turns a coauthor's name into a link to their homepage.

**Sections.** Each homepage section has one content file and one template, and a stylesheet where the shared styles are not enough, all with the same stem (`profile`, `about`, `publications`, `teaching`, `service`, `talks`, `notes` and `references`). An unknown field in a content file fails the build, so a field that you remove can never linger unused.

**Contact address.** The address sits in `content/profile.toml` twice, once encoded as Base64 in `email_token` and once in readable form with `[at]` and `[dot]` in `email_display`. The page shows the readable form and decodes the address only when a visitor clicks it, which keeps it out of the page text (this deters simple scrapers, though it is no real protection).

## How the code fits together

| Path                    | Purpose                                                                                                                     |
| ----------------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `content/`              | One typed TOML file per section                                                                                             |
| `templates/`            | The page shell (`layouts/`), the pages (`pages/`), one template per section (`sections/`) and shared pieces (`components/`) |
| `styles/`               | Tokens, foundation and layout rules, then shared components, files for the sections that need them, and responsive rules    |
| `static/assets/`        | Images, fonts and the shared bibliography                                                                                   |
| `crates/sitegen/`       | The generator, with content, rendering, assets, BibTeX parsing and the publication cards                                    |
| `crates/webapp/`        | The browser runtime for the theme, search, sections, contact and citations                                                  |
| `crates/browser-tests/` | Optional WebDriver tests                                                                                                    |
| `xtask/`                | The build, check, serve and audit commands                                                                                  |

The bundle order of the CSS lives in `sitegen::STYLE_MODULES` in `crates/sitegen/src/assets.rs`, and the audits reject any stylesheet that the list leaves out. Likewise, the `PAGES` list in `render.rs` defines the routes, the canonical URLs and the sitemap. The homepage also carries a JSON-LD block for search engines, which the generator builds from the profile and the publication list and which leaves out the contact address. Everything that a visitor folds or expands uses native browser disclosures, so the page still works without the runtime, and the build generates the Wasm loader, so the repository has no handwritten JavaScript.

## Privacy

The site has no analytics and no backend, and the only thing that its code stores is a `theme` cookie after a visitor switches themes (first-party, one year, `SameSite=Lax`). The site serves its fonts itself, so a page loads nothing from other sites. Cloudflare, which handles the domain, adds its own bot check and error reporting outside this repository, and GitHub Pages keeps its own logs, which the [Privacy Note](https://agnidatta.com/privacy/) explains. When you change any of those services in their dashboards, update the Privacy Note to match.

## Deployment

A push to `main` starts the GitHub Pages workflow, which checks the site and publishes `public/`. The footer shows the date of the latest commit that touched `content/`, `static/assets/` or `templates/pages/`, so the workflow fetches the full history to read it, and only sources belong in Git, since the build generates `public/` and `target/`.

## License

The site code is under the [MIT license](LICENSE), while the fonts in `static/assets/fonts/` keep their own licenses (the GUST Font License for Latin Modern and the ParaType license for PT Mono), whose texts sit next to them with the list of fonts.
