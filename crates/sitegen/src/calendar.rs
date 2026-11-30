//! UTC footer dates and Gregorian calendar arithmetic.
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const SECONDS_IN_DAY: u64 = 86_400;
/// A commit counts as an update only when it changes the text, papers or images.
const CONTENT_PATHS: [&str; 3] = ["content", "static/assets", "templates/pages"];
const MONTHS: [(&str, u64); 12] = [
    ("January", 31),
    ("February", 28),
    ("March", 31),
    ("April", 30),
    ("May", 31),
    ("June", 30),
    ("July", 31),
    ("August", 31),
    ("September", 30),
    ("October", 31),
    ("November", 30),
    ("December", 31),
];

/// A UTC date in machine-readable and displayed form.
#[derive(Debug, Eq, PartialEq, Serialize)]
pub(crate) struct CalendarDate {
    pub(crate) iso: String,
    pub(crate) label: String,
}

pub(crate) fn current_utc_year() -> Result<i32> {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .context("system clock predates the Unix epoch")?
        .as_secs()
        / SECONDS_IN_DAY;
    Ok(year_and_day(days).0)
}

/// Reads the date of the latest commit that changed the content of the site.
pub(crate) fn last_content_update(root: &Path) -> Result<CalendarDate> {
    // A shallow clone assigns every file to its oldest commit, so its dates are wrong.
    ensure!(
        git(root, &["rev-parse", "--is-shallow-repository"])? == "false",
        "the last-updated date needs the full Git history; run git fetch --unshallow"
    );
    let mut arguments = vec!["log", "-1", "--format=%ct", "--"];
    arguments.extend(CONTENT_PATHS);
    let seconds: u64 = git(root, &arguments)?
        .parse()
        .context("no commit changes the content of the site")?;
    Ok(date_from_days_since_epoch(seconds / SECONDS_IN_DAY))
}

fn git(root: &Path, arguments: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(arguments)
        .output()
        .context("running git")?;
    ensure!(
        output.status.success(),
        "git {} failed: {}",
        arguments[0],
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

fn date_from_days_since_epoch(days: u64) -> CalendarDate {
    let (year, mut day) = year_and_day(days);
    let mut month = 0;
    loop {
        let (name, mut length) = MONTHS[month];
        if month == 1 && is_leap_year(year) {
            length += 1;
        }
        if day < length {
            return CalendarDate {
                iso: format!("{year}-{:02}-{:02}", month + 1, day + 1),
                label: format!("{} {name} {year}", day + 1),
            };
        }
        day -= length;
        month += 1;
    }
}

/// Splits days since the Unix epoch into the year and the day within it.
fn year_and_day(mut days: u64) -> (i32, u64) {
    let mut year = 1970;
    loop {
        let days_in_year = if is_leap_year(year) { 366 } else { 365 };
        if days < days_in_year {
            return (year, days);
        }
        days -= days_in_year;
        year += 1;
    }
}

fn is_leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

#[cfg(test)]
mod tests {
    use super::{
        CONTENT_PATHS, date_from_days_since_epoch, is_leap_year, last_content_update, year_and_day,
    };
    use std::path::Path;

    #[test]
    fn computes_year_from_unix_days() {
        assert_eq!(year_and_day(0), (1970, 0));
        assert_eq!(year_and_day(364), (1970, 364));
        assert_eq!(year_and_day(365), (1971, 0));
        assert_eq!(year_and_day(10_957), (2000, 0));
        assert_eq!(year_and_day(11_323), (2001, 0));
    }

    #[test]
    fn formats_dates_across_month_and_leap_year_boundaries() {
        for (days, iso, label) in [
            (0, "1970-01-01", "1 January 1970"),
            (11_016, "2000-02-29", "29 February 2000"),
            (11_017, "2000-03-01", "1 March 2000"),
            (11_322, "2000-12-31", "31 December 2000"),
            (20_783, "2026-11-26", "26 November 2026"),
        ] {
            let date = date_from_days_since_epoch(days);
            assert_eq!((date.iso.as_str(), date.label.as_str()), (iso, label));
        }
    }

    #[test]
    fn content_paths_exist_and_the_date_needs_a_repository() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for path in CONTENT_PATHS {
            assert!(root.join(path).is_dir(), "{path} is missing");
        }
        assert!(last_content_update(Path::new("/nonexistent")).is_err());
    }

    #[test]
    fn applies_gregorian_leap_year_rules() {
        assert!(is_leap_year(2000));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(1900));
        assert!(!is_leap_year(2025));
    }
}
