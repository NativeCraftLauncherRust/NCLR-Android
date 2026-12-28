//! NCLR account (Microsoft device-code sign-in + offline) and NCLR resource
//! center (NCLR Mod Community mods, Modrinth shaders and resource packs).
//!
//! The state types live here so both the UI (`options_ui`) and the background
//! jobs in `horizon-client` can use them; the network and disk work lives in
//! `horizon-client/src/game/interface/nclr_center.rs` and in the helpers at the
//! bottom of this file.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const STORE_FILE: &str = "nclr-accounts.json";
pub const SESSION_FILE: &str = "nclr-session.tmp";
pub const ENV_CLIENT_ID: &str = "HORIZON_MSA_CLIENT_ID";

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn store_path(game_dir: &Path) -> PathBuf {
    game_dir.join(STORE_FILE)
}

// ---------------------------------------------------------------------------
// Account store
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AccountStore {
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub offline_name: Option<String>,
    #[serde(default)]
    pub active: Option<StoredAccount>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredAccount {
    /// "microsoft" or "offline"
    pub kind: String,
    pub name: String,
    #[serde(default)]
    pub uuid: Option<String>,
    #[serde(default)]
    pub access_token: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub xuid: Option<String>,
    #[serde(default)]
    pub expires_at: u64,
}

impl StoredAccount {
    pub fn is_microsoft(&self) -> bool {
        self.kind == "microsoft"
    }
}

pub fn load_store(game_dir: &Path) -> AccountStore {
    let path = store_path(game_dir);
    let mut store = std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<AccountStore>(&text).ok())
        .unwrap_or_default();
    if store
        .client_id
        .as_deref()
        .map_or(true, |v| v.trim().is_empty())
    {
        if let Ok(env) = std::env::var(ENV_CLIENT_ID) {
            if !env.trim().is_empty() {
                store.client_id = Some(env.trim().to_owned());
            }
        }
    }
    store
}

pub fn save_store(game_dir: &Path, store: &AccountStore) -> Result<(), String> {
    let path = store_path(game_dir);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let text = serde_json::to_string_pretty(store).map_err(|e| format!("序列化失败：{e}"))?;
    let tmp = game_dir.join("nclr-accounts.tmp");
    std::fs::write(&tmp, text).map_err(|e| format!("写入失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, &path).map_err(|e| format!("保存失败：{e}"))
}

/// What the host must hand to the engine: an exported session file path, or
/// an offline player name. The host sets `HORIZON_SESSION_FILE` /
/// `HORIZON_PLAYER_NAME` (this crate forbids `unsafe`, and edition 2024 makes
/// `std::env::set_var` unsafe).
#[derive(Clone, Debug, Default)]
pub struct PreparedLaunch {
    pub session_file: Option<PathBuf>,
    pub offline_name: Option<String>,
}

/// Write a fresh 0600 session file for `LaunchOptions::read`.
fn export_session_file(game_dir: &Path, account: &StoredAccount) -> Result<PathBuf, String> {
    let (Some(token), Some(uuid)) = (account.access_token.as_deref(), account.uuid.as_deref())
    else {
        return Err("账号缺少令牌或 UUID".into());
    };
    if token.is_empty() || uuid.is_empty() {
        return Err("账号缺少令牌或 UUID".into());
    }
    let mut v = serde_json::json!({
        "name": account.name,
        "uuid": uuid,
        "access_token": token,
        "user_type": "msa",
    });
    if let Some(xuid) = account.xuid.as_deref().filter(|x| !x.is_empty()) {
        v["xuid"] = serde_json::Value::String(xuid.to_owned());
    }
    let path = game_dir.join(SESSION_FILE);
    let _ = std::fs::remove_file(&path);
    std::fs::write(&path, v.to_string()).map_err(|e| format!("写会话文件失败：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(path)
}

/// Called by the host once the working directory is the game dir and before
/// the engine reads `LaunchOptions`. Refreshes an expired Microsoft token when
/// possible, writes the session file, and returns what the host should put
/// into `HORIZON_SESSION_FILE` / `HORIZON_PLAYER_NAME`.
pub fn prepare_launch(game_dir: &Path) -> PreparedLaunch {
    let mut store = load_store(game_dir);
    let Some(account) = store.active.clone() else {
        return PreparedLaunch::default();
    };
    if account.is_microsoft() {
        let stale = account.access_token.as_deref().map_or(true, str::is_empty)
            || account.expires_at <= now_secs().saturating_add(300);
        if stale && account.refresh_token.as_deref().is_some() {
            if let Some(client_id) = store
                .client_id
                .clone()
                .filter(|c| !c.trim().is_empty())
            {
                log_line(format_args!(
                    "Horizon: refreshing Microsoft session for {}",
                    account.name
                ));
                match refresh_account(&client_id, &account) {
                    Ok(refreshed) => {
                        store.active = Some(refreshed);
                        let _ = save_store(game_dir, &store);
                    }
                    Err(why) => log_line(format_args!("Horizon: session refresh failed: {why}")),
                }
            }
        }
        if let Some(account) = store.active.clone() {
            match export_session_file(game_dir, &account) {
                Ok(path) => {
                    log_line(format_args!(
                        "Horizon: using Microsoft account {}",
                        account.name
                    ));
                    return PreparedLaunch {
                        session_file: Some(path),
                        offline_name: None,
                    };
                }
                Err(why) => log_line(format_args!("Horizon: no session file: {why}")),
            }
        }
        return PreparedLaunch {
            session_file: None,
            offline_name: store.offline_name.clone().filter(|n| !n.is_empty()),
        };
    }
    if account.kind == "offline" {
        log_line(format_args!("Horizon: using offline name {}", account.name));
        return PreparedLaunch {
            session_file: None,
            offline_name: Some(account.name),
        };
    }
    PreparedLaunch::default()
}
pub fn log_line(args: std::fmt::Arguments<'_>) {
    // Android's stdout goes to logcat under the app tag; keep it one line.
    println!("{args}");
}

// ---------------------------------------------------------------------------
// Microsoft / Xbox / Minecraft OAuth (ureq, blocking; run on worker threads)
// ---------------------------------------------------------------------------

fn http_agent(timeout_secs: u64) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(timeout_secs.min(20)))
        .timeout_read(Duration::from_secs(timeout_secs.max(20)))
        .timeout_write(Duration::from_secs(45))
        .build()
}

fn read_json(result: Result<ureq::Response, ureq::Error>, what: &str) -> Result<(u16, serde_json::Value), String> {
    match result {
        Ok(resp) => {
            let status = resp.status();
            let text = resp.into_string().map_err(|e| format!("{what} 响应读取失败：{e}"))?;
            let v = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
            Ok((status, v))
        }
        Err(ureq::Error::Status(code, resp)) => {
            let text = resp.into_string().unwrap_or_default();
            let v = serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
            Ok((code, v))
        }
        Err(e) => Err(format!("{what} 网络错误：{e}")),
    }
}

fn oauth_error(v: &serde_json::Value) -> String {
    let err = v.get("error").and_then(|x| x.as_str()).unwrap_or("");
    let desc = v
        .get("error_description")
        .and_then(|x| x.as_str())
        .or_else(|| v.get("errorMessage").and_then(|x| x.as_str()))
        .unwrap_or("");
    let short: String = desc.chars().take(180).collect();
    if err.is_empty() {
        if short.is_empty() { "未知错误".into() } else { short }
    } else if short.is_empty() {
        err.to_owned()
    } else {
        format!("{err}: {short}")
    }
}

fn form_body(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        out.push_str(&urlencode(k));
        out.push('=');
        out.push_str(&urlencode(v));
    }
    out
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[derive(Clone, Debug)]
pub struct DeviceCodePrompt {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub interval: u64,
    pub expires_in: u64,
}

pub fn start_device_code(client_id: &str) -> Result<DeviceCodePrompt, String> {
    let agent = http_agent(20);
    let body = form_body(&[
        ("client_id", client_id),
        ("scope", "XboxLive.signin offline_access"),
    ]);
    let result = agent
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode")
        .set("Content-Type", "application/x-www-form-urlencoded")
        .set("Accept", "application/json")
        .send_string(&body);
    let (status, v) = read_json(result, "Microsoft 登录服务")?;
    let field = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    if status != 200 {
        return Err(format!("申请登录代码失败（HTTP {status}）：{}", oauth_error(&v)));
    }
    let device_code = field("device_code").ok_or("Microsoft 未返回 device_code")?;
    let user_code = field("user_code").ok_or("Microsoft 未返回 user_code")?;
    let verification_uri = field("verification_uri")
        .or_else(|| field("verification_url"))
        .ok_or("Microsoft 未返回验证网址")?;
    let interval = v.get("interval").and_then(|x| x.as_u64()).unwrap_or(5).clamp(2, 30);
    let expires_in = v.get("expires_in").and_then(|x| x.as_u64()).unwrap_or(900);
    Ok(DeviceCodePrompt {
        device_code,
        user_code,
        verification_uri,
        interval,
        expires_in,
    })
}

enum PollOutcome {
    Pending,
    SlowDown,
    Done { access_token: String, refresh_token: String },
}

fn poll_device_code(client_id: &str, prompt: &DeviceCodePrompt) -> Result<PollOutcome, String> {
    let agent = http_agent(20);
    let body = form_body(&[
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("client_id", client_id),
        ("device_code", &prompt.device_code),
    ]);
    let result = agent
        .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
        .set("Content-Type", "application/x-www-form-urlencoded")
        .set("Accept", "application/json")
        .send_string(&body);
    let (status, v) = read_json(result, "Microsoft 登录服务")?;
    if status == 200 {
        let access = v.get("access_token").and_then(|x| x.as_str()).unwrap_or("");
        let refresh = v.get("refresh_token").and_then(|x| x.as_str()).unwrap_or("");
        if !access.is_empty() && !refresh.is_empty() {
            return Ok(PollOutcome::Done {
                access_token: access.to_owned(),
                refresh_token: refresh.to_owned(),
            });
        }
        return Err("Microsoft 未返回完整令牌".into());
    }
    let err = v.get("error").and_then(|x| x.as_str()).unwrap_or("");
    match err {
        "authorization_pending" => Ok(PollOutcome::Pending),
        "slow_down" => Ok(PollOutcome::SlowDown),
        "expired_token" => Err("登录代码已过期，请重新点击登录".into()),
        "authorization_declined" => Err("你已在网页上取消授权".into()),
        _ => Err(format!("登录未完成：{}", oauth_error(&v))),
    }
}

struct McLogin {
    access_token: String,
    expires_at: u64,
    xuid: Option<String>,
}

fn minecraft_login(ms_access: &str) -> Result<McLogin, String> {
    let agent = http_agent(25);
    let xbl_body = serde_json::json!({
        "Properties": {
            "AuthMethod": "RPS",
            "SiteName": "user.auth.xboxlive.com",
            "RpsTicket": format!("d={ms_access}"),
        },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT",
    });
    let (status, xbl) = read_json(
        agent
            .post("https://user.auth.xboxlive.com/user/authenticate")
            .set("Content-Type", "application/json")
            .set("Accept", "application/json")
            .send_string(&xbl_body.to_string()),
        "Xbox Live",
    )?;
    let xbl_token = xbl
        .get("Token")
        .and_then(|x| x.as_str())
        .filter(|_| status == 200)
        .ok_or_else(|| format!("Xbox Live 拒绝了登录（HTTP {status}）"))?;
    let xsts_body = serde_json::json!({
        "Properties": { "SandboxId": "RETAIL", "UserTokens": [xbl_token] },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT",
    });
    let (status, xsts) = read_json(
        agent
            .post("https://xsts.auth.xboxlive.com/xsts/authorize")
            .set("Content-Type", "application/json")
            .set("Accept", "application/json")
            .send_string(&xsts_body.to_string()),
        "Xbox Live",
    )?;
    if let Some(code) = xsts.get("XErr").and_then(|x| x.as_u64()) {
        let why = match code {
            2148916233 => "该微软账号还没有 Xbox 档案，请先登录一次 xbox.com 创建档案".to_owned(),
            2148916235 => "你所在的地区无法使用 Xbox Live".to_owned(),
            2148916236 | 2148916237 => "该账号需要先在 xbox.com 完成成人验证".to_owned(),
            2148916238 => "这是儿童账号，需要成人将其加入 Microsoft 家庭组".to_owned(),
            _ => format!("Xbox Live 拒绝了登录（错误代码 {code}）"),
        };
        return Err(why);
    }
    let claims = xsts.pointer("/DisplayClaims/xui/0");
    let xsts_token = xsts
        .get("Token")
        .and_then(|x| x.as_str())
        .filter(|_| status == 200);
    let uhs = claims.and_then(|c| c.get("uhs")).and_then(|x| x.as_str());
    let (Some(xsts_token), Some(uhs)) = (xsts_token, uhs) else {
        return Err(format!("Xbox Live 拒绝了登录（HTTP {status}）"));
    };
    let xuid = claims
        .and_then(|c| c.get("xid"))
        .and_then(|x| x.as_str())
        .map(str::to_owned);
    let xtoken = format!("XBL3.0 x={uhs};{xsts_token}");
    // Prefer /launcher/login (its token names the profile), fall back to the
    // classic endpoint, as the desktop launcher does.
    let (_, launcher) = read_json(
        agent
            .post("https://api.minecraftservices.com/launcher/login")
            .set("Content-Type", "application/json")
            .set("Accept", "application/json")
            .send_string(
                &serde_json::json!({ "xtoken": xtoken, "platform": "PC_LAUNCHER" }).to_string(),
            ),
        "Minecraft 服务",
    )?;
    let (token, expires_in) = if let Some(token) = launcher.get("access_token").and_then(|x| x.as_str()) {
        (
            token.to_owned(),
            launcher.get("expires_in").and_then(|x| x.as_u64()).unwrap_or(86_400),
        )
    } else {
        let (status, mc) = read_json(
            agent
                .post("https://api.minecraftservices.com/authentication/login_with_xbox")
                .set("Content-Type", "application/json")
                .set("Accept", "application/json")
                .send_string(&serde_json::json!({ "identityToken": xtoken }).to_string()),
            "Minecraft 服务",
        )?;
        let token = mc
            .get("access_token")
            .and_then(|x| x.as_str())
            .filter(|_| status == 200)
            .ok_or_else(|| format!("Minecraft 登录失败（HTTP {status}）：{}", oauth_error(&mc)))?;
        (
            token.to_owned(),
            mc.get("expires_in").and_then(|x| x.as_u64()).unwrap_or(86_400),
        )
    };
    Ok(McLogin {
        access_token: token,
        expires_at: now_secs().saturating_add(expires_in.min(7 * 86_400)),
        xuid,
    })
}

fn check_owns_and_profile(mc_token: &str) -> Result<(String, String), String> {
    let agent = http_agent(25);
    let bearer = format!("Bearer {mc_token}");
    let (status, ent) = read_json(
        agent
            .get("https://api.minecraftservices.com/entitlements/mcstore")
            .set("Authorization", &bearer)
            .set("Accept", "application/json")
            .call(),
        "Minecraft 服务",
    )?;
    if status == 401 {
        return Err("Minecraft 令牌无效，请重新登录".into());
    }
    if status != 200 {
        return Err(format!("检查游戏所有权失败（HTTP {status}）"));
    }
    let owns = ent
        .get("items")
        .and_then(|x| x.as_array())
        .is_some_and(|items| {
            items.iter().any(|i| {
                matches!(
                    i.get("name").and_then(|x| x.as_str()),
                    Some("game_minecraft" | "product_minecraft")
                )
            })
        });
    if !owns {
        return Err("该微软账号没有购买 Minecraft: Java 版（也不在 Game Pass 内）".into());
    }
    let (status, profile) = read_json(
        agent
            .get("https://api.minecraftservices.com/minecraft/profile")
            .set("Authorization", &bearer)
            .set("Accept", "application/json")
            .call(),
        "Minecraft 服务",
    )?;
    if status == 404 {
        return Err("该账号尚未创建 Minecraft 角色名，请先在官网创建".into());
    }
    if status != 200 {
        return Err(format!("读取 Minecraft 档案失败（HTTP {status}）"));
    }
    let name = profile.get("name").and_then(|x| x.as_str()).unwrap_or("");
    let id = profile.get("id").and_then(|x| x.as_str()).unwrap_or("");
    if name.is_empty() || id.is_empty() {
        return Err("Minecraft 档案缺少名字或 UUID".into());
    }
    Ok((name.to_owned(), id.replace('-', "").to_lowercase()))
}

fn refresh_account(client_id: &str, account: &StoredAccount) -> Result<StoredAccount, String> {
    let refresh = account
        .refresh_token
        .as_deref()
        .filter(|t| !t.is_empty())
        .ok_or("没有刷新令牌")?;
    let agent = http_agent(12);
    let body = form_body(&[
        ("grant_type", "refresh_token"),
        ("client_id", client_id),
        ("refresh_token", refresh),
        ("scope", "XboxLive.signin offline_access"),
    ]);
    let (status, v) = read_json(
        agent
            .post("https://login.microsoftonline.com/consumers/oauth2/v2.0/token")
            .set("Content-Type", "application/x-www-form-urlencoded")
            .set("Accept", "application/json")
            .send_string(&body),
        "Microsoft 登录服务",
    )?;
    if status != 200 {
        return Err(oauth_error(&v));
    }
    let access = v.get("access_token").and_then(|x| x.as_str()).unwrap_or("");
    if access.is_empty() {
        return Err("Microsoft 未返回访问令牌".into());
    }
    let new_refresh = v
        .get("refresh_token")
        .and_then(|x| x.as_str())
        .unwrap_or(refresh);
    let mc = minecraft_login(access)?;
    // Profile may be unavailable right now; keep the cached name and uuid.
    let mut out = account.clone();
    out.access_token = Some(mc.access_token);
    out.refresh_token = Some(new_refresh.to_owned());
    out.expires_at = mc.expires_at;
    if let Some(xuid) = mc.xuid {
        out.xuid = Some(xuid);
    }
    Ok(out)
}

/// Blocking device-code sign-in, reporting the user code through `on_code`,
/// polling until the user finishes in the browser or `cancel` is raised.
pub fn sign_in_microsoft(
    client_id: &str,
    cancel: &AtomicBool,
    on_code: &dyn Fn(DeviceCodePrompt),
) -> Result<StoredAccount, String> {
    let prompt = start_device_code(client_id)?;
    let deadline = now_secs().saturating_add(prompt.expires_in.max(60));
    let device_code = prompt.device_code.clone();
    let user_code = prompt.user_code.clone();
    let verification_uri = prompt.verification_uri.clone();
    let base_interval = prompt.interval;
    let expires_in = prompt.expires_in;
    on_code(prompt);
    let mut interval = base_interval;
    let mut last_err: Option<String> = None;
    loop {
        let target_ms = interval.saturating_mul(1000);
        let mut waited = 0u64;
        while waited < target_ms {
            if cancel.load(Ordering::SeqCst) {
                return Err("已取消登录".into());
            }
            let step = 250u64.min(target_ms - waited);
            std::thread::sleep(Duration::from_millis(step));
            waited += step;
        }
        if cancel.load(Ordering::SeqCst) {
            return Err("已取消登录".into());
        }
        if now_secs() >= deadline {
            return Err(last_err.unwrap_or_else(|| "登录代码已过期，请重新点击登录".into()));
        }
        let prompt = DeviceCodePrompt {
            device_code: device_code.clone(),
            user_code: user_code.clone(),
            verification_uri: verification_uri.clone(),
            interval: base_interval,
            expires_in,
        };
        match poll_device_code(client_id, &prompt) {
            Ok(PollOutcome::Pending) => {
                last_err = None;
                interval = base_interval;
            }
            Ok(PollOutcome::SlowDown) => {
                last_err = None;
                interval = (interval + 5).min(60);
            }
            Ok(PollOutcome::Done { access_token, refresh_token }) => {
                if cancel.load(Ordering::SeqCst) {
                    return Err("已取消登录".into());
                }
                let mc = minecraft_login(&access_token)?;
                let (name, uuid) = check_owns_and_profile(&mc.access_token)?;
                return Ok(StoredAccount {
                    kind: "microsoft".into(),
                    name,
                    uuid: Some(uuid),
                    access_token: Some(mc.access_token),
                    refresh_token: Some(refresh_token),
                    xuid: mc.xuid,
                    expires_at: mc.expires_at,
                });
            }
            Err(why) => {
                // Transient network error: keep trying until the code expires.
                last_err = Some(why);
                interval = (interval * 2).min(60);
            }
        }
    }
}
// ---------------------------------------------------------------------------
// Resource center state
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResourceKind {
    #[default]
    Mods,
    Shaders,
    Packs,
}

impl ResourceKind {
    pub fn tab_label(self) -> &'static str {
        match self {
            ResourceKind::Mods => "模组",
            ResourceKind::Shaders => "光影",
            ResourceKind::Packs => "资源包",
        }
    }
    pub fn unit(self) -> &'static str {
        match self {
            ResourceKind::Mods => "模组",
            ResourceKind::Shaders => "光影",
            ResourceKind::Packs => "资源包",
        }
    }
    pub fn source_note(self) -> &'static str {
        match self {
            ResourceKind::Mods => "内容来自 NCLR 模组社区（nclauncher.top）",
            ResourceKind::Shaders => "内容来自 Modrinth",
            ResourceKind::Packs => "内容来自 Modrinth",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum LoadState {
    #[default]
    Idle,
    Loading,
    Ready,
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResourceHit {
    /// Mods: project slug. Modrinth: project id.
    pub key: String,
    pub title: String,
    pub author: String,
    pub summary: String,
    pub downloads: u64,
    pub icon_url: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResourceVersion {
    pub id: String,
    pub label: String,
    pub file_name: String,
    pub url: String,
    pub size: u64,
    pub sha1: Option<String>,
    pub sha256: Option<String>,
    pub extra: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ResourceDetails {
    pub title: String,
    pub author: String,
    pub summary: String,
    pub description: String,
    pub versions: Vec<ResourceVersion>,
}

#[derive(Clone, Debug, Default)]
pub struct ResourcesUi {
    pub kind: ResourceKind,
    pub status: LoadState,
    pub items: Vec<ResourceHit>,
    pub open: Option<String>,
    pub open_title: String,
    pub details: Option<ResourceDetails>,
    pub detail_status: LoadState,
    pub busy_version: Option<String>,
    pub message: Option<(String, bool)>,
    pub installed: BTreeSet<String>,
}

impl ResourcesUi {
    pub fn installed_key(&self, key: &str) -> bool {
        self.installed.contains(key)
    }
    pub fn set_message(&mut self, text: impl Into<String>, ok: bool) {
        self.message = Some((text.into(), ok));
    }
}

// ---------------------------------------------------------------------------
// Account UI state
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
pub enum AccountPhase {
    #[default]
    Idle,
    Starting,
    Waiting {
        user_code: String,
        verification_uri: String,
    },
    Finishing,
}

#[derive(Clone, Debug, Default)]
pub struct AccountUi {
    pub phase: AccountPhase,
    pub active_kind: Option<String>,
    pub active_name: Option<String>,
    pub active_uuid: Option<String>,
    pub client_id: String,
    pub offline_name: String,
    pub editing_client_id: bool,
    pub client_id_input: String,
    pub message: Option<(String, bool)>,
}

impl AccountUi {
    pub fn from_store(store: &AccountStore) -> Self {
        let mut ui = Self::default();
        ui.client_id = store.client_id.clone().unwrap_or_default();
        ui.offline_name = store.offline_name.clone().unwrap_or_default();
        if let Some(a) = &store.active {
            ui.active_kind = Some(a.kind.clone());
            ui.active_name = Some(a.name.clone());
            ui.active_uuid = a.uuid.clone();
        }
        ui
    }
    pub fn is_microsoft(&self) -> bool {
        self.active_kind.as_deref() == Some("microsoft")
    }
    pub fn is_offline(&self) -> bool {
        self.active_kind.as_deref() == Some("offline")
    }
    pub fn set_message(&mut self, text: impl Into<String>, ok: bool) {
        self.message = Some((text.into(), ok));
    }
    pub fn apply_store(&mut self, store: &AccountStore) {
        self.client_id = store.client_id.clone().unwrap_or_default();
        self.offline_name = store.offline_name.clone().unwrap_or_default();
        match &store.active {
            Some(a) => {
                self.active_kind = Some(a.kind.clone());
                self.active_name = Some(a.name.clone());
                self.active_uuid = a.uuid.clone();
            }
            None => {
                self.active_kind = None;
                self.active_name = None;
                self.active_uuid = None;
            }
        }
    }
}

/// Copy/paste-safe hex digits accepted for an Azure Client ID (a GUID).
pub fn clean_client_id(input: &str) -> String {
    input
        .chars()
        .filter(|c| c.is_ascii_hexdigit() || *c == '-')
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

pub fn client_id_looks_valid(id: &str) -> bool {
    let id = clean_client_id(id);
    id.len() == 36
        && id.chars().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == '-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

pub fn mask_client_id(id: &str) -> String {
    if id.is_empty() {
        "未配置".into()
    } else if id.len() <= 12 {
        id.to_owned()
    } else {
        format!("{}…{}", &id[..8], &id[id.len() - 4..])
    }
}

// ---------------------------------------------------------------------------
// Small text helpers
// ---------------------------------------------------------------------------

/// Wrap mixed CJK/Latin text to roughly `width` display columns (CJK counts 2).
pub fn wrap_text(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for raw in text.lines() {
        let raw = raw.trim();
        if raw.is_empty() {
            if lines.len() < max_lines && !lines.is_empty() && lines.last().map_or(false, |l: &String| !l.is_empty()) {
                lines.push(String::new());
            }
            continue;
        }
        let mut line = String::new();
        let mut used = 0usize;
        for ch in raw.chars() {
            let w = if (ch as u32) > 0x2E80 { 2 } else { 1 };
            if used + w > width && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0;
                if lines.len() >= max_lines {
                    return lines;
                }
            }
            line.push(ch);
            used += w;
        }
        if !line.is_empty() && lines.len() < max_lines {
            lines.push(line);
        }
        if lines.len() >= max_lines {
            break;
        }
    }
    lines
}

pub fn fmt_size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

/// Strip simple HTML/rich text noise from Modrinth descriptions so they fit
/// in a note row.
pub fn plain_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            '\r' => {}
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
}

/// Where a downloaded file belongs for the resource kind.
pub fn install_dir(game_dir: &Path, kind: ResourceKind) -> PathBuf {
    match kind {
        ResourceKind::Mods => game_dir.join("horizon-mods"),
        ResourceKind::Shaders => game_dir.join("shaderpacks"),
        ResourceKind::Packs => game_dir.join("resourcepacks"),
    }
}