//! Whether an engine has a newer version, and installing it through whatever installed it:
//! apt inside a WSL distro or on Linux, winget on Windows, Homebrew on macOS.

use anyhow::{Result, anyhow, bail};

use crate::engine::{EngineConfig, EngineKind, RunOutput, find_tool, run};

#[derive(Clone, Debug, PartialEq)]
pub enum UpdateCheck {
    UpToDate { current: String },
    Available { current: String, latest: String },
    /// ContainerUI can't update this engine; how to do it instead.
    Manual(String),
}

/// Where an engine's updates come from.
enum Channel {
    /// apt inside a WSL distro, run as root.
    WslApt { distro: String, main: &'static [&'static str], related: &'static [&'static str] },
    /// apt on this Linux machine; installing goes through pkexec.
    Apt { main: &'static [&'static str], related: &'static [&'static str] },
    Winget(&'static str),
    Brew { names: &'static [&'static str], cask: bool, otherwise: &'static str },
    Manual(&'static str),
}

const DOCKER_MAIN: &[&str] = &["docker-ce", "docker.io"];
const DOCKER_RELATED: &[&str] = &[
    "docker-ce",
    "docker-ce-cli",
    "docker-ce-rootless-extras",
    "containerd.io",
    "docker-buildx-plugin",
    "docker-compose-plugin",
    "docker.io",
    "containerd",
    "runc",
];
const PODMAN: &[&str] = &["podman"];
const PODMAN_RELATED: &[&str] = &["podman", "crun", "conmon", "netavark", "aardvark-dns"];
const DESKTOP_UPDATES_ITSELF: &str = "Docker Desktop updates itself. Open it and choose Check for updates.";

/// Packages, minutes: installing can take a while on a slow connection.
const CHECK_SECS: u64 = 180;
const INSTALL_SECS: u64 = 30 * 60;

impl EngineConfig {
    fn channel(&self) -> Channel {
        let linux_apt = cfg!(target_os = "linux") && find_tool("apt-get").is_some();
        match self.kind {
            EngineKind::DockerWsl => Channel::WslApt { distro: self.machine.trim().to_string(), main: DOCKER_MAIN, related: DOCKER_RELATED },
            EngineKind::Docker if linux_apt => Channel::Apt { main: DOCKER_MAIN, related: DOCKER_RELATED },
            EngineKind::Docker => Channel::Manual("Update Docker with your distribution's package manager."),
            EngineKind::Podman if cfg!(windows) => Channel::Winget("RedHat.Podman"),
            EngineKind::Podman if cfg!(target_os = "macos") => {
                Channel::Brew { names: PODMAN, cask: false, otherwise: "Podman wasn't installed with Homebrew. Update it from podman.io." }
            }
            EngineKind::Podman if linux_apt => Channel::Apt { main: PODMAN, related: PODMAN_RELATED },
            EngineKind::Podman => Channel::Manual("Update Podman with your distribution's package manager."),
            EngineKind::DockerDesktop if cfg!(windows) => Channel::Winget("Docker.DockerDesktop"),
            EngineKind::DockerDesktop if cfg!(target_os = "macos") => {
                Channel::Brew { names: &["docker-desktop", "docker"], cask: true, otherwise: DESKTOP_UPDATES_ITSELF }
            }
            EngineKind::DockerDesktop => Channel::Manual(DESKTOP_UPDATES_ITSELF),
            EngineKind::Colima => Channel::Brew { names: &["colima"], cask: false, otherwise: "Colima wasn't installed with Homebrew. Update it the way you installed it." },
            EngineKind::OrbStack => Channel::Manual("OrbStack updates itself. Open OrbStack and choose Check for Updates."),
            EngineKind::AppleContainer => Channel::Brew {
                names: &["container", "socktainer"],
                cask: false,
                otherwise: "Update Apple's container from github.com/apple/container/releases, and socktainer from its releases page.",
            },
        }
    }

    /// Looks for a newer version. For apt in WSL this refreshes the distro's package lists first.
    pub async fn check_update(&self) -> Result<UpdateCheck> {
        match self.channel() {
            Channel::WslApt { distro, main, related } => {
                let out = wsl_root(&distro, &format!("apt-get update -qq >/dev/null 2>&1; {}", apt_status_script(main)), CHECK_SECS).await?;
                apt_check(&out.stdout, related)
            }
            Channel::Apt { main, related } => {
                // Without root the lists can't be refreshed; the system's own update checks do that.
                let out = run("sh", &["-c", &apt_status_script(main)], CHECK_SECS).await?;
                apt_check(&out.stdout, related)
            }
            Channel::Winget(id) => winget_check(id).await,
            Channel::Brew { names, cask, otherwise } => brew_check(names, cask, otherwise).await,
            Channel::Manual(how) => Ok(UpdateCheck::Manual(how.into())),
        }
    }

    /// Installs the newest version. `progress` hears what is happening, a step at a time.
    /// Returns false when there turned out to be nothing newer to install.
    pub async fn update(&self, progress: impl Fn(&str) + Send) -> Result<bool> {
        match self.channel() {
            Channel::WslApt { distro, main, related } => {
                progress("Refreshing package lists");
                wsl_root(&distro, "apt-get update -qq", CHECK_SECS).await.and_then(ok)?;
                let out = wsl_root(&distro, &apt_status_script(main), CHECK_SECS).await?;
                let packages = apt_upgradable(&out.stdout, related);
                if packages.is_empty() {
                    return Ok(false);
                }
                progress(&format!("Installing {}", packages.join(", ")));
                wsl_root(&distro, &apt_install_script(&packages), INSTALL_SECS).await.and_then(ok)?;
                if self.kind == EngineKind::DockerWsl {
                    progress("Starting Docker");
                    wsl_root(&distro, "service docker start 2>/dev/null || systemctl start docker", 120).await.and_then(ok)?;
                }
                Ok(true)
            }
            Channel::Apt { main, related } => {
                let out = run("sh", &["-c", &apt_status_script(main)], CHECK_SECS).await?;
                let packages = apt_upgradable(&out.stdout, related);
                if packages.is_empty() {
                    return Ok(false);
                }
                progress(&format!("Installing {}", packages.join(", ")));
                let script = format!("apt-get update -qq && {}", apt_install_script(&packages));
                run("pkexec", &["sh", "-c", &script], INSTALL_SECS).await.and_then(ok).map(|_| true)
            }
            Channel::Winget(id) => {
                progress("Downloading and installing with winget");
                let winget = find_tool("winget").ok_or_else(|| anyhow!("winget wasn't found."))?;
                let args = [
                    "upgrade",
                    "--id",
                    id,
                    "--exact",
                    "--silent",
                    "--accept-package-agreements",
                    "--accept-source-agreements",
                    "--disable-interactivity",
                ];
                let out = run(&winget, &args, INSTALL_SECS).await?;
                let text = format!("{}{}", out.stdout, out.stderr);
                if text.contains("No available upgrade found") || text.contains("No newer package versions") {
                    Ok(false)
                } else if out.ok {
                    Ok(true)
                } else {
                    bail!("{}", winget_failure(&out))
                }
            }
            Channel::Brew { names, cask, .. } => {
                let brew = find_tool("brew").ok_or_else(|| anyhow!("Homebrew wasn't found."))?;
                let installed = brew_installed(&brew, names, cask).await;
                if installed.is_empty() {
                    bail!("None of {} was installed with Homebrew.", names.join(", "));
                }
                progress(&format!("Upgrading {} with Homebrew", installed.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")));
                let mut args = vec!["upgrade"];
                if cask {
                    args.push("--cask");
                }
                args.extend(installed.iter().map(|(n, _)| n.as_str()));
                run(&brew, &args, INSTALL_SECS).await.and_then(ok).map(|_| true)
            }
            Channel::Manual(how) => bail!("{how}"),
        }
    }
}

fn ok(out: RunOutput) -> Result<()> {
    if out.ok {
        Ok(())
    } else {
        let m = out.message();
        bail!("{}", if m.is_empty() { "The update failed.".to_string() } else { last_lines(&m, 4) })
    }
}

fn last_lines(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

async fn wsl_root(distro: &str, script: &str, timeout: u64) -> Result<RunOutput> {
    let script = format!("export LC_ALL=C DEBIAN_FRONTEND=noninteractive; {script}");
    let out = run("wsl.exe", &["-d", distro, "-u", "root", "-e", "sh", "-c", &script], timeout).await?;
    Ok(RunOutput { ok: out.ok, stdout: out.stdout.replace('\0', ""), stderr: out.stderr.replace('\0', "") })
}

/// Prints `MAIN <package> <installed> <candidate>` for the engine's package that is installed,
/// then `UP <package>` for every package apt can upgrade.
fn apt_status_script(main: &[&str]) -> String {
    let mut s = String::from("export LC_ALL=C; ");
    for p in main {
        s.push_str(&format!(
            "apt-cache policy {p} 2>/dev/null | awk '/Installed:/{{i=$2}} /Candidate:/{{c=$2}} END{{if (i != \"\" && i != \"(none)\") print \"MAIN {p} \" i \" \" c}}'; "
        ));
    }
    s.push_str("apt list --upgradable 2>/dev/null | awk -F/ 'NR>1 && NF>1 {print \"UP \" $1}'");
    s
}

fn apt_install_script(packages: &[String]) -> String {
    format!("DEBIAN_FRONTEND=noninteractive apt-get install -y -q --only-upgrade -o Dpkg::Options::=--force-confold {}", packages.join(" "))
}

fn apt_upgradable(stdout: &str, related: &[&str]) -> Vec<String> {
    stdout.lines().filter_map(|l| l.strip_prefix("UP ")).map(str::trim).filter(|p| related.contains(p)).map(String::from).collect()
}

fn apt_check(stdout: &str, related: &[&str]) -> Result<UpdateCheck> {
    let main = stdout.lines().find_map(|l| l.strip_prefix("MAIN ")).ok_or_else(|| anyhow!("The engine's package wasn't found with apt."))?;
    let parts: Vec<&str> = main.split_whitespace().collect();
    let (installed, candidate) = (parts.get(1).copied().unwrap_or_default(), parts.get(2).copied().unwrap_or_default());
    let current = deb_version(installed);
    let upgradable = apt_upgradable(stdout, related);
    if upgradable.is_empty() {
        return Ok(UpdateCheck::UpToDate { current });
    }
    // A newer containerd or plugin alone still counts, under the engine's own version.
    let latest = if candidate != installed && candidate != "(none)" { deb_version(candidate) } else { format!("{current} (newer {})", upgradable.join(", ")) };
    Ok(UpdateCheck::Available { current, latest })
}

/// `5:29.10.2-1~ubuntu.24.04~noble` → `29.10.2`.
fn deb_version(v: &str) -> String {
    let v = v.split_once(':').map_or(v, |(_, rest)| rest);
    v.split(['-', '~', '+']).next().unwrap_or(v).to_string()
}

async fn winget_check(id: &str) -> Result<UpdateCheck> {
    let Some(winget) = find_tool("winget") else {
        return Ok(UpdateCheck::Manual("winget wasn't found. Install App Installer from the Microsoft Store, or update the engine from its website.".into()));
    };
    let out = run(&winget, &["list", "--id", id, "--exact", "--accept-source-agreements", "--disable-interactivity"], CHECK_SECS).await?;
    Ok(parse_winget_list(&out.stdout, id).unwrap_or_else(|| {
        UpdateCheck::Manual(match id {
            "Docker.DockerDesktop" => DESKTOP_UPDATES_ITSELF.into(),
            _ => "winget doesn't know how this engine was installed. Update it the way you installed it.".into(),
        })
    }))
}

/// Reads the row for `id` from `winget list`: version, then the newer one when there is one.
fn parse_winget_list(stdout: &str, id: &str) -> Option<UpdateCheck> {
    let line = stdout.split(['\r', '\n']).find(|l| l.split_whitespace().any(|t| t.eq_ignore_ascii_case(id)))?;
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let at = tokens.iter().position(|t| t.eq_ignore_ascii_case(id))?;
    let mut after: Vec<&str> = tokens[at + 1..].to_vec();
    if after.last().is_some_and(|s| matches!(*s, "winget" | "msstore")) {
        after.pop();
    }
    let current = after.first()?.to_string();
    Some(match after.get(1) {
        Some(latest) => UpdateCheck::Available { current, latest: latest.to_string() },
        None => UpdateCheck::UpToDate { current },
    })
}

fn winget_failure(out: &RunOutput) -> String {
    let text = format!("{}\n{}", out.stdout, out.stderr);
    let useful: Vec<&str> = text
        .split(['\r', '\n'])
        .map(str::trim)
        // Progress bars and spinners.
        .filter(|l| !l.is_empty() && !l.chars().all(|c| "-\\|/█▒ ".contains(c)) && !l.contains("█") && !l.contains('▒'))
        .collect();
    let tail = useful[useful.len().saturating_sub(3)..].join("\n");
    if tail.is_empty() { "winget couldn't install the update.".into() } else { tail }
}

/// The names that Homebrew installed, with their versions.
async fn brew_installed(brew: &std::path::Path, names: &[&str], cask: bool) -> Vec<(String, String)> {
    let mut found = vec![];
    for name in names {
        let mut args = vec!["list", "--versions"];
        if cask {
            args.push("--cask");
        }
        args.push(name);
        if let Ok(out) = run(brew, &args, 60).await
            && out.ok
            && let Some(version) = out.stdout.split_whitespace().nth(1)
        {
            found.push((name.to_string(), version.to_string()));
        }
    }
    found
}

async fn brew_check(names: &[&str], cask: bool, otherwise: &str) -> Result<UpdateCheck> {
    let Some(brew) = find_tool("brew") else {
        return Ok(UpdateCheck::Manual(otherwise.into()));
    };
    let installed = brew_installed(&brew, names, cask).await;
    let Some((_, current)) = installed.first().cloned() else {
        return Ok(UpdateCheck::Manual(otherwise.into()));
    };
    let _ = run(&brew, &["update", "--quiet"], CHECK_SECS).await;
    let mut args = vec!["outdated", "--json=v2"];
    if cask {
        // Casks that update themselves are skipped unless asked for.
        args.extend(["--cask", "--greedy"]);
    }
    args.extend(installed.iter().map(|(n, _)| n.as_str()));
    let out = run(&brew, &args, CHECK_SECS).await?;
    let json: serde_json::Value = serde_json::from_str(out.stdout.trim()).unwrap_or_default();
    let newer = ["formulae", "casks"]
        .iter()
        .filter_map(|k| json.get(k).and_then(|v| v.as_array()))
        .flatten()
        .find_map(|p| p.get("current_version").and_then(|v| v.as_str()).map(String::from));
    Ok(match newer {
        Some(latest) => UpdateCheck::Available { current, latest },
        None => UpdateCheck::UpToDate { current },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debian_versions_lose_epoch_and_revision() {
        assert_eq!(deb_version("5:29.10.2-1~ubuntu.24.04~noble"), "29.10.2");
        assert_eq!(deb_version("28.2.2-0ubuntu1~24.04.1"), "28.2.2");
    }

    #[test]
    fn apt_reports_the_engine_version() {
        let out = "MAIN docker-ce 5:29.10.2-1~ubuntu.24.04~noble 5:29.10.3-1~ubuntu.24.04~noble\nUP docker-ce\nUP docker-ce-cli\nUP libc6\n";
        assert_eq!(apt_check(out, DOCKER_RELATED).unwrap(), UpdateCheck::Available { current: "29.10.2".into(), latest: "29.10.3".into() });
        assert_eq!(apt_upgradable(out, DOCKER_RELATED), vec!["docker-ce", "docker-ce-cli"]);
        let same = "MAIN docker-ce 5:29.10.2-1~noble 5:29.10.2-1~noble\nUP libc6\n";
        assert_eq!(apt_check(same, DOCKER_RELATED).unwrap(), UpdateCheck::UpToDate { current: "29.10.2".into() });
    }

    #[test]
    fn winget_rows() {
        let up = "Name           Id                   Version Available Source\n------\nDocker Desktop Docker.DockerDesktop 4.40.0  4.41.2    winget\n";
        assert_eq!(parse_winget_list(up, "Docker.DockerDesktop"), Some(UpdateCheck::Available { current: "4.40.0".into(), latest: "4.41.2".into() }));
        let same = "Name   Id            Version Source\n-----\nPodman RedHat.Podman 5.6.1   winget\n";
        assert_eq!(parse_winget_list(same, "RedHat.Podman"), Some(UpdateCheck::UpToDate { current: "5.6.1".into() }));
        assert_eq!(parse_winget_list("No installed package found matching input criteria.", "RedHat.Podman"), None);
    }
}
