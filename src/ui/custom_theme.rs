//! Draws custom bootstrapper themes, with a small version of WPF's layout.
//!
//! As in WPF this takes two passes: first every element is asked how big it
//! wants to be, and then it is given a rectangle to draw itself in.

use std::{collections::HashMap, fs, io::Cursor, path::PathBuf, sync::Arc, time::Duration};

use eframe::{
    egui::{
        self, pos2, text::LayoutJob, vec2, Align2, Color32, CursorIcon, FontId, Galley, Mesh, Pos2, Rect,
        Sense, Shape, Stroke, StrokeKind, TextFormat, TextureHandle, Ui, Vec2, ViewportCommand,
    },
    epaint::{PathShape, RectShape, Shadow},
};
use image::{codecs::gif::GifDecoder, AnimationDecoder};

use crate::{
    dialog::DialogState,
    log,
    theme_xml::{Align, Brush, Content, Control, Element, Kind, Length, Source, Stretch, Theme, Thickness, Track, Transform, Visibility},
};

use super::{glyph, icon_family, palette_for, progress_bar, semibold};

const TITLE_BAR_HEIGHT: f32 = 32.0;

/// The images of a file, with how long each is shown. Most have just one.
struct Picture {
    frames: Vec<(TextureHandle, Duration)>,
}

impl Picture {
    fn current(&self, time: f64) -> Option<&TextureHandle> {
        let total: Duration = self.frames.iter().map(|(_, delay)| *delay).sum();
        if self.frames.len() > 1 && !total.is_zero() {
            let mut position = time % total.as_secs_f64();
            for (frame, delay) in &self.frames {
                if position < delay.as_secs_f64() {
                    return Some(frame);
                }
                position -= delay.as_secs_f64();
            }
        }
        self.frames.first().map(|(frame, _)| frame)
    }
}

fn load_picture(context: &egui::Context, path: &PathBuf, animated: bool) -> Option<Picture> {
    let data = fs::read(path).ok()?;
    let name = path.display().to_string();
    if animated && data.starts_with(b"GIF8") {
        let frames = GifDecoder::new(Cursor::new(&data)).ok()?.into_frames();
        let frames = frames
            .filter_map(|frame| frame.ok())
            .enumerate()
            .map(|(i, frame)| {
                let delay = Duration::from(frame.delay()).max(Duration::from_millis(20));
                let buffer = frame.into_buffer();
                let size = [buffer.width() as usize, buffer.height() as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &buffer);
                (context.load_texture(format!("{name}#{i}"), image, Default::default()), delay)
            })
            .collect();
        return Some(Picture { frames });
    }
    Some(Picture { frames: vec![(super::load_texture(context, &name, &data)?, Duration::ZERO)] })
}

pub struct CustomView {
    theme: Arc<Theme>,
    dark: bool,
    icon: Option<TextureHandle>,
    pictures: HashMap<PathBuf, Picture>,
}

/// What elements need to know while drawing.
struct Context<'a> {
    view: &'a CustomView,
    state: &'a DialogState,
    opacity: f32,
    cancelled: bool,
}

fn is_interactive(element: &Element, state: &DialogState) -> bool {
    element.enabled && (!element.is_named("CancelButton") || state.cancel_enabled)
}

impl CustomView {
    pub fn new(context: &egui::Context, theme: Theme, icon: Option<TextureHandle>, dark: bool) -> Self {
        let mut sources = Vec::new();
        let mut brushes: Vec<&Brush> = [&theme.background, &theme.border_brush].into_iter().flatten().collect();
        let mut pending: Vec<&Element> = theme.elements.iter().collect();
        while let Some(element) = pending.pop() {
            let control = |style: &Control| -> Vec<Brush> {
                [&style.foreground, &style.background, &style.border_brush].into_iter().flatten().cloned().collect()
            };
            let mut found = Vec::new();
            match &element.kind {
                Kind::Button { style, content } => {
                    found = control(style);
                    if let Some(Content::Element(child)) = content.as_deref() {
                        pending.push(child);
                    }
                }
                Kind::ProgressBar { style, .. } | Kind::ProgressRing { style, .. } | Kind::Text { style, .. } => {
                    found = control(style)
                }
                Kind::Image { source: Source::File(path), animated, .. } => sources.push((path.clone(), *animated)),
                Kind::Image { .. } => {}
                Kind::Grid { children, .. } | Kind::Stack { children, .. } => pending.extend(children),
                Kind::Border { style, child, .. } => {
                    found = control(style);
                    pending.extend(child.as_deref());
                }
                Kind::Ellipse { fill, stroke, .. } | Kind::Rectangle { fill, stroke, .. } => {
                    brushes.extend([fill, stroke].into_iter().flatten())
                }
                Kind::Line { stroke, .. } => brushes.extend(stroke),
            }
            sources.extend(found.iter().filter_map(brush_file));
        }
        sources.extend(brushes.into_iter().filter_map(brush_file));

        let mut pictures = HashMap::new();
        for (path, animated) in sources {
            match load_picture(context, &path, animated) {
                Some(picture) => drop(pictures.insert(path, picture)),
                None => log!("Ui::CustomTheme", "Could not load {}", path.display()),
            }
        }
        Self { theme: Arc::new(theme), dark, icon, pictures }
    }

    /// Draws the theme, and returns whether it was cancelled.
    pub fn ui(&mut self, ui: &mut Ui, rect: Rect, state: &DialogState) -> bool {
        let theme = self.theme.clone();
        let colors = palette_for(self.dark);
        let mut context = Context { view: self, state, opacity: 1.0, cancelled: false };

        ui.painter().rect_filled(rect, 0.0, colors.background);
        if let Some(background) = &theme.background {
            context.fill(ui, rect, 0.0, background);
        }

        let top = if theme.ignore_title_bar_inset { 0.0 } else { TITLE_BAR_HEIGHT };
        let area = Rect::from_min_max(rect.min + vec2(0.0, top), rect.max);
        let area = shrink(area, &theme.margin);
        context.draw_children(ui, &theme.elements, |_, _| area);
        context.title_bar(ui, rect, &theme);
        if let (Some(thickness), Some(brush)) = (&theme.border, &theme.border_brush) {
            let color = context.color(brush);
            let radius = if theme.round_corners { 8.0 } else { 0.0 };
            ui.painter().rect_stroke(rect, radius, Stroke::new(thickness.left, color), StrokeKind::Inside);
        }
        context.cancelled
    }
}

fn brush_file(brush: &Brush) -> Option<(PathBuf, bool)> {
    match brush {
        Brush::Image { source: Source::File(path), .. } => Some((path.clone(), false)),
        _ => None,
    }
}

fn shrink(rect: Rect, by: &Thickness) -> Rect {
    let max = pos2(rect.right() - by.right, rect.bottom() - by.bottom);
    let min = pos2(rect.left() + by.left, rect.top() + by.top);
    Rect::from_min_max(min, max.max(min))
}

fn extent(by: &Thickness) -> Vec2 {
    vec2(by.left + by.right, by.top + by.bottom)
}

/// Sizes of rows or columns. Stars share what the others leave over.
fn track_sizes(tracks: &[Track], wanted: &[f32], available: f32) -> Vec<f32> {
    let limit = |size: f32, track: &Track| size.max(track.min).min(track.max);
    let mut sizes: Vec<f32> = tracks
        .iter()
        .zip(wanted)
        .map(|(track, wanted)| match track.length {
            Length::Pixels(size) => limit(size, track),
            Length::Auto => limit(*wanted, track),
            Length::Star(_) => 0.0,
        })
        .collect();
    let stars: f32 = tracks.iter().map(|t| if let Length::Star(weight) = t.length { weight } else { 0.0 }).sum();
    let left = (available - sizes.iter().sum::<f32>()).max(0.0);
    for (size, track) in sizes.iter_mut().zip(tracks) {
        if let Length::Star(weight) = track.length {
            *size = limit(left * weight / stars.max(f32::EPSILON), track);
        }
    }
    sizes
}

/// Where to put something of a certain size in the space that it is given.
fn aligned(align: Align, start: f32, available: f32, size: f32) -> f32 {
    match align {
        Align::Start => start,
        Align::Center | Align::Stretch => start + (available - size) / 2.0,
        Align::End => start + available - size,
    }
}

impl Context<'_> {
    fn resource(&self, name: &str) -> Color32 {
        let colors = palette_for(self.view.dark);
        let name = name.trim_end_matches("Brush");
        match name {
            _ if name.starts_with("TextOnAccent") => colors.on_accent,
            _ if name.contains("Accent") => colors.accent,
            _ if name.contains("Secondary") && name.starts_with("Text") => colors.text_secondary,
            _ if name.starts_with("TextFillColorPrimary") => colors.text,
            _ if name.starts_with("Text") => colors.text_tertiary,
            _ if name.contains("Stroke") || name.contains("Border") => colors.border,
            _ if name.contains("Critical") => colors.danger,
            _ if name.starts_with("Control") => colors.control,
            _ if name.starts_with("Card") => colors.card,
            _ => colors.background,
        }
    }

    fn fade(&self, color: Color32) -> Color32 {
        color.gamma_multiply(self.opacity)
    }

    /// One color for a brush, for things that cannot be drawn with a gradient.
    fn color(&self, brush: &Brush) -> Color32 {
        self.fade(match brush {
            Brush::Solid([r, g, b, a]) => Color32::from_rgba_unmultiplied(*r, *g, *b, *a),
            Brush::Resource(name) => self.resource(name),
            Brush::Gradient { stops, .. } => {
                stops.first().map_or(Color32::TRANSPARENT, |(_, [r, g, b, a])| {
                    Color32::from_rgba_unmultiplied(*r, *g, *b, *a)
                })
            }
            Brush::Image { .. } => Color32::TRANSPARENT,
        })
    }

    fn color_or(&self, brush: &Option<Brush>, default: Color32) -> Color32 {
        brush.as_ref().map_or_else(|| self.fade(default), |brush| self.color(brush))
    }

    fn texture(&self, ui: &Ui, source: &Source) -> Option<TextureHandle> {
        match source {
            Source::Icon => self.view.icon.clone(),
            Source::File(path) => {
                let picture = self.view.pictures.get(path)?;
                if picture.frames.len() > 1 {
                    ui.ctx().request_repaint_after(Duration::from_millis(20));
                }
                picture.current(ui.input(|i| i.time)).cloned()
            }
        }
    }

    fn draw_texture(&self, ui: &Ui, rect: Rect, texture: &TextureHandle, stretch: Stretch, radius: f32, tint: Color32) {
        let full = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let size = texture.resolution_vec2();
        let ratio = rect.size() / size;
        let (area, uv) = match stretch {
            Stretch::Fill => (rect, full),
            Stretch::None => (Rect::from_center_size(rect.center(), size), full),
            Stretch::Uniform => (Rect::from_center_size(rect.center(), size * ratio.min_elem()), full),
            Stretch::UniformToFill => {
                let part = rect.size() / (size * ratio.max_elem());
                (rect, Rect::from_center_size(full.center(), part))
            }
        };
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        painter.add(RectShape::filled(area, radius, tint).with_texture(texture.id(), uv));
    }

    /// Fills a rectangle with any kind of brush.
    fn fill(&self, ui: &Ui, rect: Rect, radius: f32, brush: &Brush) {
        match brush {
            Brush::Image { source, stretch, opacity } => {
                if let Some(texture) = self.texture(ui, source) {
                    let tint = self.fade(Color32::WHITE).gamma_multiply(*opacity);
                    self.draw_texture(ui, rect, &texture, *stretch, radius, tint);
                }
            }
            Brush::Gradient { start, end, stops } => drop(ui.painter().add(self.gradient(rect, *start, *end, stops))),
            _ => drop(ui.painter().rect_filled(rect, radius, self.color(brush))),
        }
    }

    /// A grid of colored points, which the graphics card blends between.
    fn gradient(&self, rect: Rect, start: [f32; 2], end: [f32; 2], stops: &[(f32, [u8; 4])]) -> Shape {
        const STEPS: u32 = 16;
        let direction = vec2(end[0] - start[0], end[1] - start[1]);
        let length = direction.length_sq().max(f32::EPSILON);
        let mut mesh = Mesh::default();
        for row in 0..=STEPS {
            for column in 0..=STEPS {
                let at = vec2(column as f32, row as f32) / STEPS as f32;
                let position = ((at - vec2(start[0], start[1])).dot(direction) / length).clamp(0.0, 1.0);
                mesh.colored_vertex(rect.min + at * rect.size(), self.fade(sample(stops, position)));
                if row < STEPS && column < STEPS {
                    let first = row * (STEPS + 1) + column;
                    mesh.add_triangle(first, first + 1, first + STEPS + 1);
                    mesh.add_triangle(first + 1, first + STEPS + 1, first + STEPS + 2);
                }
            }
        }
        Shape::mesh(mesh)
    }

    fn galley(&self, ui: &Ui, text: &str, style: &Control, color: Color32, default_size: f32, width: f32) -> Arc<Galley> {
        let size = style.font_size.unwrap_or(default_size);
        let font = if style.bold { FontId::new(size, semibold()) } else { FontId::proportional(size) };
        let format = TextFormat { font_id: font, color, italics: style.italic, ..Default::default() };
        let mut job = LayoutJob::single_section(text.to_string(), format);
        job.wrap.max_width = width;
        ui.painter().layout_job(job)
    }

    /// How much space an element wants, including its margin.
    fn measure(&self, ui: &Ui, element: &Element, available: Vec2) -> Vec2 {
        if element.visibility == Visibility::Collapsed {
            return Vec2::ZERO;
        }
        let margin = extent(&element.margin);
        let inner = vec2(
            element.width.unwrap_or((available.x - margin.x).max(0.0)),
            element.height.unwrap_or((available.y - margin.y).max(0.0)),
        );
        let content = match &element.kind {
            _ if element.width.is_some() && element.height.is_some() => inner,
            Kind::Text { style, text, wrap, .. } => {
                let text = if element.is_named("StatusText") { &self.state.message } else { text };
                let width = if *wrap { inner.x } else { f32::INFINITY };
                let padding = extent(&style.padding.unwrap_or_default());
                self.galley(ui, text, style, Color32::WHITE, 14.0, width - padding.x).size() + padding
            }
            Kind::Button { style, content } => {
                let padding = extent(&style.padding.unwrap_or(Thickness { left: 12.0, top: 6.0, right: 12.0, bottom: 6.0 }));
                padding
                    + match content.as_deref() {
                        None => Vec2::ZERO,
                        Some(Content::Text(text)) => {
                            self.galley(ui, text, style, Color32::WHITE, 14.0, f32::INFINITY).size()
                        }
                        Some(Content::Element(child)) => self.measure(ui, child, inner - padding),
                    }
            }
            Kind::ProgressBar { .. } => vec2(0.0, 4.0),
            Kind::ProgressRing { .. } => Vec2::splat(60.0),
            Kind::Image { source, stretch, .. } => match self.texture(ui, source) {
                None => Vec2::ZERO,
                Some(texture) => {
                    let size = texture.resolution_vec2();
                    match (stretch, element.width, element.height) {
                        (Stretch::None, ..) => size,
                        (_, Some(width), _) => vec2(width, size.y * width / size.x),
                        (_, _, Some(height)) => vec2(size.x * height / size.y, height),
                        _ => size * (inner / size).min_elem(),
                    }
                }
            },
            Kind::Grid { rows, columns, children } => {
                let (rows, columns) = self.grid_sizes(ui, rows, columns, children, inner, false);
                vec2(columns.iter().sum(), rows.iter().sum())
            }
            Kind::Stack { horizontal, children } => {
                let unlimited = if *horizontal { vec2(f32::INFINITY, inner.y) } else { vec2(inner.x, f32::INFINITY) };
                let sizes = children.iter().map(|child| self.measure(ui, child, unlimited));
                sizes.fold(Vec2::ZERO, |total, size| {
                    if *horizontal {
                        vec2(total.x + size.x, total.y.max(size.y))
                    } else {
                        vec2(total.x.max(size.x), total.y + size.y)
                    }
                })
            }
            Kind::Border { style, child, .. } => {
                let around = extent(&style.padding.unwrap_or_default()) + extent(&style.border.unwrap_or_default());
                around + child.as_ref().map_or(Vec2::ZERO, |child| self.measure(ui, child, inner - around))
            }
            Kind::Line { from, to, .. } => vec2(from[0].max(to[0]), from[1].max(to[1])),
            Kind::Ellipse { .. } | Kind::Rectangle { .. } => Vec2::ZERO,
        };
        vec2(element.width.unwrap_or(content.x), element.height.unwrap_or(content.y)) + margin
    }

    /// The heights of rows and widths of columns. With `fill`, stars take up the
    /// space that is available instead of only what their contents need.
    fn grid_sizes(
        &self,
        ui: &Ui,
        rows: &[Track],
        columns: &[Track],
        children: &[Element],
        available: Vec2,
        fill: bool,
    ) -> (Vec<f32>, Vec<f32>) {
        let one = [Track { length: Length::Star(1.0), min: 0.0, max: f32::INFINITY }];
        let rows = if rows.is_empty() { &one[..] } else { rows };
        let columns = if columns.is_empty() { &one[..] } else { columns };
        let (mut heights, mut widths) = (vec![0f32; rows.len()], vec![0f32; columns.len()]);
        for child in children {
            let size = self.measure(ui, child, available);
            // those that span more than one do not count, as in most layouts
            // there is another element that decides the size
            if child.row_span == 1 {
                let height = &mut heights[child.row.min(rows.len() - 1)];
                *height = height.max(size.y);
            }
            if child.column_span == 1 {
                let width = &mut widths[child.column.min(columns.len() - 1)];
                *width = width.max(size.x);
            }
        }
        if fill {
            (track_sizes(rows, &heights, available.y), track_sizes(columns, &widths, available.x))
        } else {
            let fixed = |tracks: &[Track], wanted: Vec<f32>| -> Vec<f32> {
                tracks
                    .iter()
                    .zip(wanted)
                    .map(|(track, wanted)| match track.length {
                        Length::Pixels(size) => size.max(track.min).min(track.max),
                        _ => wanted.max(track.min).min(track.max),
                    })
                    .collect()
            };
            (fixed(rows, heights), fixed(columns, widths))
        }
    }

    /// Draws elements from back to front, each in the area that `place` gives.
    fn draw_children(&mut self, ui: &mut Ui, children: &[Element], mut place: impl FnMut(&Self, &Element) -> Rect) {
        let mut placed: Vec<(&Element, Rect)> = children.iter().map(|child| (child, place(self, child))).collect();
        placed.sort_by_key(|(child, _)| child.z);
        for (child, area) in placed {
            self.draw(ui, child, area);
        }
    }

    fn draw(&mut self, ui: &mut Ui, element: &Element, area: Rect) {
        if element.visibility != Visibility::Visible {
            return;
        }
        let wanted = self.measure(ui, element, area.size()) - extent(&element.margin);
        let area = shrink(area, &element.margin);
        let length = |align, given: Option<f32>, wanted: f32, available: f32| {
            given.unwrap_or(if align == Align::Stretch { available } else { wanted })
        };
        let mut size = vec2(
            length(element.horizontal, element.width, wanted.x, area.width()),
            length(element.vertical, element.height, wanted.y, area.height()),
        );
        let mut at = pos2(
            aligned(element.horizontal, area.left(), area.width(), size.x),
            aligned(element.vertical, area.top(), area.height(), size.y),
        );
        for transform in &element.transforms {
            match transform {
                Transform::Translate([x, y]) => at += vec2(*x, *y),
                Transform::Scale([x, y]) => size = vec2(size.x * x.abs(), size.y * y.abs()),
            }
        }
        let rect = Rect::from_min_size(at, size);

        let outer_opacity = self.opacity;
        self.opacity *= element.opacity;
        self.draw_shadow(ui, element, rect);
        self.draw_kind(ui, element, rect);
        self.opacity = outer_opacity;
    }

    fn draw_shadow(&self, ui: &Ui, element: &Element, rect: Rect) {
        let Some(shadow) = element.shadow else { return };
        let radius = match &element.kind {
            Kind::Border { radius, .. } | Kind::Rectangle { radius, .. } => *radius,
            Kind::Button { .. } => 4.0,
            Kind::Ellipse { .. } => rect.width().min(rect.height()) / 2.0,
            _ => return,
        };
        let [r, g, b, a] = shadow.color;
        let shadow = Shadow {
            offset: [shadow.offset[0] as i8, shadow.offset[1] as i8],
            blur: shadow.blur.clamp(0.0, 255.0) as u8,
            spread: 0,
            color: self.fade(Color32::from_rgba_unmultiplied(r, g, b, a)),
        };
        ui.painter().add(shadow.as_shape(rect, radius));
    }

    fn draw_kind(&mut self, ui: &mut Ui, element: &Element, rect: Rect) {
        let colors = palette_for(self.view.dark);
        match &element.kind {
            Kind::Text { style, text, align, wrap, underline, strikethrough } => {
                let text = if element.is_named("StatusText") { &self.state.message } else { text };
                if let Some(background) = &style.background {
                    self.fill(ui, rect, 0.0, background);
                }
                let color = self.color_or(&style.foreground, colors.text);
                let inner = shrink(rect, &style.padding.unwrap_or_default());
                let width = if *wrap { inner.width() + 0.5 } else { f32::INFINITY };
                let galley = self.galley(ui, text, style, color, 14.0, width);
                let at = pos2(aligned(*align, inner.left(), inner.width(), galley.size().x), inner.top());
                let drawn = Rect::from_min_size(at, galley.size());
                ui.painter().galley(at, galley, color);
                for (show, y) in [(*underline, drawn.bottom() - 2.0), (*strikethrough, drawn.center().y)] {
                    if show {
                        ui.painter().hline(drawn.x_range(), y, Stroke::new(1.0, color));
                    }
                }
            }
            Kind::Button { style, content } => self.draw_button(ui, element, rect, style, content.as_deref()),
            Kind::ProgressBar { style, value, maximum, indeterminate, radius } => {
                let progress = if element.is_named("PrimaryProgressBar") {
                    self.state.progress
                } else {
                    (!indeterminate).then(|| value / maximum.max(f32::EPSILON))
                };
                let fill = self.color_or(&style.foreground, colors.accent);
                let track = self.color_or(&style.background, colors.control);
                progress_bar(ui, rect, progress, fill, track, radius.unwrap_or(rect.height().min(4.0) / 2.0));
            }
            Kind::ProgressRing { style, value, maximum, indeterminate } => {
                let progress = if element.is_named("PrimaryProgressRing") {
                    self.state.progress
                } else {
                    (!indeterminate).then(|| value / maximum.max(f32::EPSILON))
                };
                self.draw_ring(ui, rect, progress, self.color_or(&style.foreground, colors.accent));
            }
            Kind::Image { source, stretch, .. } => {
                if let Some(texture) = self.texture(ui, source) {
                    self.draw_texture(ui, rect, &texture, *stretch, 0.0, self.fade(Color32::WHITE));
                }
            }
            Kind::Grid { rows, columns, children } => {
                let (heights, widths) = self.grid_sizes(ui, rows, columns, children, rect.size(), true);
                let span = |sizes: &[f32], first: usize, count: usize| {
                    let first = first.min(sizes.len() - 1);
                    let start: f32 = sizes[..first].iter().sum();
                    let length: f32 = sizes[first..].iter().take(count).sum();
                    (start, length)
                };
                self.draw_children(ui, children, |_, child| {
                    let (x, width) = span(&widths, child.column, child.column_span);
                    let (y, height) = span(&heights, child.row, child.row_span);
                    Rect::from_min_size(rect.min + vec2(x, y), vec2(width, height))
                });
            }
            Kind::Stack { horizontal, children } => {
                let mut at = rect.min;
                let painter: &Ui = ui;
                let sizes: Vec<Vec2> = children.iter().map(|child| self.measure(painter, child, rect.size())).collect();
                let mut sizes = sizes.into_iter();
                self.draw_children(ui, children, |_, _| {
                    let size = sizes.next().unwrap_or_default();
                    if *horizontal {
                        let area = Rect::from_min_size(at, vec2(size.x, rect.height()));
                        at.x += size.x;
                        area
                    } else {
                        let area = Rect::from_min_size(at, vec2(rect.width(), size.y));
                        at.y += size.y;
                        area
                    }
                });
            }
            Kind::Border { style, radius, child } => {
                if let Some(background) = &style.background {
                    self.fill(ui, rect, *radius, background);
                }
                let border = style.border.unwrap_or_default();
                if let Some(brush) = &style.border_brush {
                    let width = border.left.max(border.top).max(border.right).max(border.bottom);
                    ui.painter().rect_stroke(rect, *radius, Stroke::new(width, self.color(brush)), StrokeKind::Inside);
                }
                if let Some(child) = child {
                    let inner = shrink(shrink(rect, &border), &style.padding.unwrap_or_default());
                    self.draw(ui, child, inner);
                }
            }
            Kind::Rectangle { fill, stroke, thickness, radius } => {
                if let Some(fill) = fill {
                    self.fill(ui, rect, *radius, fill);
                }
                if let Some(stroke) = stroke {
                    let stroke = Stroke::new(*thickness, self.color(stroke));
                    ui.painter().rect_stroke(rect, *radius, stroke, StrokeKind::Inside);
                }
            }
            Kind::Ellipse { fill, stroke, thickness } => {
                let fill = fill.as_ref().map_or(Color32::TRANSPARENT, |fill| self.color(fill));
                let stroke = stroke.as_ref().map_or(Stroke::NONE, |s| Stroke::new(*thickness, self.color(s)));
                let points = ellipse_points(rect.shrink(stroke.width / 2.0));
                ui.painter().add(PathShape::convex_polygon(points, fill, stroke));
            }
            Kind::Line { stroke, thickness, from, to } => {
                if let Some(stroke) = stroke {
                    let point = |[x, y]: [f32; 2]| rect.min + vec2(x, y);
                    ui.painter().line_segment([point(*from), point(*to)], Stroke::new(*thickness, self.color(stroke)));
                }
            }
        }
    }

    fn draw_button(&mut self, ui: &mut Ui, element: &Element, rect: Rect, style: &Control, content: Option<&Content>) {
        let colors = palette_for(self.view.dark);
        let enabled = is_interactive(element, self.state);
        // clickable ones are told apart by their position, as names are optional
        let id = ui.scope_id().with(("button", element.name.as_deref(), rect.min.x as i32, rect.min.y as i32));
        let response = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });

        let outer_opacity = self.opacity;
        if !enabled {
            self.opacity *= 0.5;
        } else if response.hovered() {
            self.opacity *= 0.85;
        }
        match &style.background {
            Some(background) => self.fill(ui, rect, 4.0, background),
            None => drop(ui.painter().rect_filled(rect, 4.0, self.fade(colors.control))),
        }
        let border = style.border.map_or(1.0, |border| border.left);
        let border = Stroke::new(border, self.color_or(&style.border_brush, colors.border));
        ui.painter().rect_stroke(rect, 4.0, border, StrokeKind::Inside);
        match content {
            Some(Content::Text(text)) => {
                let color = self.color_or(&style.foreground, colors.text);
                let galley = self.galley(ui, text, style, color, 14.0, f32::INFINITY);
                ui.painter().galley(rect.center() - galley.size() / 2.0, galley, color);
            }
            Some(Content::Element(child)) => {
                let size = self.measure(ui, child, rect.size());
                self.draw(ui, child, Rect::from_center_size(rect.center(), size));
            }
            None => {}
        }
        self.opacity = outer_opacity;

        if enabled && element.is_named("CancelButton") {
            self.cancelled |= response.on_hover_cursor(CursorIcon::PointingHand).clicked();
        }
    }

    fn draw_ring(&self, ui: &Ui, rect: Rect, progress: Option<f32>, color: Color32) {
        let width = (rect.width().min(rect.height()) / 10.0).max(2.0);
        let radius = rect.width().min(rect.height()) / 2.0 - width / 2.0;
        let (start, length) = match progress {
            Some(progress) => (0.0, progress.clamp(0.0, 1.0)),
            None => {
                ui.ctx().request_repaint();
                ((ui.input(|i| i.time) as f32 * 0.8).fract(), 0.3)
            }
        };
        let points: Vec<Pos2> = (0..=48)
            .map(|i| {
                let turn = start + length * i as f32 / 48.0 - 0.25;
                rect.center() + radius * Vec2::angled(turn * std::f32::consts::TAU)
            })
            .collect();
        ui.painter().add(Shape::line(points, Stroke::new(width, color)));
    }

    fn title_bar(&mut self, ui: &mut Ui, rect: Rect, theme: &Theme) {
        let bar = &theme.title_bar;
        let colors = palette_for(self.view.dark);
        let area = Rect::from_min_size(rect.min, vec2(rect.width(), TITLE_BAR_HEIGHT));
        if let Some(background) = &bar.background {
            self.fill(ui, area, 0.0, background);
        }
        let color = self.color_or(&bar.foreground, colors.text);
        let at = pos2(area.left() + 12.0, area.center().y);
        ui.painter().text(at, Align2::LEFT_CENTER, &bar.title, FontId::proportional(12.0), color);

        let mut right = area.right();
        for (show, symbol) in [(bar.show_close, glyph::CLOSE), (bar.show_minimize, "\u{E921}")] {
            if !show {
                continue;
            }
            let button = Rect::from_min_max(pos2(right - 46.0, area.top()), pos2(right, area.bottom()));
            right -= 46.0;
            let response = ui.interact(button, ui.scope_id().with(symbol), Sense::click());
            if response.hovered() {
                let is_close = symbol == glyph::CLOSE;
                ui.painter().rect_filled(button, 0.0, if is_close { colors.danger } else { colors.control });
            }
            let font = FontId::new(10.0, icon_family());
            ui.painter().text(button.center(), Align2::CENTER_CENTER, symbol, font, color);
            if response.clicked() {
                if symbol == glyph::CLOSE {
                    self.cancelled = true;
                } else {
                    ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
                }
            }
        }
    }
}

/// The color of a gradient at a position from 0 to 1.
fn sample(stops: &[(f32, [u8; 4])], position: f32) -> Color32 {
    let color = |[r, g, b, a]: [u8; 4]| Color32::from_rgba_unmultiplied(r, g, b, a);
    let Some(first) = stops.first() else { return Color32::TRANSPARENT };
    let next = stops.iter().position(|(offset, _)| *offset >= position);
    match next {
        Some(0) => color(first.1),
        None => color(stops[stops.len() - 1].1),
        Some(next) => {
            let ((from, a), (to, b)) = (stops[next - 1], stops[next]);
            let part = (position - from) / (to - from).max(f32::EPSILON);
            let mixed = std::array::from_fn(|i| egui::lerp(a[i] as f32..=b[i] as f32, part) as u8);
            color(mixed)
        }
    }
}

fn ellipse_points(rect: Rect) -> Vec<Pos2> {
    (0..64)
        .map(|i| {
            let direction = Vec2::angled(i as f32 / 64.0 * std::f32::consts::TAU);
            rect.center() + direction * rect.size() / 2.0
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars_share_what_is_left() {
        let track = |length| Track { length, min: 0.0, max: f32::INFINITY };
        let tracks = [track(Length::Pixels(50.0)), track(Length::Auto), track(Length::Star(1.0)), track(Length::Star(3.0))];
        assert_eq!(track_sizes(&tracks, &[0.0, 30.0, 99.0, 0.0], 200.0), [50.0, 30.0, 30.0, 90.0]);
        assert_eq!(track_sizes(&tracks, &[0.0, 300.0, 0.0, 0.0], 200.0)[2], 0.0);
    }

    #[test]
    fn gradients_are_interpolated() {
        let stops = [(0.0, [0, 0, 0, 255]), (1.0, [200, 100, 0, 255])];
        assert_eq!(sample(&stops, 0.5), Color32::from_rgb(100, 50, 0));
        assert_eq!(sample(&stops, 1.0), Color32::from_rgb(200, 100, 0));
        assert_eq!(sample(&[], 0.5), Color32::TRANSPARENT);
    }

    #[test]
    fn alignment() {
        assert_eq!(aligned(Align::Start, 10.0, 100.0, 20.0), 10.0);
        assert_eq!(aligned(Align::Center, 10.0, 100.0, 20.0), 50.0);
        assert_eq!(aligned(Align::End, 10.0, 100.0, 20.0), 90.0);
    }
}
