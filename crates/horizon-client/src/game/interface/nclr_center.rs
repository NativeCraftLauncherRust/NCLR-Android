//! NCLR account sign-in and resource center background workers.
//!
//! Mirrors `mod_browser.rs`: each screen keeps a `Jobs`, workers run on
//! threads and results are taken on the game thread once per frame.
use super::Game;
use horizon_client::auth::{self, AuthSession};
use horizon_client::nclr_center::{
    AccountPhase, AccountUi, DeviceCodePrompt, LoadState, ResourceDetails, ResourceHit,
    ResourceKind, ResourceVersion, ResourcesUi, StoredAccount, clean_client_id,
    client_id_looks_valid, fmt_size, install_dir, load_store, now_secs, plain_text, save_store,
    sign_in_microsoft, urlencode,
};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{Receiver, TryRecvError, channel},
};

const NCLR_API: &str = "https://nclauncher.top/api/v1";
const NCLR_SITE: &str = "https://nclauncher.top";
const MODRINTH_API: &str = "https://api.modrinth.com/v2";
const UA: &str = "NCLR-Android/0.1 (https://nclauncher.top; Android port of NCLR)";

#[derive(Default)]
enum AccountDone {
    #[default]
    None,
    Code {
        user_code: String,
        verification_uri: String,
    },
    Finished(Result<StoredAccount, String>),
}

#[derive(Clone, Debug)]
enum ResourceTask {
    List(ResourceKind),
    Details(ResourceKind, String),
}

struct InstallDone {
    kind: ResourceKind,
    key: String,
    result: Result<String, String>,
}

#[derive(Default)]
pub(super) struct Outcome {
    pub changed: bool,
    pub reload_packs: bool,
    pub reload_shaders: bool,
}

#[derive(Default)]
pub(super) struct Jobs {
    account_rx: Option<Receiver<AccountDone>>,
    account_cancel: Option<Arc<AtomicBool>>,
    account_loaded: bool,
    list_rx: Option<(ResourceKind, Receiver<Result<Vec<ResourceHit>, String>>)>,
    details_rx: Option<(
        ResourceKind,
        String,
        Receiver<Result<ResourceDetails, String>>,
    )>,
    install_rx: Option<Receiver<InstallDone>>,
}

impl Jobs {
    pub(super) fn ensure_account_loaded(&mut self, ui: &mut AccountUi) {
        if self.account_loaded {
            return;
        }
        let store = load_store(&Game::game_dir());
        ui.apply_store(&store);
        self.account_loaded = true;
    }

    pub(super) fn save_client_id(&mut self, ui: &mut AccountUi, id: &str) {
        let id = clean_client_id(id);
        let game_dir = Game::game_dir();
        let mut store = load_store(&game_dir);
        store.client_id = Some(id.clone());
        match save_store(&game_dir, &store) {
            Ok(()) => {
                ui.client_id = id;
                ui.editing_client_id = false;
                ui.set_message("已保存 Azure Client ID", true);
            }
            Err(e) => ui.set_message(format!("保存 Client ID 失败：{e}"), false),
        }
    }

    pub(super) fn login(&mut self, ui: &mut AccountUi) {
        if self.account_rx.is_some() || !matches!(ui.phase, AccountPhase::Idle) {
            return;
        }
        let client_id = clean_client_id(&ui.client_id);
        if client_id.is_empty() || !client_id_looks_valid(&client_id) {
            ui.editing_client_id = true;
            ui.set_message("请先填写有效的 Azure Client ID（36 位 GUID）", false);
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.account_cancel = Some(cancel.clone());
        let (tx, rx) = channel();
        self.account_rx = Some(rx);
        ui.phase = AccountPhase::Starting;
        ui.message = None;
        let game_dir = Game::game_dir();
        spawn("nclr-account", move || {
            let code_tx = tx.clone();
            let on_code = move |prompt: DeviceCodePrompt| {
                let _ = code_tx.send(AccountDone::Code {
                    user_code: prompt.user_code,
                    verification_uri: prompt.verification_uri,
                });
            };
            let result = sign_in_microsoft(&client_id, &cancel, &on_code);
            let done = match result {
                Ok(acc) => {
                    let mut store = load_store(&game_dir);
                    store.active = Some(acc.clone());
                    match save_store(&game_dir, &store) {
                        Ok(()) => Ok(acc),
                        Err(e) => Err(format!("保存账号失败：{e}")),
                    }
                }
                Err(e) => Err(e),
            };
            let _ = tx.send(AccountDone::Finished(done));
        });
    }

    pub(super) fn cancel_login(&mut self, ui: &mut AccountUi) {
        if let Some(cancel) = &self.account_cancel {
            cancel.store(true, Ordering::SeqCst);
        }
        ui.phase = AccountPhase::Idle;
        ui.set_message("已取消登录", false);
    }

    pub(super) fn logout(&mut self, ui: &mut AccountUi) {
        let game_dir = Game::game_dir();
        let mut store = load_store(&game_dir);
        store.active = None;
        match save_store(&game_dir, &store) {
            Ok(()) => {
                self.account_cancel
                    .as_ref()
                    .map(|c| c.store(true, Ordering::SeqCst));
                ui.apply_store(&store);
                ui.phase = AccountPhase::Idle;
                auth::clear_current();
                ui.set_message("已退出当前账号，重启游戏后生效", true);
            }
            Err(e) => ui.set_message(format!("退出失败：{e}"), false),
        }
    }

    pub(super) fn offline(&mut self, ui: &mut AccountUi) {
        let game_dir = Game::game_dir();
        let mut store = load_store(&game_dir);
        let name = store
            .offline_name
            .clone()
            .filter(|n| valid_offline_name(n))
            .unwrap_or_else(|| format!("NCLR{:05}", now_secs() % 100_000));
        let acc = StoredAccount {
            kind: "offline".into(),
            name: name.clone(),
            uuid: None,
            access_token: None,
            refresh_token: None,
            xuid: None,
            expires_at: 0,
        };
        store.offline_name = Some(name.clone());
        store.active = Some(acc);
        match save_store(&game_dir, &store) {
            Ok(()) => {
                self.account_cancel
                    .as_ref()
                    .map(|c| c.store(true, Ordering::SeqCst));
                ui.apply_store(&store);
                ui.phase = AccountPhase::Idle;
                auth::clear_current();
                ui.set_message(format!("已切换到离线模式：{name}（仅单人游戏，重启后生效）"), true);
            }
            Err(e) => ui.set_message(format!("切换离线模式失败：{e}"), false),
        }
    }

    pub(super) fn load_resources(&mut self, ui: &mut ResourcesUi) {
        let kind = ui.kind;
        ui.open = None;
        ui.details = None;
        ui.detail_status = LoadState::Idle;
        ui.items.clear();
        ui.status = LoadState::Loading;
        ui.message = None;
        let (tx, rx) = channel();
        self.list_rx = Some((kind, rx));
        spawn("nclr-resources", move || {
            let res = fetch_list(kind);
            let _ = tx.send(res);
        });
    }

    pub(super) fn load_details(&mut self, ui: &mut ResourcesUi) {
        let kind = ui.kind;
        let Some(key) = ui.open.clone() else {
            return;
        };
        let author = ui
            .items
            .iter()
            .find(|h| h.key == key)
            .map(|h| h.author.clone())
            .unwrap_or_default();
        let (tx, rx) = channel();
        self.details_rx = Some((kind, key.clone(), rx));
        spawn("nclr-resource-details", move || {
            let res = fetch_details(kind, &key, &author);
            let _ = tx.send(res);
        });
    }

    pub(super) fn install(&mut self, ui: &mut ResourcesUi, index: usize) {
        if self.install_rx.is_some() || ui.busy_version.is_some() {
            return;
        }
        let kind = ui.kind;
        let Some(key) = ui.open.clone() else {
            return;
        };
        let Some(version) = ui
            .details
            .as_ref()
            .and_then(|d| d.versions.get(index))
            .cloned()
        else {
            return;
        };
        ui.busy_version = Some(version.id.clone());
        ui.message = None;
        let (tx, rx) = channel();
        self.install_rx = Some(rx);
        let game_dir = Game::game_dir();
        spawn("nclr-resource-install", move || {
            let result = install_version(&game_dir, kind, &key, &version);
            let _ = tx.send(InstallDone { kind, key, result });
        });
    }

    /// Take worker results into the UI. Called once per frame by the startup
    /// menu and by the game.
    pub(super) fn poll(&mut self, ui: &mut AccountUi, res: &mut ResourcesUi) -> Outcome {
        let mut out = Outcome::default();

        // --- account ---
        if let Some(rx) = &self.account_rx {
            let mut finished = false;
            let mut disconnected = false;
            loop {
                match rx.try_recv() {
                    Ok(AccountDone::None) => {}
                    Ok(AccountDone::Code {
                        user_code,
                        verification_uri,
                    }) => {
                        ui.phase = AccountPhase::Waiting {
                            user_code,
                            verification_uri,
                        };
                        out.changed = true;
                    }
                    Ok(AccountDone::Finished(result)) => {
                        ui.phase = AccountPhase::Idle;
                        match result {
                            Ok(acc) => {
                                ui.active_kind = Some(acc.kind.clone());
                                ui.active_name = Some(acc.name.clone());
                                ui.active_uuid = acc.uuid.clone();
                                ui.set_message(
                                    format!("登录成功：{}（重启游戏后生效）", acc.name),
                                    true,
                                );
                                if let (Some(token), Some(uuid)) =
                                    (acc.access_token.as_deref(), acc.uuid.as_deref())
                                {
                                    if let Some(u) = auth::parse_uuid(uuid) {
                                        auth::set_current(AuthSession::new(&acc.name, u, token));
                                        auth::prepare_chat_keys(true);
                                    }
                                }
                            }
                            Err(e) => ui.set_message(format!("登录失败：{e}"), false),
                        }
                        finished = true;
                        out.changed = true;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if finished || disconnected {
                self.account_rx = None;
                self.account_cancel = None;
                if disconnected && matches!(ui.phase, AccountPhase::Starting | AccountPhase::Waiting { .. } | AccountPhase::Finishing) {
                    ui.phase = AccountPhase::Idle;
                    ui.set_message("登录线程意外停止", false);
                    out.changed = true;
                }
            }
        }

        // --- list ---
        let mut clear_list = false;
        if let Some((kind, rx)) = &self.list_rx {
            match rx.try_recv() {
                Ok(result) => {
                    if res.kind == *kind && res.open.is_none() {
                        match result {
                            Ok(items) => {
                                res.items = items;
                                res.status = LoadState::Ready;
                            }
                            Err(e) => {
                                res.items.clear();
                                res.status = LoadState::Failed(e);
                            }
                        }
                        out.changed = true;
                    }
                    clear_list = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    if res.kind == *kind && res.status == LoadState::Loading {
                        res.status = LoadState::Failed("加载线程意外停止".into());
                        out.changed = true;
                    }
                    clear_list = true;
                }
            }
        }
        if clear_list {
            self.list_rx = None;
        }

        // --- details ---
        let mut clear_details = false;
        if let Some((kind, key, rx)) = &self.details_rx {
            match rx.try_recv() {
                Ok(result) => {
                    if res.kind == *kind && res.open.as_deref() == Some(key.as_str()) {
                        match result {
                            Ok(details) => {
                                res.details = Some(details);
                                res.detail_status = LoadState::Ready;
                            }
                            Err(e) => {
                                res.details = None;
                                res.detail_status = LoadState::Failed(e);
                            }
                        }
                        out.changed = true;
                    }
                    clear_details = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    if res.kind == *kind && res.open.as_deref() == Some(key.as_str()) {
                        res.detail_status = LoadState::Failed("加载线程意外停止".into());
                        out.changed = true;
                    }
                    clear_details = true;
                }
            }
        }
        if clear_details {
            self.details_rx = None;
        }

        // --- install ---
        let mut clear_install = false;
        if let Some(rx) = &self.install_rx {
            match rx.try_recv() {
                Ok(done) => {
                    res.busy_version = None;
                    match done.result {
                        Ok(_msg) => {
                            res.installed.insert(done.key.clone());
                            match done.kind {
                                ResourceKind::Mods => {
                                    res.set_message("模组已安装并启用，重启游戏后生效", true);
                                }
                                ResourceKind::Shaders => {
                                    res.set_message(
                                        "光影已下载到 shaderpacks，可在 视频设置 → 光影包 中选择",
                                        true,
                                    );
                                    out.reload_shaders = true;
                                }
                                ResourceKind::Packs => {
                                    res.set_message(
                                        "资源包已下载到 resourcepacks，可在 资源包 页面启用",
                                        true,
                                    );
                                    out.reload_packs = true;
                                }
                            }
                            log::info!(
                                "NCLR: installed {:?} {}",
                                done.kind,
                                done.key
                            );
                        }
                        Err(e) => {
                            log::warn!("NCLR: install failed: {e}");
                            res.set_message(format!("安装失败：{e}"), false);
                        }
                    }
                    out.changed = true;
                    clear_install = true;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    res.busy_version = None;
                    res.set_message("安装线程意外停止", false);
                    out.changed = true;
                    clear_install = true;
                }
            }
        }
        if clear_install {
            self.install_rx = None;
        }

        out
    }
}

fn valid_offline_name(name: &str) -> bool {
    (3..=16).contains(&name.chars().count())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(work) {
        log::warn!("NCLR: {name} did not start: {e}");
    }
}

impl Game<'_> {
    /// Each frame: what the account/resource workers finished.
    pub(super) fn drive_nclr(&mut self) {
        let outcome = self.nclr_jobs.poll(
            &mut self.ui.options.nclr_account,
            &mut self.ui.options.nclr_resources,
        );
        if outcome.changed {
            self.ui.options.layout_changed();
        }
        if outcome.reload_shaders {
            self.settings.shader_packs =
                horizon_client::shader_pack_list::scan(&Self::shader_packs_dir());
        }
        if outcome.reload_packs {
            self.reload_packs();
        }
    }
}

// ---------------------------------------------------------------------------
// HTTP
// ---------------------------------------------------------------------------

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15))
        .timeout_read(std::time::Duration::from_secs(45))
        .timeout_write(std::time::Duration::from_secs(45))
        .build()
}

fn json_from_response(
    result: Result<ureq::Response, ureq::Error>,
    what: &str,
) -> Result<(u16, serde_json::Value), String> {
    match result {
        Ok(resp) => {
            let status = resp.status();
            let text = resp
                .into_string()
                .map_err(|e| format!("{what} 响应读取失败：{e}"))?;
            let v = serde_json::from_str(&text)
                .map_err(|_| format!("{what} 返回了无法解析的内容（HTTP {status}）"))?;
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

fn get_json(url: &str) -> Result<serde_json::Value, String> {
    let (status, v) = json_from_response(
        agent()
            .get(url)
            .set("User-Agent", UA)
            .set("Accept", "application/json")
            .call(),
        "服务器",
    )?;
    if (200..300).contains(&status) {
        Ok(v)
    } else {
        let msg = v
            .get("message")
            .or_else(|| v.get("error"))
            .and_then(|x| x.as_str())
            .unwrap_or("");
        Err(format!("HTTP {status} {msg}"))
    }
}

// ---------------------------------------------------------------------------
// List / details
// ---------------------------------------------------------------------------

fn fetch_list(kind: ResourceKind) -> Result<Vec<ResourceHit>, String> {
    match kind {
        ResourceKind::Mods => fetch_nclr_projects(),
        ResourceKind::Shaders => fetch_modrinth_search("shader"),
        ResourceKind::Packs => fetch_modrinth_search("resourcepack"),
    }
}

fn fetch_nclr_projects() -> Result<Vec<ResourceHit>, String> {
    let url = format!("{NCLR_API}/projects?page=1&limit=24&sort=downloads");
    let v = get_json(&url)?;
    let items = v
        .get("items")
        .and_then(|x| x.as_array())
        .ok_or("NCLR 社区返回格式异常（缺少 items）")?;
    let mut out = Vec::new();
    for item in items {
        let s = |k: &str| item.get(k).and_then(|x| x.as_str()).unwrap_or("");
        let slug = s("slug");
        if slug.is_empty() {
            continue;
        }
        let title = s("name");
        let title = if title.is_empty() { slug.to_owned() } else { title.to_owned() };
        let mut author = s("titleAuthor").to_owned();
        if author.is_empty() {
            author = s("username").to_owned();
        }
        if author.is_empty() {
            if let Some(arr) = item.get("authors").and_then(|x| x.as_array()) {
                author = arr
                    .iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join("、");
            }
        }
        let icon = s("icon");
        let icon_url = if icon.is_empty() {
            String::new()
        } else {
            format!("{NCLR_SITE}/media/{icon}.webp")
        };
        out.push(ResourceHit {
            key: slug.to_owned(),
            title,
            author,
            summary: plain_text(s("summary")),
            downloads: item
                .get("downloadRequests")
                .or_else(|| item.get("downloads"))
                .and_then(|x| x.as_u64())
                .unwrap_or(0),
            icon_url,
        });
    }
    Ok(out)
}

fn fetch_modrinth_search(project_type: &str) -> Result<Vec<ResourceHit>, String> {
    let facets = urlencode(&format!("[[\"project_type:{project_type}\"]]"));
    let url = format!("{MODRINTH_API}/search?facets={facets}&index=downloads&limit=20&offset=0");
    let v = get_json(&url)?;
    let hits = v
        .get("hits")
        .and_then(|x| x.as_array())
        .ok_or("Modrinth 返回格式异常（缺少 hits）")?;
    let mut out = Vec::new();
    for h in hits {
        let s = |k: &str| h.get(k).and_then(|x| x.as_str()).unwrap_or("");
        let id = s("project_id");
        if id.is_empty() {
            continue;
        }
        out.push(ResourceHit {
            key: id.to_owned(),
            title: s("title").to_owned(),
            author: s("author").to_owned(),
            summary: plain_text(s("description")),
            downloads: h.get("downloads").and_then(|x| x.as_u64()).unwrap_or(0),
            icon_url: s("icon_url").to_owned(),
        });
    }
    Ok(out)
}

fn fetch_details(
    kind: ResourceKind,
    key: &str,
    fallback_author: &str,
) -> Result<ResourceDetails, String> {
    match kind {
        ResourceKind::Mods => fetch_nclr_details(key),
        ResourceKind::Shaders | ResourceKind::Packs => {
            fetch_modrinth_details(key, fallback_author)
        }
    }
}

fn fetch_nclr_details(slug: &str) -> Result<ResourceDetails, String> {
    let project = get_json(&format!("{NCLR_API}/projects/{}", urlencode(slug)))?;
    let p = project.get("project").unwrap_or(&project);
    let s = |k: &str| p.get(k).and_then(|x| x.as_str()).unwrap_or("").to_owned();
    let mut author = s("titleAuthor");
    if author.is_empty() {
        author = s("username");
    }
    if author.is_empty() {
        if let Some(arr) = p.get("authors").and_then(|x| x.as_array()) {
            author = arr
                .iter()
                .filter_map(|x| x.as_str())
                .collect::<Vec<_>>()
                .join("、");
        }
    }
    let mut versions = Vec::new();
    let vurl = format!("{NCLR_API}/projects/{}/versions?page=1&limit=50", urlencode(slug));
    match get_json(&vurl) {
        Ok(v) => {
            if let Some(items) = v.get("items").and_then(|x| x.as_array()) {
                for it in items {
                    let s = |k: &str| it.get(k).and_then(|x| x.as_str()).unwrap_or("");
                    let file = it.get("file").unwrap_or(&serde_json::Value::Null);
                    let raw_url = file.get("url").and_then(|x| x.as_str()).unwrap_or("");
                    if raw_url.is_empty() {
                        continue;
                    }
                    let url = if raw_url.starts_with("http://") || raw_url.starts_with("https://") {
                        raw_url.to_owned()
                    } else if raw_url.starts_with('/') {
                        format!("{NCLR_SITE}{raw_url}")
                    } else {
                        format!("{NCLR_SITE}/{raw_url}")
                    };
                    let version = s("version");
                    let name = s("name");
                    let channel = s("channel");
                    let size = file.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
                    let mut label = String::new();
                    if !name.is_empty() && name != version {
                        label.push_str(&name);
                        label.push_str(" · ");
                    }
                    if !version.is_empty() {
                        label.push_str(&version);
                    } else {
                        let vid = s("id");
                        label.push_str(&vid[..vid.len().min(8)]);
                    }
                    if !channel.is_empty() {
                        label.push_str(&format!(" · {channel}"));
                    }
                    if size > 0 {
                        label.push_str(&format!(" · {}", fmt_size(size)));
                    }
                    versions.push(ResourceVersion {
                        id: s("id").to_owned(),
                        label,
                        file_name: file.get("name").and_then(|x| x.as_str()).unwrap_or("").to_owned(),
                        url,
                        size,
                        sha1: None,
                        sha256: file
                            .get("sha256")
                            .and_then(|x| x.as_str())
                            .filter(|x| !x.is_empty())
                            .map(str::to_owned),
                        extra: s("changelog").to_owned(),
                    });
                    if versions.len() >= 16 {
                        break;
                    }
                }
            }
        }
        Err(e) => {
            log::warn!("NCLR: versions of {slug} weren't loaded: {e}");
        }
    }
    Ok(ResourceDetails {
        title: {
            let n = s("name");
            if n.is_empty() { slug.to_owned() } else { n }
        },
        author,
        summary: plain_text(&s("summary")),
        description: plain_text(&s("description")),
        versions,
    })
}

fn fetch_modrinth_details(project_id: &str, fallback_author: &str) -> Result<ResourceDetails, String> {
    let p = get_json(&format!("{MODRINTH_API}/project/{}", urlencode(project_id)))?;
    let s = |k: &str| p.get(k).and_then(|x| x.as_str()).unwrap_or("").to_owned();
    let versions_json = get_json(&format!(
        "{MODRINTH_API}/project/{}/version",
        urlencode(project_id)
    ))?;
    let mut versions = Vec::new();
    if let Some(arr) = versions_json.as_array() {
        for it in arr {
            let gs = |k: &str| it.get(k).and_then(|x| x.as_str()).unwrap_or("");
            let files = it.get("files").and_then(|x| x.as_array());
            let Some(files) = files else { continue };
            let file = files
                .iter()
                .find(|f| f.get("primary").and_then(|x| x.as_bool()) == Some(true))
                .or_else(|| files.first());
            let Some(file) = file else { continue };
            let fs = |k: &str| file.get(k).and_then(|x| x.as_str()).unwrap_or("");
            let raw_url = fs("url");
            if raw_url.is_empty() {
                continue;
            }
            let size = file.get("size").and_then(|x| x.as_u64()).unwrap_or(0);
            let mut label = gs("name").to_owned();
            if label.is_empty() {
                label = gs("version_number").to_owned();
            }
            if let Some(gv) = it.get("game_versions").and_then(|x| x.as_array()) {
                let shown: Vec<&str> = gv
                    .iter()
                    .filter_map(|x| x.as_str())
                    .rev()
                    .take(2)
                    .collect();
                if !shown.is_empty() {
                    label.push_str(" · MC ");
                    label.push_str(&shown.into_iter().rev().collect::<Vec<_>>().join("/"));
                }
            }
            if size > 0 {
                label.push_str(&format!(" · {}", fmt_size(size)));
            }
            let hashes = file.get("hashes").unwrap_or(&serde_json::Value::Null);
            versions.push(ResourceVersion {
                id: gs("id").to_owned(),
                label,
                file_name: fs("filename").to_owned(),
                url: raw_url.to_owned(),
                size,
                sha1: hashes
                    .get("sha1")
                    .and_then(|x| x.as_str())
                    .filter(|x| !x.is_empty())
                    .map(str::to_owned),
                sha256: None,
                extra: gs("version_type").to_owned(),
            });
            if versions.len() >= 16 {
                break;
            }
        }
    }
    let author = {
        let a = s("author");
        if a.is_empty() { fallback_author.to_owned() } else { a }
    };
    Ok(ResourceDetails {
        title: s("title"),
        author,
        summary: plain_text(&s("description")),
        description: plain_text(&s("body")),
        versions,
    })
}

// ---------------------------------------------------------------------------
// Download / install
// ---------------------------------------------------------------------------

fn hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn sha1_hex(data: &[u8]) -> String {
    use sha1::{Digest, Sha1};
    hex(&Sha1::digest(data))
}

fn sha256_hex(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(data))
}

fn safe_file_name(name: &str, fallback: &str) -> String {
    let base = name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(name)
        .trim();
    let cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ' | '(' | ')') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches('.').trim();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned.to_owned()
    }
}

fn download(url: &str) -> Result<Vec<u8>, String> {
    let resp = agent()
        .get(url)
        .set("User-Agent", UA)
        .call()
        .map_err(|e| format!("下载失败：{e}"))?;
    if resp.status() != 200 {
        return Err(format!("下载失败：HTTP {}", resp.status()));
    }
    let mut data = Vec::new();
    let mut reader = resp.into_reader().take(256 * 1024 * 1024);
    reader
        .read_to_end(&mut data)
        .map_err(|e| format!("下载读取失败：{e}"))?;
    Ok(data)
}

fn install_version(
    game_dir: &Path,
    kind: ResourceKind,
    key: &str,
    version: &ResourceVersion,
) -> Result<String, String> {
    let data = download(&version.url)?;
    if data.is_empty() {
        return Err("下载到的文件为空".into());
    }
    if let Some(expected) = &version.sha256 {
        let got = sha256_hex(&data);
        if !got.eq_ignore_ascii_case(expected) {
            return Err(format!("SHA-256 校验失败（期望 {expected}，实际 {got}）"));
        }
    }
    if let Some(expected) = &version.sha1 {
        let got = sha1_hex(&data);
        if !got.eq_ignore_ascii_case(expected) {
            return Err(format!("SHA-1 校验失败（期望 {expected}，实际 {got}）"));
        }
    }
    let dir = install_dir(game_dir, kind);
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建目录失败：{e}"))?;
    match kind {
        ResourceKind::Mods => {
            let fallback = format!("{}.hmod", safe_file_name(key, "mod"));
            let name = {
                let f = safe_file_name(&version.file_name, &fallback);
                if f.to_ascii_lowercase().ends_with(".hmod") {
                    f
                } else {
                    format!("{fallback}")
                }
            };
            let path = dir.join(&name);
            std::fs::write(&path, &data).map_err(|e| format!("写入模组失败：{e}"))?;
            let package = match horizon_mod_package::Package::read(&path) {
                Ok(p) => p,
                Err(e) => {
                    let _ = std::fs::remove_file(&path);
                    return Err(format!("模组包无效：{e}"));
                }
            };
            if package.is_native() {
                let _ = std::fs::remove_file(&path);
                return Err("这是原生代码模组，Android 版暂不支持".into());
            }
            let id = package.manifest.id;
            enable_mod(game_dir, &id)?;
            Ok(format!("{} ({id})", path.display()))
        }
        ResourceKind::Shaders | ResourceKind::Packs => {
            let fallback = if kind == ResourceKind::Shaders {
                "shaderpack.zip".to_owned()
            } else {
                "resourcepack.zip".to_owned()
            };
            let name = safe_file_name(&version.file_name, &fallback);
            let path = dir.join(&name);
            std::fs::write(&path, &data).map_err(|e| format!("写入文件失败：{e}"))?;
            Ok(path.display().to_string())
        }
    }
}

fn enable_mod(game_dir: &Path, id: &str) -> Result<(), String> {
    let list_path = game_dir.join("horizon-mods.txt");
    let text = std::fs::read_to_string(&list_path).unwrap_or_default();
    let prefix = format!("mod.{id}:");
    let mut out = String::new();
    let mut found = false;
    for line in text.lines() {
        if line.trim_start().starts_with(&prefix) {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("{prefix}true\n"));
            found = true;
        } else {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(line);
            out.push('\n');
        }
    }
    if !found {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("{prefix}true\n"));
    }
    std::fs::write(&list_path, out).map_err(|e| format!("写入模组列表失败：{e}"))
}

#[allow(dead_code)]
fn _unused(_: PathBuf) {}