//! Reads a folder (a workspace of git repos, or a single repo) into the text the LLM maps.
//! Only a few files per repo are read: docs, compose files and manifests.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{Result, bail};

/// Characters sent in total, and per file.
const BUDGET: usize = 120_000;
const MAX_FILE: usize = 6_000;
/// A file is left out rather than cut shorter than this.
const MIN_CUT: usize = 300;
/// Entries listed per folder.
const MAX_LISTED: usize = 60;

/// Files worth reading, matched without case on the start of the name.
const DOC_PREFIXES: &[&str] = &["readme", "architecture", "docker-compose", "compose."];
const MANIFESTS: &[&str] = &[
    "package.json",
    "cargo.toml",
    "pyproject.toml",
    "requirements.txt",
    "go.mod",
    "pom.xml",
    "build.gradle",
    "build.gradle.kts",
    "gemfile",
    "composer.json",
    "serverless.yml",
    "template.yaml",
    "dockerfile",
    ".env.example",
];

/// Folder levels searched for repos below the scanned folder.
const MAX_DEPTH: usize = 2;
/// Folders never listed nor searched.
const IGNORED: &[&str] = &[".git", ".DS_Store", "node_modules", "target"];

pub struct Repo {
    /// `owner/name` from `.gitmodules` or the `origin` remote, else the folder name.
    pub name: String,
    /// May not exist: a submodule that is not cloned.
    pub dir: PathBuf,
    /// `dir` relative to the scanned folder; empty for the folder itself.
    pub path: String,
}

impl Repo {
    /// `owner/name (path)`.
    pub fn title(&self) -> String {
        if self.path.is_empty() { self.name.clone() } else { format!("{} ({})", self.name, self.path) }
    }
}

pub struct Scan {
    pub repos: Vec<Repo>,
    /// Folder listings and file contents, ready for the prompt.
    pub text: String,
}

fn is_repo(dir: &Path) -> bool {
    dir.join(".git").exists()
}

fn dir_name(dir: &Path) -> String {
    dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string())
}

/// `owner/name` from a git remote URL (https, ssh or scp-like).
pub fn parse_remote(url: &str) -> Option<String> {
    let url = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let path = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?.1,
        None => url.split_once(':')?.1,
    };
    let mut parts = path.rsplit('/');
    let name = parts.next().filter(|s| !s.is_empty())?;
    let owner = parts.next().filter(|s| !s.is_empty())?;
    Some(format!("{owner}/{name}"))
}

fn remote_name(dir: &Path) -> Option<String> {
    let mut git = Command::new("git");
    // Never the remote of a repo above `dir`.
    if let Some(parent) = dir.parent() {
        git.env("GIT_CEILING_DIRECTORIES", parent);
    }
    let out = git.arg("-C").arg(dir).args(["remote", "get-url", "origin"]).output().ok()?;
    out.status.success().then(|| parse_remote(&String::from_utf8_lossy(&out.stdout))).flatten()
}

/// Whether `dir` is a linked worktree: its `.git` file points into a `worktrees` folder.
fn is_worktree(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join(".git"))
        .ok()
        .and_then(|s| Some(Path::new(s.strip_prefix("gitdir:")?.trim()).parent()?.ends_with("worktrees")))
        .unwrap_or(false)
}

/// `owner/name` of a submodule; its URL may be relative to the remote of `parent` (`owner/name`).
fn submodule_name(url: &str, parent: Option<&str>) -> Option<String> {
    if !url.starts_with("./") && !url.starts_with("../") {
        return parse_remote(url);
    }
    let url = url.trim_end_matches('/').trim_end_matches(".git");
    let mut parts = url.rsplit('/').filter(|s| !matches!(*s, "" | "." | ".."));
    let name = parts.next()?;
    let owner = parts.next().or_else(|| Some(parent?.split_once('/')?.0))?;
    Some(format!("{owner}/{name}"))
}

/// The path and URL of each submodule in the `.gitmodules` of `folder`.
fn submodules(folder: &Path) -> Vec<(PathBuf, String)> {
    let file = folder.join(".gitmodules");
    if !file.is_file() {
        return vec![];
    }
    let out = Command::new("git")
        .args(["config", "-z", "--file"])
        .arg(&file)
        .args(["--get-regexp", r"^submodule\..*\.(path|url)$"])
        .output();
    let Ok(out) = out else { return vec![] };
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let entries: Vec<(&str, &str)> = text.split('\0').filter_map(|e| e.split_once('\n')).collect();
    entries
        .iter()
        .filter_map(|(key, path)| {
            let url_key = format!("{}.url", key.strip_suffix(".path")?);
            let url = entries.iter().find(|(k, _)| *k == url_key)?.1;
            let path = PathBuf::from(path);
            let inside = path.components().all(|c| matches!(c, Component::Normal(_)));
            (inside && !path.as_os_str().is_empty()).then(|| (path, url.to_string()))
        })
        .collect()
}

/// Adds the repos up to `depth` levels below `dir` to `out`, in order.
fn search(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut subs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    subs.sort();
    for sub in subs {
        let name = dir_name(&sub);
        if name.starts_with('.') || IGNORED.contains(&name.as_str()) {
            continue;
        }
        if is_repo(&sub) {
            out.push(sub);
        } else if depth > 1 {
            search(&sub, depth - 1, out);
        }
    }
}

/// The repos in `folder`: itself if it is one, its submodules (cloned or not), and the other
/// repos nested in it. Clones and worktrees of the same remote count once.
pub fn find_repos(folder: &Path) -> Vec<Repo> {
    let root = is_repo(folder).then(|| remote_name(folder));
    let parent = root.clone().flatten();

    // Each repo's folder, with the name its `.gitmodules` entry gives it.
    let mut found: Vec<(PathBuf, Option<String>)> = vec![];
    if root.is_some() {
        found.push((folder.to_path_buf(), None));
    }
    for (path, url) in submodules(folder) {
        found.push((folder.join(path), submodule_name(&url, parent.as_deref())));
    }
    let mut nested = vec![];
    search(folder, MAX_DEPTH, &mut nested);
    nested.retain(|dir| !found.iter().any(|(d, _)| d == dir));
    let (worktrees, clones): (Vec<_>, Vec<_>) = nested.into_iter().partition(|dir| is_worktree(dir));
    let first_worktree = found.len() + clones.len();
    found.extend(clones.into_iter().chain(worktrees).map(|dir| (dir, None)));

    let mut seen: HashSet<String> = HashSet::new();
    let mut repos = vec![];
    for (i, (dir, declared)) in found.into_iter().enumerate() {
        let remote = if dir == folder { parent.clone() } else { is_repo(&dir).then(|| remote_name(&dir)).flatten() };
        let name = declared.or_else(|| remote.clone());
        if name.is_none() && i >= first_worktree {
            continue;
        }
        let known = name.as_ref().is_some_and(|n| seen.contains(&n.to_ascii_lowercase()));
        // A stale local remote also identifies the clone.
        seen.extend(name.iter().chain(&remote).map(|n| n.to_ascii_lowercase()));
        if !known {
            let path = dir.strip_prefix(folder).map(|p| p.display().to_string()).unwrap_or_default();
            repos.push(Repo { name: name.unwrap_or_else(|| dir_name(&dir)), dir, path });
        }
    }
    repos
}

fn wanted(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    DOC_PREFIXES.iter().any(|p| lower.starts_with(p)) || MANIFESTS.contains(&lower.as_str())
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// What is sent about one folder.
struct Section {
    heading: String,
    /// Name and text of each file, not truncated.
    files: Vec<(String, String)>,
}

/// Characters around a file's text: its title, the truncation mark and the blank line.
fn overhead(name: &str) -> usize {
    name.len() + "---  ---\n".len() + "\n[…]".len() + "\n\n".len()
}

impl Section {
    /// Reads `dir`'s listing and wanted files; `None` when there is nothing in it.
    fn read(dir: &Path, title: &str) -> Option<Self> {
        let mut entries: Vec<(String, bool)> = std::fs::read_dir(dir)
            .ok()?
            .flatten()
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir()))
            .filter(|(n, _)| !IGNORED.contains(&n.as_str()))
            .collect();
        if entries.is_empty() {
            return None;
        }
        entries.sort();
        let listed: Vec<String> = entries
            .iter()
            .take(MAX_LISTED)
            .map(|(n, is_dir)| if *is_dir { format!("{n}/") } else { n.clone() })
            .collect();
        let more = if entries.len() > MAX_LISTED { ", …" } else { "" };
        let heading = format!(
            "==================== {title} ====================\nFiles: {}{more}\n\n",
            listed.join(", ")
        );
        let files = entries
            .into_iter()
            .filter(|(n, is_dir)| !is_dir && wanted(n))
            .filter_map(|(n, _)| {
                let text = std::fs::read_to_string(dir.join(&n)).ok()?.trim().to_string();
                (!text.is_empty()).then_some((n, text))
            })
            .collect();
        Some(Self { heading, files })
    }

    /// Length that holds every file, each cut at [`MAX_FILE`].
    fn wanted_len(&self) -> usize {
        self.heading.len() + self.files.iter().map(|(n, t)| overhead(n) + t.len().min(MAX_FILE)).sum::<usize>()
    }

    /// The heading, then the files that fit in `limit`; the last one may be cut short.
    fn render(&self, limit: usize) -> String {
        let mut out = self.heading.clone();
        for (name, text) in &self.files {
            let room = limit.saturating_sub(out.len() + overhead(name)).min(MAX_FILE);
            if room < text.len() && room < MIN_CUT {
                break;
            }
            let cut = truncate(text, room);
            let mark = if cut.len() < text.len() { "\n[…]" } else { "" };
            out.push_str(&format!("--- {name} ---\n{cut}{mark}\n\n"));
        }
        out
    }
}

/// Splits `budget` between needs: those below an equal share leave the rest to the others.
fn shares(needs: &[usize], budget: usize) -> Vec<usize> {
    let mut order: Vec<usize> = (0..needs.len()).collect();
    order.sort_by_key(|&i| needs[i]);
    let mut out = vec![0; needs.len()];
    let mut left = budget;
    for (done, &i) in order.iter().enumerate() {
        out[i] = needs[i].min(left / (order.len() - done));
        left -= out[i];
    }
    out
}

/// Reads `folder`. Fails when it holds no repo and no file worth reading.
pub fn scan(folder: &Path) -> Result<Scan> {
    if !folder.is_dir() {
        bail!("{} is not a folder", folder.display());
    }
    let repos = find_repos(folder);
    let mut sections = vec![];
    if !repos.iter().any(|r| r.dir == folder) {
        sections.extend(Section::read(folder, &format!("FOLDER {}", dir_name(folder))));
    }
    for repo in &repos {
        sections.extend(Section::read(&repo.dir, &format!("REPOSITORY {}", repo.title())));
    }
    if repos.is_empty() && sections.iter().all(|s| s.files.is_empty()) {
        bail!("{} holds no git repository and no README, compose file or manifest", folder.display());
    }
    let needs: Vec<usize> = sections.iter().map(Section::wanted_len).collect();
    let text = sections.iter().zip(shares(&needs, BUDGET)).map(|(s, limit)| s.render(limit)).collect();
    Ok(Scan { repos, text })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_remotes() {
        assert_eq!(parse_remote("git@github.com:acme/api.git").as_deref(), Some("acme/api"));
        assert_eq!(parse_remote("https://github.com/acme/web\n").as_deref(), Some("acme/web"));
        assert_eq!(parse_remote("ssh://git@gitlab.com/group/sub/svc.git").as_deref(), Some("sub/svc"));
        assert_eq!(parse_remote("nonsense"), None);
    }

    #[test]
    fn scans_a_workspace_of_repos() {
        let root = std::env::temp_dir().join(format!("memento-scan-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for repo in ["api", "web"] {
            std::fs::create_dir_all(root.join(repo).join(".git")).unwrap();
            std::fs::write(root.join(repo).join("README.md"), format!("# {repo}\nThe {repo} service.")).unwrap();
            std::fs::write(root.join(repo).join("main.rs"), "fn main() {}").unwrap();
        }
        std::fs::create_dir_all(root.join("notes")).unwrap();
        std::fs::write(root.join("docker-compose.yml"), "services:\n  api: {}\n").unwrap();

        let scan = scan(&root).unwrap();
        let names: Vec<&str> = scan.repos.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["api", "web"]);
        assert!(scan.text.contains("REPOSITORY api"));
        assert!(scan.text.contains("The web service."));
        assert!(scan.text.contains("--- docker-compose.yml ---"));
        assert!(!scan.text.contains("fn main"), "source files are listed, not read");

        let empty = root.join("notes");
        assert!(super::scan(&empty).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A temp folder deleted at the end of the test.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("memento-scan-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// A git repo at `path` with that `origin`.
        fn repo(&self, path: &str, origin: &str) -> PathBuf {
            let dir = self.0.join(path);
            std::fs::create_dir_all(&dir).unwrap();
            let git = |args: &[&str]| {
                assert!(Command::new("git").arg("-C").arg(&dir).args(args).output().unwrap().status.success());
            };
            git(&["init", "-q"]);
            if !origin.is_empty() {
                git(&["remote", "add", "origin", origin]);
            }
            dir
        }

        fn found(&self) -> Vec<String> {
            find_repos(&self.0).iter().map(Repo::title).collect()
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_submodules_and_nested_clones() {
        let t = TempDir::new("nested");
        t.repo(".", "git@github.com:acme/workspace.git");
        std::fs::write(
            t.0.join(".gitmodules"),
            "[submodule \"studio/web\"]\n\tpath = repos/web\n\turl = git@github.com:acme/studio-web.git\n\
             [submodule \"infra\"]\n\tpath = repos/infra\n\turl = ../infra.git\n\
             [submodule \"web again\"]\n\tpath = repos/web-2\n\turl = git@github.com:acme/studio-web.git\n\
             [submodule \"outside\"]\n\tpath = ../outside\n\turl = git@github.com:acme/outside.git\n\
             [submodule \"missing\"]\n\tpath = repos/missing\n\turl = https://github.com/acme/missing\n",
        )
        .unwrap();
        // An empty folder of a submodule that is not cloned must not get the workspace's remote.
        std::fs::create_dir_all(t.0.join("repos/missing")).unwrap();
        t.repo("repos/web", "git@github.com:acme/studio-web.git");
        t.repo("repos/web-2", "git@github.com:acme/studio-web.git");
        t.repo("repos/infra", "git@github.com:old-acme/old-infra.git");
        t.repo("repos/old-infra", "git@github.com:old-acme/old-infra.git");
        t.repo("repos/api", "https://github.com/acme/api.git");
        t.repo("repos/.hidden", "https://github.com/acme/hidden.git");
        t.repo("repos/node_modules", "https://github.com/acme/dep.git");
        t.repo("a/b/too-deep", "https://github.com/acme/too-deep.git");
        assert_eq!(
            t.found(),
            [
                "acme/workspace",
                "acme/studio-web (repos/web)",
                "acme/infra (repos/infra)",
                "acme/missing (repos/missing)",
                "acme/api (repos/api)",
            ]
        );
        let scan = scan(&t.0).unwrap();
        assert!(scan.text.contains("REPOSITORY acme/workspace ="));
        assert!(!scan.text.contains("REPOSITORY acme/missing"), "nothing to read");
    }

    #[test]
    fn worktrees_do_not_duplicate_their_repo() {
        let t = TempDir::new("worktrees");
        let api = t.repo("api", "git@github.com:acme/api.git");
        let elsewhere = TempDir::new("worktrees-elsewhere");
        let web = elsewhere.repo("web", "git@github.com:acme/web.git");
        let local = elsewhere.repo("local", "");
        for (repo, worktree) in [(&api, "aaa-api"), (&web, "web-a"), (&web, "web-b"), (&local, "local-wt")] {
            let git = |args: &[&str]| {
                let out = Command::new("git").arg("-C").arg(repo).args(args).output().unwrap();
                assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
            };
            git(&["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "x"]);
            git(&["worktree", "add", "-q", "--detach", t.0.join(worktree).to_str().unwrap()]);
        }
        assert_eq!(t.found(), ["acme/api (api)", "acme/web (web-a)"]);
    }

    #[test]
    fn names_submodules() {
        assert_eq!(submodule_name("../web.git", Some("acme/ws")).as_deref(), Some("acme/web"));
        assert_eq!(submodule_name("../../other/web", Some("acme/ws")).as_deref(), Some("other/web"));
        assert_eq!(submodule_name("../web.git", None), None);
        assert_eq!(submodule_name("git@github.com:acme/web.git", None).as_deref(), Some("acme/web"));
    }

    #[test]
    fn the_budget_is_shared() {
        assert_eq!(shares(&[100, 10, 100], 1000), [100, 10, 100]);
        assert_eq!(shares(&[100, 10, 100], 110), [50, 10, 50]);
        assert!(shares(&[], 10).is_empty());

        let t = TempDir::new("budget");
        let long = "x".repeat(MAX_FILE * 2);
        for i in 0..30 {
            let dir = t.repo(&format!("r{i:02}"), &format!("git@github.com:acme/r{i:02}.git"));
            std::fs::write(dir.join("README.md"), format!("start-{i:02} {long}")).unwrap();
        }
        let scan = scan(&t.0).unwrap();
        assert!(scan.text.len() <= BUDGET, "{}", scan.text.len());
        assert!(scan.text.contains("start-00") && scan.text.contains("start-29"));
    }
}
