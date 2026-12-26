// game-module-cfg: feature = "friends"
//! The menu owns the sharing lifetime. Only the integrated server chooses a port.
use super::{Game, Screen, lan::LanSettings};
use horizon_client::{Result, hud::HudBatch, text::Text, ui, widgets};
use hzr_p2p::{Room, Status};
use std::time::{Duration, Instant};
use winit::keyboard::KeyCode;

pub const TITLE: &str = "邀请好友联机";
pub const HELP: &[&str] = &[];
pub fn title() -> String {
    TITLE.into()
}
pub(super) struct Sharing {
    room: Room,
    port: u16,
    opened: bool,
    copied: Option<Instant>,
    page: usize,
    announced: Vec<u64>,
}
#[derive(Clone, Copy)]
enum Action {
    Start,
    Copy,
    Share,
    Close,
    Accept(u64),
    Remove(u64),
    Next,
    Done,
}
struct Button {
    rect: [f32; 4],
    text: &'static str,
    action: Action,
}
struct Layout {
    buttons: Vec<Button>,
    lines: Vec<(f32, String)>,
}

impl Game<'_> {
    pub(super) fn friends_shown(&self) -> bool {
        self.title.is_none() && self.integrated.is_some() && !self.options.developer_single_player
    }
    fn direct_start(&mut self) -> Result<()> {
        if self.friends.is_some() || !self.friends_shown() {
            return Ok(());
        }
        let opened = self.lan_port().is_none();
        let port = if let Some(port) = self.lan_port() {
            port
        } else {
            let settings = LanSettings {
                port: 0,
                guest_commands: false,
                force_game_mode: true,
            };
            self.integrated
                .as_ref()
                .ok_or("请先打开单人世界")?
                .call(move |g| g.publish_bound(settings, true))
                .ok_or(super::integrated::NO_ANSWER)??
        };
        self.friends = Some(Sharing {
            room: Room::create(port, horizon_client::net::direct_version()),
            port,
            opened,
            copied: None,
            page: 0,
            announced: Vec::new(),
        });
        Ok(())
    }
    pub(super) fn friends_lan_closed(&mut self) {
        self.friends = None;
    }
    fn direct_stop(&mut self) {
        if let Some(s) = self.friends.take() {
            let close = s.opened && self.lan_port() == Some(s.port);
            drop(s);
            if close {
                self.lan_close(false)
            }
        }
    }
    pub(super) fn tick_friends(&mut self) {
        let Some(s) = self.friends.as_ref() else {
            return;
        };
        if self.lan_port() != Some(s.port) || !self.friends_shown() {
            self.friends_lan_closed();
            return;
        }
        let state = s.room.status();
        if state.closed {
            self.direct_stop();
            self.direct_notice = state.notice.to_owned();
            self.system_message(Text::literal(state.notice));
            return;
        }
        if let Some(s) = self.friends.as_mut() {
            s.announced.retain(|id| state.members.contains_key(id));
            let mut requests = Vec::new();
            for (&id, player) in &state.members {
                if !s.announced.contains(&id) {
                    s.announced.push(id);
                    requests.push(format!("{} 申请加入，请在暂停菜单中确认", player.name));
                }
            }
            for message in requests {
                self.system_message(Text::literal(message));
            }
        }
    }
    fn direct_layout(&self, (w, h): (f32, f32)) -> Layout {
        let width = (w - 16.).min(304.);
        let x = ((w - width) / 2.).floor();
        let mut lines = vec![
            (
                9.,
                format!(
                    "{} · {}",
                    TITLE,
                    self.level.name.chars().take(18).collect::<String>()
                ),
            ),
            (25., "仅限 P2P 直连，获准加入的玩家可见你的网络地址".into()),
        ];
        let mut buttons = Vec::new();
        let mut row = |y: f32, items: &[(&'static str, Action)]| {
            let n = items.len() as f32;
            let size = ((width + 4.) / n).floor() - 4.;
            for (i, &(text, action)) in items.iter().enumerate() {
                buttons.push(Button {
                    rect: [x + i as f32 * (size + 4.), y, size, 20.],
                    text,
                    action,
                })
            }
        };
        if let Some(s) = &self.friends {
            let Status {
                members,
                code,
                notice,
                ..
            } = s.room.status();
            let count = 1 + members.values().filter(|p| p.connected).count();
            lines.push((
                42.,
                format!(
                    "邀请码  {}    ·    直连人数 {count}",
                    code.as_deref().unwrap_or("------")
                ),
            ));
            let copied = s
                .copied
                .is_some_and(|t| t.elapsed() < Duration::from_secs(2));
            if code.is_some() {
                row(
                    57.,
                    &[
                        (
                            if copied {
                                "已复制"
                            } else {
                                "复制邀请码"
                            },
                            Action::Copy,
                        ),
                        ("分享", Action::Share),
                        ("关闭房间", Action::Close),
                    ],
                )
            } else {
                row(57., &[("关闭房间", Action::Close)])
            }
            if !members.is_empty() {
                let page = s.page % members.len();
                let (&id, p) = members.iter().nth(page).unwrap();
                lines.push((
                    86.,
                    format!("{}/{}   {} · {}", page + 1, members.len(), p.name, p.state),
                ));
                let mut actions = vec![];
                if p.state == "申请加入" {
                    actions.push(("同意", Action::Accept(id)));
                    actions.push(("拒绝", Action::Remove(id)))
                } else {
                    actions.push((
                        if p.connected {
                            "踢出"
                        } else {
                            "取消连接"
                        },
                        Action::Remove(id),
                    ))
                }
                if members.len() > 1 {
                    actions.push(("下一位", Action::Next))
                }
                row(102., &actions);
            } else {
                lines.push((88., "暂无加入申请".into()))
            }
            if !notice.is_empty() {
                lines.push((130., notice.into()))
            }
        } else {
            lines.push((49., "仅同意你认识的玩家。申请昵称由对方填写。".into()));
            if self.lan_port().is_some() {
                lines.push((62., "当前已开放局域网，关闭房间后仍保持开放".into()))
            }
            row(81., &[("创建房间", Action::Start)]);
            lines.push((111., self.direct_notice.clone()));
        }
        row(h - 26., &[("返回", Action::Done)]);
        Layout { buttons, lines }
    }
    pub(super) fn draw_friends_screen(&mut self, batch: &mut HudBatch) {
        self.tick_friends();
        let (w, h) = (batch.width, batch.height);
        let layout = self.direct_layout((w, h));
        widgets::begin_screen(|| widgets::ScreenInfo::new("friends", TITLE));
        ui::menu_background(batch, &self.gui.atlas, 0., 0., w, h, true);
        self.draw_screen_phase(batch, horizon_client::screen_draw::RenderPhase::Background);
        let atlas = &self.gui.atlas;
        for (y, mut line) in layout.lines {
            while HudBatch::text_width(atlas, &line) > w - 8. && !line.is_empty() {
                line.pop();
            }
            let x = ((w - HudBatch::text_width(atlas, &line)) / 2.).floor();
            batch.text(atlas, &line, x, y, u32::MAX, true);
        }
        for (i, b) in layout.buttons.iter().enumerate() {
            let [x, y, bw, bh] = b.rect;
            let hover = ui::hovered(self.cursor.pixel(), x, y, bw, bh) || self.direct_focus == Some(i);
            ui::button(
                batch,
                atlas,
                x,
                y,
                bw,
                bh,
                &Text::literal(b.text),
                true,
                hover,
            );
        }
        self.draw_screen_phase(batch, horizon_client::screen_draw::RenderPhase::Foreground);
    }
    pub(super) fn friends_screen_click(&mut self) {
        let layout = self.direct_layout(self.gui_size());
        for b in layout.buttons {
            let [x, y, w, h] = b.rect;
            if ui::hovered(self.cursor.input(), x, y, w, h) {
                self.direct_action(b.action);
                break;
            }
        }
    }
    pub(super) fn direct_key(&mut self, key: KeyCode) -> bool {
        let buttons = self.direct_layout(self.gui_size()).buttons;
        let n = buttons.len();
        match key {
            KeyCode::ArrowUp | KeyCode::ArrowLeft => {
                self.direct_focus = Some((self.direct_focus.unwrap_or(0) + n - 1) % n)
            }
            KeyCode::Tab | KeyCode::ArrowDown | KeyCode::ArrowRight => {
                self.direct_focus = Some(self.direct_focus.map_or(0, |i| (i + 1) % n))
            }
            KeyCode::Enter | KeyCode::Space | KeyCode::NumpadEnter => {
                if let Some(b) = self.direct_focus.and_then(|i| buttons.get(i)) {
                    self.direct_action(b.action)
                }
            }
            _ => return false,
        }
        true
    }
    fn direct_action(&mut self, action: Action) {
        self.audio.play_button_click();
        self.direct_focus = None;
        match action {
            Action::Start => {
                self.direct_notice.clear();
                if let Err(e) = self.direct_start() {
                    self.direct_notice = e.to_string()
                }
            }
            Action::Close => self.direct_stop(),
            Action::Done => self.set_screen(Screen::Paused),
            _ => {
                if let Some(s) = &mut self.friends {
                    match action {
                        Action::Copy | Action::Share => {
                            if let Some(code) = s.room.status().code {
                                let share = matches!(action, Action::Share);
                                hzr_p2p::invite_action(&code, share);
                                if !share {
                                    s.copied = Some(Instant::now())
                                }
                            }
                        }
                        Action::Next => s.page = s.page.wrapping_add(1),
                        Action::Accept(id) => {
                            s.room.approve(id);
                        }
                        Action::Remove(id) => {
                            s.room.remove(id);
                        }
                        _ => (),
                    }
                }
            }
        }
    }
    pub(super) fn friends_control(&mut self, words: &[&str]) -> Result<Option<serde_json::Value>> {
        if words.first() != Some(&"friends") {
            return Ok(None);
        }
        Ok(Some(serde_json::json!({"sharing":self.friends.is_some()})))
    }
}
