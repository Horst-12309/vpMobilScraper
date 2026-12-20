use anyhow::{Context, Result, anyhow, bail};
use chrono::{Datelike, Local, NaiveDate, Timelike, Utc, Weekday};
use clap::Parser;
use reqwest::blocking::{Client, Response};
use roxmltree::{Document, Node};
use serde::Serialize;
use std::collections::HashSet;
use std::io::{self, Write};
use std::path::PathBuf;
use std::time::Duration;
use url::Url;

const DEFAULT_URL: &str = "https://www.stundenplan24.de/10040832/mobil/plankl.html";
const DEFAULT_CLASS: &str = "10e";

#[derive(Debug, Parser)]
#[command(version, about = "Fetch a Stundenplan24 class timetable as JSON")]
struct Args {
    /// Stundenplan24 mobile class-plan URL
    #[arg(long, default_value = DEFAULT_URL)]
    url: String,
}

#[derive(Debug, Serialize)]
struct Timetable {
    url: String,
    fetched_at: String,
    plan: String,
    aktualisiert: String,
    stunden: Vec<Lesson>,
}

#[derive(Debug, Serialize)]
struct Lesson {
    stunde: String,
    fach: String,
    lehrer: String,
    raum: String,
    info: String,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("Error: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let env_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".env");
    if env_path.exists() {
        dotenvy::from_path(&env_path)
            .with_context(|| format!("Could not read {}", env_path.display()))?;
    }

    let args = Args::parse();
    let username = credential("STUNDENPLAN_USERNAME", "Username")?;
    let password = credential("STUNDENPLAN_PASSWORD", "Password")?;
    let class_name =
        std::env::var("STUNDENPLAN_KLASSE").unwrap_or_else(|_| DEFAULT_CLASS.to_owned());

    let timetable = scrape(&args.url, &username, &password, &class_name)?;
    println!("{}", serde_json::to_string_pretty(&timetable)?);
    Ok(())
}

fn credential(variable: &str, prompt: &str) -> Result<String> {
    if let Ok(value) = std::env::var(variable)
        && !value.trim().is_empty()
    {
        return Ok(value);
    }

    if variable == "STUNDENPLAN_PASSWORD" {
        return rpassword::prompt_password(format!("{prompt}: "))
            .with_context(|| format!("Could not read {prompt}"));
    }

    print!("{prompt}: ");
    io::stdout().flush().context("Could not display prompt")?;
    let mut value = String::new();
    io::stdin()
        .read_line(&mut value)
        .with_context(|| format!("Could not read {prompt}"))?;
    let value = value.trim().to_owned();
    if value.is_empty() {
        bail!("{prompt} must not be empty");
    }
    Ok(value)
}

fn scrape(page_url: &str, username: &str, password: &str, class_name: &str) -> Result<Timetable> {
    let page_url = Url::parse(page_url).context("Invalid timetable URL")?;
    let base_url = page_url
        .join(".")
        .context("Could not determine timetable directory")?;
    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .user_agent("vpMobilScraper/1.0")
        .build()
        .context("Could not create HTTP client")?;

    let classes_url = base_url
        .join("mobdaten/Klassen.xml")
        .context("Could not build class-list URL")?;
    let now = Local::now();
    let candidate_date = next_school_day(now.date_naive(), now.hour(), &HashSet::new())?;
    let candidate_file = format!("PlanKl{}.xml", candidate_date.format("%Y%m%d"));
    let candidate_url = base_url
        .join(&format!("mobdaten/{candidate_file}"))
        .context("Could not build candidate timetable URL")?;

    let (classes_result, candidate_plan_result) = std::thread::scope(|scope| {
        let classes = scope.spawn(|| fetch_xml(&client, &classes_url, username, password));
        let candidate_plan = scope.spawn(|| fetch_xml(&client, &candidate_url, username, password));
        let classes = classes
            .join()
            .map_err(|_| anyhow!("Class-list request thread panicked"))?;
        let plan = candidate_plan
            .join()
            .map_err(|_| anyhow!("Timetable request thread panicked"))?;
        Ok::<_, anyhow::Error>((classes, plan))
    })?;
    let classes_xml = classes_result?;
    let classes_doc = Document::parse(&classes_xml).context("Invalid class-list XML")?;
    let (free_days, class_exists) = parse_classes(&classes_doc, class_name);
    if !class_exists {
        bail!("Class {class_name:?} is not available in the school timetable");
    }

    let plan_date = next_school_day(now.date_naive(), now.hour(), &free_days)?;
    let file_name = format!("PlanKl{}.xml", plan_date.format("%Y%m%d"));
    let plan_xml = if plan_date == candidate_date {
        candidate_plan_result?
    } else {
        let plan_url = base_url
            .join(&format!("mobdaten/{file_name}"))
            .context("Could not build timetable URL")?;
        fetch_xml(&client, &plan_url, username, password)?
    };
    let plan_doc = Document::parse(&plan_xml).context("Invalid timetable XML")?;
    let (lessons, updated) = parse_plan(&plan_doc, class_name, &file_name)?;

    if lessons.is_empty() {
        bail!("The timetable for class {class_name:?} contains no lessons");
    }

    Ok(Timetable {
        url: page_url.to_string(),
        fetched_at: Utc::now().to_rfc3339(),
        plan: format!("{} - {}", format_plan_date(plan_date), class_name),
        aktualisiert: if updated.is_empty() {
            String::new()
        } else {
            format!("(aktualisiert am {updated})")
        },
        stunden: lessons,
    })
}

fn fetch_xml(client: &Client, url: &Url, username: &str, password: &str) -> Result<String> {
    let response = client
        .get(url.clone())
        .basic_auth(username, Some(password))
        .send()
        .with_context(|| format!("Could not fetch {}", url.path()))?;
    checked_body(response, url)
}

fn checked_body(response: Response, url: &Url) -> Result<String> {
    let status = response.status();
    if status == reqwest::StatusCode::UNAUTHORIZED {
        bail!("Login failed (HTTP 401)");
    }
    if !status.is_success() {
        bail!("Server returned HTTP {status} for {}", url.path());
    }
    response
        .text()
        .with_context(|| format!("Could not read response from {}", url.path()))
}

fn parse_classes(document: &Document<'_>, class_name: &str) -> (HashSet<String>, bool) {
    let root = document.root_element();
    let class_exists = root
        .descendants()
        .filter(|node| node.has_tag_name("Kl"))
        .any(|node| child_text(node, "Kurz") == class_name);
    let free_days = root
        .descendants()
        .filter(|node| node.has_tag_name("ft"))
        .filter_map(|node| node.text())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .collect();
    (free_days, class_exists)
}

fn next_school_day(today: NaiveDate, hour: u32, free_days: &HashSet<String>) -> Result<NaiveDate> {
    let mut candidate = today;
    if hour >= 12 {
        candidate = candidate
            .succ_opt()
            .ok_or_else(|| anyhow!("Date is out of range"))?;
    }

    for _ in 0..100 {
        let date_key = candidate.format("%y%m%d").to_string();
        if !matches!(candidate.weekday(), Weekday::Sat | Weekday::Sun)
            && !free_days.contains(&date_key)
        {
            return Ok(candidate);
        }
        candidate = candidate
            .succ_opt()
            .ok_or_else(|| anyhow!("Date is out of range"))?;
    }
    bail!("Could not find a school day within the next 100 days")
}

fn parse_plan(
    document: &Document<'_>,
    class_name: &str,
    expected_file: &str,
) -> Result<(Vec<Lesson>, String)> {
    let root = document.root_element();
    let actual_file = root
        .descendants()
        .find(|node| node.has_tag_name("datei"))
        .and_then(|node| node.text())
        .unwrap_or_default()
        .trim();
    if !actual_file.is_empty() && actual_file != expected_file {
        bail!("No timetable data is available for this date");
    }

    let updated = root
        .descendants()
        .find(|node| node.has_tag_name("zeitstempel"))
        .and_then(|node| node.text())
        .unwrap_or_default()
        .trim()
        .to_owned();

    let class_node = root
        .descendants()
        .filter(|node| node.has_tag_name("Kl"))
        .find(|node| child_text(*node, "Kurz") == class_name)
        .ok_or_else(|| anyhow!("Class {class_name:?} was not found in the timetable"))?;

    let mut lessons = Vec::new();
    for lesson_node in class_node
        .children()
        .filter(|node| node.has_tag_name("Pl"))
        .flat_map(|plan| plan.children().filter(|node| node.has_tag_name("Std")))
    {
        lessons.push(Lesson {
            stunde: format!("{}.", child_text(lesson_node, "St")),
            fach: child_text(lesson_node, "Fa"),
            lehrer: child_text(lesson_node, "Le"),
            raum: child_text(lesson_node, "Ra"),
            info: child_text(lesson_node, "If"),
        });
    }
    Ok((lessons, updated))
}

fn child_text(node: Node<'_, '_>, name: &str) -> String {
    node.children()
        .find(|child| child.has_tag_name(name))
        .and_then(|child| child.text())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

fn format_plan_date(date: NaiveDate) -> String {
    let weekday = match date.weekday() {
        Weekday::Mon => "Mo",
        Weekday::Tue => "Di",
        Weekday::Wed => "Mi",
        Weekday::Thu => "Do",
        Weekday::Fri => "Fr",
        Weekday::Sat => "Sa",
        Weekday::Sun => "So",
    };
    format!("{weekday}, {}", date.format("%d.%m.%Y"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_school_day_skips_weekends_and_school_free_days() {
        let free_days = HashSet::from(["261221".to_owned()]);
        let friday = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        assert_eq!(
            next_school_day(friday, 15, &free_days).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 22).unwrap()
        );
    }

    #[test]
    fn candidate_skips_weekends_before_free_days_are_loaded() {
        let friday = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        assert_eq!(
            next_school_day(friday, 15, &HashSet::new()).unwrap(),
            NaiveDate::from_ymd_opt(2026, 12, 21).unwrap()
        );
    }

    #[test]
    fn before_noon_returns_today_when_it_is_a_school_day() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        assert_eq!(next_school_day(today, 11, &HashSet::new()).unwrap(), today);
    }

    #[test]
    fn parses_selected_class_lessons_and_metadata() {
        let xml = r#"
            <VpMobil>
              <Kopf><zeitstempel>18.12.2026, 13:08</zeitstempel><datei>PlanKl20261221.xml</datei></Kopf>
              <Klassen>
                <Kl><Kurz>10e</Kurz><Pl>
                  <Std><St>1</St><Fa>Biology</Fa><Le>AB</Le><Ra>R1</Ra><If>Note</If><Ku2></Ku2></Std>
                  <Std><St>2</St><Fa>Music</Fa><Le>CD</Le><Ra>M2</Ra><If></If><Ku2>Choir</Ku2></Std>
                </Pl></Kl>
                <Kl><Kurz>10a</Kurz><Pl>
                  <Std><St>1</St><Fa>Other class</Fa></Std>
                </Pl></Kl>
              </Klassen>
            </VpMobil>
        "#;
        let document = Document::parse(xml).unwrap();
        let (lessons, updated) = parse_plan(&document, "10e", "PlanKl20261221.xml").unwrap();

        assert_eq!(updated, "18.12.2026, 13:08");
        assert_eq!(lessons.len(), 2);
        assert_eq!(lessons[0].stunde, "1.");
        assert_eq!(lessons[0].fach, "Biology");
        assert_eq!(lessons[0].info, "Note");
        assert_eq!(lessons[1].fach, "Music");
    }
}
