//! Modrinth API v2 (https://docs.modrinth.com/api/). Read-only endpoints, no key needed.

use super::*;
use serde_json::Value;

pub const API: &str = "https://api.modrinth.com/v2";

pub struct Modrinth {
    client: reqwest::Client,
}

fn s(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(|x| x.as_str())
        .unwrap_or_default()
        .to_string()
}
fn so(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(|x| x.as_str())
        .map(String::from)
        .filter(|s| !s.is_empty())
}
fn u(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64()).unwrap_or(0)
}
fn arr(v: &Value, k: &str) -> Vec<String> {
    v.get(k)
        .and_then(|x| x.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

pub fn parse_version(v: &Value) -> ContentVersion {
    ContentVersion {
        source: "modrinth".into(),
        id: s(v, "id"),
        project_id: s(v, "project_id"),
        name: s(v, "name"),
        version_number: s(v, "version_number"),
        game_versions: arr(v, "game_versions"),
        loaders: arr(v, "loaders"),
        version_type: s(v, "version_type"),
        date_published: s(v, "date_published"),
        downloads: u(v, "downloads"),
        files: v
            .get("files")
            .and_then(|f| f.as_array())
            .map(|a| {
                a.iter()
                    .map(|f| ContentFile {
                        url: so(f, "url"),
                        file_name: s(f, "filename"),
                        size: u(f, "size"),
                        primary: f.get("primary").and_then(|x| x.as_bool()).unwrap_or(false),
                        sha1: f.get("hashes").and_then(|h| so(h, "sha1")),
                        sha512: f.get("hashes").and_then(|h| so(h, "sha512")),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        dependencies: v
            .get("dependencies")
            .and_then(|d| d.as_array())
            .map(|a| {
                a.iter()
                    .map(|d| Dependency {
                        project_id: so(d, "project_id"),
                        version_id: so(d, "version_id"),
                        kind: s(d, "dependency_type"),
                        file_name: so(d, "file_name"),
                    })
                    .collect()
            })
            .unwrap_or_default(),
        changelog: so(v, "changelog"),
    }
}

fn kind_of(project_type: &str) -> String {
    match project_type {
        "shader" => "shader",
        "resourcepack" => "resourcepack",
        "modpack" => "modpack",
        "datapack" => "datapack",
        _ => "mod",
    }
    .into()
}

pub fn parse_project(p: &Value) -> Project {
    let mut links = Vec::new();
    for (k, label) in [
        ("source_url", "源代码"),
        ("issues_url", "问题反馈"),
        ("wiki_url", "Wiki"),
        ("discord_url", "Discord"),
    ] {
        if let Some(url) = so(p, k) {
            links.push(Link {
                label: label.into(),
                url,
            });
        }
    }
    let slug = s(p, "slug");
    let kind = kind_of(&s(p, "project_type"));
    Project {
        source: "modrinth".into(),
        id: s(p, "id"),
        title: s(p, "title"),
        description: s(p, "description"),
        body: s(p, "body"),
        body_format: "markdown".into(),
        author: String::new(),
        icon_url: so(p, "icon_url"),
        downloads: u(p, "downloads"),
        follows: u(p, "followers"),
        categories: arr(p, "categories"),
        loaders: arr(p, "loaders"),
        game_versions: arr(p, "game_versions"),
        client_side: s(p, "client_side"),
        server_side: s(p, "server_side"),
        license: p.get("license").and_then(|l| so(l, "id")),
        updated: s(p, "updated"),
        page_url: format!(
            "https://modrinth.com/{}/{}",
            if kind == "shader" {
                "shader"
            } else {
                kind.as_str()
            },
            slug
        ),
        slug,
        kind,
        links,
        gallery: p
            .get("gallery")
            .and_then(|g| g.as_array())
            .map(|a| a.iter().filter_map(|x| so(x, "url")).take(8).collect())
            .unwrap_or_default(),
    }
}

impl Modrinth {
    pub fn new(client: reqwest::Client) -> Self {
        Self { client }
    }

    async fn get(&self, url: &str) -> AppResult<Value> {
        let r = crate::net::send(&self.client, reqwest::Method::GET, url, &[], None).await?;
        let st = r.status();
        if st.as_u16() == 404 {
            return Err(AppError::not_found("Modrinth 上找不到该项目或版本"));
        }
        if st.as_u16() == 429 {
            return Err(AppError::new(
                "rate_limited",
                "Modrinth 请求过于频繁，请稍后再试",
            ));
        }
        if !st.is_success() {
            return Err(AppError::new(
                "network",
                format!("Modrinth 返回 HTTP {}", st.as_u16()),
            ));
        }
        Ok(r.json().await?)
    }

    /// Identify files by SHA-1 (exact match = reliable identification).
    pub async fn versions_by_hash(
        &self,
        sha1s: &[String],
    ) -> AppResult<std::collections::HashMap<String, ContentVersion>> {
        if sha1s.is_empty() {
            return Ok(Default::default());
        }
        let r = crate::net::send(
            &self.client,
            reqwest::Method::POST,
            &format!("{API}/version_files"),
            &[],
            Some(&serde_json::json!({"hashes": sha1s, "algorithm": "sha1"})),
        )
        .await?
            .error_for_status()
            .map_err(|e| AppError::new("network", "Modrinth 文件识别失败").with_detail(e))?;
        let v: std::collections::HashMap<String, Value> = r.json().await?;
        Ok(v.into_iter()
            .map(|(h, ver)| (h, parse_version(&ver)))
            .collect())
    }

    /// Latest compatible version for each hash.
    pub async fn updates_by_hash(
        &self,
        sha1s: &[String],
        loaders: &[String],
        game_versions: &[String],
    ) -> AppResult<std::collections::HashMap<String, ContentVersion>> {
        if sha1s.is_empty() {
            return Ok(Default::default());
        }
        let mut body = serde_json::json!({"hashes": sha1s, "algorithm": "sha1", "game_versions": game_versions});
        if !loaders.is_empty() {
            body["loaders"] = serde_json::json!(loaders);
        }
        let r = crate::net::send(
            &self.client,
            reqwest::Method::POST,
            &format!("{API}/version_files/update"),
            &[],
            Some(&body),
        )
        .await?
            .error_for_status()
            .map_err(|e| AppError::new("network", "Modrinth 更新检查失败").with_detail(e))?;
        let v: std::collections::HashMap<String, Value> = r.json().await?;
        Ok(v.into_iter()
            .map(|(h, ver)| (h, parse_version(&ver)))
            .collect())
    }

    pub async fn versions_by_ids(&self, ids: &[String]) -> AppResult<Vec<ContentVersion>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let v = self
            .get(&format!(
                "{API}/versions?ids={}",
                enc(&serde_json::to_string(ids)?)
            ))
            .await?;
        Ok(v.as_array()
            .map(|a| a.iter().map(parse_version).collect())
            .unwrap_or_default())
    }

    pub async fn categories(&self) -> AppResult<Vec<(String, String)>> {
        let v = self.get(&format!("{API}/tag/category")).await?;
        Ok(v.as_array()
            .map(|a| {
                a.iter()
                    .map(|c| (s(c, "name"), s(c, "project_type")))
                    .collect()
            })
            .unwrap_or_default())
    }
}

#[async_trait::async_trait]
impl ContentSource for Modrinth {
    fn name(&self) -> &'static str {
        "modrinth"
    }

    async fn search(&self, q: &SearchQuery) -> AppResult<SearchResult> {
        let mut facets: Vec<Vec<String>> = vec![vec![format!(
            "project_type:{}",
            if q.kind.is_empty() { "mod" } else { &q.kind }
        )]];
        if let Some(gv) = q.game_version.as_ref().filter(|s| !s.is_empty()) {
            facets.push(vec![format!("versions:{gv}")]);
        }
        if let Some(l) = q.loader.as_ref().filter(|s| !s.is_empty()) {
            let ls: Vec<String> = l
                .split(',')
                .map(|x| format!("categories:{}", x.trim()))
                .collect();
            facets.push(ls);
        }
        for c in &q.categories {
            facets.push(vec![format!("categories:{c}")]);
        }
        let index = match q.sort.as_str() {
            "downloads" | "updated" | "newest" | "follows" => q.sort.as_str(),
            _ => "relevance",
        };
        let limit = q.limit.clamp(1, 50);
        let url = format!(
            "{API}/search?query={}&facets={}&index={index}&offset={}&limit={limit}",
            enc(&q.query),
            enc(&serde_json::to_string(&facets)?),
            q.offset
        );
        let v = self.get(&url).await?;
        let hits = v
            .get("hits")
            .and_then(|h| h.as_array())
            .map(|a| {
                a.iter()
                    .map(|h| SearchHit {
                        source: "modrinth".into(),
                        id: s(h, "project_id"),
                        slug: s(h, "slug"),
                        title: s(h, "title"),
                        description: s(h, "description"),
                        author: s(h, "author"),
                        icon_url: so(h, "icon_url"),
                        downloads: u(h, "downloads"),
                        follows: u(h, "follows"),
                        categories: arr(h, "display_categories"),
                        game_versions: arr(h, "versions"),
                        date_modified: s(h, "date_modified"),
                        client_side: s(h, "client_side"),
                        server_side: s(h, "server_side"),
                        kind: kind_of(&s(h, "project_type")),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(SearchResult {
            hits,
            total: u(&v, "total_hits"),
            offset: q.offset,
            limit,
        })
    }

    async fn project(&self, id: &str) -> AppResult<Project> {
        let p = self.get(&format!("{API}/project/{}", enc(id))).await?;
        let mut proj = parse_project(&p);
        if let Ok(members) = self
            .get(&format!("{API}/project/{}/members", enc(id)))
            .await
        {
            let owner = members.as_array().and_then(|a| {
                a.iter()
                    .find(|m| s(m, "role") == "Owner")
                    .or_else(|| a.first())
                    .and_then(|m| m.get("user"))
                    .map(|u| s(u, "username"))
            });
            proj.author = owner.unwrap_or_default();
        }
        Ok(proj)
    }

    async fn versions(
        &self,
        project_id: &str,
        f: &VersionFilter,
    ) -> AppResult<Vec<ContentVersion>> {
        let mut url = format!(
            "{API}/project/{}/version?include_changelog=false",
            enc(project_id)
        );
        if !f.loaders.is_empty() {
            url.push_str(&format!(
                "&loaders={}",
                enc(&serde_json::to_string(&f.loaders)?)
            ));
        }
        if let Some(gv) = &f.game_version {
            url.push_str(&format!(
                "&game_versions={}",
                enc(&serde_json::to_string(&[gv])?)
            ));
        }
        let v = self.get(&url).await?;
        Ok(v.as_array()
            .map(|a| a.iter().map(parse_version).collect())
            .unwrap_or_default())
    }

    async fn version(&self, version_id: &str) -> AppResult<ContentVersion> {
        Ok(parse_version(
            &self
                .get(&format!("{API}/version/{}", enc(version_id)))
                .await?,
        ))
    }

    async fn projects(&self, ids: &[String]) -> AppResult<Vec<Project>> {
        if ids.is_empty() {
            return Ok(vec![]);
        }
        let v = self
            .get(&format!(
                "{API}/projects?ids={}",
                enc(&serde_json::to_string(ids)?)
            ))
            .await?;
        Ok(v.as_array()
            .map(|a| a.iter().map(parse_project).collect())
            .unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_version_json() {
        let v: Value = serde_json::from_str(
            r#"{"id":"bAo1Qhte","project_id":"YL57xq9U","name":"Iris","version_number":"1.8.14","version_type":"beta","loaders":["fabric"],"game_versions":["1.21.1"],
            "date_published":"2026-01-01","downloads":5,"dependencies":[{"version_id":"s7adptIg","project_id":"AANobbMI","file_name":null,"dependency_type":"required"}],
            "files":[{"hashes":{"sha1":"aa","sha512":"bb"},"url":"https://cdn.modrinth.com/x.jar","filename":"iris.jar","primary":true,"size":10}]}"#,
        )
        .unwrap();
        let p = parse_version(&v);
        assert_eq!(p.dependencies[0].version_id.as_deref(), Some("s7adptIg"));
        assert_eq!(p.dependencies[0].kind, "required");
        assert_eq!(p.primary_file().unwrap().sha1.as_deref(), Some("aa"));
    }

    /// Live API check; run with `cargo test -- --ignored modrinth_live`.
    #[tokio::test]
    #[ignore]
    async fn modrinth_live() {
        let m = Modrinth::new(crate::net::build_client(&Default::default()).unwrap());
        let r = m
            .search(&SearchQuery {
                query: "sodium".into(),
                kind: "mod".into(),
                game_version: Some("1.21.1".into()),
                loader: Some("fabric".into()),
                limit: 5,
                ..Default::default()
            })
            .await
            .unwrap();
        assert!(r.hits.iter().any(|h| h.slug == "sodium"));
        let vs = m
            .versions(
                "iris",
                &VersionFilter {
                    game_version: Some("1.21.1".into()),
                    loaders: vec!["fabric".into()],
                },
            )
            .await
            .unwrap();
        assert!(!vs.is_empty());
        assert!(
            vs.iter()
                .all(|v| v.game_versions.contains(&"1.21.1".to_string()))
        );
    }
}
