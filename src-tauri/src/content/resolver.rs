//! Dependency resolution for installing content into an instance.
//!
//! * required dependencies are followed transitively (cycles are cut by a visited set)
//! * pinned dependency versions (Modrinth `version_id`) are honoured
//! * optional dependencies are listed for the user, never installed automatically
//! * already-installed projects are skipped; incompatibilities become conflicts
//! * a project without a compatible version is reported, never "latest" by guess

use super::*;
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledRef {
    pub project_id: String,
    pub file_name: String,
    pub version_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    pub project_id: String,
    pub title: String,
    pub version: ContentVersion,
    pub kind: String,
    /// `requested` or the title of the project that requires it.
    pub reason: String,
    /// File currently installed for this project that will be replaced.
    pub replaces: Option<String>,
    pub client_side: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OptionalDep {
    pub project_id: String,
    pub title: String,
    pub required_by: String,
    pub installed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlan {
    pub items: Vec<PlanItem>,
    pub optional: Vec<OptionalDep>,
    pub conflicts: Vec<String>,
    pub unresolved: Vec<String>,
    pub warnings: Vec<String>,
    /// Already-installed projects that satisfied a dependency.
    pub satisfied: Vec<String>,
}

pub struct Request {
    pub project_id: String,
    pub version_id: Option<String>,
    pub kind: String,
}

pub async fn plan(
    src: &dyn ContentSource,
    installed: &[InstalledRef],
    filter: &VersionFilter,
    req: Request,
    is_client: bool,
) -> AppResult<InstallPlan> {
    let mut out = InstallPlan::default();
    let installed_by_project: HashMap<&str, &InstalledRef> = installed
        .iter()
        .map(|i| (i.project_id.as_str(), i))
        .collect();
    let mut visited: HashSet<String> = HashSet::new();
    let mut projects = HashMap::<String, Project>::new();
    let mut selected = HashMap::<String, String>::new();
    let mut pins = HashMap::<String, String>::new();
    let mut titles: HashMap<String, String> = HashMap::new();
    let mut incompatible: Vec<(String, String)> = Vec::new(); // (project, by)
    let mut queue: VecDeque<(String, Option<String>, String, bool)> = VecDeque::new();
    queue.push_back((
        req.project_id.clone(),
        req.version_id.clone(),
        "requested".into(),
        true,
    ));

    while let Some((pid, vid, reason, is_root)) = queue.pop_front() {
        let project = match projects.get(&pid).cloned() {
            Some(p) => Some(p),
            None => src
                .projects(std::slice::from_ref(&pid))
                .await?
                .into_iter()
                .next(),
        };
        let project = match project {
            Some(p) => p,
            None => {
                out.unresolved
                    .push(format!("找不到依赖项目 {pid}（{reason} 需要）"));
                continue;
            }
        };
        // Requests may use a slug; always continue with the canonical project id.
        projects.insert(pid.clone(), project.clone());
        projects.insert(project.id.clone(), project.clone());
        let pid = project.id.clone();
        if let Some(v) = &vid {
            if let Some(previous) = pins.get(&pid)
                && previous != v
            {
                out.conflicts.push(format!(
                    "{} 被要求使用不同的固定版本：{previous} 与 {v}（{reason} 需要）",
                    project.title
                ));
                continue;
            }
            pins.insert(pid.clone(), v.clone());
        }
        if !visited.insert(pid.clone()) {
            if let Some(required) = &vid
                && selected.get(&pid) != Some(required)
            {
                out.conflicts.push(format!(
                    "{} 已选择的版本与 {reason} 要求的固定版本 {required} 不一致",
                    project.title
                ));
            }
            continue;
        }
        titles.insert(pid.clone(), project.title.clone());
        if let Some(existing) = installed_by_project.get(pid.as_str()) {
            if !is_root && (vid.is_none() || existing.version_id == vid) {
                if let Some(v) = &existing.version_id {
                    selected.insert(pid.clone(), v.clone());
                }
                out.satisfied.push(project.title.clone());
                continue;
            }
            if vid.is_some() && existing.version_id == vid {
                selected.insert(pid.clone(), vid.clone().unwrap());
                out.warnings
                    .push(format!("{} 的这个版本已经安装", project.title));
                continue;
            }
        }
        if is_client && project.client_side == "unsupported" {
            out.warnings.push(format!(
                "{} 仅适用于服务端，安装到客户端没有作用",
                project.title
            ));
            if is_root {
                return Err(AppError::new(
                    "server_only",
                    format!("{} 是仅服务端内容，不能安装到客户端实例", project.title),
                ));
            }
            continue;
        }
        let version = match &vid {
            Some(v) => {
                let ver = src.version(v).await?;
                // A pinned version must still fit the instance.
                if let Some(gv) = &filter.game_version
                    && !ver.game_versions.is_empty()
                    && !ver.game_versions.contains(gv)
                    && req.kind == "mod"
                {
                    out.warnings.push(format!(
                        "{} {} 未声明支持 {gv}",
                        project.title, ver.version_number
                    ));
                }
                Some(ver)
            }
            None => {
                let f = if is_root {
                    filter.clone()
                } else {
                    VersionFilter {
                        game_version: filter.game_version.clone(),
                        loaders: filter.loaders.clone(),
                    }
                };
                best_version(src.versions(&pid, &f).await?)
            }
        };
        let Some(version) = version else {
            let msg = format!(
                "{} 没有与当前实例（{}{}）兼容的版本",
                project.title,
                filter.game_version.clone().unwrap_or_default(),
                if filter.loaders.is_empty() {
                    String::new()
                } else {
                    format!(" / {}", filter.loaders.join("、"))
                }
            );
            if is_root {
                return Err(AppError::new("no_compatible_version", msg));
            }
            out.unresolved.push(format!("{msg}（{reason} 需要）"));
            continue;
        };
        if version.project_id != pid {
            out.conflicts.push(format!(
                "固定版本 {} 不属于项目 {}",
                version.id, project.title
            ));
            continue;
        }
        selected.insert(pid.clone(), version.id.clone());
        if version
            .primary_file()
            .map(|f| f.url.is_none())
            .unwrap_or(true)
        {
            out.unresolved.push(format!(
                "{} 的作者不允许第三方启动器下载，请到官网手动下载",
                project.title
            ));
            continue;
        }
        if version.version_type != "release" {
            out.warnings.push(format!(
                "{} 只有{}版本可用（{}）",
                project.title,
                if version.version_type == "beta" {
                    "测试"
                } else {
                    "早期测试"
                },
                version.version_number
            ));
        }
        for d in &version.dependencies {
            let dp = match (&d.project_id, &d.version_id) {
                (Some(p), _) => p.clone(),
                (None, Some(v)) => src.version(v).await?.project_id,
                _ => continue,
            };
            match d.kind.as_str() {
                "required" => {
                    queue.push_back((dp, d.version_id.clone(), project.title.clone(), false))
                }
                "optional" => {
                    if !out.optional.iter().any(|o| o.project_id == dp) {
                        out.optional.push(OptionalDep {
                            installed: installed_by_project.contains_key(dp.as_str()),
                            project_id: dp,
                            title: String::new(),
                            required_by: project.title.clone(),
                        });
                    }
                }
                "incompatible" => incompatible.push((dp, project.title.clone())),
                _ => {} // embedded: bundled inside the jar
            }
        }
        out.items.push(PlanItem {
            project_id: pid.clone(),
            title: project.title.clone(),
            kind: if is_root {
                req.kind.clone()
            } else {
                "mod".into()
            },
            reason: if is_root {
                "requested".into()
            } else {
                reason.clone()
            },
            replaces: installed_by_project
                .get(pid.as_str())
                .map(|i| i.file_name.clone()),
            client_side: project.client_side.clone(),
            version,
        });
    }

    // Conflicts: an incompatible project that is installed or planned.
    for (p, by) in incompatible {
        let planned = out.items.iter().any(|i| i.project_id == p);
        if planned || installed_by_project.contains_key(p.as_str()) {
            let name = titles
                .get(&p)
                .cloned()
                .or_else(|| {
                    installed_by_project
                        .get(p.as_str())
                        .map(|i| i.file_name.clone())
                })
                .unwrap_or(p.clone());
            out.conflicts.push(format!("{by} 与 {name} 不兼容"));
        }
    }
    // Names for optional deps (one batched request).
    let ids: Vec<String> = out
        .optional
        .iter()
        .filter(|o| !out.items.iter().any(|i| i.project_id == o.project_id))
        .map(|o| o.project_id.clone())
        .collect();
    out.optional.retain(|o| ids.contains(&o.project_id));
    if !ids.is_empty()
        && let Ok(ps) = src.projects(&ids).await
    {
        for o in &mut out.optional {
            if let Some(p) = ps.iter().find(|p| p.id == o.project_id) {
                o.title = p.title.clone();
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        projects: HashMap<String, Project>,
        versions: HashMap<String, Vec<ContentVersion>>,
        calls: Mutex<u32>,
    }

    fn proj(id: &str, side: &str) -> Project {
        Project {
            source: "modrinth".into(),
            id: id.into(),
            slug: id.into(),
            title: id.to_uppercase(),
            description: String::new(),
            body: String::new(),
            body_format: "markdown".into(),
            author: String::new(),
            icon_url: None,
            downloads: 0,
            follows: 0,
            categories: vec![],
            loaders: vec![],
            game_versions: vec![],
            client_side: side.into(),
            server_side: "optional".into(),
            kind: "mod".into(),
            license: None,
            updated: String::new(),
            page_url: String::new(),
            links: vec![],
            gallery: vec![],
        }
    }

    fn ver(
        id: &str,
        pid: &str,
        gv: &str,
        loader: &str,
        deps: &[(&str, &str, Option<&str>)],
    ) -> ContentVersion {
        ContentVersion {
            source: "modrinth".into(),
            id: id.into(),
            project_id: pid.into(),
            name: id.into(),
            version_number: id.into(),
            game_versions: vec![gv.into()],
            loaders: vec![loader.into()],
            version_type: "release".into(),
            date_published: "2026".into(),
            downloads: 0,
            files: vec![ContentFile {
                url: Some(format!("https://cdn.modrinth.com/{id}.jar")),
                file_name: format!("{id}.jar"),
                size: 1,
                primary: true,
                sha1: Some("a".into()),
                sha512: None,
            }],
            dependencies: deps
                .iter()
                .map(|(p, k, v)| Dependency {
                    project_id: Some(p.to_string()),
                    version_id: v.map(String::from),
                    kind: k.to_string(),
                    file_name: None,
                })
                .collect(),
            changelog: None,
        }
    }

    #[async_trait::async_trait]
    impl ContentSource for Fake {
        fn name(&self) -> &'static str {
            "fake"
        }
        async fn search(&self, _q: &SearchQuery) -> AppResult<SearchResult> {
            unimplemented!()
        }
        async fn project(&self, id: &str) -> AppResult<Project> {
            self.projects
                .get(id)
                .cloned()
                .ok_or_else(|| AppError::not_found("x"))
        }
        async fn versions(&self, pid: &str, f: &VersionFilter) -> AppResult<Vec<ContentVersion>> {
            *self.calls.lock().unwrap() += 1;
            Ok(self
                .versions
                .get(pid)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|v| {
                    f.game_version
                        .as_ref()
                        .map(|g| v.game_versions.contains(g))
                        .unwrap_or(true)
                })
                .filter(|v| f.loaders.is_empty() || v.loaders.iter().any(|l| f.loaders.contains(l)))
                .collect())
        }
        async fn version(&self, id: &str) -> AppResult<ContentVersion> {
            self.versions
                .values()
                .flatten()
                .find(|v| v.id == id)
                .cloned()
                .ok_or_else(|| AppError::not_found("v"))
        }
        async fn projects(&self, ids: &[String]) -> AppResult<Vec<Project>> {
            Ok(ids
                .iter()
                .filter_map(|i| self.projects.get(i).cloned())
                .collect())
        }
    }

    fn filter() -> VersionFilter {
        VersionFilter {
            game_version: Some("1.21.1".into()),
            loaders: vec!["fabric".into()],
        }
    }

    fn fake() -> Fake {
        let mut f = Fake::default();
        for (id, side) in [
            ("iris", "required"),
            ("sodium", "required"),
            ("api", "optional"),
            ("a", "required"),
            ("b", "required"),
            ("opt", "optional"),
            ("srv", "unsupported"),
            ("bad", "required"),
        ] {
            f.projects.insert(id.into(), proj(id, side));
        }
        f.versions.insert(
            "iris".into(),
            vec![ver(
                "iris-1",
                "iris",
                "1.21.1",
                "fabric",
                &[
                    ("sodium", "required", Some("sodium-pinned")),
                    ("opt", "optional", None),
                ],
            )],
        );
        f.versions.insert(
            "sodium".into(),
            vec![
                ver("sodium-latest", "sodium", "1.21.1", "fabric", &[]),
                ver("sodium-pinned", "sodium", "1.21.1", "fabric", &[]),
            ],
        );
        // a <-> b cycle
        f.versions.insert(
            "a".into(),
            vec![ver(
                "a-1",
                "a",
                "1.21.1",
                "fabric",
                &[("b", "required", None), ("bad", "incompatible", None)],
            )],
        );
        f.versions.insert(
            "b".into(),
            vec![ver(
                "b-1",
                "b",
                "1.21.1",
                "fabric",
                &[("a", "required", None), ("api", "required", None)],
            )],
        );
        f.versions.insert(
            "api".into(),
            vec![ver("api-1", "api", "1.21.1", "fabric", &[])],
        );
        f.versions.insert(
            "srv".into(),
            vec![ver("srv-1", "srv", "1.21.1", "fabric", &[])],
        );
        f.versions.insert("opt".into(), vec![]);
        f
    }

    fn req(p: &str) -> Request {
        Request {
            project_id: p.into(),
            version_id: None,
            kind: "mod".into(),
        }
    }

    #[tokio::test]
    async fn installed_dependency_is_replaced_when_pin_differs() {
        let installed = [InstalledRef {
            project_id: "sodium".into(),
            file_name: "old.jar".into(),
            version_id: Some("sodium-latest".into()),
        }];
        let p = plan(&fake(), &installed, &filter(), req("iris"), true)
            .await
            .unwrap();
        assert!(p.satisfied.is_empty());
        assert!(p.conflicts.is_empty());
        let dep = p.items.iter().find(|i| i.project_id == "sodium").unwrap();
        assert_eq!(dep.version.id, "sodium-pinned");
        assert_eq!(dep.replaces.as_deref(), Some("old.jar"));
    }

    #[tokio::test]
    async fn incompatible_transitive_pins_are_reported() {
        let mut f = fake();
        f.versions.get_mut("iris").unwrap()[0]
            .dependencies
            .push(Dependency {
                project_id: Some("a".into()),
                version_id: None,
                kind: "required".into(),
                file_name: None,
            });
        f.versions.get_mut("a").unwrap()[0]
            .dependencies
            .push(Dependency {
                project_id: Some("sodium".into()),
                version_id: Some("sodium-latest".into()),
                kind: "required".into(),
                file_name: None,
            });
        let p = plan(&f, &[], &filter(), req("iris"), true).await.unwrap();
        assert_eq!(p.conflicts.len(), 1);
        assert!(p.conflicts[0].contains("sodium-pinned"));
    }

    #[tokio::test]
    async fn dependency_with_version_only_is_resolved() {
        let mut f = fake();
        f.versions.get_mut("iris").unwrap()[0].dependencies[0].project_id = None;
        let p = plan(&f, &[], &filter(), req("iris"), true).await.unwrap();
        assert!(p.items.iter().any(|i| i.version.id == "sodium-pinned"));
    }

    #[tokio::test]
    async fn pinned_required_dep_and_optional_not_installed() {
        let f = fake();
        let p = plan(&f, &[], &filter(), req("iris"), true).await.unwrap();
        let ids: Vec<&str> = p.items.iter().map(|i| i.version.id.as_str()).collect();
        assert_eq!(ids, vec!["iris-1", "sodium-pinned"]);
        assert_eq!(p.items[1].reason, "IRIS");
        assert_eq!(p.optional.len(), 1);
        assert_eq!(p.optional[0].title, "OPT");
    }

    #[tokio::test]
    async fn cycles_terminate_and_installed_deps_are_skipped() {
        let f = fake();
        let installed = vec![InstalledRef {
            project_id: "api".into(),
            file_name: "api-1.jar".into(),
            version_id: Some("api-1".into()),
        }];
        let p = plan(&f, &installed, &filter(), req("a"), true)
            .await
            .unwrap();
        let ids: Vec<&str> = p.items.iter().map(|i| i.project_id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["a", "b"],
            "cycle visited once, installed api skipped"
        );
        assert_eq!(p.satisfied, vec!["API"]);
    }

    #[tokio::test]
    async fn conflicts_reported() {
        let f = fake();
        let installed = vec![InstalledRef {
            project_id: "bad".into(),
            file_name: "bad.jar".into(),
            version_id: None,
        }];
        let p = plan(&f, &installed, &filter(), req("a"), true)
            .await
            .unwrap();
        assert_eq!(p.conflicts.len(), 1);
        assert!(p.conflicts[0].contains("A"));
    }

    #[tokio::test]
    async fn no_compatible_version_is_an_error_not_a_guess() {
        let f = fake();
        let other = VersionFilter {
            game_version: Some("1.20.1".into()),
            loaders: vec!["fabric".into()],
        };
        let e = plan(&f, &[], &other, req("iris"), true).await.unwrap_err();
        assert_eq!(e.code, "no_compatible_version");
        let forge = VersionFilter {
            game_version: Some("1.21.1".into()),
            loaders: vec!["forge".into()],
        };
        assert!(plan(&f, &[], &forge, req("sodium"), true).await.is_err());
    }

    #[tokio::test]
    async fn server_only_blocked_for_client() {
        let f = fake();
        assert_eq!(
            plan(&f, &[], &filter(), req("srv"), true)
                .await
                .unwrap_err()
                .code,
            "server_only"
        );
    }

    #[tokio::test]
    async fn reinstalling_marks_replacement() {
        let f = fake();
        let installed = vec![InstalledRef {
            project_id: "sodium".into(),
            file_name: "old-sodium.jar".into(),
            version_id: Some("old".into()),
        }];
        let p = plan(
            &f,
            &installed,
            &filter(),
            Request {
                project_id: "sodium".into(),
                version_id: Some("sodium-latest".into()),
                kind: "mod".into(),
            },
            true,
        )
        .await
        .unwrap();
        assert_eq!(p.items[0].replaces.as_deref(), Some("old-sodium.jar"));
    }
}
