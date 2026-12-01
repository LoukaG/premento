//! The saved service maps, and the AI job that generates one from a folder.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use chrono::Utc;

use super::graph::{ServiceMap, map_id};
use super::{ai, scan, store};
use crate::features::providers::{Selection, runner};

/// A map being generated in the background.
pub struct Job {
    pub started: Instant,
    pub provider: String,
    pub folder: PathBuf,
    pub stage: String,
    pub cancel: Arc<AtomicBool>,
}

pub enum Event {
    Stage(String),
    Done(Box<Result<ServiceMap>>),
}

#[derive(Default)]
pub struct ServiceMaps {
    /// Where the maps are saved.
    pub dir: PathBuf,
    pub maps: Vec<ServiceMap>,
    pub job: Option<Job>,
    pub error: Option<String>,
}

impl ServiceMaps {
    pub fn load() -> Self {
        let dir = store::maps_dir();
        Self { maps: store::load_all(&dir), dir, ..Default::default() }
    }

    /// The first map with a service whose code lives in `repo`, else the first one generated
    /// from a folder holding it.
    pub fn for_repo(&self, repo: &str) -> Option<&ServiceMap> {
        self.maps.iter().find(|m| m.has_repo(repo)).or_else(|| self.maps.iter().find(|m| m.covers(repo)))
    }

    /// Whether the map `id` is being generated again.
    pub fn regenerating(&self, id: &str) -> bool {
        self.job.as_ref().is_some_and(|job| map_id(&job.folder) == id)
    }

    /// Generates the map of `folder` in the background with the picked provider. One map is
    /// generated at a time: does nothing while a job is running.
    pub fn start(
        &mut self,
        folder: PathBuf,
        selection: Selection,
        timeout: Duration,
        emit: impl Fn(Event) + Send + 'static,
    ) {
        if self.job.is_some() {
            return;
        }
        let Selection { provider, model, label } = selection;
        let cancel = Arc::new(AtomicBool::new(false));
        self.error = None;
        self.job = Some(Job {
            started: Instant::now(),
            provider: label.clone(),
            folder: folder.clone(),
            stage: "Reading the folder…".into(),
            cancel: cancel.clone(),
        });
        let dir = self.dir.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<ServiceMap> {
                let scan = scan::scan(&folder)?;
                let folder_name = folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                emit(Event::Stage(format!("{label} is mapping {} repositories…", scan.repos.len())));
                let prompt = ai::build_prompt(&folder_name, &scan);
                let raw = runner::run(&provider, model.as_deref(), &prompt, timeout, cancel)?;
                let mut map = ai::parse(&raw)?;
                if map.name.is_empty() {
                    map.name = folder_name;
                }
                map.id = map_id(&folder);
                map.folder = folder;
                map.repos = scan.repos.into_iter().map(|r| r.name).collect();
                map.provider = label;
                map.created_at = Utc::now().timestamp();
                store::save(&dir, &map)?;
                Ok(map)
            })();
            emit(Event::Done(Box::new(result)));
        });
    }

    /// Asks the running job to stop; it ends with its `Done` event.
    pub fn cancel(&mut self) {
        if let Some(job) = &mut self.job {
            job.cancel.store(true, Ordering::Relaxed);
            job.stage = "Cancelling…".into();
        }
    }

    pub fn on_event(&mut self, event: Event) {
        match event {
            Event::Stage(stage) => {
                if let Some(job) = &mut self.job
                    && !job.cancel.load(Ordering::Relaxed)
                {
                    job.stage = stage;
                }
            }
            Event::Done(result) => {
                let cancelled = self.job.take().is_some_and(|job| job.cancel.load(Ordering::Relaxed));
                match *result {
                    Ok(map) => {
                        self.maps.retain(|m| m.id != map.id);
                        self.maps.push(map);
                        self.maps.sort_by_key(|m| m.name.to_ascii_lowercase());
                    }
                    Err(_) if cancelled => {}
                    Err(e) => self.error = Some(format!("Could not generate the service map: {e:#}")),
                }
            }
        }
    }

    /// Deletes the map `id`. It stays listed if its file can't be deleted: it would be back on
    /// the next launch.
    pub fn remove(&mut self, id: &str) {
        match store::delete(&self.dir, id) {
            Ok(()) => {
                self.error = None;
                self.maps.retain(|m| m.id != id);
            }
            Err(e) => self.error = Some(format!("Could not delete the map: {e:#}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::service_map::impact::tests::sample_map;

    fn map(id: &str, name: &str) -> ServiceMap {
        ServiceMap { id: id.into(), name: name.into(), ..sample_map() }
    }

    /// Maps saved in their own temp folder, deleted at the end of the test.
    struct TempMaps(ServiceMaps);

    impl TempMaps {
        fn new(name: &str, maps: Vec<ServiceMap>) -> Self {
            let dir = std::env::temp_dir().join(format!("premento-maps-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            for map in &maps {
                store::save(&dir, map).unwrap();
            }
            Self(ServiceMaps { dir, maps, ..Default::default() })
        }

        fn saved(&self) -> Vec<String> {
            store::load_all(&self.0.dir).into_iter().map(|m| m.id).collect()
        }

        fn run_job(&mut self, folder: &str) {
            self.0.job = Some(Job {
                started: Instant::now(),
                provider: "Claude Code".into(),
                folder: folder.into(),
                stage: String::new(),
                cancel: Default::default(),
            });
        }
    }

    impl Drop for TempMaps {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0.dir);
        }
    }

    #[test]
    fn a_map_is_used_for_every_repo_of_its_folder() {
        let workspace = ServiceMap { repos: vec!["acme/workspace".into(), "acme/logs".into(), "acme/web".into()], nodes: vec![], ..map("w", "A workspace") };
        let maps = ServiceMaps { maps: vec![workspace, map("b", "B")], ..Default::default() };
        let used = |repo| maps.for_repo(repo).map(|m| m.id.as_str());
        assert_eq!(used("Acme/Logs"), Some("w"), "no service linked to it");
        assert_eq!(used("acme/web"), Some("b"), "a map with a linked service comes first");
        assert_eq!(used("acme/other"), None);
    }

    #[test]
    fn remove_deletes_the_file() {
        let mut t = TempMaps::new("remove", vec![map("a", "A"), map("b", "B")]);
        t.0.error = Some("earlier".into());
        t.0.remove("a");
        assert_eq!(t.saved(), ["b"]);
        assert_eq!(t.0.maps.len(), 1);
        assert_eq!(t.0.error, None);
        std::fs::remove_file(t.0.dir.join("b.json")).unwrap();
        t.0.remove("b");
        assert!(t.0.maps.is_empty() && t.0.error.is_none(), "already gone from disk");
    }

    #[test]
    fn a_map_that_cannot_be_deleted_stays_listed() {
        let mut t = TempMaps::new("stuck", vec![]);
        // A folder in place of the file.
        std::fs::create_dir(t.0.dir.join("a.json")).unwrap();
        t.0.maps = vec![map("a", "A")];
        t.0.remove("a");
        assert_eq!(t.0.maps.len(), 1);
        assert!(t.0.error.is_some());
    }

    #[test]
    fn regenerating_replaces_the_map_only_on_success() {
        let id = map_id("/work/system".as_ref());
        let mut t = TempMaps::new("regenerate", vec![map(&id, "Old"), map("b", "B")]);
        t.run_job("/work/system");
        assert!(t.0.regenerating(&id) && !t.0.regenerating("b"));
        t.0.on_event(Event::Done(Box::new(Err(anyhow::anyhow!("bad answer")))));
        assert_eq!(t.0.maps[0].name, "Old");
        assert!(t.0.error.as_ref().unwrap().contains("bad answer"));

        t.run_job("/work/system");
        t.0.on_event(Event::Done(Box::new(Ok(map(&id, "New")))));
        let names: Vec<&str> = t.0.maps.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["B", "New"]);
        assert!(t.0.job.is_none());
    }

    #[test]
    fn cancelling_is_not_an_error() {
        let mut t = TempMaps::new("cancel", vec![]);
        t.run_job("/work/system");
        t.0.cancel();
        t.0.on_event(Event::Stage("late".into()));
        assert_eq!(t.0.job.as_ref().unwrap().stage, "Cancelling…");
        t.0.on_event(Event::Done(Box::new(Err(anyhow::anyhow!("cancelled")))));
        assert!(t.0.job.is_none() && t.0.error.is_none());
    }

    #[test]
    fn generates_and_saves_a_map() {
        let mut t = TempMaps::new("generate", vec![]);
        let folder = t.0.dir.join("shop");
        std::fs::create_dir_all(folder.join("api/.git")).unwrap();
        std::fs::write(folder.join("api/README.md"), "The API").unwrap();
        let answer = r#"{"name": "Shop", "nodes": [{"id": "api", "name": "API", "repos": ["api"]}], "edges": []}"#;
        let tool = crate::features::providers::config::provider("Fake", "sh", &["-c", &format!("cat > /dev/null; echo '{answer}'")]);
        let selection = || Selection { provider: tool.clone(), model: None, label: "Fake".into() };
        let (tx, rx) = std::sync::mpsc::channel();
        let emit = move |e| drop(tx.send(e));
        t.0.start(folder.clone(), selection(), Duration::from_secs(20), emit);
        t.0.start("/elsewhere".into(), selection(), Duration::from_secs(20), |_| {});
        assert_eq!(t.0.job.as_ref().unwrap().folder, folder, "one at a time");
        for event in rx {
            t.0.on_event(event);
        }
        assert_eq!(t.0.error, None);
        let map = &t.0.maps[0];
        assert_eq!((map.name.as_str(), &map.folder, map.provider.as_str()), ("Shop", &folder, "Fake"));
        assert_eq!(map.repos, ["api"]);
        assert_eq!(t.saved(), [map_id(&folder)]);
    }
}
