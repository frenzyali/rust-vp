//! Online links: the small window a link is pasted into, the channel list a link can turn out to
//! be, and its tab in the panel. A link only goes online when the person presses Open or picks a
//! channel. Links often carry a user name and password: they are never saved, and only the name of
//! the site is shown.
use egui::{Align, Align2, CornerRadius, Id, Layout, Rect, Sense, Ui, pos2, vec2};

use super::actions::Action;
use super::theme::{R_SEG, S1, S2, S3, S4, Text};
use super::widgets::{self, Button, Head, colors, note, one_line, put, region};

/// TODO(A): the one place the app meets the player for links (issue 138). Until the `contract` PR
/// is in `dev` this stands in for `Player::open_link` and `Player::take_channels`.
pub mod engine {
    use rust_vp_player::Player;

    #[derive(Debug, Clone)]
    pub struct Channel {
        pub name: String,
        pub link: String,
        pub group: Option<String>,
    }

    pub fn open_link(_player: &mut Player, _link: &str) -> Result<(), String> {
        Err("This version cannot play links yet.".to_owned())
    }

    pub fn take_channels(_player: &mut Player) -> Option<Vec<Channel>> {
        None
    }
}

use engine::Channel;

/// What was typed or pasted, as a web address; `None` when it cannot be one.
pub fn clean_link(typed: &str) -> Option<String> {
    let text = typed.trim();
    if text.is_empty() || text.contains(char::is_whitespace) || text.contains('\\') {
        return None;
    }
    match text.split_once("://") {
        Some((scheme, rest)) => {
            let web = scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https");
            (web && !rest.is_empty()).then(|| text.to_owned())
        }
        // "example.com/live.m3u8", as browsers accept it.
        None => text.split('/').next().is_some_and(|host| host.contains('.')).then(|| format!("https://{text}")),
    }
}

/// The site a link leads to: all of a link that is ever shown.
pub fn site(link: &str) -> &str {
    let rest = link.split_once("://").map_or(link, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.rsplit_once('@').map_or(host, |(_, host)| host)
}

/// The channel list that is open, and what is shown of it.
#[derive(Default)]
pub struct Channels {
    list: Vec<Channel>,
    groups: Vec<String>,
    query: String,
    group: Option<String>,
    /// Places in `list` that match the search and the group. Worked out when those change, not on
    /// every frame: lists can be tens of thousands long.
    shown: Vec<usize>,
    /// The channel last picked.
    playing: Option<usize>,
}

impl Channels {
    pub fn set(&mut self, list: Vec<Channel>) {
        let mut groups: Vec<String> = list.iter().filter_map(|channel| channel.group.clone()).collect();
        groups.sort_unstable();
        groups.dedup();
        *self = Self { list, groups, ..Self::default() };
        self.filter();
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// The channel at `index`, now marked as the one picked.
    pub fn pick(&mut self, index: usize) -> Option<&Channel> {
        let channel = self.list.get(index)?;
        self.playing = Some(index);
        Some(channel)
    }

    fn filter(&mut self) {
        let query = self.query.trim().to_lowercase();
        let group = self.group.as_deref();
        self.shown = self
            .list
            .iter()
            .enumerate()
            .filter(|(_, c)| group.is_none_or(|g| c.group.as_deref() == Some(g)))
            .filter(|(_, c)| query.is_empty() || c.name.to_lowercase().contains(&query))
            .map(|(index, _)| index)
            .collect();
    }
}

const ROW: f32 = 32.0;

/// The "Links" tab of the panel, in `rect`.
pub fn panel(ui: &mut Ui, rect: Rect, channels: &mut Channels, can_play: bool, actions: &mut Vec<Action>) {
    let c = colors(ui);
    let mut body = region(ui, "panel_links", rect, Layout::top_down(Align::Min));
    let ui = &mut body;
    ui.spacing_mut().item_spacing = vec2(0.0, S2);
    if Button::new("Open a link\u{2026}").enabled(can_play).show(ui).clicked() {
        actions.push(Action::LinkBox);
    }
    if channels.is_empty() {
        note(ui, "Paste the address of a video, a live stream or a TV channel list. A channel list shows here.");
        return;
    }
    let mut changed = ui.add(egui::TextEdit::singleline(&mut channels.query).hint_text("Search channels").font(Text::Body.regular()).desired_width(f32::INFINITY)).changed();
    if !channels.groups.is_empty() {
        let chosen = channels.group.clone().unwrap_or_else(|| "All groups".to_owned());
        egui::ComboBox::from_id_salt("channel_group").selected_text(chosen).width(ui.available_width()).height(280.0).show_ui(ui, |ui| {
            changed |= ui.selectable_value(&mut channels.group, None, "All groups").changed();
            for group in &channels.groups {
                changed |= ui.selectable_value(&mut channels.group, Some(group.clone()), group).changed();
            }
        });
    }
    if changed {
        channels.filter();
    }
    if channels.shown.is_empty() {
        note(ui, "No channel matches.");
        return;
    }
    // Only the rows in sight are built.
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, ROW, channels.shown.len(), |ui, rows| {
        for &index in channels.shown.get(rows).unwrap_or_default() {
            let Some(channel) = channels.list.get(index) else { continue };
            let now = channels.playing == Some(index);
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
            if now || response.hovered() {
                ui.painter().rect_filled(rect, CornerRadius::same(R_SEG), if response.hovered() { c.surface_3 } else { c.surface_2 });
            }
            let font = if now { Text::Body.strong() } else { Text::Body.regular() };
            let name = one_line(ui, &channel.name, font, c.text, rect.width() - 2.0 * S2);
            put(ui.painter(), pos2(rect.left() + S2, rect.center().y), Align2::LEFT_CENTER, name);
            if response.clicked() && can_play {
                actions.push(Action::PlayChannel(index));
            }
        }
    });
}

const WIDTH: f32 = 480.0;

/// The window a link is pasted into. `text` is what is in the box; `focus` asks for the keyboard.
pub fn window(ctx: &egui::Context, text: &mut String, focus: &mut bool) -> Vec<Action> {
    let mut actions = Vec::new();
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        actions.push(Action::LinkClose);
    }
    let screen = ctx.content_rect();
    widgets::floating(ctx, Id::unique("link_window"), Align2::CENTER_CENTER, screen.center(), WIDTH.min(screen.width() - 2.0 * S4), 16, |ui| {
        if Head::new("Open a link").close().show(ui).close {
            actions.push(Action::LinkClose);
        }
        let field = Rect::from_min_size(pos2(ui.cursor().left() + S3, ui.cursor().top()), vec2(ui.available_width() - 2.0 * S3, 36.0));
        let edit = egui::TextEdit::singleline(text)
            .hint_text("Paste a link here (Ctrl+V)")
            .font(Text::Body.regular())
            .margin(egui::Margin::symmetric(S3 as i8, S2 as i8))
            .desired_width(field.width() - 2.0 * S3);
        let edited = ui.put(field, edit);
        if std::mem::take(focus) {
            edited.request_focus();
        }
        note(ui, "A video, a live stream or a TV channel list. YouTube pages do not work yet.");
        let usable = clean_link(text).is_some();
        let entered = usable && edited.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 36.0 + S2), Sense::hover());
        let mut row = region(ui, "link_buttons", Rect::from_min_max(pos2(rect.left() + S3, rect.top()), pos2(rect.right() - S3, rect.bottom() - S2)), Layout::left_to_right(Align::Center));
        if Button::new("Open").primary().enabled(usable).show(&mut row).clicked() || entered {
            actions.push(Action::LinkOpen);
        }
        row.add_space(S1);
        if Button::new("Cancel").show(&mut row).clicked() {
            actions.push(Action::LinkClose);
        }
    });
    actions
}

#[cfg(test)]
mod tests {
    use super::engine::Channel;
    use super::{Channels, clean_link, site};

    #[test]
    fn only_web_addresses_are_links() {
        assert_eq!(clean_link(" https://a.tv/x.m3u8 ").as_deref(), Some("https://a.tv/x.m3u8"));
        assert_eq!(clean_link("a.tv/x.m3u8").as_deref(), Some("https://a.tv/x.m3u8"));
        for bad in ["", "hello", "file:///c:/a.mp4", "rtmp://a.tv/x", "C:\\films\\a.mp4", "two words.com", "https://"] {
            assert_eq!(clean_link(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_password_in_a_link_is_never_shown() {
        assert_eq!(site("http://name:secret@tv.example:8080/get?password=x"), "tv.example:8080");
        assert_eq!(site("https://tv.example?token=x"), "tv.example");
    }

    #[test]
    fn channels_are_found_by_name_and_group() {
        let channel = |name: &str, group: &str| Channel { name: name.into(), link: "http://a.tv".into(), group: Some(group.into()) };
        let mut channels = Channels::default();
        channels.set(vec![channel("World News", "News"), channel("Cup", "Sports"), channel("Local news", "News")]);
        assert_eq!(channels.groups, ["News", "Sports"]);
        channels.query = "NEWS".into();
        channels.filter();
        assert_eq!(channels.shown, [0, 2]);
        channels.group = Some("Sports".into());
        channels.filter();
        assert!(channels.shown.is_empty());
        assert_eq!(channels.pick(1).map(|c| c.name.as_str()), Some("Cup"));
        assert!(channels.pick(9).is_none());
    }
}
