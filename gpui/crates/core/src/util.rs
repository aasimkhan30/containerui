//! Small text helpers shared by the engines and the UI.

use chrono::{DateTime, Local, TimeZone, Utc};

/// Splits a command line the way a POSIX shell would, honouring quotes and backslashes.
pub fn split_command(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_token = false;
    let mut quote: Option<char> = None;
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '\\' && q == '"' && i + 1 < chars.len() && matches!(chars[i + 1], '"' | '\\') {
                i += 1;
                cur.push(chars[i]);
            } else {
                cur.push(c);
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
            in_token = true;
        } else if c == '\\' && i + 1 < chars.len() {
            i += 1;
            cur.push(chars[i]);
            in_token = true;
        } else if c.is_whitespace() {
            if in_token {
                out.push(std::mem::take(&mut cur));
                in_token = false;
            }
        } else {
            cur.push(c);
            in_token = true;
        }
        i += 1;
    }
    if in_token {
        out.push(cur);
    }
    out
}

/// Quotes one argument for a POSIX shell, leaving plain words alone.
pub fn quote(arg: &str) -> String {
    if arg.is_empty() {
        return "''".into();
    }
    if arg.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c)) {
        return arg.into();
    }
    format!("'{}'", arg.replace('\'', "'\\''"))
}

pub fn join_command<S: AsRef<str>>(args: &[S]) -> String {
    args.iter().map(|a| quote(a.as_ref())).collect::<Vec<_>>().join(" ")
}

/// Parses a `.env` file into key/value pairs.
pub fn parse_env_file(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim_start();
        }
        let Some(eq) = line.find('=') else { continue };
        if eq == 0 {
            continue;
        }
        let key = line[..eq].trim().to_string();
        let mut value = line[eq + 1..].trim().to_string();
        let bytes = value.as_bytes();
        if value.len() >= 2 && (bytes[0] == b'"' || bytes[0] == b'\'') && bytes[value.len() - 1] == bytes[0] {
            let q = bytes[0];
            value = value[1..value.len() - 1].to_string();
            if q == b'"' {
                value = value.replace("\\n", "\n").replace("\\\"", "\"");
            }
        } else if let Some(i) = value.find(" #") {
            value = value[..i].trim_end().to_string();
        }
        out.push((key, value));
    }
    out
}

pub const MASK: &str = "••••••••";

/// True for variable names that usually hold a password, token or key.
pub fn is_secret_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase().replace('_', "");
    ["PASSWORD", "PASSWD", "SECRET", "TOKEN", "APIKEY", "PRIVATEKEY", "CREDENTIAL", "ACCESSKEY"]
        .iter()
        .any(|w| n.contains(w))
}

/// Hides a secret value, or the password part of a URL such as `postgres://user:pw@host`.
pub fn mask_value(name: &str, value: &str) -> String {
    if is_secret_name(name) {
        return MASK.into();
    }
    if let Some(scheme) = value.find("://") {
        let rest = &value[scheme + 3..];
        if let (Some(colon), Some(at)) = (rest.find(':'), rest.find('@'))
            && colon < at && !rest[..colon].contains('/') {
                return format!("{}{}{}", &value[..scheme + 3 + colon + 1], MASK, &rest[at..]);
            }
    }
    value.into()
}

/// Shells to try, in order, when opening a terminal in a container.
pub fn parse_shell_list(setting: &str) -> Vec<String> {
    let mut shells: Vec<String> = Vec::new();
    for s in setting.split([',', ';']).map(str::trim) {
        let safe = !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "_./-".contains(c));
        if safe && !shells.iter().any(|x| x == s) {
            shells.push(s.into());
        }
    }
    if shells.is_empty() {
        vec!["bash".into(), "sh".into()]
    } else {
        shells
    }
}

/// `command -v bash && exec bash || exec sh`. Chained with `||` because Windows Terminal treats `;` as a separator.
pub fn try_shells_script(shells: &[String]) -> String {
    match shells {
        [] => "exec sh".into(),
        [only] => format!("exec {only}"),
        [init @ .., last] => {
            let tries: Vec<String> = init.iter().map(|s| format!("command -v {s} >/dev/null 2>&1 && exec {s}")).collect();
            format!("{} || exec {last}", tries.join(" || "))
        }
    }
}

/// `C:\src\app` → `/mnt/c/src/app`, for engines that run Linux in a VM.
pub fn windows_to_wsl(path: &str) -> String {
    let b = path.as_bytes();
    if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
        let rest = path[2..].trim_start_matches(['\\', '/']).replace('\\', "/");
        let rest = rest.trim_end_matches('/');
        let drive = (b[0] as char).to_ascii_lowercase();
        if rest.is_empty() { format!("/mnt/{drive}") } else { format!("/mnt/{drive}/{rest}") }
    } else {
        path.into()
    }
}

// ---- Files inside a container ----

/// Prints one line per entry: `<d|f>|<size>|<mtime epoch>|<mode>|<name>`.
pub const LIST_FILES_SCRIPT: &str = "cd -- \"$1\" 2>/dev/null || { echo \"cannot open $1\" >&2; exit 3; }; \
for f in * .[!.]* ..?*; do [ -e \"$f\" ] || [ -L \"$f\" ] || continue; \
if [ -d \"$f\" ]; then t=d; else t=f; fi; \
printf '%s|' \"$t\"; stat -c '%s|%Y|%A|%U|%n' -- \"$f\" 2>/dev/null || echo \"0|0|?|?|$f\"; done";

pub fn list_files_command(path: &str) -> Vec<String> {
    vec!["sh".into(), "-c".into(), LIST_FILES_SCRIPT.into(), "sh".into(), path.into()]
}

pub fn parse_file_listing(output: &str) -> Vec<crate::model::FileEntry> {
    let mut list: Vec<crate::model::FileEntry> = output
        .lines()
        .filter_map(|line| {
            let p: Vec<&str> = line.trim_end_matches('\r').splitn(6, '|').collect();
            if p.len() < 6 {
                return None;
            }
            let is_dir = p[0] == "d";
            let modified = p[2].parse::<i64>().ok().filter(|t| *t > 0);
            Some(crate::model::FileEntry {
                name: p[5].into(),
                is_dir,
                size: if is_dir { 0 } else { p[1].parse().unwrap_or(0) },
                modified,
                mode: p[3].into(),
                owner: p[4].into(),
            })
        })
        .collect();
    list.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    list
}

pub fn join_path(folder: &str, name: &str) -> String {
    if folder.ends_with('/') { format!("{folder}{name}") } else { format!("{folder}/{name}") }
}

pub fn parent_path(path: &str) -> String {
    let t = path.trim_end_matches('/');
    match t.rfind('/') {
        Some(i) if i > 0 => t[..i].into(),
        _ => "/".into(),
    }
}

// ---- Formatting ----

/// An image's name without Docker Hub's address, which Podman writes out and Docker leaves off.
pub fn short_image(name: &str) -> &str {
    let name = name.strip_prefix("docker.io/").unwrap_or(name);
    name.strip_prefix("library/").unwrap_or(name)
}

pub fn format_size(bytes: i64) -> String {
    if bytes < 0 {
        return "—".into();
    }
    let b = bytes as f64;
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b;
    let mut u = 0;
    while v >= 1000.0 && u < UNITS.len() - 1 {
        v /= 1000.0;
        u += 1;
    }
    if u == 0 {
        format!("{bytes} B")
    } else if v < 10.0 {
        format!("{v:.1} {}", UNITS[u])
    } else {
        format!("{v:.0} {}", UNITS[u])
    }
}

pub fn parse_time(s: &str) -> Option<DateTime<Utc>> {
    let t = DateTime::parse_from_rfc3339(s).ok()?.with_timezone(&Utc);
    // Docker reports "0001-01-01T00:00:00Z" for "never".
    (t.timestamp() > 0).then_some(t)
}

pub fn from_unix(secs: i64) -> Option<DateTime<Utc>> {
    (secs > 0).then(|| Utc.timestamp_opt(secs, 0).single()).flatten()
}

/// "just now", "5 minutes ago", "3 days ago".
pub fn relative_time(t: DateTime<Utc>) -> String {
    let secs = (Utc::now() - t).num_seconds().max(0);
    let (n, unit) = match secs {
        0..=44 => return "just now".into(),
        45..=3599 => ((secs + 30) / 60, "minute"),
        3600..=86_399 => ((secs + 1800) / 3600, "hour"),
        86_400..=2_591_999 => ((secs + 43_200) / 86_400, "day"),
        2_592_000..=31_535_999 => ((secs + 1_296_000) / 2_592_000, "month"),
        _ => ((secs + 15_768_000) / 31_536_000, "year"),
    };
    let n = n.max(1);
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// "Today, 1:52 PM", "Dec 18, 2:20 PM", "Dec 18, 2025".
pub fn short_time(t: DateTime<Utc>) -> String {
    let local = t.with_timezone(&Local);
    let now = Local::now();
    if local.date_naive() == now.date_naive() {
        format!("Today, {}", local.format("%-I:%M %p"))
    } else if local.format("%Y").to_string() == now.format("%Y").to_string() {
        local.format("%b %-d, %-I:%M %p").to_string()
    } else {
        local.format("%b %-d, %Y").to_string()
    }
}

pub fn full_time(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%b %-d, %Y %-I:%M %p").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_quotes() {
        assert_eq!(split_command(r#"sh -c "echo 'hi there'" a\ b"#), ["sh", "-c", "echo 'hi there'", "a b"]);
        assert_eq!(quote("plain"), "plain");
        assert_eq!(quote("it's"), r#"'it'\''s'"#);
        assert_eq!(join_command(&["a", "b c"]), "a 'b c'");
    }

    #[test]
    fn env_files() {
        let v = parse_env_file("# c\nexport A=1\nB=\"x\\ny\"\nC=plain # note\n=bad\n");
        assert_eq!(v, vec![("A".into(), "1".into()), ("B".into(), "x\ny".into()), ("C".into(), "plain".into())]);
    }

    #[test]
    fn secrets() {
        assert_eq!(mask_value("MSSQL_SA_PASSWORD", "x"), MASK);
        assert_eq!(mask_value("DB_URL", "postgres://me:pw@db:5432/x"), format!("postgres://me:{MASK}@db:5432/x"));
        assert_eq!(mask_value("PATH", "/usr/bin"), "/usr/bin");
    }

    #[test]
    fn shells() {
        assert_eq!(parse_shell_list("bash, sh; bad name"), ["bash", "sh"]);
        assert_eq!(try_shells_script(&["bash".into(), "sh".into()]), "command -v bash >/dev/null 2>&1 && exec bash || exec sh");
    }

    #[test]
    fn paths() {
        assert_eq!(windows_to_wsl(r"C:\src\app\"), "/mnt/c/src/app");
        assert_eq!(parent_path("/var/opt/"), "/var");
        assert_eq!(parent_path("/var"), "/");
        assert_eq!(join_path("/", "etc"), "/etc");
    }

    #[test]
    fn listing() {
        let l = parse_file_listing("f|12|1700000000|-rw-r--r--|root|b.txt\nd|4096|1700000000|drwxr-xr-x|root|a dir\n");
        assert_eq!(l[0].name, "a dir");
        assert!(l[0].is_dir);
        assert_eq!(l[1].size, 12);
    }

    #[test]
    fn sizes() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(48_000), "48 KB");
        assert_eq!(format_size(2_300_000_000), "2.3 GB");
    }
}
