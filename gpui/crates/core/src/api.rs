//! Docker Engine API calls, mapped into [`crate::model`] records.
//! Docker Desktop, Podman (its Docker-compatible API) and Docker Engine all speak this API.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context as _, Result, anyhow, bail};
use bollard::Docker;
use bollard::models::{
    ContainerCreateBody, ContainerInspectResponse, HostConfig, Ipam, IpamConfig, NetworkCreateRequest, PortBinding as ApiPortBinding,
    RestartPolicy, RestartPolicyNameEnum, VolumeCreateRequest,
};
use bollard::query_parameters as q;
use futures::{Stream, StreamExt, TryStreamExt};

use crate::model::*;
use crate::util::{self, from_unix, join_command, parse_time};

fn filters(pairs: &[(&str, &str)]) -> HashMap<String, Vec<String>> {
    let mut m: HashMap<String, Vec<String>> = HashMap::new();
    for (k, v) in pairs {
        m.entry(k.to_string()).or_default().push(v.to_string());
    }
    m
}

/// Turns the engine's error into a sentence for people.
pub fn describe(e: &bollard::errors::Error) -> String {
    match e {
        bollard::errors::Error::DockerResponseServerError { message, .. } => message.trim().to_string(),
        bollard::errors::Error::RequestTimeoutError => "The engine took too long to respond.".into(),
        other => other.to_string(),
    }
}

trait Friendly<T> {
    fn friendly(self) -> Result<T>;
}

impl<T> Friendly<T> for std::result::Result<T, bollard::errors::Error> {
    fn friendly(self) -> Result<T> {
        self.map_err(|e| anyhow!(describe(&e)))
    }
}

// ---- System ----

pub async fn ping(d: &Docker) -> bool {
    tokio::time::timeout(std::time::Duration::from_secs(4), d.ping()).await.map(|r| r.is_ok()).unwrap_or(false)
}

pub async fn engine_info(d: &Docker) -> Result<EngineInfo> {
    let v = d.version().await.friendly()?;
    let info = d.info().await.ok();
    Ok(EngineInfo {
        version: v.version.unwrap_or_else(|| "?".into()),
        api_version: v.api_version.unwrap_or_default(),
        os: v.os.unwrap_or_else(|| "linux".into()),
        arch: v.arch.unwrap_or_default(),
        cpus: info.as_ref().and_then(|i| i.ncpu).unwrap_or(0),
        daemon_id: info.as_ref().and_then(|i| i.id.clone()).unwrap_or_default(),
        memory: info.as_ref().and_then(|i| i.mem_total).unwrap_or(0),
    })
}

pub fn events(d: &Docker) -> impl Stream<Item = Result<EngineEvent>> + use<> {
    let f = filters(&[("type", "container"), ("type", "image"), ("type", "volume"), ("type", "network")]);
    d.events(Some(q::EventsOptionsBuilder::new().filters(&f).build())).map(|r| {
        let e = r.friendly()?;
        let actor = e.actor.unwrap_or_default();
        Ok(EngineEvent {
            kind: e.typ.map(|t| t.to_string()).unwrap_or_default(),
            action: e.action.unwrap_or_default(),
            id: actor.id.unwrap_or_default(),
            attributes: actor.attributes.unwrap_or_default(),
        })
    })
}

// ---- Containers ----

pub async fn list_containers(d: &Docker) -> Result<Vec<Container>> {
    let list = d.list_containers(Some(q::ListContainersOptionsBuilder::new().all(true).build())).await.friendly()?;
    let mut out: Vec<Container> = list
        .into_iter()
        .map(|c| {
            let name = c
                .names
                .as_ref()
                .and_then(|n| n.first())
                .map(|n| n.trim_start_matches('/').to_string())
                .unwrap_or_else(|| c.id.clone().unwrap_or_default());
            let ports = c
                .ports
                .unwrap_or_default()
                .into_iter()
                .map(|p| Port {
                    host_ip: p.ip,
                    private: p.private_port,
                    public: p.public_port,
                    protocol: p.typ.map(|t| t.to_string()).filter(|t| !t.is_empty()).unwrap_or_else(|| "tcp".into()),
                })
                .collect();
            Container {
                engine: String::new(),
                id: c.id.unwrap_or_default(),
                name,
                image: c.image.unwrap_or_default(),
                image_id: c.image_id.unwrap_or_default(),
                state: ContainerState::parse(&c.state.map(|s| s.to_string()).unwrap_or_default()),
                status: c.status.unwrap_or_default(),
                created: c.created.and_then(from_unix),
                ports: dedupe_ports(ports),
                labels: c.labels.unwrap_or_default(),
                volumes: c.mounts.unwrap_or_default().into_iter().filter_map(|m| m.name).collect(),
            }
        })
        .collect();
    out.sort_by_key(|a| a.name.to_lowercase());
    Ok(out)
}

fn ports_from_map(map: Option<&bollard::models::PortMap>) -> Vec<Port> {
    let mut out = Vec::new();
    for (key, bindings) in map.into_iter().flatten() {
        let (port, proto) = key.split_once('/').unwrap_or((key, "tcp"));
        let Ok(private) = port.parse::<u16>() else { continue };
        match bindings {
            Some(list) if !list.is_empty() => {
                for b in list {
                    out.push(Port {
                        host_ip: b.host_ip.clone(),
                        private,
                        public: b.host_port.as_deref().and_then(|p| p.parse().ok()),
                        protocol: proto.into(),
                    })
                }
            }
            _ => out.push(Port { host_ip: None, private, public: None, protocol: proto.into() }),
        }
    }
    dedupe_ports(out)
}

fn split_env(list: Option<Vec<String>>) -> Vec<(String, String)> {
    list.unwrap_or_default()
        .into_iter()
        .map(|e| match e.split_once('=') {
            Some((k, v)) => (k.to_string(), v.to_string()),
            None => (e, String::new()),
        })
        .collect()
}

fn joined(v: Option<Vec<String>>) -> Option<String> {
    v.filter(|v| !v.is_empty()).map(|v| join_command(&v))
}

pub async fn inspect_container(d: &Docker, id: &str) -> Result<ContainerDetails> {
    let r: ContainerInspectResponse = d.inspect_container(id, None).await.friendly()?;
    let raw_json = serde_json::to_string_pretty(&r).unwrap_or_default();
    let state = r.state.clone().unwrap_or_default();
    let config = r.config.clone().unwrap_or_default();
    let host = r.host_config.clone().unwrap_or_default();
    let net = r.network_settings.clone().unwrap_or_default();
    Ok(ContainerDetails {
        id: r.id.clone().unwrap_or_default(),
        name: r.name.clone().unwrap_or_default().trim_start_matches('/').to_string(),
        image: config.image.clone().unwrap_or_default(),
        state: ContainerState::parse(&state.status.map(|s| s.to_string()).unwrap_or_default()),
        exit_code: state.exit_code,
        error: state.error.filter(|e| !e.is_empty()),
        tty: config.tty.unwrap_or(false),
        command: joined(config.cmd.clone()),
        entrypoint: joined(config.entrypoint.clone()),
        working_dir: config.working_dir.clone().filter(|w| !w.is_empty()),
        created: r.created.as_deref().and_then(parse_time),
        started_at: state.started_at.as_deref().and_then(parse_time),
        finished_at: state.finished_at.as_deref().and_then(parse_time),
        restart_policy: host.restart_policy.and_then(|p| p.name).map(|n| n.to_string()).filter(|n| !n.is_empty()),
        health: state.health.and_then(|h| h.status).map(|s| s.to_string()).filter(|s| !s.is_empty() && s != "none"),
        hostname: config.hostname.clone(),
        platform: r.platform.clone(),
        env: split_env(config.env.clone()),
        mounts: r
            .mounts
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|m| Mount {
                kind: m.typ.map(|t| t.to_string()).unwrap_or_default(),
                name: m.name,
                source: m.source.unwrap_or_default(),
                destination: m.destination.unwrap_or_default(),
                read_write: m.rw.unwrap_or(true),
            })
            .collect(),
        networks: net
            .networks
            .clone()
            .unwrap_or_default()
            .into_iter()
            .map(|(name, e)| NetworkAttachment {
                network: name,
                ip: e.ip_address.filter(|s| !s.is_empty()),
                mac: e.mac_address.filter(|s| !s.is_empty()),
            })
            .collect(),
        ports: ports_from_map(net.ports.as_ref()),
        labels: config.labels.clone().unwrap_or_default(),
        raw_json,
    })
}

pub async fn start_container(d: &Docker, id: &str) -> Result<()> {
    d.start_container(id, None).await.friendly().map(|_| ())
}

pub async fn stop_container(d: &Docker, id: &str) -> Result<()> {
    d.stop_container(id, None).await.friendly().map(|_| ())
}

pub async fn restart_container(d: &Docker, id: &str) -> Result<()> {
    d.restart_container(id, None).await.friendly()
}

pub async fn remove_container(d: &Docker, id: &str, force: bool) -> Result<()> {
    d.remove_container(id, Some(q::RemoveContainerOptionsBuilder::new().force(force).build())).await.friendly()
}

/// Removes every stopped container. Returns how many were removed.
pub async fn prune_containers(d: &Docker) -> Result<usize> {
    let r = d.prune_containers(None::<q::PruneContainersOptions>).await.friendly()?;
    Ok(r.containers_deleted.map(|v| v.len()).unwrap_or(0))
}

/// One reading of a running container's CPU and memory.
pub async fn usage(d: &Docker, id: &str) -> Result<Usage> {
    let mut s = d.stats(id, Some(q::StatsOptionsBuilder::new().stream(false).one_shot(false).build()));
    let r = s.next().await.ok_or_else(|| anyhow!("No stats"))?.friendly()?;
    let cpu = r.cpu_stats.unwrap_or_default();
    let pre = r.precpu_stats.unwrap_or_default();
    let total = |c: &bollard::models::ContainerCpuStats| c.cpu_usage.as_ref().and_then(|u| u.total_usage).unwrap_or(0);
    let cpu_delta = total(&cpu).saturating_sub(total(&pre)) as f64;
    let sys_delta = cpu.system_cpu_usage.unwrap_or(0).saturating_sub(pre.system_cpu_usage.unwrap_or(0)) as f64;
    let cpus = cpu.online_cpus.unwrap_or(1).max(1) as f64;
    let cpu_percent = if sys_delta > 0.0 { cpu_delta / sys_delta * cpus * 100.0 } else { 0.0 };
    let mem = r.memory_stats.unwrap_or_default();
    // Like `docker stats`: leave out page cache.
    let cache = mem.stats.as_ref().and_then(|s| s.get("inactive_file").or(s.get("total_inactive_file")).copied()).unwrap_or(0);
    Ok(Usage {
        cpu_percent,
        memory: mem.usage.unwrap_or(0).saturating_sub(cache),
        memory_limit: mem.limit.unwrap_or(0),
    })
}

// ---- Compose projects ----

async fn in_project(d: &Docker, project: &str) -> Result<Vec<Container>> {
    let mut list: Vec<Container> = list_containers(d).await?.into_iter().filter(|c| c.compose_project() == Some(project)).collect();
    list.sort_by_key(|c| c.created);
    Ok(list)
}

pub async fn compose_start(d: &Docker, project: &str) -> Result<()> {
    // Creation order follows the order Compose created them in, dependencies first.
    for c in in_project(d, project).await?.into_iter().filter(|c| !c.is_running()) {
        start_container(d, &c.id).await?;
    }
    Ok(())
}

pub async fn compose_stop(d: &Docker, project: &str) -> Result<()> {
    let running: Vec<Container> = in_project(d, project).await?.into_iter().filter(|c| c.is_running()).collect();
    futures::future::try_join_all(running.iter().map(|c| stop_container(d, &c.id))).await?;
    Ok(())
}

pub async fn compose_restart(d: &Docker, project: &str) -> Result<()> {
    for c in in_project(d, project).await? {
        restart_container(d, &c.id).await?;
    }
    Ok(())
}

/// Like `docker compose down`: stops and removes the project's containers and networks.
pub async fn compose_down(d: &Docker, project: &str) -> Result<()> {
    let list = in_project(d, project).await?;
    futures::future::try_join_all(list.iter().filter(|c| c.is_running()).map(|c| stop_container(d, &c.id))).await?;
    futures::future::try_join_all(list.iter().map(|c| remove_container(d, &c.id, true))).await?;
    for n in list_networks(d).await? {
        if n.labels.get(LABEL_COMPOSE_PROJECT).map(String::as_str) == Some(project) {
            let _ = remove_network(d, &n.id).await;
        }
    }
    Ok(())
}

// ---- Logs ----

fn parse_log_line(stderr: bool, raw: &str) -> LogLine {
    let line = raw.trim_end_matches(['\n', '\r']);
    if let Some((ts, text)) = line.split_once(' ')
        && let Some(t) = parse_time(ts) {
            return LogLine { timestamp: Some(t), stderr, text: text.to_string() };
        }
    LogLine { timestamp: None, stderr, text: line.to_string() }
}

/// The container's log, oldest first. With `follow`, keeps going as new lines arrive.
pub fn logs(d: &Docker, id: &str, follow: bool, tail: Option<usize>) -> impl Stream<Item = Result<LogLine>> + use<> {
    let tail = tail.map(|n| n.to_string()).unwrap_or_else(|| "all".into());
    let opts = q::LogsOptionsBuilder::new().stdout(true).stderr(true).timestamps(true).follow(follow).tail(&tail).build();
    // Frames can carry several lines, or part of one; split them here.
    let mut pending: HashMap<bool, String> = HashMap::new();
    d.logs(id, Some(opts))
        .map(move |r| {
            let out = r.friendly()?;
            let (stderr, bytes) = match out {
                bollard::container::LogOutput::StdErr { message } => (true, message),
                bollard::container::LogOutput::StdOut { message }
                | bollard::container::LogOutput::Console { message }
                | bollard::container::LogOutput::StdIn { message } => (false, message),
            };
            let buf = pending.entry(stderr).or_default();
            buf.push_str(&String::from_utf8_lossy(&bytes));
            let mut lines = Vec::new();
            while let Some(i) = buf.find('\n') {
                let line: String = buf.drain(..=i).collect();
                lines.push(Ok(parse_log_line(stderr, &line)));
            }
            Ok::<_, anyhow::Error>(futures::stream::iter(lines))
        })
        .try_flatten()
}

// ---- Exec and files ----

pub struct ExecOutput {
    pub exit_code: i64,
    pub stdout: String,
    pub stderr: String,
}

pub async fn exec(d: &Docker, id: &str, cmd: Vec<String>) -> Result<ExecOutput> {
    use bollard::exec::{CreateExecOptions, StartExecResults};
    let created = d
        .create_exec(
            id,
            CreateExecOptions { attach_stdout: Some(true), attach_stderr: Some(true), tty: Some(false), cmd: Some(cmd), ..Default::default() },
        )
        .await
        .friendly()?;
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let StartExecResults::Attached { mut output, .. } = d.start_exec(&created.id, None).await.friendly()? {
        while let Some(chunk) = output.next().await {
            match chunk.friendly()? {
                bollard::container::LogOutput::StdErr { message } => stderr.push_str(&String::from_utf8_lossy(&message)),
                other => stdout.push_str(&other.to_string()),
            }
        }
    }
    let inspect = d.inspect_exec(&created.id).await.friendly()?;
    Ok(ExecOutput { exit_code: inspect.exit_code.unwrap_or(0), stdout, stderr })
}

fn no_shell(out: &ExecOutput) -> bool {
    let e = out.stderr.to_lowercase();
    out.exit_code == 127 || e.contains("executable file not found") || e.contains("no such file or directory: sh")
}

pub async fn list_files(d: &Docker, id: &str, path: &str) -> Result<Vec<FileEntry>> {
    let out = exec(d, id, util::list_files_command(path)).await?;
    if no_shell(&out) {
        bail!("This container has no shell, so its files can't be listed.");
    }
    if out.exit_code != 0 {
        bail!("{}", if out.stderr.trim().is_empty() { format!("Couldn't open {path}.") } else { out.stderr.trim().to_string() });
    }
    Ok(util::parse_file_listing(&out.stdout))
}

/// The last lines of a text file in the container, for a preview.
pub async fn tail_file(d: &Docker, id: &str, path: &str, lines: usize) -> Result<String> {
    let cmd = vec!["tail".into(), "-n".into(), lines.to_string(), "--".into(), path.into()];
    let out = exec(d, id, cmd).await?;
    if out.exit_code != 0 {
        bail!("{}", out.stderr.trim());
    }
    // Binary files make poor previews.
    if out.stdout.contains('\0') {
        bail!("This file isn't text.");
    }
    Ok(out.stdout)
}

/// Copies a file or folder out of a container into a folder on this computer.
pub async fn download(d: &Docker, id: &str, container_path: &str, destination: &Path) -> Result<()> {
    let bytes: Vec<u8> = d
        .download_from_container(id, Some(q::DownloadFromContainerOptionsBuilder::new().path(container_path).build()))
        .map(|r| r.friendly())
        .try_fold(Vec::new(), |mut acc, chunk| async move {
            acc.extend_from_slice(&chunk);
            Ok(acc)
        })
        .await?;
    let destination = destination.to_path_buf();
    tokio::task::spawn_blocking(move || -> Result<()> {
        std::fs::create_dir_all(&destination)?;
        tar::Archive::new(std::io::Cursor::new(bytes)).unpack(&destination).context("Couldn't unpack the download.")
    })
    .await??;
    Ok(())
}

/// Copies files or folders from this computer into a folder in a container.
pub async fn upload(d: &Docker, id: &str, container_folder: &str, local: Vec<std::path::PathBuf>) -> Result<()> {
    let tar_bytes = tokio::task::spawn_blocking(move || -> Result<Vec<u8>> {
        let mut b = tar::Builder::new(Vec::new());
        for p in &local {
            let name = p.file_name().ok_or_else(|| anyhow!("{} has no name", p.display()))?;
            if p.is_dir() {
                b.append_dir_all(name, p)?;
            } else {
                b.append_path_with_name(p, name)?;
            }
        }
        Ok(b.into_inner()?)
    })
    .await??;
    d.upload_to_container(
        id,
        Some(q::UploadToContainerOptionsBuilder::new().path(container_folder).build()),
        bollard::body_full(tar_bytes.into()),
    )
    .await
    .friendly()
}

// ---- Images ----

pub async fn list_images(d: &Docker) -> Result<Vec<Image>> {
    let list = d.list_images(Some(q::ListImagesOptionsBuilder::new().build())).await.friendly()?;
    let mut out = Vec::new();
    for i in list {
        let tags: Vec<String> = i.repo_tags.iter().filter(|t| t.as_str() != "<none>:<none>").cloned().collect();
        let make = |repo: String, tag: String| Image {
            engine: String::new(),
            id: i.id.clone(),
            repository: repo,
            tag,
            size: i.size,
            created: from_unix(i.created),
            containers: i.containers,
        };
        if tags.is_empty() {
            out.push(make("<none>".into(), "<none>".into()));
        } else {
            for t in tags {
                let (repo, tag) = t.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')).map(|(r, t)| (r.to_string(), t.to_string())).unwrap_or((t.clone(), "latest".into()));
                out.push(make(repo, tag));
            }
        }
    }
    out.sort_by_key(|a| (a.is_dangling(), a.repository.to_lowercase(), a.tag.clone()));
    Ok(out)
}

pub async fn inspect_image(d: &Docker, reference: &str) -> Result<ImageDetails> {
    let r = d.inspect_image(reference, None::<q::InspectImageOptions>).await.friendly()?;
    let config = r.config.unwrap_or_default();
    let platform = [r.os.clone().unwrap_or_default(), r.architecture.clone().unwrap_or_default()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("/");
    Ok(ImageDetails {
        id: r.id.unwrap_or_default(),
        entrypoint: joined(config.entrypoint),
        command: joined(config.cmd),
        exposed_ports: config.exposed_ports.unwrap_or_default(),
        platform,
        env: split_env(config.env),
        working_dir: config.working_dir.filter(|w| !w.is_empty()),
        created: r.created.as_deref().and_then(parse_time),
        size: r.size.unwrap_or(0),
    })
}

pub async fn remove_image(d: &Docker, reference: &str, force: bool) -> Result<()> {
    d.remove_image(reference, Some(q::RemoveImageOptionsBuilder::new().force(force).build()), None).await.friendly().map(|_| ())
}

/// Removes untagged images, or with `all_unused` every image no container uses. Returns bytes freed.
pub async fn prune_images(d: &Docker, all_unused: bool) -> Result<i64> {
    let f = filters(&[("dangling", if all_unused { "false" } else { "true" })]);
    let r = d.prune_images(Some(q::PruneImagesOptionsBuilder::new().filters(&f).build())).await.friendly()?;
    Ok(r.space_reclaimed.unwrap_or(0))
}

/// Pulls an image, reporting each status line.
/// How far along a pull is, worked out from the per-layer updates Docker sends.
#[derive(Clone, Debug, Default)]
pub struct PullProgress {
    /// Bytes downloaded and extracted, and the size, by layer.
    layers: HashMap<String, Layer>,
    /// The last thing Docker said, such as "Waiting".
    last: String,
}

#[derive(Clone, Copy, Debug, Default)]
struct Layer {
    downloaded: i64,
    extracted: i64,
    size: i64,
}

impl PullProgress {
    fn update(&mut self, id: Option<&str>, status: &str, current: Option<i64>, total: Option<i64>) {
        self.last = status.to_string();
        let Some(id) = id else { return };
        // Digest and status lines carry an ID that isn't a layer.
        if !matches!(
            status,
            "Pulling fs layer" | "Waiting" | "Downloading" | "Verifying Checksum" | "Download complete" | "Extracting" | "Pull complete" | "Already exists"
        ) {
            return;
        }
        if status == "Already exists" {
            self.layers.remove(id);
            return;
        }
        let layer = self.layers.entry(id.to_string()).or_default();
        if let Some(t) = total.filter(|t| *t > 0) {
            layer.size = t;
        }
        match status {
            "Downloading" => layer.downloaded = current.unwrap_or(layer.downloaded),
            "Verifying Checksum" | "Download complete" => layer.downloaded = layer.size,
            "Extracting" => {
                layer.downloaded = layer.size;
                layer.extracted = current.unwrap_or(layer.extracted);
            }
            "Pull complete" => {
                layer.downloaded = layer.size;
                layer.extracted = layer.size;
            }
            _ => {}
        }
    }

    /// From 0 to 1, counting downloading and extracting each as half; `None` until a size is known.
    pub fn fraction(&self) -> Option<f32> {
        let size: i64 = self.layers.values().map(|l| l.size).sum();
        if size == 0 {
            return None;
        }
        let done: i64 = self.layers.values().map(|l| l.downloaded.min(l.size) + l.extracted.min(l.size)).sum();
        Some((done as f64 / (2 * size) as f64).clamp(0., 1.) as f32)
    }

    /// One line for where the pull is, such as "Downloading 120 MB of 400 MB".
    pub fn summary(&self) -> String {
        let size: i64 = self.layers.values().map(|l| l.size).sum();
        let downloaded: i64 = self.layers.values().map(|l| l.downloaded.min(l.size)).sum();
        if size > 0 && downloaded < size {
            format!("Downloading {} of {}", util::format_size(downloaded), util::format_size(size))
        } else if size > 0 && self.layers.values().any(|l| l.extracted < l.size) {
            "Extracting".into()
        } else if self.last.starts_with("Digest") || self.last.starts_with("Status") {
            "Finishing".into()
        } else {
            self.last.clone()
        }
    }
}

pub async fn pull_image(d: &Docker, reference: &str, progress: impl FnMut(&PullProgress) + Send) -> Result<()> {
    pull(d, reference, progress).await.map_err(|e| {
        let text = e.to_string();
        if text.contains("pull access denied") || text.contains("repository does not exist") {
            let (repo, _) = split_reference(reference);
            anyhow!(
                "{repo} isn't in Docker Hub or the registry its name points to. If it was built, committed or loaded on this machine, \
                 there is nothing to pull. If it's in a private registry, sign in with \"docker login\" first."
            )
        } else {
            e
        }
    })
}

async fn pull(d: &Docker, reference: &str, mut progress: impl FnMut(&PullProgress) + Send) -> Result<()> {
    let (repo, tag) = split_reference(reference);
    let mut s = d.create_image(Some(q::CreateImageOptionsBuilder::new().from_image(&repo).tag(&tag).build()), None, None);
    let mut state = PullProgress::default();
    while let Some(item) = s.next().await {
        let info = item.friendly()?;
        if let Some(e) = info.error_detail.and_then(|e| e.message) {
            bail!("{e}");
        }
        let (current, total) = info.progress_detail.map(|p| (p.current, p.total)).unwrap_or_default();
        state.update(info.id.as_deref(), info.status.as_deref().unwrap_or_default(), current, total);
        progress(&state);
    }
    Ok(())
}

/// "mcr.microsoft.com/mssql/server:2022-latest" → ("mcr.microsoft.com/mssql/server", "2022-latest").
pub fn split_reference(reference: &str) -> (String, String) {
    let r = reference.trim();
    if let Some((name, digest)) = r.split_once('@') {
        return (name.into(), digest.into());
    }
    match r.rsplit_once(':') {
        Some((repo, tag)) if !tag.contains('/') => (repo.into(), tag.into()),
        _ => (r.into(), "latest".into()),
    }
}

// ---- Volumes ----

pub async fn list_volumes(d: &Docker) -> Result<Vec<Volume>> {
    let r = d.list_volumes(None::<q::ListVolumesOptions>).await.friendly()?;
    let sizes = volume_sizes(d).await;
    let mut out: Vec<Volume> = r
        .volumes
        .unwrap_or_default()
        .into_iter()
        .map(|v| Volume {
            engine: String::new(),
            size: sizes.get(&v.name).copied().or_else(|| v.usage_data.as_ref().map(|u| u.size).filter(|s| *s >= 0)),
            name: v.name,
            driver: v.driver,
            mountpoint: v.mountpoint,
            created: v.created_at.as_deref().and_then(parse_time),
            labels: v.labels,
        })
        .collect();
    out.sort_by_key(|a| (a.is_anonymous(), a.name.to_lowercase()));
    Ok(out)
}

async fn volume_sizes(d: &Docker) -> HashMap<String, i64> {
    // bollard can't encode the `type` filter, so this reads every category. `verbose` is what
    // makes the engine list each volume with its size.
    let opts = q::DataUsageOptionsBuilder::new().verbose(true).build();
    let Ok(Ok(r)) = tokio::time::timeout(std::time::Duration::from_secs(20), d.df(Some(opts))).await else {
        return HashMap::new();
    };
    r.volume_usage
        .and_then(|u| u.items)
        .unwrap_or_default()
        .iter()
        .filter_map(|v| {
            let name = v.get("Name")?.as_str()?.to_string();
            let size = v.pointer("/UsageData/Size")?.as_i64().filter(|s| *s >= 0)?;
            Some((name, size))
        })
        .collect()
}

pub async fn create_volume(d: &Docker, name: &str) -> Result<()> {
    d.create_volume(VolumeCreateRequest { name: Some(name.trim().into()), driver: Some("local".into()), ..Default::default() })
        .await
        .friendly()
        .map(|_| ())
}

pub async fn remove_volume(d: &Docker, name: &str) -> Result<()> {
    d.remove_volume(name, None::<q::RemoveVolumeOptions>).await.friendly()
}

/// Removes every volume no container uses. Returns bytes freed.
pub async fn prune_volumes(d: &Docker) -> Result<i64> {
    let f = filters(&[("all", "true")]);
    let r = d.prune_volumes(Some(q::PruneVolumesOptionsBuilder::new().filters(&f).build())).await.friendly()?;
    Ok(r.space_reclaimed.unwrap_or(0))
}

// ---- Networks ----

pub async fn list_networks(d: &Docker) -> Result<Vec<Network>> {
    let list = d.list_networks(None).await.friendly()?;
    let ids: Vec<String> = list.into_iter().filter_map(|n| n.id.or(n.name)).collect();
    let details = futures::future::join_all(ids.iter().map(|id| d.inspect_network(id, None))).await;
    let mut out: Vec<Network> = details
        .into_iter()
        .filter_map(|r| r.ok())
        .map(|n| {
            let ipam = n.ipam.and_then(|i| i.config).and_then(|c| c.into_iter().next()).unwrap_or_default();
            let mut members: Vec<NetworkMember> = n
                .containers
                .unwrap_or_default()
                .into_iter()
                .map(|(id, e)| NetworkMember {
                    id,
                    name: e.name.unwrap_or_default(),
                    ipv4: e.ipv4_address.filter(|s| !s.is_empty()),
                    mac: e.mac_address.filter(|s| !s.is_empty()),
                })
                .collect();
            members.sort_by(|a, b| a.name.cmp(&b.name));
            Network {
                engine: String::new(),
                id: n.id.unwrap_or_default(),
                name: n.name.unwrap_or_default(),
                driver: n.driver.unwrap_or_default(),
                scope: n.scope.unwrap_or_default(),
                subnet: ipam.subnet.filter(|s| !s.is_empty()),
                gateway: ipam.gateway.filter(|s| !s.is_empty()),
                internal: n.internal.unwrap_or(false),
                ipv6: n.enable_ipv6.unwrap_or(false),
                created: n.created.as_deref().and_then(parse_time),
                labels: n.labels.unwrap_or_default(),
                members,
            }
        })
        .collect();
    out.sort_by_key(|a| (!a.is_built_in(), a.name.to_lowercase()));
    Ok(out)
}

pub async fn create_network(d: &Docker, name: &str, driver: &str, subnet: &str, gateway: &str, internal: bool) -> Result<()> {
    let ipam = (!subnet.trim().is_empty()).then(|| Ipam {
        config: Some(vec![IpamConfig {
            subnet: Some(subnet.trim().into()),
            gateway: (!gateway.trim().is_empty()).then(|| gateway.trim().into()),
            ..Default::default()
        }]),
        ..Default::default()
    });
    d.create_network(NetworkCreateRequest { name: name.trim().into(), driver: Some(driver.into()), internal: Some(internal), ipam, ..Default::default() })
        .await
        .friendly()
        .map(|_| ())
}

pub async fn remove_network(d: &Docker, id: &str) -> Result<()> {
    d.remove_network(id).await.friendly()
}

pub async fn prune_networks(d: &Docker) -> Result<usize> {
    let r = d.prune_networks(None::<q::PruneNetworksOptions>).await.friendly()?;
    Ok(r.networks_deleted.map(|v| v.len()).unwrap_or(0))
}

// ---- Run ----

/// Creates a container from the Run form and, if asked, starts it. Returns the new container's ID.
/// Creates a container, pulling its image first when it isn't here, and starts it if asked.
pub async fn run_container(d: &Docker, req: &RunRequest, host_path: impl Fn(&str) -> String, pulling: impl FnMut(&PullProgress) + Send) -> Result<String> {
    let mut exposed = Vec::new();
    let mut bindings: HashMap<String, Option<Vec<ApiPortBinding>>> = HashMap::new();
    for p in req.ports.iter().filter(|p| !p.container.trim().is_empty()) {
        let key = format!("{}/{}", p.container.trim(), if p.udp { "udp" } else { "tcp" });
        exposed.push(key.clone());
        let host_port = (!p.host.trim().is_empty()).then(|| p.host.trim().to_string());
        bindings.entry(key).or_insert_with(|| Some(Vec::new())).get_or_insert_with(Vec::new).push(ApiPortBinding { host_ip: None, host_port });
    }
    let binds: Vec<String> = req
        .volumes
        .iter()
        .filter(|v| !v.source.trim().is_empty() && !v.target.trim().is_empty())
        .map(|v| {
            let source = if v.is_host_folder() { host_path(v.source.trim()) } else { v.source.trim().to_string() };
            format!("{source}:{}{}", v.target.trim(), if v.read_only { ":ro" } else { "" })
        })
        .collect();
    let restart = (!req.auto_remove && !req.restart.is_empty() && req.restart != "no").then_some(RestartPolicy {
        name: Some(match req.restart.as_str() {
            "always" => RestartPolicyNameEnum::ALWAYS,
            "on-failure" => RestartPolicyNameEnum::ON_FAILURE,
            _ => RestartPolicyNameEnum::UNLESS_STOPPED,
        }),
        maximum_retry_count: None,
    });
    let cmd = util::split_command(&req.command);
    let body = ContainerCreateBody {
        image: Some(req.image.trim().into()),
        env: Some(req.env.iter().filter(|(k, _)| !k.trim().is_empty()).map(|(k, v)| format!("{}={v}", k.trim())).collect()),
        exposed_ports: Some(exposed),
        cmd: (!cmd.is_empty()).then_some(cmd),
        host_config: Some(HostConfig {
            port_bindings: Some(bindings),
            binds: Some(binds),
            auto_remove: Some(req.auto_remove),
            restart_policy: restart,
            network_mode: (!req.network.trim().is_empty()).then(|| req.network.trim().into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    let name = req.name.trim();
    let opts = (!name.is_empty()).then(|| q::CreateContainerOptionsBuilder::new().name(name).build());
    let created = match d.create_container(opts.clone(), body.clone()).await {
        Ok(c) => c,
        // The image isn't here yet: pull it, then try again.
        Err(bollard::errors::Error::DockerResponseServerError { status_code: 404, .. }) => {
            pull_image(d, &req.image, pulling).await?;
            d.create_container(opts, body).await.friendly()?
        }
        Err(e) => return Err(anyhow!(describe(&e))),
    };
    if req.start {
        start_container(d, &created.id).await?;
    }
    Ok(created.id)
}

#[cfg(test)]
mod tests {
    #[test]
    fn pull_progress_counts_download_and_extract() {
        let mut p = super::PullProgress::default();
        assert_eq!(p.fraction(), None);
        p.update(Some("a"), "Pulling fs layer", None, None);
        p.update(Some("b"), "Already exists", None, None);
        p.update(Some("a"), "Downloading", Some(50), Some(100));
        assert_eq!(p.fraction(), Some(0.25));
        assert_eq!(p.summary(), "Downloading 50 B of 100 B");
        p.update(Some("a"), "Download complete", None, None);
        p.update(Some("a"), "Extracting", Some(100), Some(100));
        assert_eq!(p.fraction(), Some(1.0));
        p.update(Some("a"), "Pull complete", None, None);
        p.update(None, "Digest: sha256:abc", None, None);
        assert_eq!(p.summary(), "Finishing");
    }

    use super::*;

    #[test]
    fn references() {
        assert_eq!(split_reference("mcr.microsoft.com/mssql/server:2022-latest"), ("mcr.microsoft.com/mssql/server".into(), "2022-latest".into()));
        assert_eq!(split_reference("localhost:5000/app"), ("localhost:5000/app".into(), "latest".into()));
        assert_eq!(split_reference("postgres"), ("postgres".into(), "latest".into()));
    }

    #[test]
    fn log_lines() {
        let l = parse_log_line(false, "2026-12-18T14:02:11.123456789Z SQL Server is ready\n");
        assert!(l.timestamp.is_some());
        assert_eq!(l.text, "SQL Server is ready");
        assert!(parse_log_line(true, "no stamp").timestamp.is_none());
    }
}
