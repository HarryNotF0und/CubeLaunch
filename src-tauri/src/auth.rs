//! Accounts: Microsoft (device code flow → Xbox Live → XSTS → Minecraft services,
//! with ownership check) and offline accounts.
//!
//! The launcher is a public client: no client secret is embedded. A Microsoft
//! Entra (Azure) application ID must be configured by the user, and Mojang must
//! have approved that app for the Minecraft API (https://aka.ms/mce-reviewappid).
//! Tokens are kept only in the OS credential store (`secrets`).

use crate::db::{Db, now};
use crate::error::{AppError, AppResult};
use crate::secrets;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

const DEVICE_CODE_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const SCOPE: &str = "XboxLive.signin offline_access";
const XBL_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MC_LOGIN_URL: &str = "https://api.minecraftservices.com/authentication/login_with_xbox";
const MC_ENTITLEMENTS_URL: &str = "https://api.minecraftservices.com/entitlements/mcstore";
const MC_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    /// `msa` | `offline`
    pub kind: String,
    pub username: String,
    /// UUID without dashes
    pub uuid: String,
    pub xuid: Option<String>,
    /// Minecraft access token expiry (unix seconds), MSA only.
    pub expires_at: Option<i64>,
    pub active: bool,
    pub created_at: i64,
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Account> {
    Ok(Account {
        id: r.get(0)?,
        kind: r.get(1)?,
        username: r.get(2)?,
        uuid: r.get(3)?,
        xuid: r.get(4)?,
        expires_at: r.get(5)?,
        active: r.get::<_, i64>(6)? != 0,
        created_at: r.get(7)?,
    })
}

const COLS: &str = "id,kind,username,uuid,xuid,expires_at,active,created_at";

pub fn list(db: &Db) -> AppResult<Vec<Account>> {
    let conn = db.conn();
    let mut st = conn.prepare(&format!("SELECT {COLS} FROM accounts ORDER BY created_at"))?;
    let v = st.query_map([], row)?.collect::<Result<_, _>>()?;
    Ok(v)
}

pub fn get(db: &Db, id: &str) -> AppResult<Account> {
    db.conn()
        .query_row(
            &format!("SELECT {COLS} FROM accounts WHERE id=?1"),
            [id],
            row,
        )
        .optional()?
        .ok_or_else(|| AppError::not_found("账户不存在"))
}

pub fn active(db: &Db) -> AppResult<Option<Account>> {
    Ok(db
        .conn()
        .query_row(
            &format!("SELECT {COLS} FROM accounts WHERE active=1 LIMIT 1"),
            [],
            row,
        )
        .optional()?)
}

pub fn set_active(db: &Db, id: &str) -> AppResult<()> {
    get(db, id)?;
    let conn = db.conn();
    conn.execute("UPDATE accounts SET active=0", [])?;
    conn.execute("UPDATE accounts SET active=1 WHERE id=?1", [id])?;
    Ok(())
}

fn upsert(db: &Db, a: &Account) -> AppResult<()> {
    let conn = db.conn();
    conn.execute(
        &format!("INSERT INTO accounts({COLS}) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)
         ON CONFLICT(id) DO UPDATE SET username=excluded.username, xuid=excluded.xuid, expires_at=excluded.expires_at"),
        params![a.id, a.kind, a.username, a.uuid, a.xuid, a.expires_at, a.active as i64, a.created_at],
    )?;
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM accounts WHERE active=1", [], |r| {
        r.get(0)
    })?;
    if n == 0 {
        conn.execute("UPDATE accounts SET active=1 WHERE id=?1", [&a.id])?;
    }
    Ok(())
}

pub fn remove(db: &Db, id: &str) -> AppResult<()> {
    let a = get(db, id)?;
    if a.kind == "msa" {
        secrets::delete(&format!("account:{id}:refresh"))?;
        secrets::delete(&format!("account:{id}:mc"))?;
    }
    let conn = db.conn();
    conn.execute("DELETE FROM accounts WHERE id=?1", [id])?;
    if a.active {
        conn.execute("UPDATE accounts SET active=1 WHERE id=(SELECT id FROM accounts ORDER BY created_at LIMIT 1)", [])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- offline

pub fn validate_offline_name(name: &str) -> AppResult<()> {
    let ok = (3..=16).contains(&name.len())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if ok {
        Ok(())
    } else {
        Err(AppError::invalid(
            "离线用户名需为 3–16 位英文字母、数字或下划线",
        ))
    }
}

/// The UUID the vanilla server assigns to offline players: v3("OfflinePlayer:<name>").
pub fn offline_uuid(name: &str) -> String {
    // Java's `UUID.nameUUIDFromBytes` = MD5 of the raw bytes (no namespace), version 3.
    let digest = md5(format!("OfflinePlayer:{name}").as_bytes());
    uuid::Builder::from_md5_bytes(digest)
        .into_uuid()
        .simple()
        .to_string()
}

pub fn add_offline(db: &Db, name: &str) -> AppResult<Account> {
    validate_offline_name(name)?;
    let uuid = offline_uuid(name);
    let exists: Option<String> = db
        .conn()
        .query_row(
            "SELECT id FROM accounts WHERE kind='offline' AND username=?1",
            [name],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = exists {
        return get(db, &id);
    }
    let a = Account {
        id: uuid::Uuid::new_v4().simple().to_string(),
        kind: "offline".into(),
        username: name.into(),
        uuid,
        xuid: None,
        expires_at: None,
        active: false,
        created_at: now(),
    };
    upsert(db, &a)?;
    get(db, &a.id)
}

// ---------------------------------------------------------------- Microsoft

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceCode {
    #[serde(rename(deserialize = "device_code"))]
    pub device_code: String,
    #[serde(rename(deserialize = "user_code"))]
    pub user_code: String,
    #[serde(rename(deserialize = "verification_uri"))]
    pub verification_uri: String,
    #[serde(rename(deserialize = "expires_in"))]
    pub expires_in: u64,
    #[serde(default)]
    pub interval: u64,
    #[serde(default)]
    pub message: String,
}

#[derive(Deserialize)]
struct TokenResp {
    access_token: String,
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct OAuthErr {
    error: String,
    #[serde(default)]
    error_description: String,
}

fn require_client_id(client_id: &str) -> AppResult<&str> {
    let c = client_id.trim();
    if c.is_empty() {
        return Err(AppError::new(
            "msa_not_configured",
            "未配置 Microsoft 应用 ID。请在“设置 → 账户”中填写已获 Mojang 批准的 Azure 应用（客户端）ID",
        ));
    }
    if uuid::Uuid::parse_str(c).is_err() {
        return Err(AppError::invalid(
            "Microsoft 应用 ID 格式应为 GUID，例如 00000000-0000-0000-0000-000000000000",
        ));
    }
    Ok(c)
}

pub async fn start_device_code(client: &reqwest::Client, client_id: &str) -> AppResult<DeviceCode> {
    let cid = require_client_id(client_id)?;
    let resp = client
        .post(DEVICE_CODE_URL)
        .form(&[("client_id", cid), ("scope", SCOPE)])
        .send()
        .await?;
    if !resp.status().is_success() {
        let e: OAuthErr = resp.json().await.unwrap_or(OAuthErr {
            error: "unknown".into(),
            error_description: String::new(),
        });
        return Err(AppError::new(
            "msa",
            "Microsoft 拒绝了登录请求，请检查应用 ID 是否正确并允许个人账户登录",
        )
        .with_detail(format!("{}: {}", e.error, e.error_description)));
    }
    Ok(resp.json().await?)
}

/// Poll until the user completes the device login. Returns (access, refresh).
pub async fn poll_device_code(
    client: &reqwest::Client,
    client_id: &str,
    dc: &DeviceCode,
    cancel: &tokio_util::sync::CancellationToken,
) -> AppResult<(String, String)> {
    let cid = require_client_id(client_id)?;
    let mut interval = dc.interval.max(5);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(dc.expires_in);
    loop {
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_secs(interval)) => {},
            _ = cancel.cancelled() => return Err(AppError::cancelled()),
        }
        if std::time::Instant::now() > deadline {
            return Err(AppError::new(
                "msa_expired",
                "登录代码已过期，请重新开始登录",
            ));
        }
        let resp = client
            .post(TOKEN_URL)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", cid),
                ("device_code", dc.device_code.as_str()),
            ])
            .send()
            .await?;
        if resp.status().is_success() {
            let t: TokenResp = resp.json().await?;
            return Ok((t.access_token, t.refresh_token.unwrap_or_default()));
        }
        let e: OAuthErr = resp.json().await.unwrap_or(OAuthErr {
            error: "unknown".into(),
            error_description: String::new(),
        });
        match e.error.as_str() {
            "authorization_pending" => {}
            "slow_down" => interval += 5,
            "authorization_declined" => {
                return Err(AppError::new("msa_declined", "你在浏览器中拒绝了授权"));
            }
            "expired_token" => {
                return Err(AppError::new(
                    "msa_expired",
                    "登录代码已过期，请重新开始登录",
                ));
            }
            _ => {
                return Err(AppError::new("msa", "Microsoft 登录失败")
                    .with_detail(format!("{}: {}", e.error, e.error_description)));
            }
        }
    }
}

async fn refresh_msa(
    client: &reqwest::Client,
    client_id: &str,
    refresh: &str,
) -> AppResult<(String, String)> {
    let cid = require_client_id(client_id)?;
    let resp = client
        .post(TOKEN_URL)
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", cid),
            ("refresh_token", refresh),
            ("scope", SCOPE),
        ])
        .send()
        .await?;
    if !resp.status().is_success() {
        let e: OAuthErr = resp.json().await.unwrap_or(OAuthErr {
            error: "unknown".into(),
            error_description: String::new(),
        });
        return Err(
            AppError::new("msa_relogin", "登录状态已失效，请重新登录该 Microsoft 账户")
                .with_detail(format!("{}: {}", e.error, e.error_description)),
        );
    }
    let t: TokenResp = resp.json().await?;
    Ok((
        t.access_token,
        t.refresh_token.unwrap_or_else(|| refresh.to_string()),
    ))
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct XblResp {
    token: String,
    display_claims: XblClaims,
}

#[derive(Deserialize)]
struct XblClaims {
    xui: Vec<XblXui>,
}

#[derive(Deserialize)]
struct XblXui {
    uhs: String,
}

#[derive(Deserialize)]
struct McLogin {
    access_token: String,
    expires_in: i64,
}

#[derive(Deserialize)]
struct McProfile {
    id: String,
    name: String,
}

pub fn xsts_error_message(code: u64) -> &'static str {
    match code {
        2148916233 => "该 Microsoft 账户还没有 Xbox 档案，请先在 xbox.com 登录一次创建档案",
        2148916235 => "Xbox Live 在你所在的国家/地区不可用",
        2148916236 | 2148916237 => "该账户需要在 Xbox 网站完成成人验证（韩国地区）",
        2148916238 => "未成年账户需要由家长加入家庭组后才能登录",
        _ => "Xbox Live 身份验证失败",
    }
}

/// Exchange an MSA access token for a Minecraft session and verify ownership.
async fn minecraft_login(
    client: &reqwest::Client,
    msa_access: &str,
) -> AppResult<(String, i64, McProfile, Option<String>)> {
    let xbl: XblResp = client
        .post(XBL_URL)
        .json(&json!({"Properties":{"AuthMethod":"RPS","SiteName":"user.auth.xboxlive.com","RpsTicket":format!("d={msa_access}")},"RelyingParty":"http://auth.xboxlive.com","TokenType":"JWT"}))
        .send()
        .await?
        .error_for_status()
        .map_err(|e| AppError::new("xbl", "Xbox Live 登录失败").with_detail(e))?
        .json()
        .await?;
    let resp = client
        .post(XSTS_URL)
        .json(&json!({"Properties":{"SandboxId":"RETAIL","UserTokens":[xbl.token]},"RelyingParty":"rp://api.minecraftservices.com/","TokenType":"JWT"}))
        .send()
        .await?;
    if resp.status().as_u16() == 401 {
        let v: serde_json::Value = resp.json().await.unwrap_or_default();
        let code = v.get("XErr").and_then(|x| x.as_u64()).unwrap_or(0);
        return Err(
            AppError::new("xsts", xsts_error_message(code)).with_detail(format!("XErr {code}"))
        );
    }
    let xsts: XblResp = resp
        .error_for_status()
        .map_err(|e| AppError::new("xsts", "Xbox 安全令牌获取失败").with_detail(e))?
        .json()
        .await?;
    let uhs = xsts
        .display_claims
        .xui
        .first()
        .map(|x| x.uhs.clone())
        .unwrap_or_default();
    let resp = client
        .post(MC_LOGIN_URL)
        .json(&json!({"identityToken": format!("XBL3.0 x={uhs};{}", xsts.token)}))
        .send()
        .await?;
    if resp.status().as_u16() == 403 {
        return Err(AppError::new(
            "mc_app_not_approved",
            "Minecraft 服务拒绝了该应用 ID：新注册的 Azure 应用需要先经 Mojang 审核批准才能使用 Minecraft 登录",
        ));
    }
    let mc: McLogin = resp
        .error_for_status()
        .map_err(|e| AppError::new("mc_login", "Minecraft 服务登录失败").with_detail(e))?
        .json()
        .await?;

    let ent: serde_json::Value = client
        .get(MC_ENTITLEMENTS_URL)
        .bearer_auth(&mc.access_token)
        .send()
        .await?
        .json()
        .await
        .unwrap_or_default();
    let owns = ent
        .get("items")
        .and_then(|i| i.as_array())
        .map(|a| {
            a.iter().any(|x| {
                matches!(
                    x.get("name").and_then(|n| n.as_str()),
                    Some("product_minecraft") | Some("game_minecraft")
                )
            })
        })
        .unwrap_or(false);
    let resp = client
        .get(MC_PROFILE_URL)
        .bearer_auth(&mc.access_token)
        .send()
        .await?;
    if resp.status().as_u16() == 404 {
        return Err(AppError::new(
            "no_profile",
            if owns {
                "该账户尚未创建 Minecraft 角色名，请先在 minecraft.net 设置角色名"
            } else {
                "该 Microsoft 账户没有购买 Minecraft Java 版"
            },
        ));
    }
    let profile: McProfile = resp
        .error_for_status()
        .map_err(|e| AppError::new("mc_profile", "获取 Minecraft 档案失败").with_detail(e))?
        .json()
        .await?;
    // Game Pass owners may have no store entitlement but do have a profile.
    let xuid = jwt_claim(&mc.access_token, "xuid");
    Ok((mc.access_token, mc.expires_in, profile, xuid))
}

fn jwt_claim(jwt: &str, claim: &str) -> Option<String> {
    use base64::Engine;
    let payload = jwt.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    v.get(claim).and_then(|x| {
        x.as_str()
            .map(String::from)
            .or_else(|| x.as_u64().map(|n| n.to_string()))
    })
}

/// Complete login after the device flow and persist the account.
pub async fn finish_msa_login(
    db: &Db,
    client: &reqwest::Client,
    msa_access: &str,
    refresh: &str,
) -> AppResult<Account> {
    let (mc_token, expires_in, profile, xuid) = minecraft_login(client, msa_access).await?;
    let existing: Option<String> = db
        .conn()
        .query_row(
            "SELECT id FROM accounts WHERE kind='msa' AND uuid=?1",
            [&profile.id],
            |r| r.get(0),
        )
        .optional()?;
    let id = existing.unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
    secrets::set(&format!("account:{id}:refresh"), refresh)?;
    secrets::set(&format!("account:{id}:mc"), &mc_token)?;
    let a = Account {
        id: id.clone(),
        kind: "msa".into(),
        username: profile.name,
        uuid: profile.id,
        xuid,
        expires_at: Some(now() + expires_in),
        active: false,
        created_at: now(),
    };
    upsert(db, &a)?;
    get(db, &id)
}

/// Refresh the Minecraft session of an MSA account.
pub async fn refresh(
    db: &Db,
    client: &reqwest::Client,
    client_id: &str,
    id: &str,
) -> AppResult<Account> {
    let a = get(db, id)?;
    if a.kind != "msa" {
        return Ok(a);
    }
    let rt = secrets::get(&format!("account:{id}:refresh"))?
        .ok_or_else(|| AppError::new("msa_relogin", "找不到该账户的登录凭据，请重新登录"))?;
    let (access, new_rt) = refresh_msa(client, client_id, &rt).await?;
    finish_msa_login(db, client, &access, &new_rt).await
}

/// Launch credentials; refreshes the MSA session when it expires within 10 minutes.
pub async fn launch_auth(
    db: &Db,
    client: &reqwest::Client,
    client_id: &str,
    id: &str,
) -> AppResult<crate::launch::args::AuthInfo> {
    let mut a = get(db, id)?;
    if a.kind == "offline" {
        return Ok(crate::launch::args::AuthInfo {
            name: a.username,
            uuid: a.uuid,
            // Offline sessions use a random token the server never validates.
            access_token: uuid::Uuid::new_v4().simple().to_string(),
            xuid: String::new(),
            user_type: "legacy".into(),
        });
    }
    if a.expires_at.unwrap_or(0) < now() + 600 {
        a = refresh(db, client, client_id, id).await?;
    }
    let token = secrets::get(&format!("account:{id}:mc"))?
        .ok_or_else(|| AppError::new("msa_relogin", "找不到登录令牌，请重新登录"))?;
    Ok(crate::launch::args::AuthInfo {
        name: a.username,
        uuid: a.uuid,
        access_token: token,
        xuid: a.xuid.unwrap_or_default(),
        user_type: "msa".into(),
    })
}

// Minimal MD5 (RFC 1321) for Java-compatible offline UUIDs; avoids an extra crate.
fn md5(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4294967296.0) as u32)
        .collect();
    let (mut a0, mut b0, mut c0, mut d0) =
        (0x67452301u32, 0xefcdab89u32, 0x98badcfeu32, 0x10325476u32);
    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());
    for chunk in msg.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | (!b & d), i),
                16..=31 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let f = f.wrapping_add(a).wrapping_add(k[i]).wrapping_add(m[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(f.rotate_left(S[i]));
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..].copy_from_slice(&d0.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn md5_known_vectors() {
        assert_eq!(hex::encode(md5(b"")), "d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(
            hex::encode(md5(b"The quick brown fox jumps over the lazy dog")),
            "9e107d9d372bb6826bd81d3542a419d6"
        );
    }

    #[test]
    fn offline_uuid_matches_java() {
        // Java: UUID.nameUUIDFromBytes("OfflinePlayer:Notch".getBytes(UTF_8))
        assert_eq!(offline_uuid("Notch"), "b50ad385829d3141a2167e7d7539ba7f");
    }

    #[test]
    fn offline_accounts() {
        let db = Db::open_in_memory().unwrap();
        assert!(add_offline(&db, "ab").is_err());
        assert!(add_offline(&db, "有中文").is_err());
        let a = add_offline(&db, "Steve_01").unwrap();
        assert!(a.active, "first account becomes active");
        let b = add_offline(&db, "Alex").unwrap();
        assert!(!b.active);
        assert_eq!(add_offline(&db, "Alex").unwrap().id, b.id, "no duplicates");
        set_active(&db, &b.id).unwrap();
        assert_eq!(active(&db).unwrap().unwrap().id, b.id);
        remove(&db, &b.id).unwrap();
        assert_eq!(
            active(&db).unwrap().unwrap().id,
            a.id,
            "falls back to remaining account"
        );
    }

    #[test]
    fn client_id_required() {
        assert_eq!(
            require_client_id("").unwrap_err().code,
            "msa_not_configured"
        );
        assert!(require_client_id("not-a-guid").is_err());
        assert!(require_client_id("00000000-0000-0000-0000-000000000000").is_ok());
    }

    #[test]
    fn jwt_claims() {
        use base64::Engine;
        let p =
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(br#"{"xuid":"2535","x":1}"#);
        assert_eq!(
            jwt_claim(&format!("h.{p}.s"), "xuid").as_deref(),
            Some("2535")
        );
        assert_eq!(xsts_error_message(2148916233).contains("Xbox"), true);
    }
}
