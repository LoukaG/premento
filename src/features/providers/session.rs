//! Provider-specific conversation IDs and exact-session resume commands.

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use chrono::{DateTime, Utc};

use super::ProviderConfig;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
}

impl Agent {
    pub fn for_provider(provider: &ProviderConfig) -> Option<Self> {
        match Path::new(&provider.command).file_stem()?.to_str()? {
            "claude" => Some(Self::Claude),
            "codex" => Some(Self::Codex),
            _ => None,
        }
    }

    pub fn new_session_id(self) -> Option<String> {
        match self {
            Self::Claude => Some(uuid::Uuid::new_v4().to_string()),
            Self::Codex => None,
        }
    }
}

/// Keep the original launch's options (model, sandbox, custom config), but not its prompt.
pub fn resume_args(agent: Agent, options: &[String], id: &str) -> Result<Vec<String>> {
    if uuid::Uuid::parse_str(id).is_err() {
        bail!("Invalid saved session ID");
    }
    let mut args = options.to_vec();
    match agent {
        Agent::Claude => args.extend(["--resume".to_owned(), id.to_owned()]),
        Agent::Codex => {
            args.insert(0, "resume".to_owned());
            args.push(id.to_owned());
        }
    }
    Ok(args)
}

pub fn codex_home() -> Option<PathBuf> {
    let path =
        std::env::var_os("CODEX_HOME").map(PathBuf::from).or_else(|| dirs::home_dir().map(|p| p.join(".codex")))?;
    std::path::absolute(path).ok()
}

/// Read only native session headers, never conversation contents. A distinct working directory
/// for each launch makes this an exact match even with concurrent launches for the same PR.
/// Older and current Codex CLIs both persist a `session_meta` header in their rollout files.
pub fn find_codex_session(home: &Path, cwd: &Path, created_at: i64) -> Result<Option<String>> {
    let root = home.join("sessions");
    if !root.exists() {
        return Ok(None);
    }
    let since = DateTime::<Utc>::from_timestamp(created_at, 0)
        .ok_or_else(|| anyhow::anyhow!("Invalid session creation time"))?
        .format("%Y/%m/%d")
        .to_string();
    let mut ids = std::collections::BTreeSet::new();
    for year in std::fs::read_dir(&root)? {
        let year = year?;
        if !year.file_type()?.is_dir() {
            continue;
        }
        for month in std::fs::read_dir(year.path())? {
            let month = month?;
            if !month.file_type()?.is_dir() {
                continue;
            }
            for day in std::fs::read_dir(month.path())? {
                let day = day?;
                if !day.file_type()?.is_dir() {
                    continue;
                }
                let path = day.path();
                if path.strip_prefix(&root)?.to_string_lossy().replace('\\', "/") < since {
                    continue;
                }
                for entry in std::fs::read_dir(path)? {
                    let entry = entry?;
                    if !entry.file_type()?.is_file()
                        || entry.path().extension().and_then(|s| s.to_str()) != Some("jsonl")
                    {
                        continue;
                    }
                    if let Some(id) = read_codex_header(&entry.path(), cwd)? {
                        ids.insert(id);
                    }
                }
            }
        }
    }
    match ids.len() {
        0 => Ok(None),
        1 => Ok(ids.into_iter().next()),
        _ => bail!("Multiple Codex sessions match this conversation's folder; cannot safely choose one"),
    }
}

fn read_codex_header(path: &Path, cwd: &Path) -> Result<Option<String>> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let mut line = Vec::new();
    // Bound reads of unexpected files; partial writes are retried on the next history refresh.
    BufReader::new(file.take(1024 * 1024)).read_until(b'\n', &mut line)?;
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&line) else { return Ok(None) };
    if value["type"] != "session_meta" {
        return Ok(None);
    }
    let meta = &value["payload"];
    if meta["source"] != "cli" || meta["cwd"].as_str().map(Path::new) != Some(cwd) {
        return Ok(None);
    }
    Ok(meta["id"].as_str().filter(|id| uuid::Uuid::parse_str(id).is_ok()).map(str::to_owned))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_exact_id_with_original_options() {
        let id = uuid::Uuid::new_v4().to_string();
        assert_eq!(
            resume_args(Agent::Claude, &["--model".into(), "haiku".into()], &id).unwrap(),
            ["--model", "haiku", "--resume", &id]
        );
        assert_eq!(
            resume_args(Agent::Codex, &["--sandbox".into(), "read-only".into()], &id).unwrap(),
            ["resume", "--sandbox", "read-only", &id]
        );
        assert!(resume_args(Agent::Codex, &[], "--last").is_err());
    }

    #[test]
    fn captures_only_exact_cwd_and_rejects_ambiguous_sessions() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let day = root.join("sessions/2026/12/01");
        std::fs::create_dir_all(&day).unwrap();
        let cwd = Path::new("/workspace/ask/unique");
        let id = uuid::Uuid::new_v4().to_string();
        let write = |name: &str, dir: &Path, source: serde_json::Value, id: &str| {
            std::fs::write(
                day.join(name),
                serde_json::json!({"type":"session_meta", "payload": {
                    "id": id, "cwd": dir, "source": source
                }})
                .to_string()
                    + "\n",
            )
            .unwrap();
        };
        write("other.jsonl", Path::new("/elsewhere"), "cli".into(), &uuid::Uuid::new_v4().to_string());
        write("child.jsonl", cwd, serde_json::json!({"subagent":"review"}), &uuid::Uuid::new_v4().to_string());
        std::fs::write(day.join("partial.jsonl"), "{\"type\":").unwrap();
        assert_eq!(find_codex_session(&root, cwd, 0).unwrap(), None);
        write("ours.jsonl", cwd, "cli".into(), &id);
        assert_eq!(find_codex_session(&root, cwd, 0).unwrap(), Some(id));
        write("ambiguous.jsonl", cwd, "cli".into(), &uuid::Uuid::new_v4().to_string());
        assert!(find_codex_session(&root, cwd, 0).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }
}
