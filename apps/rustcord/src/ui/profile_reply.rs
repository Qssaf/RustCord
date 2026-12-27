//! Discord's small "Reply to …'s status" window under a status, avatar or
//! activity on someone's profile (web module 804329). What you write goes to
//! your DM with them under a quote of it, and you stay where you are.

use super::profile::ReplySource;
use crate::app::RustCord;
use crate::style::{icon, overlay, POPOUT_SHADOW};
use discord::model::{channel_kind, Activity, Id, User};
use eframe::egui::{self, pos2, vec2, FontId, Frame, Key, Margin, Order, Rect, Stroke, TextEdit, Ui};

/// 300 px inside 16 px of padding, as in Discord's CSS.
const INNER: f32 = 300.0;
const PAD: f32 = 16.0;
const BOX: f32 = 88.0;
const TALLEST: f32 = 200.0;
const GAP: f32 = 6.0;

/// The profile it was opened on: it goes away with it.
#[derive(Clone, Copy, PartialEq)]
pub enum Host {
    Card,
    Full,
    /// The panel beside this DM.
    Panel(Id),
}

pub struct ProfileReply {
    host: Host,
    user: User,
    guild: Option<Id>,
    source: ReplySource,
    /// The status it quotes.
    details: String,
    /// The bubble, avatar or activity it hangs under.
    target: Rect,
    /// The middle of the card, or of the target in the full profile.
    middle: f32,
    pub text: String,
    opened: u64,
    /// The pass its emoji picker closed in with an emoji.
    pub picked: u64,
    /// Where it was last drawn.
    rect: Rect,
}

pub fn text_id() -> egui::Id {
    egui::Id::new("profile_reply_text")
}

/// A custom status as Discord quotes it: its emoji (a server's own as code,
/// by its name), then its text.
pub(super) fn quoted_status(status: &Activity) -> String {
    let emoji = status.emoji.as_ref().and_then(|e| {
        let name = e.name.as_deref().filter(|n| !n.is_empty())?;
        Some(if e.id.is_some() { format!("`:{name}:`") } else { name.to_string() })
    });
    let words = status.state.as_deref().filter(|s| !s.is_empty());
    [emoji.as_deref(), words].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// Its top-left corner: under the target, or over it where the window ends.
fn place(target: Rect, middle: f32, size: egui::Vec2, screen: Rect) -> egui::Pos2 {
    let x = (middle - size.x / 2.0).min(screen.right() - size.x - 8.0).max(screen.left() + 8.0);
    let below = target.bottom() + GAP;
    let y = if below + size.y > screen.bottom() - 8.0 { (target.top() - GAP - size.y).max(screen.top() + 8.0) } else { below };
    pos2(x, y)
}

impl RustCord {
    pub(super) fn status_details(&self, user: Id) -> String {
        self.store.presences.get(&user).and_then(|p| p.custom_status()).map(quoted_status).unwrap_or_default()
    }

    pub(super) fn open_profile_reply(&mut self, host: Host, user: &User, guild: Option<Id>, source: ReplySource, target: Rect, middle: f32) {
        let details = if source == ReplySource::Status { self.status_details(user.id) } else { String::new() };
        self.emoji_picker = None;
        self.profile_reply = Some(ProfileReply { host, user: user.clone(), guild, source, details, target, middle, text: String::new(), opened: self.ctx.cumulative_pass_nr(), picked: 0, rect: Rect::NOTHING });
        self.ctx.request_repaint();
    }

    /// Whether the pointer is on it, or on the emoji picker opened from it: a
    /// click there leaves the profile under it open.
    pub(super) fn on_profile_reply(&self, ctx: &egui::Context) -> bool {
        self.profile_reply.as_ref().is_some_and(|r| self.reply_emoji_open() || r.picked == ctx.cumulative_pass_nr() || ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| r.rect.contains(p)))
    }

    fn reply_emoji_open(&self) -> bool {
        self.emoji_picker.as_ref().is_some_and(|p| matches!(p.target, crate::features::PickerTarget::ProfileReply))
    }

    pub(super) fn profile_reply_ui(&mut self, ctx: &egui::Context) {
        let Some(mut r) = self.profile_reply.take() else { return };
        let there = match r.host {
            Host::Card => self.profile.as_ref().is_some_and(|p| p.user.id == r.user.id),
            Host::Full => self.full_profile.as_ref().is_some_and(|p| p.user.id == r.user.id),
            Host::Panel(dm) => self.current_channel == Some(dm) && self.prefs.show_dm_profile,
        };
        // (A reply to a status that changed meanwhile would quote another one.)
        if !there || r.source == ReplySource::Status && self.status_details(r.user.id) != r.details {
            if self.reply_emoji_open() {
                self.emoji_picker = None;
            }
            return;
        }
        let t = self.theme.clone();
        let name = self.store.name_in(r.guild, None, &r.user);
        let hint = match r.source {
            ReplySource::Status => crate::i18n::trf("Reply to {username}'s status", &[("username", &name)]),
            ReplySource::Activity => crate::i18n::trf("Reply to {username}'s activity", &[("username", &name)]),
            ReplySource::Avatar => crate::i18n::trf("Reply to {username}'s avatar", &[("username", &name)]),
        };
        // (Once the click that opened it is over: egui takes the focus from
        // whatever isn't under a click.)
        if (r.opened + 1..=r.opened + 2).contains(&ctx.cumulative_pass_nr()) {
            ctx.memory_mut(|m| m.request_focus(text_id()));
            ctx.request_repaint();
        }
        let focused = ctx.memory(|m| m.has_focus(text_id()));
        let send = focused && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
        let size = if r.rect.is_positive() { r.rect.size() } else { vec2(INNER + 2.0 * PAD, BOX + 2.0 * PAD) };
        let mut emoji = None;
        let area = egui::Area::new(egui::Id::new("profile_reply")).order(Order::Foreground).fixed_pos(place(r.target, r.middle, size, ctx.screen_rect())).show(ctx, |ui| {
            if !self.reply_emoji_open() {
                ui.ctx().move_to_top(ui.layer_id());
            }
            Frame::none().fill(t.bg_secondary_alt).rounding(8.0).stroke(Stroke::new(1.0_f32, t.border_subtle)).shadow(POPOUT_SHADOW).inner_margin(PAD).show(ui, |ui| {
                emoji = reply_box(ui, &t, &mut r.text, &hint);
            });
        });
        r.rect = area.response.rect;
        if let Some(at) = emoji {
            if self.reply_emoji_open() {
                self.emoji_picker = None;
            } else {
                self.open_emoji_picker(crate::features::PickerTarget::ProfileReply, at);
            }
        }
        let written = r.text.trim();
        if send && !written.is_empty() {
            let dm = self.store.channels.private().find(|c| c.kind == channel_kind::DM && c.recipients.first().is_some_and(|u| u.id == r.user.id)).map(|c| c.id);
            let words = self.expand_shortcodes(&self.convert_emoticons(written), dm.unwrap_or(Id(0)));
            self.status_interaction(r.user.id, r.source, &r.details, true, &words);
            return;
        }
        let elsewhere = area.response.clicked_elsewhere() && ctx.cumulative_pass_nr() > r.opened + 1;
        if !self.reply_emoji_open() && r.picked != ctx.cumulative_pass_nr() && (elsewhere || ctx.input(|i| i.key_pressed(Key::Escape))) {
            return;
        }
        self.profile_reply = Some(r);
    }
}

/// The text box with its emoji button; where a picker goes once that's clicked.
fn reply_box(ui: &mut Ui, t: &crate::style::Theme, text: &mut String, hint: &str) -> Option<egui::Pos2> {
    let mut emoji = None;
    let frame = Frame::none().fill(t.input_bg).rounding(8.0).inner_margin(Margin { left: 12.0, right: 6.0, top: 6.0, bottom: 6.0 });
    frame.show(ui, |ui| {
        ui.set_width(INNER - 18.0);
        ui.set_min_height(BOX - 12.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.horizontal_top(|ui| {
            let room = ui.available_width() - 36.0;
            ui.vertical(|ui| {
                ui.set_width(room);
                ui.add_space(6.0);
                crate::ui::scroll::vertical().id_salt("profile_reply_scroll").max_height(TALLEST).show(ui, |ui| {
                    let r = ui.add(
                        TextEdit::multiline(text)
                            .id(text_id())
                            .frame(false)
                            .margin(Margin::ZERO)
                            .desired_rows(3)
                            .desired_width(room)
                            .font(FontId::proportional(14.0))
                            .text_color(t.text_normal)
                            .hint_text(egui::RichText::new(hint).size(14.0).color(t.text_muted)),
                    );
                    super::a11y(&r, egui::WidgetType::TextEdit, hint);
                });
            });
            let (b, _) = ui.allocate_exact_size(vec2(32.0, 32.0), egui::Sense::hover());
            let r = ui.interact(b, egui::Id::new("profile_reply_emoji"), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(crate::i18n::tr("Select emoji"));
            if r.hovered() {
                ui.painter().rect_filled(b, 8.0, overlay(0.12));
            }
            super::paint_icon(ui.painter(), Rect::from_center_size(b.center(), vec2(20.0, 20.0)), icon::EMOJI, if r.hovered() { t.interactive_hover } else { t.interactive_normal });
            if r.clicked() {
                emoji = Some(b.left_bottom() + vec2(0.0, 6.0));
            }
        });
    });
    emoji
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quoted_status_keeps_its_emoji() {
        let status = |v: serde_json::Value| quoted_status(&serde_json::from_value::<Activity>(v).unwrap());
        assert_eq!(status(serde_json::json!({ "type": 4, "name": "Custom Status", "state": "rewriting it in Rust", "emoji": { "name": "🦀" } })), "🦀 rewriting it in Rust");
        assert_eq!(status(serde_json::json!({ "type": 4, "name": "Custom Status", "state": "hi", "emoji": { "name": "blob", "id": "123" } })), "`:blob:` hi");
        assert_eq!(status(serde_json::json!({ "type": 4, "name": "Custom Status", "emoji": { "name": "🔥" } })), "🔥");
        assert_eq!(status(serde_json::json!({ "type": 4, "name": "Custom Status", "state": "just words" })), "just words");
    }

    #[test]
    fn it_hangs_under_its_target_and_stays_in_the_window() {
        let screen = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 700.0));
        let size = vec2(332.0, 120.0);
        let at = |target: Rect, middle: f32| place(target, middle, size, screen);
        let bubble = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), vec2(150.0, 36.0));
        // The card is 300 px wide: the window stands out 16 px either side.
        assert_eq!(at(bubble(506.0, 200.0), 550.0), pos2(384.0, 242.0));
        assert_eq!(at(bubble(806.0, 200.0), 850.0), pos2(660.0, 242.0), "not past the right edge");
        assert_eq!(at(bubble(506.0, 600.0), 550.0), pos2(384.0, 474.0), "no room below: above it");
    }
}
