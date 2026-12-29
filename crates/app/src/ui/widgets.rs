//! The small parts the interface is built from: icon button, button, row, tile, switch, segmented
//! choice, slider, stepper, chip, key cap, and the text helpers they share.
//!
//! They paint themselves with flat, opaque fills (the picture is a window of its own above the
//! interface, so nothing can be see-through or cast a shadow) and never move by themselves.
//! Colours, corners, spacing and text sizes all come from `theme.rs`.
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat, TextWrapping};
use egui::{Align2, Color32, CornerRadius, FontId, Galley, Id, Layout, Painter, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2};

use super::icons::{self, Icon};
use super::theme::{self, Colors, R_CTL, R_SEG, ROW, S1, S2, S3, Text};

pub fn colors(ui: &Ui) -> Colors {
    theme::colors(ui.ctx())
}

// ------------------------------------------------------------------ places

/// A part of the window with a layout of its own: `rect`, filled from the left, the right or the
/// top. `name` must be different for every region on screen (it keeps what is in it apart).
pub fn region(ui: &mut Ui, name: &str, rect: Rect, layout: Layout) -> Ui {
    let mut region = ui.new_child(UiBuilder::new().scope_id(Id::unique(name)).max_rect(rect).layout(layout));
    region.spacing_mut().item_spacing = Vec2::ZERO;
    region
}

/// A card that floats over everything else (a popover, a small window): `pivot` of it sits at
/// `at`, it is `width` wide outside and as high as what is in it. Returns what `contents`
/// returned and the space the card takes.
///
/// The card is an `Area` of its own, so the video (a window above the interface) makes room for it.
pub fn floating<R>(ctx: &egui::Context, id: Id, pivot: Align2, at: Pos2, width: f32, radius: u8, contents: impl FnOnce(&mut Ui) -> R) -> (R, Rect) {
    let c = theme::colors(ctx);
    let before = ctx.memory(|memory| memory.area_rect(id)).map(|rect| rect.size());
    let room = ctx.content_rect().height();
    let area = egui::Area::new(id).order(egui::Order::Foreground).pivot(pivot).fixed_pos(at).fade_in(false);
    let shown = area.show(ctx, |ui| {
        // egui gives an area the room it took the last time (400 points the first time): a list
        // that scrolls could then never grow. The window is the limit.
        ui.set_max_height(room);
        let frame = egui::Frame::new().fill(c.surface).stroke(Stroke::new(1.0, c.line)).corner_radius(CornerRadius::same(radius)).inner_margin(S2);
        frame
            .show(ui, |ui| {
                ui.set_width((width - 2.0 * S2 - 2.0).max(0.0));
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                contents(ui)
            })
            .inner
    });
    let rect = shown.response.rect;
    // The size was not known (shown for the first time) or has changed (other contents): the card
    // was laid out in the wrong place, so this frame is done again before anybody sees it.
    if before != Some(rect.size()) {
        ctx.request_discard("the size of a floating card");
    }
    (shown.inner, rect)
}

// ------------------------------------------------------------------ text

/// A small label in capital letters, a little spread out (tiles, "Carry on watching").
pub fn caps(ui: &Ui, text: &str, color: Color32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    let format = TextFormat { font_id: Text::Tiny.strong(), color, extra_letter_spacing: 0.8, ..Default::default() };
    job.append(&text.to_uppercase(), 0.0, format);
    job.wrap.max_width = f32::INFINITY;
    ui.painter().layout_job(job)
}

/// One line of text, cut short with "…" when it is wider than `width`.
pub fn one_line(ui: &Ui, text: &str, font: FontId, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping { max_width: width.max(0.0), max_rows: 1, break_anywhere: true, ..Default::default() };
    ui.painter().layout_job(job)
}

/// Text that wraps at `width`, with the line distance of its size.
pub fn paragraph(ui: &Ui, text: &str, size: Text, color: Color32, width: f32) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    let format = TextFormat { font_id: size.regular(), color, line_height: Some(size.line()), ..Default::default() };
    job.append(text, 0.0, format);
    job.wrap.max_width = width.max(0.0);
    ui.painter().layout_job(job)
}

/// Paints laid-out text with `anchor` of its box at `pos`; returns where it ended up.
pub fn put(painter: &Painter, pos: Pos2, anchor: Align2, galley: Arc<Galley>) -> Rect {
    let rect = anchor.anchor_size(pos, galley.size());
    painter.galley(rect.min, galley, Color32::PLACEHOLDER);
    rect
}

/// A piece of text as a widget of its own: takes its space in the layout and paints itself.
pub fn label(ui: &mut Ui, text: &str, font: FontId, color: Color32) -> Response {
    let galley = one_line(ui, text, font, color, ui.available_width());
    let (rect, response) = ui.allocate_exact_size(galley.size(), Sense::hover());
    put(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, galley);
    response
}

/// The outline that shows which control the keyboard is on.
fn focus_ring(ui: &Ui, response: &Response, rect: Rect, radius: u8) {
    if response.has_focus() {
        ui.painter().rect_stroke(rect, CornerRadius::same(radius), Stroke::new(2.0, colors(ui).text), StrokeKind::Inside);
    }
}

// ------------------------------------------------------------------ key cap and tooltip

const KEY_HEIGHT: f32 = 22.0;

fn key_galley(ui: &Ui, key: &str) -> Arc<Galley> {
    one_line(ui, key, Text::Caption.regular(), colors(ui).text_2, f32::INFINITY)
}

fn key_width(galley: &Galley, height: f32) -> f32 {
    (galley.size().x + 12.0).max(height)
}

fn paint_key(ui: &Ui, rect: Rect, galley: Arc<Galley>) {
    let c = colors(ui);
    ui.painter().rect(rect, CornerRadius::same(6), c.surface_2, Stroke::new(1.0, c.line), StrokeKind::Inside);
    put(ui.painter(), rect.center(), Align2::CENTER_CENTER, galley);
}

/// A key cap as a widget (the welcome screen shows "Ctrl" and "O").
pub fn key(ui: &mut Ui, text: &str) -> Response {
    let galley = key_galley(ui, text);
    let (rect, response) = ui.allocate_exact_size(vec2(key_width(&galley, KEY_HEIGHT), KEY_HEIGHT), Sense::hover());
    paint_key(ui, rect, galley);
    response
}

/// The small label that shows when the pointer rests on a control: what it does, and its key.
pub fn tip(response: Response, text: &str, key: Option<&str>) -> Response {
    // Far enough from a button on the bar to clear the seek line above it.
    egui::Tooltip::for_enabled(&response).gap(16.0).show(|ui| {
        const HEIGHT: f32 = 18.0;
        let c = colors(ui);
        let words = one_line(ui, text, Text::Caption.regular(), c.text, f32::INFINITY);
        let cap = key.map(|key| key_galley(ui, key));
        let cap_width = cap.as_ref().map_or(0.0, |galley| key_width(galley, HEIGHT));
        let width = words.size().x + if cap.is_some() { S2 + cap_width } else { 0.0 };
        let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::hover());
        put(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, words);
        if let Some(cap) = cap {
            paint_key(ui, Rect::from_min_max(pos2(rect.right() - cap_width, rect.top()), rect.max), cap);
        }
    });
    response
}

// ------------------------------------------------------------------ icon button

/// A button that is only an icon. Give it a [`tip`], so that it has a name.
#[must_use]
pub struct IconButton {
    icon: Icon,
    size: Vec2,
    icon_size: f32,
    quiet: bool,
    on: bool,
    open: bool,
    enabled: bool,
    on_surface: bool,
}

impl IconButton {
    pub fn new(icon: Icon) -> Self {
        Self { icon, size: Vec2::splat(theme::IB), icon_size: theme::ICON, quiet: false, on: false, open: false, enabled: true, on_surface: false }
    }

    /// Another size for the button and the icon in it.
    pub fn sized(mut self, button: f32, icon: f32) -> Self {
        self.size = Vec2::splat(button);
        self.icon_size = icon;
        self
    }

    pub fn wide(mut self, width: f32) -> Self {
        self.size.x = width;
        self
    }

    /// Greyer until pointed at: for buttons that are not the main thing.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// What it switches is on: accent colour and a small line under it.
    pub fn on(mut self, on: bool) -> Self {
        self.on = on;
        self
    }

    /// Its popover is showing.
    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// It sits on a popover or panel, not on the bar: pointing at it needs the next lighter fill.
    pub fn on_surface(mut self) -> Self {
        self.on_surface = true;
        self
    }

    fn sense(&self) -> Sense {
        if self.enabled { Sense::click() } else { Sense::hover() }
    }

    /// The next thing in the layout.
    pub fn show(self, ui: &mut Ui) -> Response {
        let (rect, response) = ui.allocate_exact_size(self.size, self.sense());
        self.finish(ui, rect, response)
    }

    /// At a place of the caller's choosing (its size is that of `rect`).
    pub fn put(mut self, ui: &Ui, rect: Rect, id: Id) -> Response {
        self.size = rect.size();
        let response = ui.interact(rect, id, self.sense());
        self.finish(ui, rect, response)
    }

    fn finish(self, ui: &Ui, rect: Rect, response: Response) -> Response {
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let c = colors(ui);
        let pointed = self.enabled && (response.hovered() || response.is_pointer_button_down_on());
        let radius = if self.size.y < theme::IB { 8 } else { R_CTL };
        if pointed || self.open {
            ui.painter().rect_filled(rect, CornerRadius::same(radius), if self.on_surface { c.surface_3 } else { c.surface_2 });
        }
        let color = match () {
            () if !self.enabled => c.text_3,
            () if self.on => c.accent,
            () if self.quiet && !pointed && !self.open => c.text_2,
            () => c.text,
        };
        icons::paint(ui.painter(), self.icon, rect.center(), self.icon_size, color);
        if self.on {
            let inset = (rect.width() - 14.0) / 2.0;
            let line = Rect::from_min_max(pos2(rect.left() + inset, rect.bottom() - 5.0), pos2(rect.right() - inset, rect.bottom() - 3.0));
            ui.painter().rect_filled(line, CornerRadius::same(1), c.accent);
        }
        focus_ring(ui, &response, rect, radius);
        response
    }
}

// ------------------------------------------------------------------ button

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Normal,
    Primary,
    Ghost,
}

/// A button with words on it.
#[must_use]
pub struct Button<'a> {
    text: &'a str,
    icon: Option<Icon>,
    kind: Kind,
    height: f32,
    enabled: bool,
    width: Option<f32>,
}

impl<'a> Button<'a> {
    pub fn new(text: &'a str) -> Self {
        Self { text, icon: None, kind: Kind::Normal, height: 36.0, enabled: true, width: None }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The one thing to do here: filled with the accent.
    pub fn primary(mut self) -> Self {
        self.kind = Kind::Primary;
        self
    }

    /// No fill until pointed at.
    pub fn ghost(mut self) -> Self {
        self.kind = Kind::Ghost;
        self
    }

    pub fn small(mut self) -> Self {
        self.height = 28.0;
        self
    }

    pub fn big(mut self) -> Self {
        self.height = 44.0;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// As wide as this, whatever the words need.
    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }

    /// Padding at the sides, corner, text size: they go with the height.
    fn shape(&self) -> (f32, u8, Text) {
        match self.height {
            h if h < 30.0 => (10.0, 8, Text::Caption),
            h if h > 40.0 => (20.0, 12, Text::Body),
            _ => (14.0, R_CTL, Text::Body),
        }
    }

    fn icon_space(&self) -> f32 {
        if self.icon.is_some() { 18.0 + S2 } else { 0.0 }
    }

    fn words(&self, ui: &Ui) -> Arc<Galley> {
        let (padding, _, size) = self.shape();
        let limit = self.width.map_or(f32::INFINITY, |width| width - 2.0 * padding - self.icon_space());
        // The colour is filled in when it is painted, once it is known whether the pointer is on the button.
        one_line(ui, self.text, size.strong(), Color32::PLACEHOLDER, limit)
    }

    /// The room the button takes.
    pub fn size(&self, ui: &Ui) -> Vec2 {
        let width = self.width.unwrap_or_else(|| self.words(ui).size().x + self.icon_space() + 2.0 * self.shape().0);
        vec2(width, self.height)
    }

    fn sense(&self) -> Sense {
        if self.enabled { Sense::click() } else { Sense::hover() }
    }

    /// The next thing in the layout.
    pub fn show(self, ui: &mut Ui) -> Response {
        let (rect, response) = ui.allocate_exact_size(self.size(ui), self.sense());
        self.finish(ui, rect, response)
    }

    /// At a place of the caller's choosing (as wide and high as `rect`).
    pub fn put(mut self, ui: &Ui, rect: Rect, id: Id) -> Response {
        self.width = Some(rect.width());
        self.height = rect.height();
        let response = ui.interact(rect, id, self.sense());
        self.finish(ui, rect, response)
    }

    fn finish(self, ui: &Ui, rect: Rect, response: Response) -> Response {
        let c = colors(ui);
        let (_, radius, _) = self.shape();
        let icon_space = self.icon_space();
        let words = self.words(ui);
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let pointed = self.enabled && (response.hovered() || response.is_pointer_button_down_on());
        let (fill, ink) = match self.kind {
            Kind::Primary if !self.enabled => (Some(c.surface_2), c.text_3),
            Kind::Primary => (Some(if pointed { c.accent_hover } else { c.accent }), c.on_accent),
            Kind::Normal if !self.enabled => (Some(c.surface_2), c.text_3),
            Kind::Normal => (Some(if pointed { c.surface_3 } else { c.surface_2 }), c.text),
            Kind::Ghost if !self.enabled => (None, c.text_3),
            Kind::Ghost => (pointed.then_some(c.surface_2), if pointed { c.text } else { c.text_2 }),
        };
        if let Some(fill) = fill {
            ui.painter().rect_filled(rect, CornerRadius::same(radius), fill);
        }
        let content = words.size().x + icon_space;
        let mut x = rect.center().x - content / 2.0;
        if let Some(icon) = self.icon {
            icons::paint(ui.painter(), icon, pos2(x + 9.0, rect.center().y), 18.0, ink);
            x += icon_space;
        }
        ui.painter().galley(pos2(x, rect.center().y - words.size().y / 2.0), words, ink);
        focus_ring(ui, &response, rect, radius);
        response
    }
}

/// Words that act like a link: small, grey, lighter when pointed at (and a fill behind them).
pub fn text_button(ui: &mut Ui, text: &str, before: Option<Icon>, after: Option<Icon>) -> Response {
    let c = colors(ui);
    let words = one_line(ui, text, Text::Caption.regular(), Color32::PLACEHOLDER, f32::INFINITY);
    let icon = |on: bool| if on { 14.0 + S1 } else { 0.0 };
    let width = words.size().x + icon(before.is_some()) + icon(after.is_some()) + 2.0 * S2;
    let (rect, response) = ui.allocate_exact_size(vec2(width, 26.0), Sense::click());
    let pointed = response.hovered() || response.is_pointer_button_down_on();
    if pointed {
        ui.painter().rect_filled(rect, CornerRadius::same(R_SEG), c.surface_3);
    }
    let ink = if pointed { c.text } else { c.text_2 };
    let mut x = rect.left() + S2;
    if let Some(before) = before {
        icons::paint(ui.painter(), before, pos2(x + 7.0, rect.center().y), 14.0, ink);
        x += icon(true);
    }
    let end = x + words.size().x;
    ui.painter().galley(pos2(x, rect.center().y - words.size().y / 2.0), words, ink);
    if let Some(after) = after {
        icons::paint(ui.painter(), after, pos2(end + S1 + 7.0, rect.center().y), 14.0, ink);
    }
    focus_ring(ui, &response, rect, R_SEG);
    response
}

// ------------------------------------------------------------------ switch

const SWITCH: Vec2 = Vec2::new(36.0, 20.0);

fn paint_switch(ui: &Ui, rect: Rect, on: bool) {
    let c = colors(ui);
    ui.painter().rect_filled(rect, CornerRadius::same(10), if on { c.accent } else { c.rail });
    let x = if on { rect.right() - 10.0 } else { rect.left() + 10.0 };
    ui.painter().circle_filled(pos2(x, rect.center().y), 7.0, if on { c.on_accent } else { c.knob });
}

// ------------------------------------------------------------------ row

/// A row in a popover or list: a label, and around it whatever the row needs.
#[must_use]
pub struct Row<'a> {
    label: &'a str,
    plain: bool,
    lead: Option<Icon>,
    swatch: Option<[Color32; 3]>,
    when: Option<&'a str>,
    sub: Option<&'a str>,
    value: Option<&'a str>,
    key: Option<&'a str>,
    trail: Option<Icon>,
    checked: bool,
    toggle: Option<bool>,
    now: bool,
    enabled: bool,
    height: f32,
}

impl<'a> Row<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            plain: false,
            lead: None,
            swatch: None,
            when: None,
            sub: None,
            value: None,
            key: None,
            trail: None,
            checked: false,
            toggle: None,
            now: false,
            enabled: true,
            height: ROW,
        }
    }

    /// The label in the normal weight (lists of things, as opposed to names of settings).
    pub fn plain(mut self) -> Self {
        self.plain = true;
        self
    }

    /// An icon before the label.
    pub fn lead(mut self, icon: Icon) -> Self {
        self.lead = Some(icon);
        self
    }

    /// A round sample of a theme before the label: its surface, its outline and its accent.
    pub fn swatch(mut self, surface: Color32, line: Color32, accent: Color32) -> Self {
        self.swatch = Some([surface, line, accent]);
        self
    }

    /// A time before the label (a chapter's start).
    pub fn when(mut self, when: &'a str) -> Self {
        self.when = Some(when);
        self
    }

    /// A second, smaller line under the label. It wraps, and the row grows with it.
    pub fn sub(mut self, sub: &'a str) -> Self {
        self.sub = Some(sub);
        self
    }

    /// Small grey text at the right: what the setting is now.
    pub fn value(mut self, value: &'a str) -> Self {
        self.value = Some(value);
        self
    }

    /// The key that does the same.
    pub fn key(mut self, key: &'a str) -> Self {
        self.key = Some(key);
        self
    }

    /// An icon at the right end: an arrow for "more behind this", or what the row does.
    pub fn trail(mut self, icon: Icon) -> Self {
        self.trail = Some(icon);
        self
    }

    /// This is the chosen one of a list: a tick at the right.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// A switch at the right; clicking anywhere on the row flips it.
    pub fn toggle(mut self, on: bool) -> Self {
        self.toggle = Some(on);
        self
    }

    /// This is what plays now (a chapter): accent colour.
    pub fn now(mut self, now: bool) -> Self {
        self.now = now;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn show(self, ui: &mut Ui) -> Response {
        let c = colors(ui);
        let width = ui.available_width();
        let (left_pad, right_pad) = (S3, S2);
        let mut text_left = left_pad;
        if self.when.is_some() {
            text_left += 52.0;
        }
        if self.lead.is_some() || self.swatch.is_some() {
            text_left += theme::ICON + S3;
        }
        let mut right = width - right_pad;
        if self.toggle.is_some() {
            right -= SWITCH.x + S3;
        }
        if self.trail.is_some() || self.checked {
            right -= theme::ICON + S2;
        }
        let cap = self.key.map(|key| key_galley(ui, key));
        if let Some(cap) = &cap {
            right -= key_width(cap, KEY_HEIGHT) + S2;
        }
        let room = (right - text_left).max(0.0);
        let value = self.value.map(|value| one_line(ui, value, Text::Caption.regular(), if self.enabled { c.text_2 } else { c.text_3 }, room * 0.6));
        let value_width = value.as_ref().map_or(0.0, |galley| galley.size().x + S3);
        let label_color = match () {
            () if !self.enabled => c.text_3,
            () if self.now => c.accent,
            () => c.text,
        };
        let font = if self.plain && !self.now { Text::Body.regular() } else { Text::Body.strong() };
        let label = one_line(ui, self.label, font, label_color, room - value_width);
        let sub = self.sub.map(|sub| paragraph(ui, sub, Text::Caption, c.text_3, room - value_width));
        let height = sub.as_ref().map_or(self.height, |sub| (9.0 + Text::Body.line() + 2.0 + sub.size().y + 9.0).max(self.height));

        let sense = if self.enabled { Sense::click() } else { Sense::hover() };
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), sense);
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let painter = ui.painter();
        if self.enabled && (response.hovered() || response.is_pointer_button_down_on()) {
            painter.rect_filled(rect, CornerRadius::same(R_SEG), c.surface_3);
        }
        // With a second line everything hangs from the top; otherwise it sits in the middle.
        let middle = if sub.is_some() { rect.top() + 9.0 + Text::Body.line() / 2.0 } else { rect.center().y };
        let mut x = rect.left() + left_pad;
        if let Some(when) = self.when {
            let ink = if self.now { c.accent } else { c.text_3 };
            put(painter, pos2(x, middle), Align2::LEFT_CENTER, one_line(ui, when, Text::Caption.regular(), ink, 52.0));
            x += 52.0;
        }
        if let Some(lead) = self.lead {
            icons::paint(painter, lead, pos2(x + theme::ICON / 2.0, middle), theme::ICON, if self.enabled { c.text_2 } else { c.text_3 });
        }
        if let Some([surface, line, accent]) = self.swatch {
            icons::swatch(painter, pos2(x + theme::ICON / 2.0, middle), surface, line, accent);
        }
        let text_x = rect.left() + text_left;
        put(painter, pos2(text_x, middle), Align2::LEFT_CENTER, label);
        if let Some(sub) = sub {
            painter.galley(pos2(text_x, rect.top() + 9.0 + Text::Body.line() + 2.0), sub, c.text_3);
        }

        let mut x = rect.right() - right_pad;
        if let Some(on) = self.toggle {
            let switch = Rect::from_min_size(pos2(x - SWITCH.x, middle - SWITCH.y / 2.0), SWITCH);
            paint_switch(ui, switch, on);
            x -= SWITCH.x + S3;
        }
        if self.checked {
            icons::paint(painter, Icon::Check, pos2(x - theme::ICON / 2.0, middle), theme::ICON, c.accent);
            x -= theme::ICON + S2;
        } else if let Some(trail) = self.trail {
            let ink = if self.now { c.accent } else { c.text_3 };
            icons::paint(painter, trail, pos2(x - theme::ICON / 2.0, middle), 18.0, ink);
            x -= theme::ICON + S2;
        }
        if let Some(cap) = cap {
            let cap_width = key_width(&cap, KEY_HEIGHT);
            paint_key(ui, Rect::from_min_size(pos2(x - cap_width, middle - KEY_HEIGHT / 2.0), vec2(cap_width, KEY_HEIGHT)), cap);
            x -= cap_width + S2;
        }
        if let Some(value) = value {
            put(painter, pos2(x, middle), Align2::RIGHT_CENTER, value);
        }
        focus_ring(ui, &response, rect, R_SEG);
        response
    }
}

// ------------------------------------------------------------------ tiles

/// One of the tiles at the top of the Controls popover.
pub struct Tile<'a> {
    pub icon: Icon,
    pub caption: &'a str,
    pub value: &'a str,
    /// The setting is not at its normal value: the value shows in the accent colour.
    pub changed: bool,
    pub enabled: bool,
}

/// Two tiles side by side per line. Returns the number of the tile that was clicked.
pub fn tiles(ui: &mut Ui, tiles: &[Tile<'_>]) -> Option<usize> {
    const HEIGHT: f32 = 62.0;
    let c = colors(ui);
    let lines = tiles.len().div_ceil(2);
    let width = ui.available_width();
    let height = 4.0 + lines as f32 * HEIGHT + lines.saturating_sub(1) as f32 * S2 + 6.0;
    let (area, whole) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let tile_width = (width - 4.0 - S2) / 2.0;
    let mut clicked = None;
    for (index, tile) in tiles.iter().enumerate() {
        let (column, line) = ((index % 2) as f32, (index / 2) as f32);
        let min = pos2(area.left() + 2.0 + column * (tile_width + S2), area.top() + 2.0 + line * (HEIGHT + S2));
        let rect = Rect::from_min_size(min, vec2(tile_width, HEIGHT));
        let sense = if tile.enabled { Sense::click() } else { Sense::hover() };
        let response = ui.interact(rect, whole.id.with(index), sense);
        let pointed = tile.enabled && (response.hovered() || response.is_pointer_button_down_on());
        ui.painter().rect_filled(rect, CornerRadius::same(R_CTL), if pointed { c.surface_3 } else { c.surface_2 });

        icons::paint(ui.painter(), tile.icon, pos2(rect.left() + S3 + 7.0, rect.top() + 10.0 + 7.0), 14.0, c.text_3);
        put(ui.painter(), pos2(rect.left() + S3 + 14.0 + 6.0, rect.top() + 10.0 + 7.0), Align2::LEFT_CENTER, caps(ui, tile.caption, c.text_3));

        let ink = match () {
            () if !tile.enabled => c.text_3,
            () if tile.changed => c.accent,
            () => c.text,
        };
        let value = one_line(ui, tile.value, Text::Body.strong(), ink, tile_width - 2.0 * S3);
        put(ui.painter(), pos2(rect.left() + S3, rect.bottom() - 10.0 - Text::Body.line() / 2.0), Align2::LEFT_CENTER, value);
        focus_ring(ui, &response, rect, R_CTL);
        if response.clicked() {
            clicked = Some(index);
        }
    }
    clicked
}

// ------------------------------------------------------------------ segmented choice

/// A row (or, with fewer `columns` than labels, a grid) of choices of which one is chosen.
/// Returns the number of the one that was clicked.
pub fn segmented(ui: &mut Ui, labels: &[&str], chosen: Option<usize>, columns: usize, enabled: bool) -> Option<usize> {
    const HEIGHT: f32 = 30.0;
    const GAP: f32 = 2.0;
    const EDGE: f32 = 3.0;
    let c = colors(ui);
    let columns = columns.clamp(1, labels.len().max(1));
    let lines = labels.len().div_ceil(columns);
    let width = ui.available_width();
    let height = 2.0 * EDGE + lines as f32 * HEIGHT + lines.saturating_sub(1) as f32 * GAP;
    let (track, whole) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    ui.painter().rect_filled(track, CornerRadius::same(R_CTL), c.surface_2);
    let cell = (width - 2.0 * EDGE - (columns - 1) as f32 * GAP) / columns as f32;
    // On one line every choice gets the room its words need and an equal share of what is left,
    // so a long word does not get cut while a short one has room to spare. In a grid all are equal.
    let needs: Vec<f32> = labels.iter().map(|text| one_line(ui, text, Text::Body.strong(), c.text, f32::INFINITY).size().x).collect();
    let spare = (width - 2.0 * EDGE - (columns - 1) as f32 * GAP - needs.iter().sum::<f32>()) / columns as f32;
    let fitted = lines == 1 && spare >= 8.0;
    let mut clicked = None;
    let mut next_left = track.left() + EDGE;
    for (index, text) in labels.iter().enumerate() {
        let (column, line) = ((index % columns) as f32, (index / columns) as f32);
        let cell = if fitted { needs[index] + spare } else { cell };
        let left = if fitted { next_left } else { track.left() + EDGE + column * (cell + GAP) };
        next_left = left + cell + GAP;
        let rect = Rect::from_min_size(pos2(left, track.top() + EDGE + line * (HEIGHT + GAP)), vec2(cell, HEIGHT));
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let response = ui.interact(rect, whole.id.with(index), sense);
        let is_chosen = chosen == Some(index);
        if is_chosen {
            ui.painter().rect_filled(rect, CornerRadius::same(R_SEG), c.surface_3);
        }
        let ink = match () {
            () if !enabled => c.text_3,
            () if is_chosen || response.hovered() => c.text,
            () => c.text_2,
        };
        put(ui.painter(), rect.center(), Align2::CENTER_CENTER, one_line(ui, text, Text::Body.strong(), ink, cell - 4.0));
        focus_ring(ui, &response, rect, R_SEG);
        if response.clicked() && !is_chosen {
            clicked = Some(index);
        }
    }
    clicked
}

// ------------------------------------------------------------------ slider

/// A slider. `fraction` is where the handle is, 0 to 1; `changed()` says when the user moved it.
/// `notch`: a small mark on the track (the volume has one at 100 %).
pub fn slider(ui: &mut Ui, width: f32, fraction: &mut f32, big: bool, notch: Option<f32>, enabled: bool) -> Response {
    let c = colors(ui);
    let (thickness, knob) = if big { (4.0, 8.0) } else { (3.0, 5.0) };
    // No keyboard focus: the arrow keys are shortcuts of the whole window.
    let sense = if enabled { Sense::CLICK | Sense::DRAG } else { Sense::hover() };
    let (rect, mut response) = ui.allocate_exact_size(vec2(width, 20.0), sense);
    let (left, right) = (rect.left() + knob, rect.right() - knob);
    if enabled
        && response.is_pointer_button_down_on()
        && let Some(pointer) = response.interact_pointer_pos()
        && right > left
    {
        let wanted = ((pointer.x - left) / (right - left)).clamp(0.0, 1.0);
        if (wanted - *fraction).abs() > f32::EPSILON {
            *fraction = wanted;
            response.mark_changed();
        }
    }
    if ui.is_rect_visible(rect) {
        let y = rect.center().y;
        let at = |fraction: f32| left + (right - left) * fraction.clamp(0.0, 1.0);
        let bar = |from: f32, to: f32| Rect::from_min_max(pos2(from, y - thickness / 2.0), pos2(to, y + thickness / 2.0));
        let painter = ui.painter();
        painter.rect_filled(bar(rect.left(), rect.right()), CornerRadius::same(2), c.rail);
        if let Some(notch) = notch {
            painter.rect_filled(Rect::from_center_size(pos2(at(notch), y), vec2(2.0, 7.0)), CornerRadius::same(1), c.rail);
        }
        let x = at(*fraction);
        painter.rect_filled(bar(rect.left(), x), CornerRadius::same(2), if enabled { c.accent } else { c.text_3 });
        painter.circle_filled(pos2(x, y), knob, if enabled { c.knob } else { c.text_3 });
    }
    response
}

// ------------------------------------------------------------------ stepper and readouts

/// Which of a stepper's two buttons was pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Less,
    More,
}

const CELL_HEIGHT: f32 = 44.0;

fn paint_readout(ui: &Ui, rect: Rect, number: &str, unit: &str) {
    let c = colors(ui);
    ui.painter().rect_filled(rect, CornerRadius::same(R_CTL), c.surface_2);
    let number = one_line(ui, number, Text::Title.strong(), c.text, f32::INFINITY);
    let unit = one_line(ui, unit, Text::Caption.regular(), c.text_3, f32::INFINITY);
    let gap = if unit.is_empty() { 0.0 } else { S1 };
    let left = rect.center().x - (number.size().x + gap + unit.size().x) / 2.0;
    let after = put(ui.painter(), pos2(left, rect.center().y), Align2::LEFT_CENTER, number).right();
    put(ui.painter(), pos2(after + gap, rect.center().y + 1.0), Align2::LEFT_CENTER, unit);
}

/// A number between two buttons that make it smaller or larger. The buttons carry words, because
/// "earlier" and "later" are easier than minus and plus.
pub fn stepper(ui: &mut Ui, less: &str, number: &str, unit: &str, more: &str, enabled: bool) -> Option<Step> {
    const MIDDLE: f32 = 76.0;
    let c = colors(ui);
    let width = ui.available_width();
    let (area, whole) = ui.allocate_exact_size(vec2(width, CELL_HEIGHT), Sense::hover());
    let side = (width - MIDDLE - 2.0 * S2) / 2.0;
    let mut pressed = None;
    let cells = [(Step::Less, less, Icon::Left, area.left()), (Step::More, more, Icon::Right, area.right() - side)];
    for (step, text, icon, x) in cells {
        let rect = Rect::from_min_size(pos2(x, area.top()), vec2(side, CELL_HEIGHT));
        let sense = if enabled { Sense::click() } else { Sense::hover() };
        let response = ui.interact(rect, whole.id.with(step == Step::More), sense);
        let pointed = enabled && (response.hovered() || response.is_pointer_button_down_on());
        ui.painter().rect_filled(rect, CornerRadius::same(R_CTL), if pointed { c.surface_3 } else { c.surface_2 });
        icons::paint(ui.painter(), icon, pos2(rect.center().x, rect.top() + 13.0), 16.0, if enabled { c.text } else { c.text_3 });
        let ink = if enabled { c.text_2 } else { c.text_3 };
        put(ui.painter(), pos2(rect.center().x, rect.top() + 30.0), Align2::CENTER_CENTER, one_line(ui, text, Text::Caption.strong(), ink, side - S2));
        focus_ring(ui, &response, rect, R_CTL);
        if response.clicked() {
            pressed = Some(step);
        }
    }
    paint_readout(ui, Rect::from_min_size(pos2(area.left() + side + S2, area.top()), vec2(MIDDLE, CELL_HEIGHT)), number, unit);
    pressed
}

/// Numbers side by side, each with a small word after it (the start and end of a section).
pub fn readouts(ui: &mut Ui, cells: &[(&str, &str)]) {
    let width = ui.available_width();
    let (area, _) = ui.allocate_exact_size(vec2(width, CELL_HEIGHT), Sense::hover());
    let count = cells.len().max(1) as f32;
    let cell = (width - (count - 1.0) * S2) / count;
    for (index, (number, unit)) in cells.iter().enumerate() {
        let rect = Rect::from_min_size(pos2(area.left() + index as f32 * (cell + S2), area.top()), vec2(cell, CELL_HEIGHT));
        paint_readout(ui, rect, number, unit);
    }
}

// ------------------------------------------------------------------ chip

/// A small pill on the bar that says something is not at its normal setting. Clicking it goes there.
pub fn chip(ui: &mut Ui, icon: Icon, text: &str) -> Response {
    let c = colors(ui);
    let words = one_line(ui, text, Text::Caption.strong(), c.text, f32::INFINITY);
    let (rect, response) = ui.allocate_exact_size(vec2(chip_width(words.size().x), 24.0), Sense::click());
    let pointed = response.hovered() || response.is_pointer_button_down_on();
    ui.painter().rect_filled(rect, CornerRadius::same(12), if pointed { c.surface_3 } else { c.surface_2 });
    icons::paint(ui.painter(), icon, pos2(rect.left() + 7.0 + 7.0, rect.center().y), 14.0, c.text_2);
    put(ui.painter(), pos2(rect.left() + 7.0 + 14.0 + 5.0, rect.center().y), Align2::LEFT_CENTER, words);
    focus_ring(ui, &response, rect, 12);
    response
}

/// How wide [`chip`] is for words of this width.
pub fn chip_width(words: f32) -> f32 {
    7.0 + 14.0 + 5.0 + words + 9.0
}

// ------------------------------------------------------------------ pieces of a popover page

/// A thin line between groups.
pub fn hairline(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 13.0), Sense::hover());
    ui.painter().hline((rect.left() + S2)..=(rect.right() - S2), rect.center().y, Stroke::new(1.0, colors(ui).line));
}

/// Small grey words that explain something.
pub fn note(ui: &mut Ui, text: &str) {
    let c = colors(ui);
    let width = ui.available_width();
    let words = paragraph(ui, text, Text::Caption, c.text_3, width - 2.0 * S3);
    let (rect, _) = ui.allocate_exact_size(vec2(width, 6.0 + words.size().y + 8.0), Sense::hover());
    ui.painter().galley(pos2(rect.left() + S3, rect.top() + 6.0), words, c.text_3);
}

/// A name with what it is set to at the right, and the control for it underneath.
pub fn field<R>(ui: &mut Ui, name: &str, value: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    let c = colors(ui);
    let margin = egui::Margin { left: S3 as i8, right: S3 as i8, top: S2 as i8, bottom: 10 };
    egui::Frame::new()
        .inner_margin(margin)
        .show(ui, |ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), Text::Body.line()), Sense::hover());
            let value = one_line(ui, value, Text::Caption.regular(), c.text_2, rect.width() * 0.6);
            let name = one_line(ui, name, Text::Body.strong(), c.text, rect.width() - value.size().x - S2);
            put(ui.painter(), rect.left_center(), Align2::LEFT_CENTER, name);
            put(ui.painter(), rect.right_center(), Align2::RIGHT_CENTER, value);
            ui.add_space(10.0);
            control(ui)
        })
        .inner
}

/// What the head of a popover page can be asked to do.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct HeadClicks {
    pub back: bool,
    pub action: bool,
    pub close: bool,
}

/// The top line of a popover page or window: a title, with a way back, an action or a way out.
#[must_use]
pub struct Head<'a> {
    title: &'a str,
    back: bool,
    close: bool,
    action: Option<(&'a str, Option<Icon>, Option<Icon>)>,
}

impl<'a> Head<'a> {
    pub fn new(title: &'a str) -> Self {
        Self { title, back: false, close: false, action: None }
    }

    pub fn back(mut self) -> Self {
        self.back = true;
        self
    }

    pub fn close(mut self) -> Self {
        self.close = true;
        self
    }

    /// Words at the right that do something, with an icon before or after them.
    pub fn action(mut self, text: &'a str, before: Option<Icon>, after: Option<Icon>) -> Self {
        self.action = Some((text, before, after));
        self
    }

    pub fn show(self, ui: &mut Ui) -> HeadClicks {
        let c = colors(ui);
        let mut clicks = HeadClicks::default();
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, 40.0), Sense::hover());
        let mut inside = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
        inside.spacing_mut().item_spacing = Vec2::ZERO;
        if self.back {
            inside.add_space(2.0);
            clicks.back = tip(IconButton::new(Icon::Back).quiet().on_surface().show(&mut inside), "Back", None).clicked();
            inside.add_space(S1);
        } else {
            inside.add_space(S3);
        }
        let title_left = inside.cursor().left();
        let mut right = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
        right.spacing_mut().item_spacing = Vec2::ZERO;
        if self.close {
            right.add_space(2.0);
            clicks.close = tip(IconButton::new(Icon::Close).quiet().on_surface().show(&mut right), "Close", Some("Esc")).clicked();
        } else {
            right.add_space(S1);
        }
        if let Some((text, before, after)) = self.action {
            clicks.action = text_button(&mut right, text, before, after).clicked();
        }
        let title_right = right.cursor().right() - S2;
        let title = one_line(ui, self.title, Text::Title.strong(), c.text, title_right - title_left);
        put(ui.painter(), pos2(title_left, rect.center().y), Align2::LEFT_CENTER, title);
        // The line under the head sits a little closer to it than other lines do.
        let (line, _) = ui.allocate_exact_size(vec2(width, 9.0), Sense::hover());
        ui.painter().hline((line.left() + S2)..=(line.right() - S2), line.top() + 2.5, Stroke::new(1.0, c.line));
        clicks
    }
}
