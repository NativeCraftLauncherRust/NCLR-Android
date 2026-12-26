//! In-game picker for local packs. Keep one instance per mod screen.
use super::*;
#[path = "model_preview.rs"]
mod preview;
use mod_api::{
    Flow, ScreenMouseButtonPressedPreEvent, ScreenRenderPostEvent, Text,
    client::widgets::{Button, Outcome, WidgetId, Widgets},
};
use preview::Preview;

#[derive(Clone)]
struct Row {
    dir: String,
    texture: usize,
    label: String,
    id: Identifier,
}
fn row(namespace: &str, dir: &str, texture: usize, file: &str) -> Result<Row> {
    let key: String = dir.bytes().map(|b| format!("{b:02x}")).collect();
    let id = Identifier::from_parts(namespace, &format!("local/p{key}/{texture}")).map_err(err)?;
    Ok(Row {
        dir: dir.into(),
        texture,
        label: format!("{} / {file}", dir.rsplit('/').next().unwrap_or(dir)),
        id,
    })
}
fn scan(files: &dyn ConfigFiles, namespace: &str, dir: &str) -> Result<(Vec<Row>, usize)> {
    let mut rows = vec![];
    let mut skipped = 0;
    let mut remaining = 4 << 20;
    for pack in discover(files, dir)? {
        let mut load = || -> Result<Vec<Row>> {
            let bytes = read(files, &path(&pack, "ysm.json")?, 262144.min(remaining))?;
            remaining -= bytes.len();
            let doc: Value = serde_json::from_slice(&bytes).map_err(err)?;
            let textures = doc["files"]["player"]["texture"]
                .as_array()
                .filter(|v| !v.is_empty() && v.len() <= 256)
                .ok_or("texture list")?;
            textures
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let name = f.as_str().ok_or("texture path")?;
                    path(&pack, name)?;
                    row(namespace, &pack, i, name)
                })
                .collect()
        };
        match load() {
            Ok(v) => {
                if rows.len() + v.len() > 1024 {
                    return Err("模型选项超过 1024".into());
                }
                rows.extend(v)
            }
            Err(_) => skipped += 1,
        }
    }
    Ok((rows, skipped))
}
fn persist(
    cache: &mut EntitySkins,
    files: &dyn ConfigFiles,
    world: &str,
    uuid: u128,
    id: Option<&Identifier>,
) -> Result<()> {
    let mut choices = cache.world_choices().clone();
    if let Some(id) = id {
        if !cache.entries.contains_key(id) {
            return Err("模型未载入".into());
        }
        choices.insert(uuid, id.clone());
    } else {
        choices.remove(&uuid);
    }
    files
        .write(&record(world)?, &encode(&choices)?)
        .map_err(err)?;
    if let Some(id) = id {
        cache.select(uuid, id);
    } else {
        cache.reset(uuid);
    }
    Ok(())
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    Import,
    Apply,
    Back,
    Left,
    Right,
    In,
    Out,
    Prev,
    Next,
    Choose(usize),
    Default,
    Refresh,
    Close,
}
pub struct Picker {
    namespace: String,
    dir: String,
    world: String,
    uuid: u128,
    rows: Vec<Row>,
    offset: usize,
    page_size: usize,
    widgets: Widgets,
    actions: Vec<(WidgetId, Action)>,
    pending: Option<Action>,
    message: String,
    selected: Option<Identifier>,
    preview: Option<Preview>,
    uploaded: bool,
    importing: bool,
    closed: bool,
}
impl Picker {
    fn new(
        namespace: &str,
        dir: &str,
        world: &str,
        uuid: u128,
        selected: Option<Identifier>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            dir: dir.into(),
            world: world.into(),
            uuid,
            rows: vec![],
            offset: 0,
            page_size: 1,
            widgets: Widgets::new(),
            actions: vec![],
            pending: None,
            message: String::new(),
            selected,
            preview: None,
            uploaded: false,
            importing: false,
            closed: false,
        }
    }

    /// Call in a writable hook with a stable UUID. Drop the picker when tick returns true.
    pub fn open(
        host: &mut dyn ClientHost,
        cache: &EntitySkins,
        namespace: &str,
        dir: &str,
        world: &str,
        uuid: u128,
    ) -> Result<Self> {
        record(world)?;
        if uuid == 0 {
            return Err("缺少实体 UUID".into());
        }
        Identifier::from_parts(namespace, "local").map_err(err)?;
        let mut picker = Self::new(namespace, dir, world, uuid, cache.selected(uuid).cloned());
        picker.refresh(host.data_files());
        if !host.mod_screen_open(namespace) {
            return Err("无法打开模型选择".into());
        }
        Ok(picker)
    }
    fn refresh(&mut self, files: &dyn ConfigFiles) {
        self.offset = 0;
        self.rows.clear();
        self.message = match scan(files, &self.namespace, &self.dir) {
            Ok((rows, n)) => {
                self.rows = rows;
                if self.rows.is_empty() {
                    format!("无可用模型 · 跳过 {n} 个包")
                } else if n > 0 {
                    format!("选择模型 · 跳过 {n} 个包")
                } else {
                    "选择模型".into()
                }
            }
            Err(e) => format!("扫描失败 · {e}"),
        };
    }
    fn layout(&mut self, [w, h]: [f32; 2]) {
        self.widgets = Widgets::new();
        self.actions.clear();
        let width = (w - 16.).clamp(1., 320.);
        let count = (((h - 12.) / 24.).floor() as usize)
            .saturating_sub(3)
            .clamp(1, 7);
        self.page_size = count;
        let step = 24f32.min(h / (count + 3) as f32);
        let x = (w - width) * 0.5;
        let y = (h - step * (count + 3) as f32) * 0.5;
        let n = self.rows.len();
        let page = self.offset.min(n.saturating_sub(1)) / count;
        self.offset = page * count;
        let mut add =
            |line: usize, col: usize, total: usize, label: String, action: Option<Action>| {
                let cw = width / total as f32;
                let mut b = Button::new(
                    [
                        x + cw * col as f32,
                        y + step * line as f32,
                        (cw - 2.).max(1.),
                        (step - 2.).max(1.),
                    ],
                    Text::literal(label),
                );
                b.active = action.is_some();
                let id = self.widgets.add_button(b);
                if let Some(a) = action {
                    self.actions.push((id, a))
                }
            };
        add(
            0,
            0,
            1,
            format!(
                "{}  {}/{}",
                self.message,
                page + 1,
                n.max(1).div_ceil(count)
            ),
            None,
        );
        if self.preview.is_some() {
            for (i, (label, a)) in [
                ("左转", Action::Left),
                ("右转", Action::Right),
                ("缩小", Action::Out),
                ("放大", Action::In),
            ]
            .into_iter()
            .enumerate()
            {
                add(count + 1, i, 4, label.into(), Some(a));
            }
            add(count + 2, 0, 2, "返回".into(), Some(Action::Back));
            add(count + 2, 1, 2, "应用".into(), Some(Action::Apply));
            return;
        }
        for (i, r) in self.rows.iter().enumerate().skip(self.offset).take(count) {
            let label = if self.selected.as_ref() == Some(&r.id) {
                format!("✓ {}", r.label)
            } else {
                r.label.clone()
            };
            add(i - self.offset + 1, 0, 1, label, Some(Action::Choose(i)));
        }
        add(
            count + 1,
            0,
            3,
            "上一页".into(),
            (page > 0).then_some(Action::Prev),
        );
        add(count + 1, 1, 3, "刷新".into(), Some(Action::Refresh));
        add(
            count + 1,
            2,
            3,
            "下一页".into(),
            (self.offset + count < n).then_some(Action::Next),
        );
        add(count + 2, 0, 3, "恢复默认".into(), Some(Action::Default));
        add(
            count + 2,
            1,
            3,
            "导入目录".into(),
            (self.dir == "models" && !self.importing).then_some(Action::Import),
        );
        add(count + 2, 2, 3, "取消".into(), Some(Action::Close));
    }
    pub fn render(&mut self, host: &dyn ClientHost, e: &mut ScreenRenderPostEvent<'_>) {
        if self.closed || host.mod_screen() != Some(self.namespace.as_str()) {
            return;
        }
        let size = e.draw.size();
        self.layout(size);
        e.draw.fill([0., 0., size[0], size[1]], 0x99000000);
        if self.preview.is_some() && self.uploaded {
            let step = 24f32.min(size[1] / (self.page_size + 3) as f32);
            let side = (step * self.page_size as f32).min(size[0]).min(168.);
            let _ = e.draw.sprite(
                &format!("{}:local/preview", self.namespace),
                [0., 0., 128., 128.],
                [
                    (size[0] - side) * 0.5,
                    (size[1] - side) * 0.5 - step * 0.5,
                    side,
                    side,
                ],
                None,
            );
        }
        let _ = self.widgets.draw(&mut *e.draw, host, e.screen.mouse);
    }
    pub fn press(
        &mut self,
        host: &dyn ClientHost,
        e: &mut ScreenMouseButtonPressedPreEvent<'_>,
    ) -> Flow {
        if self.closed || host.mod_screen() != Some(self.namespace.as_str()) {
            return Flow::Continue;
        }
        if self.pending.is_none() {
            if let Outcome::Pressed(id) =
                self.widgets
                    .mouse_pressed(host, e.screen.mouse, e.button, e.modifiers)
            {
                self.pending = self.actions.iter().find(|(k, _)| *k == id).map(|(_, a)| *a);
            }
        }
        Flow::Cancel
    }
    fn choose(
        &self,
        host: &mut dyn ClientHost,
        cache: &mut EntitySkins,
        index: usize,
        pack: Pack,
    ) -> Result<()> {
        let r = self.rows.get(index).ok_or("选项已失效")?;
        let files = host.data_files();
        let fresh = !cache.entries.contains_key(&r.id);
        pack.install(cache, host, r.id.clone())?;
        let result = persist(cache, files, &self.world, self.uuid, Some(&r.id));
        if result.is_err() && fresh && !cache.world_choices().values().any(|id| id == &r.id) {
            cache.unload(host, &r.id);
        }
        result
    }
    fn texture(&self) -> Identifier {
        Identifier::from_parts(&self.namespace, "local/preview").unwrap()
    }
    pub fn dispose(&mut self, host: &mut dyn ClientHost) {
        if self.uploaded {
            let _ = host.free_dynamic_texture(&self.texture());
            self.uploaded = false;
        }
        self.preview = None;
    }
    /// Returns true when closed. Pass the active world key every tick.
    pub fn tick(
        &mut self,
        host: &mut dyn ClientHost,
        cache: &mut EntitySkins,
        world: &str,
        roots: &[&str],
    ) -> bool {
        if self.closed || host.mod_screen() != Some(self.namespace.as_str()) {
            self.dispose(host);
            self.closed = true;
            return true;
        }
        if self.world != world {
            self.dispose(host);
            self.pending = Some(Action::Close)
        }
        if self.importing && self.world == world {
            match host.data_file_import(&self.namespace) {
                mod_api::DataFileImport::Done { copied } => {
                    self.importing = false;
                    self.refresh(host.data_files());
                    if copied == 0 {
                        self.message = "已取消导入".into()
                    }
                }
                mod_api::DataFileImport::Picking => return false,
                _ => {
                    self.importing = false;
                    self.message = "导入失败 · 检查目录与大小".into()
                }
            }
            self.pending = None;
            self.actions.clear();
            return false;
        }
        let id = self.texture();
        if let Some(p) = self.preview.as_mut() {
            if let Err(e) = p.update(host, &id, self.uploaded) {
                self.message = e;
                self.dispose(host);
                self.pending = None;
                self.actions.clear();
                return false;
            }
            self.uploaded = true;
        }
        let Some(a) = self.pending.take() else {
            return false;
        };
        self.actions.clear();
        let result = match a {
            Action::Close => Ok(()),
            Action::Refresh => {
                self.refresh(host.data_files());
                return false;
            }
            Action::Prev => {
                self.offset = self.offset.saturating_sub(1);
                return false;
            }
            Action::Next => {
                self.offset += self.page_size;
                return false;
            }
            Action::Default => persist(cache, host.data_files(), world, self.uuid, None),
            Action::Import => {
                self.importing = host.pick_data_files(&self.namespace, &["ysmfolder".into()]);
                self.message = if self.importing {
                    "请选择含 ysm.json 的目录"
                } else {
                    "目录选择器不可用"
                }
                .into();
                return false;
            }
            Action::Choose(i) => {
                if let Some(r) = self.rows.get(i) {
                    match Pack::load(host.data_files(), &r.dir, r.texture, roots) {
                        Ok(pack) => {
                            self.message = r.label.clone();
                            self.preview = Some(Preview::new(i, pack, host.millis()))
                        }
                        Err(e) => self.message = format!("无法预览 · {e}"),
                    }
                }
                return false;
            }
            Action::Back => {
                self.dispose(host);
                self.message = "选择模型".into();
                return false;
            }
            Action::Left | Action::Right | Action::In | Action::Out => {
                if let Some(p) = self.preview.as_mut() {
                    match a {
                        Action::Left => p.angle -= 0.45,
                        Action::Right => p.angle += 0.45,
                        Action::In => p.zoom = (p.zoom + 0.2).min(2.),
                        _ => p.zoom = (p.zoom - 0.2).max(0.4),
                    }
                    p.dirty = true;
                }
                return false;
            }
            Action::Apply => {
                let Some((i, pack)) = self.preview.take().map(|p| (p.index, p.pack)) else {
                    return false;
                };
                self.dispose(host);
                self.choose(host, cache, i, pack)
            }
        };
        match result {
            Ok(()) => {
                if matches!(a, Action::Default | Action::Apply) {
                    if let Some(old) = self.selected.as_ref() {
                        if old.namespace() == self.namespace
                            && old.path().starts_with("local/p")
                            && !cache.world_choices().values().any(|id| id == old)
                        {
                            cache.unload(host, old);
                        }
                    }
                }
                self.closed = true;
                self.dispose(host);
                host.mod_screen_close(&self.namespace);
                true
            }
            Err(e) => {
                self.message = format!("未应用 · {e}");
                false
            }
        }
    }
}
/// Load only the selected resources after restore_world. Missing packs retain their saved IDs.
pub fn reload_selected(
    host: &mut dyn ClientHost,
    cache: &mut EntitySkins,
    namespace: &str,
    dir: &str,
    roots: &[&str],
) -> Result<Vec<String>> {
    let files = host.data_files();
    let (rows, skipped) = scan(files, namespace, dir)?;
    let mut errors = vec![];
    if skipped > 0 {
        errors.push(format!("跳过 {skipped} 个包"))
    }
    let mut needed: BTreeSet<_> = cache
        .world_choices()
        .values()
        .filter(|id| id.namespace() == namespace && id.path().starts_with("local/p"))
        .cloned()
        .collect();
    for r in rows {
        if needed.remove(&r.id) {
            if let Err(e) = Pack::load(files, &r.dir, r.texture, roots)
                .and_then(|p| p.install(cache, host, r.id))
            {
                errors.push(format!("{}: {e}", r.label))
            }
        }
    }
    errors.extend(needed.iter().map(|id| format!("未找到 {id}")));
    Ok(errors)
}

#[cfg(test)]
mod tests {
    use super::super::tests::Disk;
    use super::*;
    use mod_api::KeptModel;
    #[test]
    fn scan_and_save_independent_choices() {
        let d = Disk::default();
        d.write(
            &path("fox", "ysm.json").unwrap(),
            br#"{"files":{"player":{"texture":["red.png","snow.png"]}}}"#,
        )
        .unwrap();
        let (rows, n) = scan(&d, "maid", "fox").unwrap();
        assert_eq!((rows.len(), n), (2, 0));
        assert_ne!(rows[0].id, rows[1].id);
        let mut c = EntitySkins::new(&rows[0].id);
        for (i, r) in rows.iter().enumerate() {
            c.publish(r.id.clone(), r.id.clone(), KeptModel::new(1, 1));
            persist(&mut c, &d, "w", i as u128 + 1, Some(&r.id)).unwrap();
        }
        assert!(persist(&mut c, &d, "../bad", 1, None).is_err());
        assert_eq!(c.selected(1), Some(&rows[0].id));
        persist(&mut c, &d, "w", 1, None).unwrap();
        let mut reloaded = EntitySkins::new(&rows[0].id);
        assert_eq!(reloaded.restore_world(&d, "w").unwrap(), 1);
        assert_eq!(reloaded.selected(2), Some(&rows[1].id));
        assert_eq!(reloaded.selected(1), None);
        d.write(&path("fox", "ysm.json").unwrap(), b"{").unwrap();
        assert_eq!(scan(&d, "maid", "fox").unwrap().1, 1);
    }
    #[test]
    fn page_actions_follow_resize() {
        let mut p = Picker::new("maid", "models", "world", 1, None);
        p.rows = (0..14)
            .map(|i| row("maid", "fox", i, "a.png").unwrap())
            .collect();
        p.layout([320., 144.]);
        assert_eq!(p.page_size, 2);
        assert!(p.actions.iter().any(|(_, a)| *a == Action::Next));
        assert!(!p.actions.iter().any(|(_, a)| *a == Action::Prev));
        p.offset = 13;
        p.layout([480., 300.]);
        assert!(p.actions.iter().any(|(_, a)| *a == Action::Choose(13)));
        assert!(!p.actions.iter().any(|(_, a)| *a == Action::Next));
        assert!(p.actions.iter().any(|(_, a)| *a == Action::Prev));
    }
}
