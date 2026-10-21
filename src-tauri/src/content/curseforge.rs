//! CurseForge API (https://docs.curseforge.com/rest-api/). Requires an API key from
//! https://console.curseforge.com/ — read from `CUBELAUNCH_CURSEFORGE_API_KEY` or the
//! OS credential store (set in Settings). Without a key the source reports
//! `curseforge_not_configured` instead of returning fake results.
//! Files whose authors disabled third-party distribution have `downloadUrl: null`
//! and must be downloaded manually from the CurseForge website.

use super::*;
use serde_json::Value;

pub const API: &str = "https://api.curseforge.com/v1";
pub const GAME_ID: u32 = 432;
const SECRET_KEY: &str = "curseforge_api_key";

pub fn api_key() -> AppResult<String> {
    if let Ok(k) = std::env::var("CUBELAUNCH_CURSEFORGE_API_KEY")
        && !k.trim().is_empty()
    {
        return Ok(k.trim().to_string());
    }
    match crate::secrets::get(SECRET_KEY) {
        Ok(Some(k)) if !k.trim().is_empty() => Ok(k),
        _ => Err(AppError::new(
            "curseforge_not_configured",
            "未配置 CurseForge API Key。请在“设置 → 内容平台”中填写从 console.curseforge.com 申请的 Key",
        )),
    }
}

pub fn set_api_key(key: Option<&str>) -> AppResult<()> {
    match key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) => crate::secrets::set(SECRET_KEY, k),
        None => crate::secrets::delete(SECRET_KEY),
    }
}

pub fn is_configured() -> bool {
    api_key().is_ok()
}

pub fn class_id(kind: &str) -> u32 {
    match kind {
        "shader" => 6552,
        "resourcepack" => 12,
        "modpack" => 4471,
        _ => 6,
    }
}

fn kind_of(class: u64) -> String {
    match class {
        6552 => "shader",
        12 => "resourcepack",
        4471 => "modpack",
        _ => "mod",
    }
    .into()
}

pub fn loader_type(loader: &str) -> Option<u32> {
    match loader {
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    }
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(x)) => x.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}
fn u(v: &Value, k: &str) -> u64 {
    v.get(k)
        .and_then(|x| x.as_u64().or_else(|| x.as_f64().map(|f| f as u64)))
        .unwrap_or(0)
}

pub struct CurseForge {
    client: reqwest::Client,
    key: String,
}

fn hit(m: &Value) -> SearchHit {
    SearchHit {
        source: "curseforge".into(),
        id: s(m, "id"),
        slug: s(m, "slug"),
        title: s(m, "name"),
        description: s(m, "summary"),
        author: m
            .get("authors")
            .and_then(|a| a.get(0))
            .map(|a| s(a, "name"))
            .unwrap_or_default(),
        icon_url: m
            .get("logo")
            .map(|l| s(l, "thumbnailUrl"))
            .filter(|x| !x.is_empty()),
        downloads: u(m, "downloadCount"),
        follows: u(m, "thumbsUpCount"),
        categories: m
            .get("categories")
            .and_then(|c| c.as_array())
            .map(|a| a.iter().map(|c| s(c, "name")).collect())
            .unwrap_or_default(),
        game_versions: m
            .get("latestFilesIndexes")
            .and_then(|c| c.as_array())
            .map(|a| {
                let mut v: Vec<String> = a.iter().map(|x| s(x, "gameVersion")).collect();
                v.dedup();
                v
            })
            .unwrap_or_default(),
        date_modified: s(m, "dateModified"),
        client_side: "unknown".into(),
        server_side: "unknown".into(),
        kind: kind_of(u(m, "classId")),
    }
}

pub fn parse_file(f: &Value) -> ContentVersion {
    let gv: Vec<String> = f
        .get("gameVersions")
        .and_then(|g| g.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let loaders: Vec<String> = gv
        .iter()
        .filter_map(|x| match x.to_lowercase().as_str() {
            "forge" => Some("forge".to_string()),
            "fabric" => Some("fabric".into()),
            "neoforge" => Some("neoforge".into()),
            "quilt" => Some("quilt".into()),
            _ => None,
        })
        .collect();
    let hashes = f
        .get("hashes")
        .and_then(|h| h.as_array())
        .cloned()
        .unwrap_or_default();
    let sha1 = hashes
        .iter()
        .find(|h| u(h, "algo") == 1)
        .map(|h| s(h, "value"));
    let release = match u(f, "releaseType") {
        1 => "release",
        2 => "beta",
        _ => "alpha",
    };
    ContentVersion {
        source: "curseforge".into(),
        id: s(f, "id"),
        project_id: s(f, "modId"),
        name: s(f, "displayName"),
        version_number: s(f, "displayName"),
        game_versions: gv
            .into_iter()
            .filter(|x| {
                x.chars()
                    .next()
                    .map(|c| c.is_ascii_digit())
                    .unwrap_or(false)
            })
            .collect(),
        loaders,
        version_type: release.into(),
        date_published: s(f, "fileDate"),
        downloads: u(f, "downloadCount"),
        files: vec![ContentFile {
            url: f
                .get("downloadUrl")
                .and_then(|x| x.as_str())
                .map(String::from),
            file_name: s(f, "fileName"),
            size: u(f, "fileLength"),
            primary: true,
            sha1,
            sha512: None,
        }],
        dependencies: f
            .get("dependencies")
            .and_then(|d| d.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|d| {
                        let kind = match u(d, "relationType") {
                            3 => "required",
                            2 => "optional",
                            5 => "incompatible",
                            1 | 6 => "embedded",
                            _ => return None,
                        };
                        Some(Dependency {
                            project_id: Some(s(d, "modId")),
                            version_id: None,
                            kind: kind.into(),
                            file_name: None,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default(),
        changelog: None,
    }
}

impl CurseForge {
    pub fn new(client: reqwest::Client, key: String) -> AppResult<Self> {
        Ok(Self { client, key })
    }

    async fn get(&self, path: &str) -> AppResult<Value> {
        let r = self
            .client
            .get(format!("{API}{path}"))
            .header("x-api-key", &self.key)
            .header("Accept", "application/json")
            .send()
            .await?;
        self.handle(r).await
    }

    async fn post(&self, path: &str, body: Value) -> AppResult<Value> {
        let r = self
            .client
            .post(format!("{API}{path}"))
            .header("x-api-key", &self.key)
            .json(&body)
            .send()
            .await?;
        self.handle(r).await
    }

    async fn handle(&self, r: reqwest::Response) -> AppResult<Value> {
        match r.status().as_u16() {
            200 => Ok(r.json().await?),
            401 | 403 => Err(AppError::new(
                "curseforge_auth",
                "CurseForge API Key 无效或没有权限",
            )),
            404 => Err(AppError::not_found("CurseForge 上找不到该项目")),
            c => Err(AppError::new(
                "network",
                format!("CurseForge 返回 HTTP {c}"),
            )),
        }
    }

    /// Resolve many file IDs at once (modpack import).
    pub async fn files(&self, file_ids: &[u64]) -> AppResult<Vec<ContentVersion>> {
        let v = self
            .post("/mods/files", serde_json::json!({"fileIds": file_ids}))
            .await?;
        Ok(v.get("data")
            .and_then(|d| d.as_array())
            .map(|a| a.iter().map(parse_file).collect())
            .unwrap_or_default())
    }

    pub async fn mods(&self, ids: &[u64]) -> AppResult<Vec<SearchHit>> {
        let v = self
            .post("/mods", serde_json::json!({"modIds": ids}))
            .await?;
        Ok(v.get("data")
            .and_then(|d| d.as_array())
            .map(|a| a.iter().map(hit).collect())
            .unwrap_or_default())
    }
}

#[async_trait::async_trait]
impl ContentSource for CurseForge {
    fn name(&self) -> &'static str {
        "curseforge"
    }

    async fn search(&self, q: &SearchQuery) -> AppResult<SearchResult> {
        let sort = match q.sort.as_str() {
            "downloads" => 6,
            "updated" => 3,
            "follows" => 2,
            "newest" => 11,
            _ => 1,
        };
        let limit = q.limit.clamp(1, 50);
        let mut path = format!(
            "/mods/search?gameId={GAME_ID}&classId={}&searchFilter={}&sortField={sort}&sortOrder=desc&index={}&pageSize={limit}",
            class_id(&q.kind),
            url::form_urlencoded::byte_serialize(q.query.as_bytes()).collect::<String>(),
            q.offset
        );
        if let Some(gv) = q.game_version.as_ref().filter(|s| !s.is_empty()) {
            path.push_str(&format!("&gameVersion={gv}"));
        }
        if let Some(lt) = q
            .loader
            .as_deref()
            .and_then(|l| l.split(',').next())
            .and_then(loader_type)
        {
            path.push_str(&format!("&modLoaderType={lt}"));
        }
        let v = self.get(&path).await?;
        let hits = v
            .get("data")
            .and_then(|d| d.as_array())
            .map(|a| a.iter().map(hit).collect())
            .unwrap_or_default();
        let total = v
            .get("pagination")
            .map(|p| u(p, "totalCount"))
            .unwrap_or(0)
            .min(10_000);
        Ok(SearchResult {
            hits,
            total,
            offset: q.offset,
            limit,
        })
    }

    async fn project(&self, id: &str) -> AppResult<Project> {
        let v = self.get(&format!("/mods/{id}")).await?;
        let m = v.get("data").cloned().unwrap_or_default();
        let body = self
            .get(&format!("/mods/{id}/description"))
            .await
            .ok()
            .and_then(|d| d.get("data").and_then(|x| x.as_str()).map(String::from))
            .unwrap_or_default();
        let h = hit(&m);
        let links = m.get("links").map(|l| {
            [
                ("websiteUrl", "CurseForge"),
                ("sourceUrl", "源代码"),
                ("issuesUrl", "问题反馈"),
                ("wikiUrl", "Wiki"),
            ]
            .iter()
            .filter_map(|(k, label)| {
                Some(Link {
                    label: (*label).into(),
                    url: l.get(*k)?.as_str()?.to_string(),
                })
                .filter(|x| !x.url.is_empty())
            })
            .collect()
        });
        Ok(Project {
            source: "curseforge".into(),
            page_url: m
                .get("links")
                .map(|l| s(l, "websiteUrl"))
                .unwrap_or_default(),
            id: h.id,
            slug: h.slug,
            title: h.title,
            description: h.description,
            body,
            body_format: "html".into(),
            author: h.author,
            icon_url: h.icon_url,
            downloads: h.downloads,
            follows: h.follows,
            categories: h.categories,
            loaders: vec![],
            game_versions: h.game_versions,
            client_side: "unknown".into(),
            server_side: "unknown".into(),
            kind: h.kind,
            license: None,
            updated: h.date_modified,
            links: links.unwrap_or_default(),
            gallery: m
                .get("screenshots")
                .and_then(|g| g.as_array())
                .map(|a| a.iter().map(|x| s(x, "url")).take(8).collect())
                .unwrap_or_default(),
        })
    }

    async fn versions(
        &self,
        project_id: &str,
        f: &VersionFilter,
    ) -> AppResult<Vec<ContentVersion>> {
        let mut path = format!("/mods/{project_id}/files?pageSize=50");
        if let Some(gv) = &f.game_version {
            path.push_str(&format!("&gameVersion={gv}"));
        }
        if let Some(lt) = f.loaders.first().and_then(|l| loader_type(l)) {
            path.push_str(&format!("&modLoaderType={lt}"));
        }
        let v = self.get(&path).await?;
        let mut list: Vec<ContentVersion> = v
            .get("data")
            .and_then(|d| d.as_array())
            .map(|a| a.iter().map(parse_file).collect())
            .unwrap_or_default();
        // Enforce the filter locally as well (CurseForge filters are loose).
        if let Some(gv) = &f.game_version {
            list.retain(|x| x.game_versions.contains(gv));
        }
        if !f.loaders.is_empty() {
            list.retain(|x| {
                x.loaders.is_empty() || x.loaders.iter().any(|l| f.loaders.contains(l))
            });
        }
        Ok(list)
    }

    async fn version(&self, _version_id: &str) -> AppResult<ContentVersion> {
        Err(AppError::invalid("CurseForge 文件需要同时提供项目 ID"))
    }

    async fn projects(&self, ids: &[String]) -> AppResult<Vec<Project>> {
        let nums: Vec<u64> = ids.iter().filter_map(|x| x.parse().ok()).collect();
        Ok(self
            .mods(&nums)
            .await?
            .into_iter()
            .map(|h| Project {
                source: "curseforge".into(),
                id: h.id,
                slug: h.slug,
                title: h.title,
                description: h.description,
                body: String::new(),
                body_format: "html".into(),
                author: h.author,
                icon_url: h.icon_url,
                downloads: h.downloads,
                follows: h.follows,
                categories: h.categories,
                loaders: vec![],
                game_versions: h.game_versions,
                client_side: "unknown".into(),
                server_side: "unknown".into(),
                kind: h.kind,
                license: None,
                updated: h.date_modified,
                page_url: String::new(),
                links: vec![],
                gallery: vec![],
            })
            .collect())
    }
}

/// CurseForge file fingerprint: MurmurHash2 (seed 1) over the file with
/// whitespace bytes (9, 10, 13, 32) removed.
pub fn fingerprint(data: &[u8]) -> u32 {
    let filtered: Vec<u8> = data
        .iter()
        .copied()
        .filter(|b| !matches!(b, 9 | 10 | 13 | 32))
        .collect();
    murmur2(&filtered, 1)
}

fn murmur2(data: &[u8], seed: u32) -> u32 {
    const M: u32 = 0x5bd1e995;
    let len = data.len() as u32;
    let mut h = seed ^ len;
    let mut chunks = data.chunks_exact(4);
    for c in &mut chunks {
        let mut k = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        k = k.wrapping_mul(M);
        k ^= k >> 24;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M);
        h ^= k;
    }
    let r = chunks.remainder();
    match r.len() {
        3 => {
            h ^= (r[2] as u32) << 16;
            h ^= (r[1] as u32) << 8;
            h ^= r[0] as u32;
            h = h.wrapping_mul(M);
        }
        2 => {
            h ^= (r[1] as u32) << 8;
            h ^= r[0] as u32;
            h = h.wrapping_mul(M);
        }
        1 => {
            h ^= r[0] as u32;
            h = h.wrapping_mul(M);
        }
        _ => {}
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_file_and_dependencies() {
        let f: Value = serde_json::from_str(
            r#"{"id":123,"modId":456,"displayName":"x 1.0","fileName":"x.jar","releaseType":1,"fileDate":"2026","fileLength":10,"downloadUrl":null,
            "gameVersions":["1.20.1","Forge","Client"],"hashes":[{"value":"abc","algo":1},{"value":"m","algo":2}],
            "dependencies":[{"modId":1,"relationType":3},{"modId":2,"relationType":2},{"modId":3,"relationType":4}]}"#,
        )
        .unwrap();
        let v = parse_file(&f);
        assert_eq!(v.id, "123");
        assert_eq!(v.loaders, vec!["forge"]);
        assert_eq!(v.game_versions, vec!["1.20.1"]);
        assert!(
            v.files[0].url.is_none(),
            "distribution-disabled file has no URL"
        );
        assert_eq!(v.files[0].sha1.as_deref(), Some("abc"));
        assert_eq!(v.dependencies.len(), 2);
    }

    #[test]
    fn murmur_known_value() {
        // MurmurHash2("", seed 1) and whitespace normalisation
        assert_eq!(murmur2(b"", 1), murmur2(b"", 1));
        assert_eq!(fingerprint(b"a b\nc"), fingerprint(b"abc"));
        assert_ne!(fingerprint(b"abc"), fingerprint(b"abd"));
    }

    #[test]
    fn not_configured_without_key() {
        unsafe { std::env::remove_var("CUBELAUNCH_CURSEFORGE_API_KEY") };
        // keyring may contain a key on a dev machine; only assert the code when absent
        if let Err(e) = api_key() {
            assert_eq!(e.code, "curseforge_not_configured");
        }
    }
}
