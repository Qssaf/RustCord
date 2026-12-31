//! User Settings → Profiles, laid out like Discord's: "Main Profile" and
//! "Per-server Profiles" at the top, what the profile says and how it looks
//! on the left, and on the right the profile card as it will be, which stays
//! in view as you scroll. (The name and pronouns can be edited on it too.)
//!
//! Save sends what Discord web's editor sends (read 2026-12-11), one request
//! after the other and only what changed: name, picture, decoration,
//! nameplate and name style to `PATCH /users/@me` (a server's to
//! `PATCH /guilds/{id}/members/@me`); pronouns, bio, banner, theme and profile
//! effect to `PATCH /users/@me/profile` (`/guilds/{id}/profile/@me`); then a
//! new server tag to `PUT /users/@me/clan`.

use super::image_crop::Shape;
use super::image_select::ImageSelect;
use crate::app::{CaptchaPrompt, RustCord};
use crate::backend::Command;
use crate::captcha_view::Challenge;
use crate::style::{icon, icon_font, overlay, Theme};
use discord::model::{AvatarDecoration, Collectibles, DisplayNameStyle, Id, Nameplate, PrimaryGuild, ProfileCollectible, ProfileEffectRef, ProfileMeta, User, UserProfile};
use super::colour_picker::{colour_picker, swatch};
use eframe::egui::{self, pos2, vec2, Align2, FontId, Frame, Key, Margin, Order, Rect, RichText, Sense, Stroke, TextEdit, Ui};
use rencord::plugins::fake_profile_themes;
use serde_json::{json, Map, Value};
use std::collections::VecDeque;
use std::sync::Arc;

/// A change to something that can also be taken away: `None` leaves it as it
/// is, `Some(None)` removes it.
type Change<T> = Option<Option<T>>;

/// Discord's collectible item types (`items[].type` of a purchase).
const DECORATION: u64 = 0;
const EFFECT: u64 = 1;
const NAMEPLATE: u64 = 2;
const PROFILE_FRAME: u64 = 3;

/// Where the collectibles you own are listed (Discord web asks the same way).
const OWNED_PATH: &str = "/users/@me/collectibles-purchases?variants_return_style=2";

/// The tag your server tag's answer comes back under (`set_server_tag`).
const TAG_STEP: &str = "set_server_tag";

/// Discord's blurple, a theme or name colour's starting point.
const BRAND: u32 = 0x5865F2;

/// How wide the page's left column is.
const FORM_W: f32 = 264.0;

/// The main profile's bio placeholders: Discord shows one of them, picked
/// at random.
const BIO_PROMPTS: [&str; 10] = [
    "Describe yourself in a haiku",
    "Describe yourself like a game character",
    "Tell us a bit about you",
    "Share a fun fact about yourself",
    "Describe yourself in three emoji",
    "Your life in one sentence",
    "What's your villain origin story?",
    "Write a brief intro",
    "Your vibe — chaotic, calm, or somewhere in between?",
    "Your vibe in five words",
];

/// A picture chosen from a file.
#[derive(Clone, Debug, Default)]
pub struct Picture {
    /// The `data:` URI Discord is sent.
    pub(super) data: Arc<str>,
    /// Its name in egui's image cache, which the preview draws it by.
    pub(super) uri: String,
    /// The recent avatar it is, worn by its id instead of being sent again.
    recent: Option<Id>,
    /// The MD5 of the file as it was picked, before any cropping.
    sum: String,
    /// What a new avatar is called under Recent Avatars.
    description: Option<String>,
}

/// (Every pick has a name of its own: comparing names spares comparing the
/// pictures themselves.)
impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.uri == other.uri
    }
}

/// A collectible worn on the profile: an avatar decoration, profile effect,
/// frame or nameplate.
#[derive(Clone, Debug, Default)]
pub struct Cosmetic {
    sku: Id,
    asset: String,
    palette: Option<String>,
}

/// (The same shop item is the same cosmetic.)
impl PartialEq for Cosmetic {
    fn eq(&self, other: &Self) -> bool {
        self.sku == other.sku
    }
}

/// A collectible you own, as a picker's tile shows it.
struct Owned {
    kind: u64,
    name: String,
    item: Cosmetic,
    /// The tile's picture: a decoration's still or an effect's thumbnail.
    picture: Option<String>,
    /// Someone wearing the nameplate, to draw it by.
    plate: Option<User>,
}

/// How the profile will look once saved. It starts as the profile is now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    /// The display name, or on a server the nickname.
    pub name: String,
    pub pronouns: String,
    pub bio: String,
    theme: Option<[u32; 2]>,
    style: Option<DisplayNameStyle>,
    avatar: Change<Picture>,
    banner: Change<Picture>,
    decoration: Option<Cosmetic>,
    effect: Option<Cosmetic>,
    frame: Option<Cosmetic>,
    nameplate: Option<Cosmetic>,
    /// The server whose tag you wear.
    tag: Option<Id>,
}

/// The card as it will look once the draft is saved, built again only when
/// the draft changes.
struct Preview {
    /// The draft it shows.
    draft: Draft,
    profile: UserProfile,
    banner: Option<String>,
    avatar: String,
    /// The decoration tile's picture.
    decoration: Option<String>,
    /// The effect tile's picture, and the answer it's read from until known.
    effect_thumbnail: Option<String>,
    effect_product: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tile {
    Nameplate,
    Avatar,
    Decoration,
    NameStyle,
    Primary,
    Accent,
    Banner,
    Effect,
    Frame,
}

/// One request of a save.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// `PATCH` `path` with `body`, answered under `tag`; `sum` is its new
    /// picture's.
    Patch { tag: &'static str, path: String, body: Value, sum: Option<String> },
    /// Wear this server's tag (or none).
    Tag(Option<Id>),
}

impl Step {
    fn tag(&self) -> &'static str {
        match self {
            Step::Patch { tag, .. } => tag,
            Step::Tag(_) => TAG_STEP,
        }
    }
}

/// The page's state, kept until it's saved or reset.
#[derive(Default)]
pub struct ProfileEditor {
    /// The server whose profile is being edited (`None`: Main Profile).
    pub guild: Option<Id>,
    /// Whose draft this is: (you, server), once its profile has arrived.
    key: Option<(Id, Option<Id>)>,
    pub draft: Draft,
    original: Draft,
    preview: Option<Preview>,
    /// The pass the page was last drawn in: shown again after a while, it
    /// reads the profile afresh.
    drawn: u64,
    /// The open tile's popup: which, the tile's place, and the pass it opened in.
    picker: Option<(Tile, Rect, u64)>,
    /// The "Select an Image" window.
    pub(crate) window: Option<Box<ImageSelect>>,
    /// When the recent avatars were last asked for.
    pub(super) recent_at: Option<std::time::Instant>,
    /// Which of [`BIO_PROMPTS`] the bio box shows.
    prompt: usize,
    /// The collectibles you own, read once per opening of Settings.
    owned: Option<Result<Vec<Owned>, String>>,
    /// The pictures put in egui's image cache for the preview.
    pictures: Vec<String>,
    /// A save under way: what's left to send, the request waiting for its
    /// answer (and whether a captcha was solved for it), and whether one failed.
    steps: VecDeque<Step>,
    sending: Option<Step>,
    solved: bool,
    failed: bool,
}

impl ProfileEditor {
    /// Something was bought: your collectibles are read again.
    pub(super) fn forget_owned(&mut self) {
        self.owned = None;
    }

    pub fn popup_open(&self) -> bool {
        self.picker.is_some() || self.window.is_some()
    }

    /// Settings closed: the popup goes, and the collectibles are read again
    /// next time.
    pub fn closed(&mut self) {
        self.picker = None;
        self.window = None;
        self.owned = None;
    }

    /// Whether a save is waiting for the answer to `tag`.
    pub fn waits_for(&self, tag: &str) -> bool {
        self.sending.as_ref().is_some_and(|s| s.tag() == tag)
    }

    /// Whether changes wait for Save or Reset, which leaving would lose sight of.
    pub fn waits_for_you(&self) -> bool {
        self.key.is_some() && self.draft != self.original && self.sending.is_none()
    }

    fn unsaved(&self) -> bool {
        self.key.is_some() && (self.draft != self.original || self.sending.is_some())
    }

    /// The bio box's placeholder (in English).
    pub fn bio_hint(&self) -> &'static str {
        match self.guild {
            Some(_) => "Tell this server a bit about yourself",
            None => BIO_PROMPTS[self.prompt % BIO_PROMPTS.len()],
        }
    }
}

/// The text box the bio is typed in.
pub fn bio_id() -> egui::Id {
    egui::Id::new("profile_editor_bio")
}

/// The most characters a bio takes: Discord gives some accounts more.
pub fn bio_limit(apex: &crate::apex::Experiments) -> usize {
    if apex.variant("2026-08-user-bio-max-length") == Some(1) { 300 } else { 190 }
}

/// The bio as it is saved: with `hidden`, the theme's colours end it.
fn full_bio(d: &Draft, hidden: bool) -> String {
    let theme = d.theme.filter(|_| hidden).map(fake_profile_themes::hide).unwrap_or_default();
    format!("{}{theme}", d.bio.trim())
}

/// The requests that save what differs between `was` and `now`, in the order
/// Discord web sends them. With `hidden`, the theme's colours go into the bio
/// (see [`fake_profile_themes`]). `worn` is what the profile wears now: an effect is
/// saved as the whole list with the new effect in place of the old.
fn save_steps(guild: Option<Id>, was: &Draft, now: &Draft, worn: &[ProfileCollectible], hidden: bool) -> VecDeque<Step> {
    let (mut user, mut profile) = (Map::new(), Map::new());
    let sku = |c: &Option<Cosmetic>| json!(c.as_ref().map(|c| c.sku.to_string()));
    // (Names and bios are sent trimmed, as Discord's boxes keep them.)
    if now.name.trim() != was.name.trim() {
        user.insert(if guild.is_some() { "nick" } else { "global_name" }.into(), json!(now.name.trim()));
    }
    match &now.avatar {
        Some(Some(Picture { recent: Some(id), .. })) => {
            user.insert("avatar_id".into(), json!(id.to_string()));
        }
        Some(p) => {
            user.insert("avatar".into(), json!(p.as_ref().map(|p| &*p.data)));
            if let Some(description) = p.as_ref().and_then(|p| p.description.as_deref()) {
                user.insert("avatar_description".into(), json!(description));
            }
        }
        None => {}
    }
    if now.decoration != was.decoration {
        user.insert("avatar_decoration_sku_id".into(), sku(&now.decoration));
    }
    if guild.is_none() && now.nameplate != was.nameplate {
        user.insert("nameplate_sku_id".into(), sku(&now.nameplate));
    }
    if now.style != was.style {
        let s = now.style.as_ref();
        user.insert("display_name_font_id".into(), json!(s.map(|s| s.font_id)));
        user.insert("display_name_effect_id".into(), json!(s.map(|s| s.effect_id)));
        user.insert("display_name_colors".into(), json!(s.map(|s| &s.colors)));
    }
    if let Some(p) = &now.banner {
        profile.insert("banner".into(), json!(p.as_ref().map(|p| &*p.data)));
    }
    let (bio, had) = (full_bio(now, hidden), full_bio(was, hidden));
    if bio != had {
        profile.insert("bio".into(), json!(bio));
    }
    if now.pronouns != was.pronouns {
        profile.insert("pronouns".into(), json!(now.pronouns));
    }
    if now.theme != was.theme && !hidden {
        // (A server's theme goes back to your main one as [null, null].)
        let colours = match (now.theme, guild) {
            (Some(c), _) => json!(c),
            (None, Some(_)) => json!([null, null]),
            (None, None) => Value::Null,
        };
        profile.insert("theme_colors".into(), colours);
    }
    // (The effect and frame are saved as one list: what didn't change stays.)
    let changed: Vec<(u64, &Option<Cosmetic>)> = [(EFFECT, &now.effect, &was.effect), (PROFILE_FRAME, &now.frame, &was.frame)].into_iter().filter(|(_, now, was)| now != was).map(|(kind, now, _)| (kind, now)).collect();
    if !changed.is_empty() {
        let mut ids: Vec<String> = worn.iter().filter(|c| changed.iter().all(|(kind, _)| u64::from(c.kind) != *kind)).map(|c| c.sku_id.to_string()).collect();
        ids.extend(changed.iter().filter_map(|(_, c)| c.as_ref()).map(|c| c.sku.to_string()));
        profile.insert("collectibles_sku_ids".into(), json!(ids));
    }
    let (user_path, profile_path) = match guild {
        Some(g) => (format!("/guilds/{g}/members/@me"), format!("/guilds/{g}/profile/@me")),
        None => ("/users/@me".to_string(), "/users/@me/profile".to_string()),
    };
    let sum = |changed: bool, picture: &Option<Option<Picture>>| picture.as_ref()?.as_ref().filter(|p| changed && p.recent.is_none()).map(|p| p.sum.clone());
    let sums = [sum(user.contains_key("avatar"), &now.avatar), sum(profile.contains_key("banner"), &now.banner)];
    let mut steps: VecDeque<Step> = [("pe:user", user_path, user), ("pe:profile", profile_path, profile)]
        .into_iter()
        .zip(sums)
        .filter(|((_, _, body), _)| !body.is_empty())
        .map(|((tag, path, body), sum)| Step::Patch { tag, path, body: Value::Object(body), sum })
        .collect();
    if now.tag != was.tag {
        steps.push_back(Step::Tag(now.tag));
    }
    steps
}

/// Web's `X-Discord-Original-MD5` for a PATCH that brings a new avatar or
/// banner: the sum of the picked file, named after which picture it is.
fn picture_md5(path: &str, sum: Option<String>) -> Option<(&'static str, String)> {
    let scope = if path.starts_with("/guilds/") { "guild" } else { "default" };
    let picture = if path.ends_with("/profile") || path.contains("/profile/") { "banner" } else { "avatar" };
    sum.map(|sum| (discord::http::ORIGINAL_MD5, format!("user_{scope}_profile_{picture}=\"{sum}\"")))
}

/// `PUT /users/@me/clan`'s body: wear `guild`'s tag, or none.
pub(super) fn server_tag_body(guild: Option<Id>) -> Value {
    match guild {
        Some(g) => json!({ "identity_guild_id": g.to_string(), "identity_enabled": true }),
        None => json!({ "identity_guild_id": Value::Null, "identity_enabled": false }),
    }
}

/// The captcha to show for a refused save, if Discord asked for one and it
/// hasn't been solved for this request already.
fn captcha_for(error: &str, solved: bool) -> Option<Challenge> {
    Challenge::from_error(error).filter(|_| !solved)
}

/// The collectibles in `GET /users/@me/collectibles-purchases` that haven't
/// run out. Bundles and colour variants count as the things in them.
fn owned(purchases: &Value, now: chrono::DateTime<chrono::Utc>) -> Vec<Owned> {
    fn add(product: &Value, out: &mut Vec<Owned>) {
        for variant in product["variants"].as_array().into_iter().flatten() {
            add(variant, out);
        }
        for item in product["items"].as_array().into_iter().flatten() {
            let (Some(kind), Some(sku)) = (item["type"].as_u64(), Id::from_value(&item["sku_id"])) else { continue };
            if out.iter().any(|o| o.item.sku == sku) {
                continue;
            }
            let string = |key: &str| item[key].as_str().filter(|s| !s.is_empty()).map(str::to_string);
            let cosmetic = Cosmetic { sku, asset: string("asset").unwrap_or_default(), palette: string("palette") };
            let (picture, plate) = match kind {
                DECORATION => (super::decoration_uri(&User { avatar_decoration_data: Some(AvatarDecoration { asset: cosmetic.asset.clone(), sku_id: Some(sku) }), ..Default::default() }, false), None),
                EFFECT => (string("thumbnailPreviewSrc"), None),
                NAMEPLATE => (None, Some(wearing(&cosmetic))),
                PROFILE_FRAME => (frame_picture(item, sku), None),
                _ => (None, None),
            };
            out.push(Owned { kind, name: product["name"].as_str().unwrap_or_default().to_string(), item: cosmetic, picture, plate });
        }
    }
    let mut out = Vec::new();
    for product in purchases.as_array().into_iter().flatten() {
        let ran_out = product["expires_at"].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).is_some_and(|at| at < now);
        if !ran_out {
            add(product, &mut out);
        }
    }
    out
}

/// A frame's tile picture: its first layer, standing still.
fn frame_picture(item: &Value, sku: Id) -> Option<String> {
    let layer = Id::from_value(&item["layers"].as_array()?.first()?["id"])?;
    Some(format!("https://cdn.discordapp.com/media/v1/collectibles-shop/{sku}/{layer}/static"))
}

/// A nameplate as a user's collectibles carry it.
fn plate_of(c: &Cosmetic) -> Nameplate {
    Nameplate { asset: c.asset.clone(), palette: c.palette.clone(), label: None, sku_id: Some(c.sku) }
}

/// Someone wearing nameplate `c` (what the nameplate painter draws from).
fn wearing(c: &Cosmetic) -> User {
    User { collectibles: Some(Box::new(Collectibles { nameplate: Some(plate_of(c)) })), ..Default::default() }
}

/// What your profile (or your profile in `guild`) says now.
fn current(me: &User, nick: Option<String>, profile: &UserProfile, guild: Option<Id>, hidden: bool) -> Draft {
    let meta: Option<&ProfileMeta> = if guild.is_some() { profile.guild_member_profile.as_ref() } else { profile.user_profile.as_ref() };
    let member = profile.guild_member.as_ref().filter(|_| guild.is_some());
    let decoration = if guild.is_some() { member.and_then(|m| m.avatar_decoration_data.as_ref()) } else { me.avatar_decoration_data.as_ref() };
    Draft {
        name: match guild {
            Some(_) => nick.unwrap_or_default(),
            None => me.global_name.clone().unwrap_or_default(),
        },
        pronouns: meta.and_then(|m| m.pronouns.clone()).unwrap_or_default(),
        bio: meta.and_then(|m| m.bio.clone()).unwrap_or_default(),
        theme: match hidden {
            true => meta.and_then(|m| m.hidden_theme),
            false => meta.and_then(|m| m.theme_colors.as_deref()).and_then(|c| Some([*c.first()?, *c.get(1)?])),
        },
        style: match guild {
            Some(_) => member.and_then(|m| m.display_name_styles.clone()),
            None => me.display_name_styles.clone().or_else(|| profile.user.display_name_styles.clone()),
        },
        avatar: None,
        banner: None,
        decoration: decoration.filter(|d| !d.asset.is_empty()).map(|d| Cosmetic { sku: d.sku_id.unwrap_or_default(), asset: d.asset.clone(), palette: None }),
        effect: meta.and_then(|m| m.profile_effect.as_ref()).map(|e| Cosmetic { sku: e.sku_id.unwrap_or(e.id), ..Default::default() }).filter(|c| c.sku.0 != 0),
        frame: meta.and_then(|m| m.collectibles.as_ref()?.iter().find(|c| u64::from(c.kind) == PROFILE_FRAME)).map(|c| Cosmetic { sku: c.sku_id, ..Default::default() }).filter(|c| c.sku.0 != 0),
        nameplate: me
            .collectibles
            .as_ref()
            .and_then(|c| c.nameplate.as_ref())
            .filter(|n| guild.is_none() && !n.asset.is_empty())
            .map(|n| Cosmetic { sku: n.sku_id.unwrap_or_default(), asset: n.asset.clone(), palette: n.palette.clone() }),
        tag: me.server_tag_guild(),
    }
}

fn extension(hash: &str) -> &'static str {
    if hash.starts_with("a_") {
        "gif"
    } else {
        "png"
    }
}

/// The profile as it will look once `d` is saved, with its banner and
/// avatar. `tag` is the server tag the draft wears.
fn preview(me: &User, profile: &UserProfile, guild: Option<Id>, d: &Draft, tag: Option<PrimaryGuild>) -> (UserProfile, Option<String>, String) {
    let mut p = profile.clone();
    let mut user = if p.user.username.is_empty() { me.clone() } else { std::mem::take(&mut p.user) };
    user.primary_guild = tag.map(Box::new);
    user.clan = user.primary_guild.clone();
    user.collectibles = me.collectibles.clone();
    user.avatar_decoration_data = match (&d.decoration, guild) {
        (Some(c), _) => Some(AvatarDecoration { asset: c.asset.clone(), sku_id: Some(c.sku) }),
        // (A server without its own wears your main one.)
        (None, Some(_)) => me.avatar_decoration_data.clone(),
        (None, None) => None,
    };
    if guild.is_none() {
        user.collectibles = Some(Box::new(Collectibles { nameplate: d.nameplate.as_ref().map(plate_of) }));
    }
    let name = (!d.name.trim().is_empty()).then(|| d.name.trim().to_string());
    match guild {
        Some(_) => {
            let m = p.guild_member.get_or_insert_with(Default::default);
            m.nick = name;
            m.display_name_styles = d.style.clone();
            user.display_name_styles = d.style.clone().or_else(|| me.display_name_styles.clone());
        }
        None => {
            user.global_name = name;
            user.display_name_styles = d.style.clone();
            // (The card falls back to the account's own bio: a cleared one
            // stays cleared.)
            user.bio = None;
        }
    }

    let banner = match &d.banner {
        Some(Some(picture)) => Some(picture.uri.clone()),
        Some(None) if guild.is_some() => profile.banner_url(),
        Some(None) => None,
        None => match (guild, profile.guild_member_profile.as_ref().and_then(|m| m.banner.as_deref())) {
            (Some(g), Some(hash)) => Some(format!("https://cdn.discordapp.com/guilds/{g}/users/{}/banners/{hash}.{}?size=600", me.id, extension(hash))),
            _ => profile.banner_url(),
        },
    };
    let avatar = match &d.avatar {
        Some(Some(picture)) => picture.uri.clone(),
        Some(None) if guild.is_none() => User { avatar: None, ..me.clone() }.avatar_or_default(160),
        Some(None) => me.avatar_animated(160),
        None => match (guild, profile.guild_member.as_ref().and_then(|m| m.avatar.as_deref())) {
            (Some(g), Some(hash)) => format!("https://cdn.discordapp.com/guilds/{g}/users/{}/avatars/{hash}.{}?size=160", me.id, extension(hash)),
            _ => me.avatar_animated(160),
        },
    };

    let meta = if guild.is_some() { &mut p.guild_member_profile } else { &mut p.user_profile }.get_or_insert_with(Default::default);
    meta.pronouns = Some(d.pronouns.clone());
    meta.bio = Some(d.bio.clone());
    (meta.theme_colors, meta.hidden_theme) = (d.theme.map(|c| c.to_vec()), None);
    meta.profile_effect = d.effect.as_ref().map(|c| ProfileEffectRef { id: c.sku, sku_id: Some(c.sku) });
    let worn = meta.collectibles.get_or_insert_with(Default::default);
    worn.retain(|c| u64::from(c.kind) != PROFILE_FRAME);
    worn.extend(d.frame.as_ref().map(|c| ProfileCollectible { sku_id: c.sku, kind: PROFILE_FRAME as u32 }));
    p.user = user;
    (p, banner, avatar)
}

/// The thumbnail in a `/collectibles-products/<sku>` answer.
fn product_thumbnail(product: &Value) -> Option<String> {
    product["items"].as_array()?.iter().find_map(|i| i["thumbnailPreviewSrc"].as_str()).map(str::to_string)
}

/// Ask for an image file and keep it for the preview and the save.
pub(super) fn pick_picture(ctx: &egui::Context) -> Option<Picture> {
    let path = rfd::FileDialog::new().add_filter("Image", &["png", "jpg", "jpeg", "gif", "webp"]).pick_file()?;
    let bytes = std::fs::read(&path).ok()?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("png").to_ascii_lowercase();
    let mime = match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        _ => "image/png",
    };
    use base64::Engine;
    let data = format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(&bytes));
    // (A name of its own each time, as the image cache goes by name; none
    // that ends in ".gif", which the animation player would take.)
    let uri = format!("bytes://profile-draft/{}", ctx.cumulative_pass_nr());
    ctx.include_bytes(uri.clone(), bytes);
    // (Only a group's icon is picked here, which web sends without a sum.)
    Some(Picture { data: data.into(), uri, recent: None, sum: String::new(), description: None })
}

/// A tile's heading, with Discord's Nitro mark on the ones that need it.
fn tile_title(ui: &mut Ui, t: &Theme, title: &str, nitro: bool) {
    ui.add_space(16.0);
    let g = ui.painter().layout_no_wrap(crate::i18n::tr(title).to_string(), crate::style::medium(14.0), t.header_primary);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let w = g.size().x;
    ui.painter().galley(pos2(r.left(), r.center().y - g.size().y / 2.0), g, t.header_primary);
    if nitro {
        super::settings::nav_icon(ui, "nitro", pos2(r.left() + w + 14.0, r.center().y), t.header_primary);
    }
    ui.add_space(8.0);
}

/// A clickable tile; `tip` is shown as it is (already in the reader's language).
fn tile(ui: &mut Ui, size: egui::Vec2, tip: &str, selected: bool) -> (Rect, egui::Response) {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(tip);
    ui.painter().rect_filled(r, 8.0, overlay(if resp.hovered() { 0.16 } else { 0.08 }));
    if selected {
        ui.painter().rect_stroke(r.shrink(1.0), 7.0, Stroke::new(2.0_f32, ui.visuals().selection.stroke.color));
    }
    (r, resp)
}

/// The "+" an empty tile shows.
fn plus(ui: &Ui, t: &Theme, at: egui::Pos2) {
    ui.painter().circle_filled(at, 11.0, t.header_primary);
    ui.painter().text(at, Align2::CENTER_CENTER, icon::ADD, icon_font(12.0), t.bg_primary);
}

/// A text box under its label, with how much of `limit` is used (when it says).
fn field(ui: &mut Ui, t: &Theme, label: &str, used: Option<(usize, usize)>, id: egui::Id, add: impl FnOnce(&mut Ui)) {
    ui.add_space(16.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    ui.painter().text(r.left_center(), Align2::LEFT_CENTER, crate::i18n::tr(label), crate::style::medium(14.0), t.header_primary);
    if let Some((used, limit)) = used {
        ui.painter().text(r.right_center(), Align2::RIGHT_CENTER, format!("{used}/{limit}"), FontId::proportional(12.0), if used > limit { t.danger } else { t.text_muted });
    }
    ui.add_space(8.0);
    let edge = if ui.memory(|m| m.has_focus(id)) { Stroke::new(1.0_f32, t.accent) } else { Stroke::new(1.0_f32, overlay(0.12)) };
    Frame::none().fill(super::select::field_fill(t)).stroke(edge).rounding(8.0).inner_margin(Margin::symmetric(12.0, 10.0)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// How far down its column the card is drawn: it follows the scrolling, and
/// ends where the column beside it (`form` high) does. One too tall for the
/// `view` shows its end once its start has passed.
fn card_offset(scrolled: f32, view: f32, card: f32, form: f32) -> f32 {
    let follow = if card > view { scrolled - (card - view) } else { scrolled };
    follow.clamp(0.0, (form - card).max(0.0))
}

/// Discord's display-name fonts that are still offered (11 is gg sans).
const FONTS: &[(u32, &str)] = &[(11, "gg sans"), (3, "Sakura"), (4, "Jellybean"), (6, "Modern"), (7, "Medieval"), (8, "8Bit"), (10, "Vampyre"), (12, "Tempo"), (13, "Monkey Bars"), (14, "Mainframe"), (15, "Headbang"), (16, "Journal")];
const EFFECTS: &[(u32, &str)] = &[(1, "Solid"), (2, "Gradient"), (3, "Neon"), (4, "Toon"), (5, "Pop")];

impl RustCord {
    /// Open User Settings → Profiles on your main profile or a server's.
    pub(crate) fn open_profile_editor(&mut self, guild: Option<Id>) {
        self.settings_open = true;
        self.settings_tab = crate::app::SettingsTab::Profiles;
        self.choose_profile(guild);
    }

    /// Switch which profile is edited, unless this one has unsaved changes.
    fn choose_profile(&mut self, guild: Option<Id>) {
        if self.profile_editor.guild == guild {
            return;
        }
        if self.profile_editor.unsaved() {
            // Discord's save bar shakes and turns red instead.
            super::server_settings::nag_save_bar(&self.ctx);
            return;
        }
        let owned = self.profile_editor.owned.take();
        self.reset_profile_editor(ProfileEditor { guild, owned, ..Default::default() });
    }

    /// Start the page over as `fresh`, letting go of the pictures it had.
    fn reset_profile_editor(&mut self, fresh: ProfileEditor) {
        let old = std::mem::replace(&mut self.profile_editor, fresh);
        for uri in old.pictures {
            self.ctx.forget_image(&uri);
        }
    }

    /// Lets go of the pictures neither the draft nor the saved profile shows.
    fn forget_unused_pictures(&mut self) {
        let e = &mut self.profile_editor;
        let shown = |uri: &str| [&e.draft.avatar, &e.draft.banner, &e.original.avatar, &e.original.banner].iter().any(|c| matches!(c, Some(Some(p)) if p.uri == uri));
        let ctx = &self.ctx;
        e.pictures.retain(|uri| {
            let keep = shown(uri);
            if !keep {
                ctx.forget_image(uri);
            }
            keep
        });
    }

    /// Nitro itself, which banners, themes, name styles, moving pictures and
    /// server profiles need (not Nitro Basic).
    pub(super) fn full_nitro(&self) -> bool {
        self.store.me.as_ref().and_then(|u| u.premium_type) == Some(2)
    }

    /// Whether the server tag list fills in the draft (Settings → Profiles
    /// is showing) rather than changing your tag at once.
    pub(super) fn tag_picker_drafts(&self) -> bool {
        self.settings_open && self.settings_tab == crate::app::SettingsTab::Profiles
    }

    /// The server tag the draft wears (`None`: none).
    pub(super) fn drafted_tag(&self) -> Option<Id> {
        self.profile_editor.draft.tag
    }

    /// Picks `choice` as the draft's server tag.
    pub(super) fn draft_tag(&mut self, choice: Option<Id>) {
        self.profile_editor.draft.tag = choice;
    }

    /// Whether a theme's colours are hidden in the bio: without Nitro, on
    /// your main profile (a server's bio is Nitro's as well).
    fn theme_goes_in_bio(&self, guild: Option<Id>) -> bool {
        guild.is_none() && !self.full_nitro()
    }

    /// "Main Profile" and "Per-server Profiles", and there which server's.
    fn profile_choice(&mut self, ui: &mut Ui, t: &Theme) {
        let guild = self.profile_editor.guild;
        let first = self.current_guild.filter(|g| self.store.guilds.contains_key(g)).or_else(|| self.store.guild_order.first().copied());
        let names: &[&str] = if first.is_some() { &["Main Profile", "Per-server Profiles"] } else { &["Main Profile"] };
        if let Some(tab) = super::server_settings::tabs(ui, t, names, usize::from(guild.is_some())) {
            self.choose_profile(first.filter(|_| tab == 1));
        }
        let Some(guild) = self.profile_editor.guild else { return };
        ui.add_space(16.0);
        ui.label(RichText::new(crate::i18n::tr("Use a different profile in each of your servers. What you leave out comes from your main one.")).size(14.0).color(t.text_muted));
        ui.add_space(12.0);
        let name_of = |g: Id| self.store.guilds.get(&g).map(|g| g.guild.name.clone()).unwrap_or_default();
        let mut choice = guild;
        super::select::Select::from_id_salt("profile_editor_which").width(ui.available_width().min(FORM_W)).height(320.0).selected_text(name_of(guild)).show_ui(ui, |ui| {
            for g in &self.store.guild_order {
                super::select::option_value(ui, &mut choice, *g, name_of(*g));
            }
        });
        if choice != guild {
            self.choose_profile(Some(choice));
        }
    }

    pub(super) fn profiles_tab(&mut self, ui: &mut Ui, t: &Theme) {
        super::settings::heading(ui, t, "Profiles");
        let Some(me) = self.store.me_id() else {
            super::chat_placeholder::text_rows(ui, 2, t.text_normal, 5);
            return;
        };
        // A server you've since left.
        if self.profile_editor.guild.is_some_and(|g| !self.store.guilds.contains_key(&g)) {
            let owned = self.profile_editor.owned.take();
            self.reset_profile_editor(ProfileEditor { owned, ..Default::default() });
        }
        self.profile_choice(ui, t);
        ui.add_space(8.0);
        let guild = self.profile_editor.guild;
        let key = (me, guild);
        // The boxes start from your profile, so wait for it: boxes filled
        // before it arrived stayed empty, and saving them erased your
        // pronouns and bio.
        match self.profiles.get(&key) {
            Some(Ok(_)) => {}
            Some(Err(e)) => {
                let text = crate::i18n::trf("Couldn't load the full profile: {error}", &[("error", e)]);
                ui.label(RichText::new(text).size(14.0).color(t.text_muted));
                return;
            }
            None => {
                self.want_profile(me, guild, discord::http::ProfileView::Plain);
                self.profile_editor.preview = None;
                super::chat_placeholder::text_rows(ui, 2, t.text_normal, 5);
                return;
            }
        }
        // Shown again after a while (or a new profile): read it afresh, and
        // until something is changed here, follow changes made elsewhere.
        let pass = ui.ctx().cumulative_pass_nr();
        let e = &mut self.profile_editor;
        let shown_before = e.drawn + 1 >= pass;
        let fresh = e.key == Some(key) && shown_before;
        e.drawn = pass;
        if !shown_before {
            e.prompt = pass as usize;
        }
        if !fresh {
            e.preview = None;
            if e.key != Some(key) || !e.unsaved() {
                let now = self.current_draft(key);
                let e = &mut self.profile_editor;
                e.key = Some(key);
                e.draft = now.clone();
                e.original = now;
                self.forget_unused_pictures();
            }
        }
        if self.profile_editor.preview.as_ref().is_none_or(|p| p.draft != self.profile_editor.draft) {
            self.build_preview(key);
        }
        let Some(mut shown) = self.profile_editor.preview.take() else { return };
        // The effect's thumbnail, once its product has arrived.
        if let Some(Some(Ok(product))) = shown.effect_product.as_ref().map(|k| self.api_results.get(k)) {
            shown.effect_thumbnail = product_thumbnail(product);
            shown.effect_product = None;
        }

        const GAP: f32 = 32.0;
        let card_w = (ui.available_width() - FORM_W - GAP).clamp(300.0, 400.0);
        let heights = egui::Id::new("profile_editor_heights");
        let (card_h, form_h): (f32, f32) = ui.data(|d| d.get_temp(heights)).unwrap_or_default();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            let top = ui.cursor().top();
            let form = ui.vertical(|ui| {
                ui.set_width(FORM_W);
                self.profile_form(ui, t, &shown);
            });
            ui.add_space(GAP);
            // (A frame reaches out over the card: that needs room above it.)
            let above = if shown.draft.frame.is_some() { 72.0 } else { 16.0 };
            let clip = ui.clip_rect();
            let card = ui.vertical(|ui| {
                ui.set_width(card_w);
                // (Level with the first box's label; a frame, clear of the tabs.)
                let start = if shown.draft.frame.is_some() { 40.0 } else { 16.0 };
                ui.add_space(start + card_offset(clip.top() + above - top - start, clip.height() - above - 32.0, card_h, form_h - start));
                ui.scope(|ui| self.profile_editor_card(ui, card_w, &mut shown.profile, shown.banner.as_deref(), &shown.avatar)).response.rect.height()
            });
            let now = (card.inner, form.response.rect.height());
            if now != (card_h, form_h) {
                ui.data_mut(|d| d.insert_temp(heights, now));
                ui.ctx().request_repaint();
            }
        });
        if self.profile_editor.key == Some(key) {
            self.profile_editor.preview = Some(shown);
        }

        if self.profile_editor.unsaved() {
            ui.add_space(80.0);
            let (save, reset) = super::server_settings::page_save_bar(ui, t, self.profile_editor.sending.is_some());
            if reset && self.profile_editor.sending.is_none() {
                self.profile_editor.draft = self.profile_editor.original.clone();
                self.forget_unused_pictures();
            } else if save && self.profile_editor.sending.is_none() {
                // (Discord counts the hidden colours too.)
                let over = full_bio(&self.profile_editor.draft, self.theme_goes_in_bio(guild)).chars().count().saturating_sub(bio_limit(&self.store.apex));
                if over > 0 {
                    self.toast(crate::i18n::trf("Your bio is {n} characters too long.", &[("n", &over)]), true);
                } else {
                    self.start_profile_save(key);
                }
            }
        }
        self.profile_picker_ui(ui.ctx(), t);
        self.image_select_ui(ui.ctx(), t);
    }

    /// The draft of how `key`'s profile is now.
    fn current_draft(&self, (me, guild): (Id, Option<Id>)) -> Draft {
        let (Some(user), Some(Ok(profile))) = (self.store.me.as_ref(), self.profiles.get(&(me, guild))) else { return Draft::default() };
        let nick = guild.and_then(|g| self.store.members.get(&(g, me))).and_then(|m| m.nick.clone()).or_else(|| profile.guild_member.as_ref().and_then(|m| m.nick.clone()));
        current(user, nick, profile, guild, self.theme_goes_in_bio(guild))
    }

    /// Builds the card the draft makes of `key`'s profile.
    fn build_preview(&mut self, (me, guild): (Id, Option<Id>)) {
        let (Some(user), Some(Ok(profile))) = (self.store.me.as_ref(), self.profiles.get(&(me, guild))) else { return };
        let draft = self.profile_editor.draft.clone();
        let tag = draft.tag.map(|g| self.primary_guild_of(g));
        let (profile, banner, avatar) = preview(user, profile, guild, &draft, tag);
        let decoration = super::decoration_uri(&profile.user, false);
        // An effect you own has its thumbnail at hand; another waits for its product.
        let effect = draft.effect.as_ref().map(|c| c.sku);
        let owned = effect.and_then(|sku| match &self.profile_editor.owned {
            Some(Ok(list)) => list.iter().find(|o| o.item.sku == sku).and_then(|o| o.picture.clone()),
            _ => None,
        });
        let (effect_thumbnail, effect_product) = match (owned, effect) {
            (Some(thumbnail), _) => (Some(thumbnail), None),
            (None, Some(sku)) => (None, Some(format!("effect:{sku}"))),
            (None, None) => (None, None),
        };
        self.profile_editor.preview = Some(Preview { draft, profile, banner, avatar, decoration, effect_thumbnail, effect_product });
    }

    /// Save: the requests go one after the other, as Discord web sends them.
    fn start_profile_save(&mut self, key: (Id, Option<Id>)) {
        let worn = self.profiles.get(&key).and_then(|r| r.as_ref().ok()).and_then(|p| if key.1.is_some() { p.guild_member_profile.as_ref() } else { p.user_profile.as_ref() }).and_then(|m| m.collectibles.clone()).unwrap_or_default();
        let hidden = self.theme_goes_in_bio(key.1);
        let e = &mut self.profile_editor;
        e.steps = save_steps(key.1, &e.original, &e.draft, &worn, hidden);
        e.failed = false;
        self.send_next_profile_step();
    }

    fn send_next_profile_step(&mut self) {
        let e = &mut self.profile_editor;
        e.solved = false;
        e.sending = e.steps.pop_front();
        match e.sending.clone() {
            Some(Step::Patch { tag, path, body, sum }) => {
                let md5 = picture_md5(&path, sum);
                self.api_with(tag, reqwest::Method::PATCH, path, Some(body), md5);
            }
            Some(Step::Tag(choice)) => self.set_server_tag(choice),
            None => self.profile_saved(),
        }
    }

    /// Every request has its answer.
    fn profile_saved(&mut self) {
        if self.profile_editor.failed {
            return;
        }
        // (No toast: the save bar going away says it, as on Discord.)
        // Fetched again once Discord has it, not when Save is pressed (an
        // earlier answer would hold the old pronouns and bio).
        // (A new avatar joins the recent ones.)
        if self.profile_editor.draft.avatar != self.profile_editor.original.avatar {
            self.profile_editor.recent_at = None;
        }
        if let Some(key) = self.profile_editor.key.take() {
            self.profiles.remove(&key);
            self.profile_requested.remove(&key);
        }
        self.profile_editor.original = self.profile_editor.draft.clone();
    }

    /// Send the challenged request again with the captcha you solved for it.
    pub(crate) fn profile_save_solved(&mut self, captcha: discord::model::CaptchaAnswer) {
        let Some(step) = self.profile_editor.sending.clone() else { return };
        self.profile_editor.solved = true;
        let tag = step.tag();
        let (method, path, body, sum) = match step {
            Step::Patch { path, body, sum, .. } => (reqwest::Method::PATCH, path, body, sum),
            Step::Tag(choice) => (reqwest::Method::PUT, "/users/@me/clan".to_string(), server_tag_body(choice), None),
        };
        let headers = picture_md5(&path, sum).into_iter().collect();
        self.api_results.remove(tag);
        self.api_pending.insert(tag.to_string());
        self.backend.send(Command::ApiSolved { tag: tag.to_string(), method, path, body, headers, captcha });
    }

    /// You closed the captcha: that request is off, and the save goes on
    /// with the next.
    pub(crate) fn profile_save_cancelled(&mut self) {
        self.profile_editor.failed = true;
        self.send_next_profile_step();
    }

    /// The answer to the request a save is waiting for (called every frame:
    /// a save goes on after Settings is closed).
    pub(super) fn profile_save_answers(&mut self) {
        let Some(tag) = self.profile_editor.sending.as_ref().map(Step::tag) else { return };
        let solved = self.profile_editor.solved;
        // A captcha at a time: a challenge waits while another is shown.
        let challenge = match self.api_result(tag) {
            None => return,
            Some(Err(e)) => captcha_for(e, solved),
            Some(Ok(_)) => None,
        };
        if let Some(challenge) = challenge {
            if self.captcha.is_none() {
                self.api_results.remove(tag);
                log::info!("captcha: Discord wants one to save your profile");
                self.captcha = Some(CaptchaPrompt { msg: Default::default(), friend: None, friend_request: Default::default(), friend_name: None, server: None, profile_save: true, gift: None, api: None, challenge, view: None, rect: None, error: None });
            }
            return;
        }
        let Some(result) = self.api_take(tag) else { return };
        match result {
            // (The clan's answer isn't a whole user: `set_server_tag` has
            // already shown the new tag.)
            Ok(v) if tag != TAG_STEP => {
                if let Ok(u) = serde_json::from_value::<User>(v) {
                    if !u.username.is_empty() && self.store.me_id() == Some(u.id) {
                        self.store.me = Some(u);
                    }
                }
            }
            Ok(_) => {}
            Err(e) => {
                self.profile_editor.failed = true;
                // What was in it (the names of the fields, not what they
                // say): a refusal alone doesn't tell which part Discord minds.
                if let Some(Step::Patch { path, body, .. }) = &self.profile_editor.sending {
                    let fields: Vec<&str> = body.as_object().into_iter().flat_map(|b| b.keys().map(String::as_str)).collect();
                    log::warn!("profile: {path} refused, with {}: {e}", fields.join(", "));
                }
                self.toast(crate::i18n::trf("Couldn't save your profile: {e}", &[("e", &e)]), true);
            }
        }
        self.send_next_profile_step();
    }

    /// What the profile says: name, pronouns and bio.
    fn profile_words(&mut self, ui: &mut Ui, t: &Theme) {
        let guild = self.profile_editor.guild;
        let server = guild.is_some();
        let username = self.store.me.as_ref().map(|m| m.display_name().to_string()).unwrap_or_default();
        let can_name = guild.is_none_or(|g| self.store.guild_perms(g) & discord::model::permissions::CHANGE_NICKNAME != 0);
        let id = egui::Id::new("profile_form_name");
        let label = if server { "Server Nickname" } else { "Display Name" };
        field(ui, t, label, None, id, |ui| {
            ui.add_enabled_ui(can_name, |ui| {
                let r = ui.add(TextEdit::singleline(&mut self.profile_editor.draft.name).id(id).frame(false).char_limit(32).hint_text(username).desired_width(f32::INFINITY));
                super::a11y(&r, egui::WidgetType::TextEdit, crate::i18n::tr(label));
            });
        });
        let id = egui::Id::new("profile_form_pronouns");
        field(ui, t, "Pronouns", None, id, |ui| {
            let r = ui.add(TextEdit::singleline(&mut self.profile_editor.draft.pronouns).id(id).frame(false).char_limit(40).hint_text(crate::i18n::tr("Add your pronouns")).desired_width(f32::INFINITY));
            super::a11y(&r, egui::WidgetType::TextEdit, crate::i18n::tr("Pronouns"));
        });
        // (As in Discord, a server bio is Nitro's: without it the card shows
        // the bio it has.)
        if server && !self.full_nitro() {
            return;
        }
        let hint = crate::i18n::tr(self.profile_editor.bio_hint());
        let theme = full_bio(&Draft { bio: String::new(), ..self.profile_editor.draft.clone() }, self.theme_goes_in_bio(guild)).chars().count();
        let limit = bio_limit(&self.store.apex).saturating_sub(theme);
        let mut emoji = None;
        field(ui, t, if server { "Server Bio" } else { "Bio" }, Some((self.profile_editor.draft.bio.trim().chars().count(), limit)), bio_id(), |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                // (The button, the gap, and the text box's own margins.)
                let w = ui.available_width() - 36.0;
                let r = ui.add(TextEdit::multiline(&mut self.profile_editor.draft.bio).id(bio_id()).frame(false).desired_rows(4).desired_width(w).hint_text(hint).char_limit(limit));
                super::a11y(&r, egui::WidgetType::TextEdit, crate::i18n::tr("Bio"));
                let (r, resp) = ui.allocate_exact_size(vec2(24.0, 24.0), Sense::click());
                super::a11y(&resp, egui::WidgetType::Button, crate::i18n::tr("Emoji"));
                ui.painter().text(r.center(), Align2::CENTER_CENTER, icon::EMOJI, icon_font(18.0), if resp.hovered() { t.header_primary } else { t.interactive_normal });
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    emoji = Some(r.left_bottom());
                }
            });
        });
        if let Some(at) = emoji {
            self.open_emoji_picker(crate::features::PickerTarget::ProfileBio, at);
        }
    }

    /// The left column: the profile's words, then a tile for each thing about
    /// its looks.
    fn profile_form(&mut self, ui: &mut Ui, t: &Theme, shown: &Preview) {
        self.profile_words(ui, t);
        let guild = self.profile_editor.guild;
        let mut open: Option<(Tile, Rect)> = None;
        let half = vec2((ui.available_width() - 8.0) / 2.0, 100.0);
        let user = &shown.profile.user;
        let server = guild.is_some();
        // (A server's nameplate isn't offered: RustCord can't tell which it wears.)
        if !server {
            tile_title(ui, t, "Nameplate", false);
            let (r, resp) = tile(ui, vec2(ui.available_width(), 40.0), crate::i18n::tr("Change Nameplate"), false);
            super::paint_nameplate(ui, r, 8.0, user, super::Plate::MemberList, resp.hovered(), false, None);
            ui.painter().circle_filled(pos2(r.left() + 22.0, r.center().y), 12.0, overlay(0.2));
            ui.painter().rect_filled(Rect::from_min_size(pos2(r.left() + 42.0, r.center().y - 6.0), vec2(r.width() * 0.5, 12.0)), 6.0, overlay(0.2));
            if resp.clicked() {
                open = Some((Tile::Nameplate, r));
            }
        }

        tile_title(ui, t, "Avatar & Decoration", server);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (r, resp) = tile(ui, half, crate::i18n::tr("Change Avatar"), false);
            super::paint_avatar(ui, Rect::from_center_size(r.center(), vec2(72.0, 72.0)), Some(super::anim(&shown.avatar)), user.display_name());
            if resp.clicked() {
                open = Some((Tile::Avatar, r));
            }
            let (r, resp) = tile(ui, half, crate::i18n::tr("Change Decoration"), false);
            match &shown.decoration {
                Some(uri) => egui::Image::new(uri.as_str()).paint_at(ui, Rect::from_center_size(r.center(), vec2(80.0, 80.0))),
                None => plus(ui, t, r.center()),
            }
            if resp.clicked() {
                open = Some((Tile::Decoration, r));
            }
        });

        tile_title(ui, t, "Display Name Style", true);
        let (r, resp) = tile(ui, vec2(ui.available_width(), 42.0), crate::i18n::tr("Change Display Name Style"), false);
        let name = shown.profile.guild_member.as_ref().filter(|_| server).and_then(|m| m.nick.as_deref()).unwrap_or_else(|| user.display_name());
        super::paint_styled_name(&ui.painter_at(r.shrink(4.0)), r.center(), Align2::CENTER_CENTER, name, crate::style::medium(20.0), user, t.header_primary);
        if resp.clicked() {
            open = Some((Tile::NameStyle, r));
        }

        tile_title(ui, t, "Profile Theme", true);
        let theme = shown.profile.theme_colors();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (which, label, colour) in [(Tile::Primary, "Primary", theme.map(|c| c.0)), (Tile::Accent, "Accent", theme.map(|c| c.1))] {
                ui.vertical(|ui| {
                    ui.set_width(half.x);
                    let label = crate::i18n::tr(label);
                    let (r, resp) = swatch(ui, t, vec2(half.x, 56.0), colour, label);
                    ui.add_space(2.0);
                    ui.vertical_centered(|ui| ui.label(RichText::new(label).size(12.0).color(t.header_secondary)));
                    if resp.clicked() {
                        open = Some((which, r));
                    }
                });
            }
        });

        tile_title(ui, t, "Banner", true);
        // (A banner's own shape, 17 : 6.)
        let w = ui.available_width();
        let (r, resp) = tile(ui, vec2(w, (w * 6.0 / 17.0).round()), crate::i18n::tr("Change Banner"), false);
        match &shown.banner {
            Some(uri) => super::paint_cover(ui, r, &super::anim(uri), egui::Rounding::same(8.0)),
            None => plus(ui, t, r.center()),
        }
        if resp.clicked() {
            open = Some((Tile::Banner, r));
        }

        tile_title(ui, t, "Profile Effect & Frame", server);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let (r, resp) = tile(ui, half, crate::i18n::tr("Change Effect"), false);
            match &shown.effect_thumbnail {
                Some(uri) => egui::Image::new(uri.as_str()).paint_at(ui, Rect::from_center_size(r.center(), vec2(56.0, 88.0))),
                None => plus(ui, t, r.center()),
            }
            if resp.clicked() {
                open = Some((Tile::Effect, r));
            }
            let (r, resp) = tile(ui, half, crate::i18n::tr("Change Frame"), false);
            match self.frame_tile_picture(shown.draft.frame.as_ref()) {
                Some(uri) => egui::Image::new(uri).paint_at(ui, Rect::from_center_size(r.center(), vec2(56.0, 88.0))),
                None => plus(ui, t, r.center()),
            }
            if resp.clicked() {
                open = Some((Tile::Frame, r));
            }
        });

        if !server {
            tile_title(ui, t, "Profile Widgets", false);
            self.board_link(ui, t);
        }

        if let Some((which, at)) = open {
            // As in Discord: a server's profile needs Nitro throughout; your
            // main one for the name style and banner. (A theme without it goes
            // into the bio: see `theme_menu`.)
            let needs_nitro = server || matches!(which, Tile::NameStyle | Tile::Banner);
            if needs_nitro && !self.full_nitro() {
                self.toast(crate::i18n::tr("You need Nitro to change this."), true);
            } else {
                self.profile_editor.picker = Some((which, at, ui.ctx().cumulative_pass_nr()));
            }
        }
    }

    /// The popup of the tile that was clicked.
    fn profile_picker_ui(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some((which, at, opened)) = self.profile_editor.picker else { return };
        let collectible = matches!(which, Tile::Decoration | Tile::Effect | Tile::Frame | Tile::Nameplate);
        // The collectibles you own: asked for once, read once.
        if collectible && self.profile_editor.owned.is_none() {
            match self.api_take("pe:owned") {
                Some(Ok(v)) => self.profile_editor.owned = Some(Ok(owned(&v, chrono::Utc::now()))),
                Some(Err(e)) => self.profile_editor.owned = Some(Err(e)),
                None => self.api_get_once("pe:owned", OWNED_PATH),
            }
        }
        let mut done = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
        // Under its tile, or over it where that has no room (by its height so
        // far; the colour picker's, the tallest, until it has one).
        let id = egui::Id::new("profile_editor_picker");
        let height = ctx.memory(|m| m.area_rect(id)).filter(|_| ctx.cumulative_pass_nr() > opened + 1).map_or(340.0, |r| r.height());
        let (at, pivot) = if at.bottom() + 4.0 + height > ctx.screen_rect().bottom() && at.top() - 4.0 > height { (at.left_top() - vec2(0.0, 4.0), Align2::LEFT_BOTTOM) } else { (at.left_bottom() + vec2(0.0, 4.0), Align2::LEFT_TOP) };
        let area = egui::Area::new(id).order(Order::Tooltip).pivot(pivot).fixed_pos(at).constrain(true).show(ctx, |ui| {
            Frame::none().fill(t.bg_floating).rounding(8.0).stroke(Stroke::new(1.0_f32, t.border_subtle)).inner_margin(Margin::same(8.0)).show(ui, |ui| {
                ui.set_width(if collectible { 328.0 } else { 248.0 });
                match which {
                    Tile::Avatar | Tile::Banner => done |= self.picture_menu(ui, t, which),
                    Tile::Primary | Tile::Accent => self.theme_menu(ui, t, which == Tile::Accent),
                    Tile::NameStyle => self.name_style_menu(ui, t),
                    Tile::Decoration | Tile::Effect | Tile::Frame | Tile::Nameplate => done |= self.cosmetic_menu(ui, t, which),
                }
            });
        });
        let outside = ctx.cumulative_pass_nr() > opened + 1 && super::pressed_outside(ctx, area.response.rect);
        if done || outside {
            self.profile_editor.picker = None;
        }
    }

    /// "Change Avatar" and, when there's one, "Remove Avatar" (on a server,
    /// "Reset Avatar": back to the main one); the banner's alike. Returns
    /// true once one is clicked.
    fn picture_menu(&mut self, ui: &mut Ui, t: &Theme, which: Tile) -> bool {
        let avatar = which == Tile::Avatar;
        let server = self.profile_editor.guild.is_some();
        let saved = self.saved_picture(avatar);
        let draft = &self.profile_editor.draft;
        // Something to take away: a picture just chosen, or the saved one.
        let has = match if avatar { &draft.avatar } else { &draft.banner } {
            Some(p) => p.is_some(),
            None => saved,
        };
        let (change_label, remove_label) = match (avatar, server) {
            (true, false) => ("Change Avatar", "Remove Avatar"),
            (true, true) => ("Change Avatar", "Reset Avatar"),
            (false, false) => ("Change Banner", "Remove Banner"),
            (false, true) => ("Change Banner", "Reset Banner"),
        };
        let change = super::ctx_row(ui, t, None, change_label, None, false, true).clicked();
        let remove = has && super::ctx_row(ui, t, None, remove_label, None, true, true).clicked();
        if !change && !remove {
            return false;
        }
        if change {
            let shape = if avatar { Shape::Avatar } else { Shape::Banner };
            self.profile_editor.window = Some(Box::new(ImageSelect::new(shape, self.profile_editor.guild)));
            return true;
        }
        // (Taking away a picture just chosen, with none saved, changes nothing.)
        let value = saved.then_some(None);
        let d = &mut self.profile_editor.draft;
        *if avatar { &mut d.avatar } else { &mut d.banner } = value;
        self.forget_unused_pictures();
        true
    }

    /// A picture made in the "Select an Image" window goes into the draft.
    pub(super) fn set_profile_picture(&mut self, avatar: bool, guild: Option<Id>, shown: Vec<u8>, data: String, animated: bool, recent: Option<Id>, sum: String, description: Option<String>) {
        if self.profile_editor.guild != guild {
            return;
        }
        // Moving pictures are a Nitro perk.
        if animated && !self.full_nitro() {
            self.toast(crate::i18n::tr("You need Nitro to change this."), true);
            return;
        }
        // (A name of its own each time, as the image cache goes by name.)
        let uri = format!("bytes://profile-draft/{}", self.ctx.cumulative_pass_nr());
        self.ctx.include_bytes(uri.clone(), shown);
        self.profile_editor.pictures.push(uri.clone());
        let picture = Some(Some(Picture { data: data.into(), uri, recent, sum, description }));
        let d = &mut self.profile_editor.draft;
        *if avatar { &mut d.avatar } else { &mut d.banner } = picture;
        self.forget_unused_pictures();
    }

    /// Whether the profile has its own avatar (or banner) saved.
    fn saved_picture(&self, avatar: bool) -> bool {
        let Some((me, guild)) = self.profile_editor.key else { return false };
        let Some(Ok(p)) = self.profiles.get(&(me, guild)) else { return false };
        match (avatar, guild) {
            (true, None) => self.store.me.as_ref().is_some_and(|m| m.avatar.is_some()),
            (true, Some(_)) => p.guild_member.as_ref().is_some_and(|m| m.avatar.is_some()),
            (false, None) => p.banner_url().is_some(),
            (false, Some(_)) => p.guild_member_profile.as_ref().is_some_and(|m| m.banner.is_some()),
        }
    }

    /// The picker of one of the theme's two colours.
    fn theme_menu(&mut self, ui: &mut Ui, t: &Theme, accent: bool) {
        let guild = self.profile_editor.guild;
        // Without Nitro the colours are FakeProfileThemes' to show.
        let hidden = self.theme_goes_in_bio(guild);
        if hidden && self.rencord.enabled(fake_profile_themes::ID).is_none() {
            ui.label(RichText::new(crate::i18n::tr("Profile colours are a Nitro perk. Rencord's FakeProfileThemes does without: it hides them in your bio, and only people with that plugin, or Vencord's, see them.")).size(14.0).color(t.text_normal));
            ui.add_space(12.0);
            if super::settings::primary_button(ui, t, "Turn On FakeProfileThemes").clicked() {
                if let Some(i) = self.rencord.entries().iter().position(|e| e.meta.id == fake_profile_themes::ID) {
                    self.switch_plugin(i, true);
                }
            }
            return;
        }
        // (Starting from the colours the card shows, your main ones on a server.)
        let shown = self.profile_editor.preview.as_ref().and_then(|p| p.profile.theme_colors());
        let avatar = self.profile_editor.preview.as_ref().map(|p| super::profile::avatar_colours(ui.ctx(), &p.profile.user)).unwrap_or_default();
        let d = &mut self.profile_editor.draft;
        let mut colours = d.theme.or(shown.map(|(a, b)| [a, b])).unwrap_or([BRAND, BRAND]);
        if colour_picker(ui, t, egui::Id::new(("profile_theme", accent)), &mut colours[usize::from(accent)], &avatar) {
            d.theme = Some(colours);
        }
        if d.theme.is_some() {
            ui.add_space(12.0);
            if super::settings::secondary_button(ui, t, if guild.is_some() { "Reset Theme" } else { "Remove Theme" }).clicked() {
                d.theme = None;
            }
        }
        if hidden {
            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::tr("Hidden in your bio. Only people with FakeProfileThemes see them.")).size(12.0).color(t.text_muted));
        }
    }

    fn name_style_menu(&mut self, ui: &mut Ui, t: &Theme) {
        let d = &mut self.profile_editor.draft;
        let was_set = d.style.is_some();
        let mut style = d.style.take().unwrap_or_else(|| DisplayNameStyle { font_id: 11, effect_id: 1, colors: vec![BRAND] });
        let mut changed = false;
        crate::ui::scroll::vertical().max_height(360.0).show(ui, |ui| {
            ui.label(RichText::new(crate::i18n::tr("Font")).size(12.0).color(t.header_secondary));
            ui.horizontal_wrapped(|ui| {
                for (id, name) in FONTS {
                    let family = crate::style::dns_family(*id);
                    if *id != 11 && family.is_none() {
                        continue;
                    }
                    let font = family.map_or_else(|| FontId::proportional(14.0), |f| FontId::new(14.0, f));
                    changed |= ui.selectable_value(&mut style.font_id, *id, RichText::new(*name).font(font)).changed();
                }
            });
            ui.add_space(8.0);
            ui.label(RichText::new(crate::i18n::tr("Effect")).size(12.0).color(t.header_secondary));
            ui.horizontal_wrapped(|ui| {
                for (id, name) in EFFECTS {
                    changed |= ui.selectable_value(&mut style.effect_id, *id, crate::i18n::tr(name)).changed();
                }
            });
            ui.add_space(8.0);
            // A gradient takes two colours, the others one.
            let first = style.colors.first().copied().unwrap_or(BRAND);
            style.colors.resize(if style.effect_id == 2 { 2 } else { 1 }, first);
            for (i, colour) in style.colors.iter_mut().enumerate() {
                changed |= colour_picker(ui, t, egui::Id::new(("profile_name_colour", i)), colour, &[]);
                ui.add_space(12.0);
            }
        });
        let removed = (was_set || changed) && super::settings::secondary_button(ui, t, "Remove Style").clicked();
        d.style = (!removed && (was_set || changed)).then_some(style);
    }

    /// The picture of frame `frame`, once what it is made of has come.
    fn frame_tile_picture(&self, frame: Option<&Cosmetic>) -> Option<String> {
        let sku = frame?.sku;
        let product = self.api_results.get(&format!("frame:{sku}"))?.as_ref().ok()?;
        product["items"].as_array()?.iter().find_map(|i| frame_picture(i, sku))
    }

    /// The decorations, effects, frames or nameplates you own. Returns true once picked.
    fn cosmetic_menu(&mut self, ui: &mut Ui, t: &Theme, which: Tile) -> bool {
        let (kind, size) = match which {
            Tile::Nameplate => (NAMEPLATE, vec2(ui.available_width(), 40.0)),
            Tile::Effect => (EFFECT, vec2(76.0, 118.0)),
            Tile::Frame => (PROFILE_FRAME, vec2(76.0, 118.0)),
            _ => (DECORATION, vec2(76.0, 76.0)),
        };
        let d = &self.profile_editor.draft;
        let worn = match which {
            Tile::Nameplate => &d.nameplate,
            Tile::Effect => &d.effect,
            Tile::Frame => &d.frame,
            _ => &d.decoration,
        };
        let worn = worn.as_ref().map(|c| c.sku);
        let list = match &self.profile_editor.owned {
            Some(Ok(list)) => list,
            Some(Err(e)) => {
                ui.label(RichText::new(e.as_str()).size(13.0).color(t.text_muted));
                return false;
            }
            None => {
                super::chat_placeholder::text_rows(ui, 3, t.text_normal, 3);
                return false;
            }
        };
        let mut pick: Option<Option<Cosmetic>> = None;
        let none = crate::i18n::tr("None");
        crate::ui::scroll::vertical().max_height(300.0).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                let (r, resp) = tile(ui, size, none, worn.is_none());
                ui.painter().text(r.center(), Align2::CENTER_CENTER, none, FontId::proportional(14.0), t.header_primary);
                if resp.clicked() {
                    pick = Some(None);
                }
                for o in list.iter().filter(|o| o.kind == kind) {
                    let (r, resp) = tile(ui, size, &o.name, worn == Some(o.item.sku));
                    match &o.plate {
                        Some(user) => {
                            super::paint_nameplate(ui, r, 8.0, user, super::Plate::MemberList, resp.hovered(), false, None);
                            ui.painter().text(pos2(r.left() + 10.0, r.center().y), Align2::LEFT_CENTER, &o.name, FontId::proportional(14.0), t.header_primary);
                        }
                        None => {
                            if let Some(uri) = &o.picture {
                                egui::Image::new(uri.as_str()).paint_at(ui, r.shrink(4.0));
                            }
                        }
                    }
                    if resp.clicked() {
                        pick = Some(Some(o.item.clone()));
                    }
                }
            });
            if !list.iter().any(|o| o.kind == kind) {
                ui.add_space(8.0);
                ui.label(RichText::new(crate::i18n::tr("You don't own any of these yet.")).size(13.0).color(t.text_muted));
            }
        });
        let Some(pick) = pick else { return false };
        let d = &mut self.profile_editor.draft;
        match which {
            Tile::Nameplate => d.nameplate = pick,
            Tile::Effect => d.effect = pick,
            Tile::Frame => d.frame = pick,
            _ => d.decoration = pick,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_frame_replaces_only_the_old_one() {
        let worn = [ProfileCollectible { sku_id: Id(7), kind: 1 }, ProfileCollectible { sku_id: Id(8), kind: 3 }];
        let was = Draft { effect: Some(cosmetic(7)), frame: Some(cosmetic(8)), ..Default::default() };
        let sent = |frame| save_steps(None, &was, &Draft { frame, ..was.clone() }, &worn, false);
        assert_eq!(sent(Some(cosmetic(9))), [Step::Patch { tag: "pe:profile", path: "/users/@me/profile".into(), body: json!({ "collectibles_sku_ids": ["7", "9"] }), sum: None }]);
        assert_eq!(sent(None), [Step::Patch { tag: "pe:profile", path: "/users/@me/profile".into(), body: json!({ "collectibles_sku_ids": ["7"] }), sum: None }]);
    }

    #[test]
    fn an_owned_frame_is_listed_with_its_first_layer_as_its_picture() {
        let purchases = json!([{ "name": "Coral", "items": [{ "type": 3, "sku_id": "2003", "layers": [{ "id": "1" }] }] }]);
        let list = owned(&purchases, chrono::Utc::now());
        assert_eq!((list[0].kind, list[0].item.sku, list[0].picture.as_deref()), (PROFILE_FRAME, Id(2003), Some("https://cdn.discordapp.com/media/v1/collectibles-shop/2003/1/static")));
    }

    fn cosmetic(sku: u64) -> Cosmetic {
        Cosmetic { sku: Id(sku), ..Default::default() }
    }

    fn picture(uri: &str) -> Picture {
        Picture { data: "data:image/png;base64,AA==".into(), uri: uri.into(), recent: None, sum: format!("sum of {uri}"), description: None }
    }

    fn body(step: &Step) -> &Value {
        match step {
            Step::Patch { body, .. } => body,
            Step::Tag(_) => panic!("not a PATCH"),
        }
    }

    #[test]
    fn a_new_picture_is_summed_as_it_was_picked_under_its_name() {
        // (Not the cropped one the body brings: web sums the file on picking it.)
        let new = |avatar, banner| Draft { avatar, banner, ..Default::default() };
        let sent = |guild, now: &Draft| -> Vec<Option<String>> {
            let steps = save_steps(guild, &Draft::default(), now, &[], false);
            steps.into_iter().map(|s| if let Step::Patch { path, sum, .. } = s { picture_md5(&path, sum).map(|h| h.1) } else { None }).collect()
        };
        let both = new(Some(Some(picture("a"))), Some(Some(picture("b"))));
        assert_eq!(sent(None, &both), [Some("user_default_profile_avatar=\"sum of a\"".to_string()), Some("user_default_profile_banner=\"sum of b\"".to_string())]);
        assert_eq!(sent(Some(Id(5)), &both), [Some("user_guild_profile_avatar=\"sum of a\"".to_string()), Some("user_guild_profile_banner=\"sum of b\"".to_string())]);
        // Taking a picture off, or wearing a recent one, brings no file.
        assert_eq!(sent(None, &new(Some(None), None)), [None]);
        assert_eq!(sent(None, &new(Some(Some(Picture { recent: Some(Id(4)), ..picture("r") })), None)), [None]);
    }

    #[test]
    fn nothing_changed_sends_nothing() {
        let was = Draft { name: "Crab".into(), bio: "hi".into(), ..Default::default() };
        assert!(save_steps(None, &was, &was.clone(), &[], false).is_empty());
        // (Spaces Discord's boxes trim away change nothing either.)
        let spaced = Draft { name: "Crab ".into(), bio: " hi".into(), ..was.clone() };
        assert!(save_steps(None, &was, &spaced, &[], false).is_empty());
    }

    #[test]
    fn main_profile_saves_the_account_then_the_profile() {
        let was = Draft { name: "Crab".into(), decoration: Some(cosmetic(9)), nameplate: Some(cosmetic(8)), effect: Some(cosmetic(7)), ..Default::default() };
        let now = Draft {
            name: "  ".into(),
            bio: "hello ".into(),
            pronouns: "they/them ".into(),
            theme: Some([1, 2]),
            avatar: Some(Some(picture("bytes://a"))),
            banner: Some(None),
            decoration: Some(cosmetic(10)),
            nameplate: None,
            effect: Some(cosmetic(20)),
            ..was.clone()
        };
        let worn = [ProfileCollectible { sku_id: Id(7), kind: 1 }, ProfileCollectible { sku_id: Id(30), kind: 3 }];
        let sent: Vec<Step> = save_steps(None, &was, &now, &worn, false).into();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0], Step::Patch { tag: "pe:user", path: "/users/@me".into(), body: json!({ "global_name": "", "avatar": "data:image/png;base64,AA==", "avatar_decoration_sku_id": "10", "nameplate_sku_id": null }), sum: Some("sum of bytes://a".into()) });
        // The frame stays; the new effect takes the old one's place.
        assert_eq!(sent[1], Step::Patch { tag: "pe:profile", path: "/users/@me/profile".into(), body: json!({ "bio": "hello", "pronouns": "they/them ", "theme_colors": [1, 2], "banner": null, "collectibles_sku_ids": ["30", "20"] }), sum: None });
    }

    #[test]
    fn a_bio_takes_what_discord_gives_the_account() {
        let with = |variant: i32| {
            let hash = crate::store::murmur3(b"2026-08-user-bio-max-length");
            crate::apex::Experiments::from_ready(&json!({ "assignments": { "1": { "42": { "assignments": [[hash, variant, 0, 0]] } } } }), Some(Id(42)))
        };
        assert_eq!([bio_limit(&with(1)), bio_limit(&with(0)), bio_limit(&Default::default())], [300, 190, 190]);
    }

    #[test]
    fn a_new_avatar_brings_its_description() {
        let named = Picture { description: Some("cat, added today".into()), ..picture("bytes://c") };
        for guild in [None, Some(Id(5))] {
            let sent: Vec<Step> = save_steps(guild, &Draft::default(), &Draft { avatar: Some(Some(named.clone())), ..Default::default() }, &[], false).into();
            assert_eq!(body(&sent[0]), &json!({ "avatar": "data:image/png;base64,AA==", "avatar_description": "cat, added today" }));
        }
    }

    #[test]
    fn a_recent_avatar_is_worn_by_its_id() {
        let now = Draft { avatar: Some(Some(Picture { recent: Some(Id(44)), ..picture("bytes://r") })), ..Default::default() };
        let sent: Vec<Step> = save_steps(None, &Draft::default(), &now, &[], false).into();
        assert_eq!(body(&sent[0]), &json!({ "avatar_id": "44" }));
    }

    #[test]
    fn a_server_profile_uses_the_servers_endpoints() {
        let was = Draft { theme: Some([1, 2]), ..Default::default() };
        let now = Draft { name: "Nick".into(), pronouns: "they/them".into(), nameplate: Some(cosmetic(4)), theme: None, ..Default::default() };
        let sent: Vec<Step> = save_steps(Some(Id(5)), &was, &now, &[], false).into();
        assert_eq!(sent[0], Step::Patch { tag: "pe:user", path: "/guilds/5/members/@me".into(), body: json!({ "nick": "Nick" }), sum: None });
        // (Back to the main profile's theme.)
        assert_eq!(sent[1], Step::Patch { tag: "pe:profile", path: "/guilds/5/profile/@me".into(), body: json!({ "pronouns": "they/them", "theme_colors": [null, null] }), sum: None });
    }

    #[test]
    fn a_cleared_nickname_is_sent_empty() {
        let was = Draft { name: "Nick".into(), ..Default::default() };
        let sent: Vec<Step> = save_steps(Some(Id(5)), &was, &Draft::default(), &[], false).into();
        assert_eq!(body(&sent[0]), &json!({ "nick": "" }));
    }

    #[test]
    fn a_name_style_is_sent_whole_and_cleared_whole() {
        let styled = Draft { style: Some(DisplayNameStyle { font_id: 3, effect_id: 2, colors: vec![1, 2] }), ..Default::default() };
        let sent: Vec<Step> = save_steps(None, &Draft::default(), &styled, &[], false).into();
        assert_eq!(sent.len(), 1);
        assert_eq!(body(&sent[0]), &json!({ "display_name_font_id": 3, "display_name_effect_id": 2, "display_name_colors": [1, 2] }));
        let cleared: Vec<Step> = save_steps(None, &styled, &Draft::default(), &[], false).into();
        assert_eq!(body(&cleared[0]), &json!({ "display_name_font_id": null, "display_name_effect_id": null, "display_name_colors": null }));
    }

    #[test]
    fn a_new_server_tag_is_saved_last() {
        let was = Draft { tag: Some(Id(3)), ..Default::default() };
        let now = Draft { bio: "x".into(), tag: None, ..Default::default() };
        let sent: Vec<Step> = save_steps(None, &was, &now, &[], false).into();
        assert_eq!(sent.last(), Some(&Step::Tag(None)));
        assert_eq!(server_tag_body(None), json!({ "identity_guild_id": null, "identity_enabled": false }));
        assert_eq!(server_tag_body(Some(Id(3))), json!({ "identity_guild_id": "3", "identity_enabled": true }));
    }

    #[test]
    fn owned_collectibles_include_bundles_and_variants_but_not_expired_ones() {
        let purchases = json!([
            { "name": "Bundle", "items": [{ "type": 0, "sku_id": "1", "asset": "a_one" }, { "type": 1, "sku_id": "2", "thumbnailPreviewSrc": "https://x/t.png" }] },
            { "name": "Plates", "items": [], "variants": [{ "name": "Red", "items": [{ "type": 2, "sku_id": "4", "asset": "plate", "palette": "crimson" }] }] },
            { "name": "Again", "items": [{ "type": 0, "sku_id": "1" }] },
            { "name": "Old", "expires_at": "2020-01-01T00:00:00+00:00", "items": [{ "type": 0, "sku_id": "9" }] }
        ]);
        let got = owned(&purchases, chrono::Utc::now());
        let ids: Vec<_> = got.iter().map(|o| (o.kind, o.item.sku.0)).collect();
        assert_eq!(ids, [(0, 1), (1, 2), (2, 4)]);
        assert_eq!(got[1].picture.as_deref(), Some("https://x/t.png"));
        assert_eq!(got[2].name, "Red");
        assert!(got[2].plate.as_ref().is_some_and(|u| u.nameplate_url().is_some()));
    }

    #[test]
    fn pictures_compare_by_name_and_cosmetics_by_item() {
        assert_eq!(picture("bytes://a"), Picture { data: "other".into(), ..picture("bytes://a") });
        assert_ne!(picture("bytes://a"), picture("bytes://b"));
        assert_eq!(cosmetic(1), Cosmetic { asset: "x".into(), ..cosmetic(1) });
    }

    #[test]
    fn a_challenged_save_asks_for_the_captcha_once() {
        let error = r#"Discord returned 400: {"captcha_key":["x"],"captcha_sitekey":"k","captcha_service":"hcaptcha"}"#;
        assert!(captcha_for(error, false).is_some());
        // Refused again after you solved it: an error, not another round.
        assert!(captcha_for(error, true).is_none());
        assert!(captcha_for("Discord returned 400: {}", false).is_none());
    }

    /// Without Nitro the theme goes with the bio, and only a change of either is sent.
    #[test]
    fn a_theme_without_nitro_is_saved_in_the_bio() {
        let was = Draft { bio: "hello ".into(), theme: Some([1, 2]), ..Default::default() };
        let bio = |now: &Draft| save_steps(None, &was, now, &[], true).iter().map(|s| body(s).clone()).collect::<Vec<_>>();
        assert!(bio(&was).is_empty());
        let coloured = Draft { theme: Some([0x5865F2, 0xFF]), ..was.clone() };
        assert_eq!(bio(&coloured), [json!({ "bio": format!("hello{}", fake_profile_themes::hide([0x5865F2, 0xFF])) })]);
        assert_eq!(bio(&Draft { theme: None, ..was.clone() }), [json!({ "bio": "hello" })]);
        assert_eq!(bio(&Draft { bio: "bye".into(), ..was.clone() }), [json!({ "bio": format!("bye{}", fake_profile_themes::hide([1, 2])) })], "typing keeps the colours");
    }

    #[test]
    fn the_card_follows_the_scrolling_as_far_as_the_form_goes() {
        assert_eq!(card_offset(-20.0, 600.0, 500.0, 1000.0), 0.0);
        assert_eq!(card_offset(200.0, 600.0, 500.0, 1000.0), 200.0);
        assert_eq!(card_offset(900.0, 600.0, 500.0, 1000.0), 500.0, "their ends meet");
        assert_eq!(card_offset(150.0, 600.0, 700.0, 1000.0), 50.0, "a tall one shows its end");
        assert_eq!(card_offset(900.0, 600.0, 700.0, 300.0), 0.0, "a form shorter than the card");
    }
}
