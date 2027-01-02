//! Suggestions for the Image box: images the engines have, and Docker Hub's repositories and versions.

use std::sync::OnceLock;
use std::time::Duration;

use anyhow::{Result, anyhow};
use serde::Deserialize;

use crate::model::Image;
use crate::util::short_image;

/// An image name as typed: the repository, and the version after the colon once there is one.
#[derive(Clone, Debug, PartialEq)]
pub struct Query {
    pub repository: String,
    pub version: Option<String>,
}

impl Query {
    pub fn parse(text: &str) -> Self {
        let text = short_image(text.trim()).to_lowercase();
        // A colon before the last slash belongs to a registry's port.
        let name = text.rfind('/').map_or(0, |i| i + 1);
        match text[name..].find(':') {
            Some(i) => Self { repository: text[..name + i].into(), version: Some(text[name + i + 1..].into()) },
            None => Self { repository: text, version: None },
        }
    }

    /// Whether it names a registry other than Docker Hub, such as ghcr.io.
    pub fn is_other_registry(&self) -> bool {
        self.repository.split_once('/').is_some_and(|(host, _)| host.contains(['.', ':']) || host == "localhost")
    }

    /// The whole name, with the version that is used when none is given.
    pub fn reference(&self) -> String {
        match self.version.as_deref() {
            None | Some("") => format!("{}:latest", self.repository),
            Some(v) => format!("{}:{v}", self.repository),
        }
    }
}

/// An image on this computer, and the engines that have it.
#[derive(Clone, Debug, PartialEq)]
pub struct Local {
    pub reference: String,
    pub engines: Vec<String>,
}

/// Images on the engines that match what was typed: those starting with it first, then by name.
pub fn local(images: &[Image], typed: &str, limit: usize) -> Vec<Local> {
    let typed = short_image(typed.trim()).to_lowercase();
    let mut found: Vec<Local> = vec![];
    for i in images.iter().filter(|i| !i.is_dangling()) {
        let reference = short_image(&i.reference()).to_string();
        let matches = if Query::parse(&typed).version.is_some() { reference.to_lowercase().starts_with(&typed) } else { reference.to_lowercase().contains(&typed) };
        if !matches {
            continue;
        }
        match found.iter_mut().find(|l| l.reference == reference) {
            Some(l) if l.engines.contains(&i.engine) => {}
            Some(l) => l.engines.push(i.engine.clone()),
            None => found.push(Local { reference, engines: vec![i.engine.clone()] }),
        }
    }
    found.sort_by_key(|l| (!l.reference.to_lowercase().starts_with(&typed), l.reference.clone()));
    found.truncate(limit);
    found
}

/// The engines that have an image, in the order of the list.
pub fn engines_with(images: &[Image], typed: &str) -> Vec<String> {
    let wanted = Query::parse(typed).reference();
    let mut out: Vec<String> = vec![];
    for i in images.iter().filter(|i| short_image(&i.reference()).eq_ignore_ascii_case(&wanted)) {
        if !out.contains(&i.engine) {
            out.push(i.engine.clone());
        }
    }
    out
}

/// A repository on Docker Hub.
#[derive(Clone, Debug, PartialEq)]
pub struct HubRepository {
    pub name: String,
    pub official: bool,
}

const HUB: &str = "https://hub.docker.com/v2";

async fn get<T: serde::de::DeserializeOwned>(path: &str, query: &[(&str, &str)]) -> Result<T> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    let client = match CLIENT.get() {
        Some(c) => c,
        None => {
            let built = reqwest::Client::builder().timeout(Duration::from_secs(8)).build()?;
            CLIENT.get_or_init(|| built)
        }
    };
    let reply = client.get(format!("{HUB}{path}")).query(query).send().await?.error_for_status()?;
    serde_json::from_slice(&reply.bytes().await?).map_err(|e| anyhow!("Docker Hub's answer couldn't be read: {e}"))
}

/// Searches Docker Hub for repositories.
pub async fn search_hub(text: &str, limit: usize) -> Result<Vec<HubRepository>> {
    #[derive(Deserialize)]
    struct Found {
        #[serde(default)]
        results: Vec<Row>,
    }
    #[derive(Deserialize)]
    struct Row {
        repo_name: String,
        #[serde(default)]
        is_official: bool,
    }
    let found: Found = get("/search/repositories/", &[("query", text), ("page_size", "25")]).await?;
    let rows = found.results.into_iter().map(|r| HubRepository { name: short_image(&r.repo_name).to_string(), official: r.is_official }).collect();
    Ok(rank_repositories(rows, text, limit))
}

/// Those whose name has the text first, the official ones and those starting with it before others;
/// Docker Hub's own order, by popularity, decides the rest. It also finds text in descriptions,
/// which is left out unless there is nothing else.
fn rank_repositories(rows: Vec<HubRepository>, text: &str, limit: usize) -> Vec<HubRepository> {
    let text = text.to_lowercase();
    let (mut named, described): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.name.to_lowercase().contains(&text));
    named.sort_by_key(|r| (!r.official, !r.name.to_lowercase().starts_with(&text)));
    let mut out = if named.is_empty() { described } else { named };
    out.truncate(limit);
    out
}

/// A repository's versions on Docker Hub that start with what was typed after the colon.
pub async fn hub_versions(repository: &str, version: &str, limit: usize) -> Result<Vec<String>> {
    #[derive(Deserialize)]
    struct Found {
        #[serde(default)]
        results: Vec<Row>,
    }
    #[derive(Deserialize)]
    struct Row {
        name: String,
    }
    // Only names that could be a repository go into the address.
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/');
    if repository.is_empty() || !repository.chars().all(allowed) || repository.split('/').any(|p| p.is_empty() || p.starts_with('.')) {
        return Ok(vec![]);
    }
    let path = if repository.contains('/') { repository.to_string() } else { format!("library/{repository}") };
    let mut query = vec![("page_size", "100"), ("ordering", "last_updated")];
    if !version.is_empty() {
        query.push(("name", version));
    }
    let found: Found = get(&format!("/repositories/{path}/tags"), &query).await?;
    Ok(rank_versions(found.results.into_iter().map(|r| r.name).collect(), version, limit))
}

/// "latest" first, then plain versions, the shortest and newest first ("18", "17", "18.7"), then the
/// variants ("18-alpine"), most recently updated first.
fn rank_versions(versions: Vec<String>, typed: &str, limit: usize) -> Vec<String> {
    let typed = typed.to_lowercase();
    let numbers = |v: &str| -> Option<Vec<u64>> { v.strip_prefix('v').unwrap_or(v).split('.').map(|n| n.parse().ok()).collect() };
    let mut out: Vec<(usize, String)> = versions.into_iter().filter(|v| v.to_lowercase().starts_with(&typed)).enumerate().collect();
    out.sort_by_cached_key(|(ix, v)| match numbers(v) {
        _ if v == "latest" => (0, 0, vec![], *ix),
        Some(n) => (1, n.len(), n.into_iter().map(std::cmp::Reverse).collect(), *ix),
        None => (2, 0, vec![], *ix),
    });
    out.dedup_by(|a, b| a.1 == b.1);
    out.into_iter().take(limit).map(|(_, v)| v).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(engine: &str, repository: &str, tag: &str) -> Image {
        Image { engine: engine.into(), id: format!("{engine}{repository}{tag}"), repository: repository.into(), tag: tag.into(), size: 0, created: None, containers: 0 }
    }

    #[test]
    fn names_are_split_into_repository_and_version() {
        let q = |t: &str| Query::parse(t);
        assert_eq!(q("Postgres"), Query { repository: "postgres".into(), version: None });
        assert_eq!(q("postgres:"), Query { repository: "postgres".into(), version: Some("".into()) });
        assert_eq!(q("localhost:5000/app:1"), Query { repository: "localhost:5000/app".into(), version: Some("1".into()) });
        assert_eq!(q("docker.io/library/postgres:17").repository, "postgres");
        assert_eq!((q("postgres").reference(), q("postgres:").reference()), ("postgres:latest".into(), "postgres:latest".into()));
        assert!(q("ghcr.io/a/b").is_other_registry() && q("localhost:5000/app").is_other_registry());
        assert!(!q("postgis/postgis").is_other_registry() && !q("postgres:17.1").is_other_registry());
    }

    #[test]
    fn local_images_are_merged_across_engines() {
        let images = [
            image("wsl", "postgres", "17"),
            image("podman", "docker.io/library/postgres", "17"),
            image("wsl", "my/postgres-tools", "1"),
            image("wsl", "nginx", "latest"),
            image("wsl", "<none>", "<none>"),
        ];
        let got = local(&images, "postg", 4);
        assert_eq!(got.iter().map(|l| l.reference.as_str()).collect::<Vec<_>>(), ["postgres:17", "my/postgres-tools:1"]);
        assert_eq!(got[0].engines, ["wsl", "podman"]);
        assert!(local(&images, "postgres:16", 4).is_empty());
        assert_eq!(engines_with(&images, "postgres:17"), ["wsl", "podman"]);
        assert_eq!(engines_with(&images, "nginx"), ["wsl"]);
        assert!(engines_with(&images, "postgres").is_empty());
    }

    #[test]
    fn official_repositories_come_first() {
        let r = |n: &str, official| HubRepository { name: n.into(), official };
        let got = rank_repositories(vec![r("bitnami/postgresql", false), r("postgis/postgis", false), r("postgres", true), r("other/db", false)], "postg", 3);
        assert_eq!(got.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["postgres", "postgis/postgis", "bitnami/postgresql"]);
    }

    #[test]
    fn plain_versions_come_before_variants() {
        let all = ["17.12-trixie", "9", "17.12", "17", "18", "latest", "18-alpine", "trixie"].map(String::from).to_vec();
        assert_eq!(rank_versions(all.clone(), "", 6), ["latest", "18", "17", "9", "17.12", "17.12-trixie"]);
        assert_eq!(rank_versions(all, "17", 6), ["17", "17.12", "17.12-trixie"]);
    }
}
