//! Reads custom bootstrapper themes.
//!
//! These are the same XML files that Corestrap uses, which are modelled after
//! WPF. This covers the elements and attributes that make up the layout. Skew
//! and rotation, blur, opacity masks and custom fonts are accepted but have no
//! effect. See `ui/bootstrapper.rs` for how a theme is drawn.

use std::{collections::HashSet, path::{Path, PathBuf}, str::FromStr};

use roxmltree::Node;

use crate::{app::VERSION, locale::{try_t, tf}};

const ROOT: &str = "BloxstrapCustomBootstrapper";
const FORMAT_VERSION: u32 = 1;
const MAX_ELEMENTS: usize = 100;

pub type Error = String;
type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Thickness {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

/// Red, green, blue and alpha.
pub type Color = [u8; 4];

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// The icon that is picked in the settings.
    Icon,
    File(PathBuf),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Brush {
    Solid(Color),
    /// A color of the light or dark theme, by its WPF UI name.
    Resource(String),
    Gradient { start: [f32; 2], end: [f32; 2], stops: Vec<(f32, Color)> },
    Image { source: Source, stretch: Stretch, opacity: f32 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stretch {
    None,
    Fill,
    Uniform,
    UniformToFill,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Visibility {
    #[default]
    Visible,
    Hidden,
    Collapsed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Auto,
    Pixels(f32),
    Star(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Track {
    pub length: Length,
    pub min: f32,
    pub max: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transform {
    Translate([f32; 2]),
    Scale([f32; 2]),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub offset: [f32; 2],
    pub blur: f32,
    pub color: Color,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Control {
    pub padding: Option<Thickness>,
    pub border: Option<Thickness>,
    pub foreground: Option<Brush>,
    pub background: Option<Brush>,
    pub border_brush: Option<Brush>,
    pub font_size: Option<f32>,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Button { style: Control, content: Option<Box<Content>> },
    ProgressBar { style: Control, value: f32, maximum: f32, indeterminate: bool, radius: Option<f32> },
    ProgressRing { style: Control, value: f32, maximum: f32, indeterminate: bool },
    Text { style: Control, text: String, align: Align, wrap: bool, underline: bool, strikethrough: bool },
    Image { source: Source, stretch: Stretch, animated: bool },
    Grid { rows: Vec<Track>, columns: Vec<Track>, children: Vec<Element> },
    Stack { horizontal: bool, children: Vec<Element> },
    Border { style: Control, radius: f32, child: Option<Box<Element>> },
    Ellipse { fill: Option<Brush>, stroke: Option<Brush>, thickness: f32 },
    Rectangle { fill: Option<Brush>, stroke: Option<Brush>, thickness: f32, radius: f32 },
    Line { stroke: Option<Brush>, thickness: f32, from: [f32; 2], to: [f32; 2] },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Text(String),
    Element(Element),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Element {
    pub kind: Kind,
    /// Some names are special, such as `StatusText` and `CancelButton`.
    pub name: Option<String>,
    pub visibility: Visibility,
    pub enabled: bool,
    pub margin: Thickness,
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub horizontal: Align,
    pub vertical: Align,
    pub opacity: f32,
    pub z: i32,
    pub row: usize,
    pub row_span: usize,
    pub column: usize,
    pub column_span: usize,
    pub transforms: Vec<Transform>,
    pub shadow: Option<Shadow>,
}

impl Element {
    pub fn is_named(&self, name: &str) -> bool {
        self.name.as_deref() == Some(name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TitleBar {
    pub title: String,
    pub show_minimize: bool,
    pub show_close: bool,
    pub foreground: Option<Brush>,
    pub background: Option<Brush>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub title: String,
    pub width: f32,
    pub height: f32,
    /// `None` to use what is picked in the settings.
    pub dark: Option<bool>,
    pub margin: Thickness,
    pub background: Option<Brush>,
    pub border: Option<Thickness>,
    pub border_brush: Option<Brush>,
    pub round_corners: bool,
    /// Whether elements can be placed where the title bar is.
    pub ignore_title_bar_inset: bool,
    pub title_bar: TitleBar,
    pub elements: Vec<Element>,
}

/// Formats an error from the list that Corestrap has for themes.
fn error<T>(key: &str, args: &[&dyn std::fmt::Display]) -> Result<T> {
    Err(tf(&format!("CustomTheme.Errors.{key}"), args))
}

/// Text in braces is the name of a translation.
fn translated(text: &str) -> String {
    match text.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
        Some("Version") => VERSION.into(),
        Some(key) => try_t(key).unwrap_or(text).to_string(),
        None => text.to_string(),
    }
}

// ---- attributes ----

fn name<'a>(node: &Node<'a, '_>) -> &'a str {
    node.tag_name().name()
}

fn invalid<T>(node: &Node, attribute: &str, kind: &str) -> Result<T> {
    error("ElementAttributeInvalidType", &[&name(node), &attribute, &kind])
}

fn number(node: &Node, attribute: &str) -> Result<Option<f32>> {
    match node.attribute(attribute) {
        None => Ok(None),
        Some(text) if text.trim().eq_ignore_ascii_case("auto") || text.trim() == "NaN" => Ok(None),
        Some(text) if text.trim().eq_ignore_ascii_case("infinity") => Ok(Some(f32::INFINITY)),
        Some(text) => match text.trim().parse::<f32>() {
            Ok(value) => Ok(Some(value)),
            Err(_) => invalid(node, attribute, "Double"),
        },
    }
}

fn number_or(node: &Node, attribute: &str, default: f32) -> Result<f32> {
    Ok(number(node, attribute)?.unwrap_or(default))
}

fn integer(node: &Node, attribute: &str, default: i32) -> Result<i32> {
    match node.attribute(attribute) {
        None => Ok(default),
        Some(text) => text.trim().parse().or_else(|_| invalid(node, attribute, "Int32")),
    }
}

fn boolean(node: &Node, attribute: &str, default: bool) -> Result<bool> {
    match node.attribute(attribute).map(|t| t.trim().to_lowercase()).as_deref() {
        None => Ok(default),
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        Some(_) => invalid(node, attribute, "Boolean"),
    }
}

fn choice<T: Copy>(node: &Node, attribute: &str, default: T, options: &[(&str, T)]) -> Result<T> {
    let Some(text) = node.attribute(attribute) else { return Ok(default) };
    match options.iter().find(|(option, _)| option.eq_ignore_ascii_case(text.trim())) {
        Some((_, value)) => Ok(*value),
        None => error("UnknownEnumValue", &[&name(node), &attribute, &text]),
    }
}

fn numbers(text: &str) -> Option<Vec<f32>> {
    text.split([',', ' ']).filter(|p| !p.is_empty()).map(|p| p.trim().parse().ok()).collect()
}

fn converted<T>(node: &Node, attribute: &str, convert: impl Fn(&str) -> Option<T>) -> Result<Option<T>> {
    let Some(text) = node.attribute(attribute) else { return Ok(None) };
    match convert(text) {
        Some(value) => Ok(Some(value)),
        None => error("ElementAttributeConversionError", &[&name(node), &attribute, &text]),
    }
}

fn parse_thickness(text: &str) -> Option<Thickness> {
    match numbers(text)?[..] {
        [all] => Some(Thickness { left: all, top: all, right: all, bottom: all }),
        [x, y] => Some(Thickness { left: x, top: y, right: x, bottom: y }),
        [left, top, right, bottom] => Some(Thickness { left, top, right, bottom }),
        _ => None,
    }
}

/// Every corner gets the same radius, which is the biggest one that is given.
fn parse_radius(text: &str) -> Option<f32> {
    let values = numbers(text)?;
    matches!(values.len(), 1 | 4).then(|| values.into_iter().fold(0.0, f32::max))
}

fn parse_point(text: &str) -> Option<[f32; 2]> {
    numbers(text)?.try_into().ok()
}

fn parse_length(text: &str) -> Option<Length> {
    let text = text.trim();
    if text.eq_ignore_ascii_case("auto") {
        Some(Length::Auto)
    } else if let Some(weight) = text.strip_suffix('*') {
        Some(Length::Star(if weight.is_empty() { 1.0 } else { weight.parse().ok()? }))
    } else {
        Some(Length::Pixels(text.trim_end_matches("px").parse().ok()?))
    }
}

/// Parses `#rgb`, `#argb`, `#rrggbb`, `#aarrggbb` or a name.
pub fn parse_color(text: &str) -> Option<Color> {
    let text = text.trim();
    let Some(hex) = text.strip_prefix('#') else {
        let lower = text.to_lowercase();
        if lower == "transparent" {
            return Some([255, 255, 255, 0]);
        }
        let (_, value) = NAMED_COLORS.iter().find(|(name, _)| *name == lower)?;
        let [_, red, green, blue] = value.to_be_bytes();
        return Some([red, green, blue, 255]);
    };
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(hex, 16).ok()?;
    let nibble = |shift: u32| ((value >> shift & 15) * 17) as u8;
    let [a, r, g, b] = value.to_be_bytes();
    match hex.len() {
        3 => Some([nibble(8), nibble(4), nibble(0), 255]),
        4 => Some([nibble(8), nibble(4), nibble(0), nibble(12)]),
        6 => Some([r, g, b, 255]),
        8 => Some([r, g, b, a]),
        _ => None,
    }
}

// ---- elements ----

struct Parser<'a> {
    directory: &'a Path,
    names: HashSet<String>,
}

/// The child elements, without properties like `<Grid.RowDefinitions>`.
fn children<'a, 'i>(node: &Node<'a, 'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    let prefix = format!("{}.", name(node));
    node.children().filter(move |n| n.is_element() && !name(n).starts_with(&prefix))
}

/// The element of a property that is written as `<Button.Content>`.
fn property<'a, 'i>(node: &Node<'a, 'i>, property: &str) -> Option<Node<'a, 'i>> {
    let wanted = format!("{}.{property}", name(node));
    node.children().find(|n| name(n) == wanted)
}

impl Parser<'_> {
    fn source(&self, node: &Node, attribute: &str) -> Result<Source> {
        let Some(text) = node.attribute(attribute) else {
            return error("ElementAttributeMissing", &[&name(node), &attribute]);
        };
        if text == "{Icon}" {
            return Ok(Source::Icon);
        }
        // themes are shared between people, so they must not fetch things
        if let Some((scheme, _)) = text.split_once("://") {
            if !["theme", "file"].contains(&scheme) {
                return error("ElementAttributeBlacklistedUriScheme", &[&name(node), &attribute, &scheme]);
            }
        }
        let path = match text.strip_prefix("theme://") {
            Some(relative) => self.directory.join(relative.replace('/', "\\")),
            None => PathBuf::from(text.trim_start_matches("file:///")),
        };
        if path.to_string_lossy().starts_with(r"\\") {
            return error("ElementAttributeBlacklistedUriScheme", &[&name(node), &attribute, &"unc"]);
        }
        if !path.is_absolute() {
            return error("ElementAttributeParseError", &[&name(node), &attribute, &"Uri"]);
        }
        Ok(Source::File(path))
    }

    fn brush_element(&self, node: &Node) -> Result<Brush> {
        let opacity = number_or(node, "Opacity", 1.0)?.clamp(0.0, 1.0);
        let color = |node: &Node| -> Result<Color> {
            let mut color = converted(node, "Color", parse_color)?.unwrap_or([0, 0, 0, 0]);
            color[3] = (color[3] as f32 * opacity) as u8;
            Ok(color)
        };
        match name(node) {
            "SolidColorBrush" => Ok(Brush::Solid(color(node)?)),
            "ImageBrush" => Ok(Brush::Image {
                source: self.source(node, "ImageSource")?,
                stretch: stretch(node, Stretch::Fill)?,
                opacity,
            }),
            "LinearGradientBrush" => {
                let mut stops = Vec::new();
                for child in children(node) {
                    if name(&child) != "GradientStop" {
                        return error("ElementInvalidChild", &[&name(node), &name(&child)]);
                    }
                    stops.push((number_or(&child, "Offset", 0.0)?.clamp(0.0, 1.0), color(&child)?));
                }
                stops.sort_by(|a, b| a.0.total_cmp(&b.0));
                Ok(Brush::Gradient {
                    start: converted(node, "StartPoint", parse_point)?.unwrap_or([0.0, 0.0]),
                    end: converted(node, "EndPoint", parse_point)?.unwrap_or([1.0, 1.0]),
                    stops,
                })
            }
            other => error("ElementInvalidChild", &[&node.parent().map_or("", |p| name(&p)), &other]),
        }
    }

    fn brush(&self, node: &Node, attribute: &str) -> Result<Option<Brush>> {
        if let Some(text) = node.attribute(attribute) {
            if let Some(resource) = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')) {
                return Ok(Some(Brush::Resource(resource.into())));
            }
            return Ok(converted(node, attribute, parse_color)?.map(Brush::Solid));
        }
        let Some(element) = property(node, attribute) else { return Ok(None) };
        match element.first_element_child() {
            Some(child) => self.brush_element(&child).map(Some),
            None => error("ElementAttributeMissingChild", &[&name(node), &attribute]),
        }
    }

    fn control(&self, node: &Node) -> Result<Control> {
        let weight = node.attribute("FontWeight").unwrap_or("Normal");
        let bold = match weight {
            "Thin" | "ExtraLight" | "UltraLight" | "Light" | "Normal" | "Regular" | "Medium" => false,
            "DemiBold" | "SemiBold" | "Bold" | "ExtraBold" | "UltraBold" | "Black" | "Heavy" | "ExtraBlack"
            | "UltraBlack" => true,
            _ => return error("UnknownEnumValue", &[&name(node), &"FontWeight", &weight]),
        };
        let styles = [("Normal", false), ("Italic", true), ("Oblique", true)];
        Ok(Control {
            padding: converted(node, "Padding", parse_thickness)?,
            border: converted(node, "BorderThickness", parse_thickness)?,
            foreground: self.brush(node, "Foreground")?,
            background: self.brush(node, "Background")?,
            border_brush: self.brush(node, "BorderBrush")?,
            font_size: number(node, "FontSize")?,
            bold,
            italic: choice(node, "FontStyle", false, &styles)?,
        })
    }

    fn text(&self, node: &Node) -> Result<Kind> {
        let alignments =
            [("Left", Align::Start), ("Center", Align::Center), ("Right", Align::End), ("Justify", Align::Start)];
        let wrapping = [("NoWrap", false), ("Wrap", true), ("WrapWithOverflow", true)];
        let decoration = node.attribute("TextDecorations").unwrap_or("");
        if !["", "Baseline", "OverLine", "Strikethrough", "Underline"].contains(&decoration) {
            return error("UnknownEnumValue", &[&name(node), &"TextDecorations", &decoration]);
        }
        Ok(Kind::Text {
            style: self.control(node)?,
            text: translated(node.attribute("Text").unwrap_or("")),
            align: choice(node, "TextAlignment", Align::Center, &alignments)?,
            wrap: choice(node, "TextWrapping", false, &wrapping)?,
            underline: matches!(decoration, "Underline" | "Baseline"),
            strikethrough: decoration == "Strikethrough",
        })
    }

    fn content(&mut self, node: &Node) -> Result<Option<Box<Content>>> {
        let attribute = node.attribute("Content");
        let element = property(node, "Content");
        match (attribute, element) {
            (Some(_), Some(_)) => error("ElementAttributeMultipleDefinitions", &[&name(node), &"Content"]),
            (Some(text), None) => Ok(Some(Box::new(Content::Text(translated(text))))),
            (None, None) => Ok(None),
            (None, Some(element)) => {
                let mut children = element.children().filter(Node::is_element);
                match (children.next(), children.next()) {
                    (Some(child), None) => Ok(Some(Box::new(Content::Element(self.element(&child)?)))),
                    (Some(_), Some(_)) => {
                        error("ElementAttributeMultipleChildren", &[&name(node), &"Content"])
                    }
                    _ => error("ElementAttributeMissingChild", &[&name(node), &"Content"]),
                }
            }
        }
    }

    fn elements(&mut self, node: &Node) -> Result<Vec<Element>> {
        let mut elements = Vec::new();
        for child in children(node) {
            elements.push(self.element(&child)?);
        }
        // a stable sort, so that later elements are on top of earlier ones
        Ok(elements)
    }

    fn grid(&mut self, node: &Node) -> Result<Kind> {
        let tracks = |list: &str, item: &str, size: &str| -> Result<Vec<Track>> {
            let wanted = format!("Grid.{list}");
            let mut lists = node.children().filter(|n| name(n) == wanted);
            let Some(element) = lists.next() else { return Ok(Vec::new()) };
            if lists.next().is_some() {
                return error("ElementAttributeMultipleDefinitions", &[&"Grid", &list]);
            }
            let mut tracks = Vec::new();
            for child in element.children().filter(Node::is_element) {
                if name(&child) != item {
                    return error("ElementInvalidChild", &[&wanted, &name(&child)]);
                }
                tracks.push(Track {
                    length: converted(&child, size, parse_length)?.unwrap_or(Length::Star(1.0)),
                    min: number_or(&child, &format!("Min{size}"), 0.0)?,
                    max: number_or(&child, &format!("Max{size}"), f32::INFINITY)?,
                });
            }
            Ok(tracks)
        };
        Ok(Kind::Grid {
            rows: tracks("RowDefinitions", "RowDefinition", "Height")?,
            columns: tracks("ColumnDefinitions", "ColumnDefinition", "Width")?,
            children: self.elements(node)?,
        })
    }

    fn kind(&mut self, node: &Node) -> Result<Kind> {
        Ok(match name(node) {
            "Button" => Kind::Button { style: self.control(node)?, content: self.content(node)? },
            "ProgressBar" => Kind::ProgressBar {
                style: self.control(node)?,
                value: number_or(node, "Value", 0.0)?,
                maximum: number_or(node, "Maximum", 100.0)?,
                indeterminate: boolean(node, "IsIndeterminate", false)?,
                radius: converted(node, "CornerRadius", parse_radius)?,
            },
            "ProgressRing" => Kind::ProgressRing {
                style: self.control(node)?,
                value: number_or(node, "Value", 0.0)?,
                maximum: number_or(node, "Maximum", 100.0)?,
                indeterminate: boolean(node, "IsIndeterminate", false)?,
            },
            "TextBlock" | "MarkdownTextBlock" => self.text(node)?,
            "Image" => Kind::Image {
                source: self.source(node, "Source")?,
                stretch: stretch(node, Stretch::Uniform)?,
                animated: boolean(node, "IsAnimated", false)?,
            },
            "Grid" => self.grid(node)?,
            "StackPanel" => Kind::Stack {
                horizontal: choice(node, "Orientation", false, &[("Vertical", false), ("Horizontal", true)])?,
                children: self.elements(node)?,
            },
            "Border" => {
                let mut children = self.elements(node)?;
                if children.len() > 1 {
                    return error("ElementMultipleChildren", &[&"Border"]);
                }
                Kind::Border {
                    style: self.control(node)?,
                    radius: converted(node, "CornerRadius", parse_radius)?.unwrap_or(0.0),
                    child: children.pop().map(Box::new),
                }
            }
            shape @ ("Ellipse" | "Rectangle" | "Line") => {
                let (fill, stroke) = (self.brush(node, "Fill")?, self.brush(node, "Stroke")?);
                let thickness = number_or(node, "StrokeThickness", 1.0)?;
                match shape {
                    "Ellipse" => Kind::Ellipse { fill, stroke, thickness },
                    "Rectangle" => Kind::Rectangle {
                        fill,
                        stroke,
                        thickness,
                        radius: number_or(node, "RadiusX", 0.0)?.max(number_or(node, "RadiusY", 0.0)?),
                    },
                    _ => Kind::Line {
                        stroke,
                        thickness,
                        from: [number_or(node, "X1", 0.0)?, number_or(node, "Y1", 0.0)?],
                        to: [number_or(node, "X2", 0.0)?, number_or(node, "Y2", 0.0)?],
                    },
                }
            }
            // these exist, but do not belong here
            other @ (ROOT | "TitleBar" | "SolidColorBrush" | "ImageBrush" | "LinearGradientBrush"
            | "GradientStop" | "ScaleTransform" | "SkewTransform" | "RotateTransform" | "TranslateTransform"
            | "BlurEffect" | "DropShadowEffect" | "RowDefinition" | "ColumnDefinition") => {
                return error("ElementInvalidChild", &[&node.parent().map_or("", |p| name(&p)), &other]);
            }
            other => return error("UnknownElement", &[&other]),
        })
    }

    fn transforms(&self, node: &Node) -> Result<Vec<Transform>> {
        let mut transforms = Vec::new();
        for list in ["LayoutTransform", "RenderTransform"] {
            for child in property(node, list).iter().flat_map(|p| p.children()).filter(Node::is_element) {
                match name(&child) {
                    "TranslateTransform" => transforms
                        .push(Transform::Translate([number_or(&child, "X", 0.0)?, number_or(&child, "Y", 0.0)?])),
                    "ScaleTransform" => transforms.push(Transform::Scale([
                        number_or(&child, "ScaleX", 1.0)?,
                        number_or(&child, "ScaleY", 1.0)?,
                    ])),
                    "SkewTransform" | "RotateTransform" => {}
                    other => {
                        return error("ElementInvalidChild", &[&format!("{}.{list}", name(node)), &other]);
                    }
                }
            }
        }
        Ok(transforms)
    }

    fn shadow(&self, node: &Node) -> Result<Option<Shadow>> {
        let Some(effect) = property(node, "Effect") else { return Ok(None) };
        let mut children = effect.children().filter(Node::is_element);
        let Some(child) = children.next() else { return Ok(None) };
        if children.next().is_some() {
            return error("ElementAttributeMultipleChildren", &[&name(node), &"Effect"]);
        }
        match name(&child) {
            "BlurEffect" => Ok(None),
            "DropShadowEffect" => {
                let angle = number_or(&child, "Direction", 315.0)?.to_radians();
                let depth = number_or(&child, "ShadowDepth", 5.0)?;
                let mut color = converted(&child, "Color", parse_color)?.unwrap_or([0, 0, 0, 255]);
                color[3] = (color[3] as f32 * number_or(&child, "Opacity", 1.0)?.clamp(0.0, 1.0)) as u8;
                Ok(Some(Shadow {
                    offset: [angle.cos() * depth, -angle.sin() * depth],
                    blur: number_or(&child, "BlurRadius", 5.0)?,
                    color,
                }))
            }
            other => error("ElementInvalidChild", &[&format!("{}.Effect", name(node)), &other]),
        }
    }

    fn use_name(&mut self, node: &Node, value: &str) -> Result<()> {
        if self.names.insert(value.into()) {
            Ok(())
        } else {
            Err(format!("{} has duplicate name {value}", name(node)))
        }
    }

    fn element(&mut self, node: &Node) -> Result<Element> {
        let given_name = node.attribute("Name").map(str::to_string);
        if let Some(value) = &given_name {
            self.use_name(node, value)?;
        }
        let horizontal =
            [("Left", Align::Start), ("Center", Align::Center), ("Right", Align::End), ("Stretch", Align::Stretch)];
        let vertical =
            [("Top", Align::Start), ("Center", Align::Center), ("Bottom", Align::End), ("Stretch", Align::Stretch)];
        let visibility = [
            ("Visible", Visibility::Visible),
            ("Hidden", Visibility::Hidden),
            ("Collapsed", Visibility::Collapsed),
        ];
        let z = integer(node, "Panel.ZIndex", 0)?;
        if z < 0 {
            return error("ElementAttributeMustBeLargerThanMin", &[&name(node), &"Panel.ZIndex", &0]);
        }
        if z > 1000 {
            return error("ElementAttributeMustBeSmallerThanMax", &[&name(node), &"Panel.ZIndex", &1000]);
        }
        let cell = |attribute, default| Ok::<_, Error>(integer(node, attribute, default)?.max(default) as usize);
        Ok(Element {
            kind: self.kind(node)?,
            name: given_name,
            visibility: choice(node, "Visibility", Visibility::Visible, &visibility)?,
            enabled: boolean(node, "IsEnabled", true)?,
            margin: converted(node, "Margin", parse_thickness)?.unwrap_or_default(),
            width: number(node, "Width")?,
            height: number(node, "Height")?,
            horizontal: choice(node, "HorizontalAlignment", Align::Start, &horizontal)?,
            vertical: choice(node, "VerticalAlignment", Align::Start, &vertical)?,
            opacity: number_or(node, "Opacity", 1.0)?.clamp(0.0, 1.0),
            z,
            row: cell("Grid.Row", 0)?,
            row_span: cell("Grid.RowSpan", 1)?,
            column: cell("Grid.Column", 0)?,
            column_span: cell("Grid.ColumnSpan", 1)?,
            transforms: self.transforms(node)?,
            shadow: self.shadow(node)?,
        })
    }

    fn title_bar(&mut self, node: &Node) -> Result<TitleBar> {
        self.use_name(node, "TitleBar")?;
        Ok(TitleBar {
            title: node.attribute("Title").unwrap_or("Ruststrap").into(),
            show_minimize: boolean(node, "ShowMinimize", true)?,
            show_close: boolean(node, "ShowClose", true)?,
            foreground: self.brush(node, "Foreground")?,
            background: self.brush(node, "Background")?,
        })
    }
}

fn stretch(node: &Node, default: Stretch) -> Result<Stretch> {
    let options = [
        ("None", Stretch::None),
        ("Fill", Stretch::Fill),
        ("Uniform", Stretch::Uniform),
        ("UniformToFill", Stretch::UniformToFill),
    ];
    choice(node, "Stretch", default, &options)
}

fn check_version(text: Option<&str>) -> Result<()> {
    let Some(text) = text.filter(|t| !t.is_empty()) else { return error("VersionNotSet", &[&ROOT]) };
    match u32::from_str(text) {
        Ok(FORMAT_VERSION) => Ok(()),
        Ok(0) => error("VersionNotSupported", &[&ROOT, &0]),
        Ok(other) => error("VersionNotRecognised", &[&ROOT, &other]),
        Err(_) => error("VersionNotNumber", &[&ROOT]),
    }
}

/// Parses the contents of a `Theme.xml`. `directory` is the folder that it is
/// in, for images that come with the theme.
pub fn parse(xml: &str, directory: &Path) -> Result<Theme> {
    let document = match roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')) {
        Ok(document) => document,
        Err(e) => return error("XMLParseFailed", &[&e]),
    };
    let root = document.root_element();
    if name(&root) != ROOT {
        return error("InvalidRoot", &[&ROOT]);
    }
    check_version(root.attribute("Version"))?;
    let count = root.descendants().filter(Node::is_element).count() - 1;
    if count > MAX_ELEMENTS {
        return error("TooManyElements", &[&MAX_ELEMENTS, &count]);
    }

    let mut parser = Parser { directory, names: HashSet::new() };
    let mut title_bar = TitleBar {
        title: "Ruststrap".into(),
        show_minimize: false,
        show_close: false,
        foreground: None,
        background: None,
    };
    let mut elements = Vec::new();
    for child in children(&root) {
        if name(&child) == "TitleBar" {
            title_bar = parser.title_bar(&child)?;
        } else {
            elements.push(parser.element(&child)?);
        }
    }

    let corners = [("Default", true), ("Round", true), ("RoundSmall", true), ("DoNotRound", false)];
    Ok(Theme {
        title: root.attribute("Title").unwrap_or("Ruststrap").into(),
        width: number_or(&root, "Width", 800.0)?.clamp(150.0, 1000.0),
        height: number_or(&root, "Height", 450.0)?.clamp(150.0, 1000.0),
        dark: choice(&root, "Theme", None, &[("Default", None), ("Light", Some(false)), ("Dark", Some(true))])?,
        margin: converted(&root, "Margin", parse_thickness)?.unwrap_or_default(),
        background: parser.brush(&root, "Background")?,
        border: converted(&root, "BorderThickness", parse_thickness)?,
        border_brush: parser.brush(&root, "BorderBrush")?,
        round_corners: choice(&root, "WindowCornerPreference", true, &corners)?,
        ignore_title_bar_inset: boolean(&root, "IgnoreTitleBarInset", false)?,
        title_bar,
        elements,
    })
}

/// Reads a theme from the folder that they are kept in.
pub fn load(name: &str) -> Result<Theme> {
    let directory = crate::paths::custom_themes().join(name);
    let xml = std::fs::read_to_string(directory.join("Theme.xml")).map_err(|e| e.to_string())?;
    parse(&xml, &directory)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Template {
    Blank,
    Simple,
}

impl Template {
    pub const ALL: [Self; 2] = [Self::Blank, Self::Simple];

    pub fn name(self) -> &'static str {
        match self {
            Self::Blank => crate::locale::t("Enums.CustomThemeTemplate.Blank"),
            Self::Simple => crate::locale::t("Enums.CustomThemeTemplate.Simple"),
        }
    }

    pub fn contents(self) -> String {
        const EXAMPLES: &str = "https://github.com/selvoxel/custom-bootstrapper-examples";
        let text = match self {
            Self::Blank => include_str!("../assets/themes/blank.xml")
                .replace("{0}", crate::locale::t("CustomTheme.Templates.Blank.UIElements"))
                .replace("{1}", &tf("CustomTheme.Templates.Blank.MoreExamples", &[&EXAMPLES])),
            Self::Simple => include_str!("../assets/themes/simple.xml")
                .replace("{0}", &tf("CustomTheme.Templates.Simple.MoreExamples", &[&EXAMPLES])),
        };
        text.trim_start_matches('\u{feff}').to_string()
    }
}

#[rustfmt::skip]
const NAMED_COLORS: &[(&str, u32)] = &[
    ("aliceblue", 0xF0F8FF), ("antiquewhite", 0xFAEBD7), ("aqua", 0x00FFFF), ("aquamarine", 0x7FFFD4),
    ("azure", 0xF0FFFF), ("beige", 0xF5F5DC), ("bisque", 0xFFE4C4), ("black", 0x000000),
    ("blanchedalmond", 0xFFEBCD), ("blue", 0x0000FF), ("blueviolet", 0x8A2BE2), ("brown", 0xA52A2A),
    ("burlywood", 0xDEB887), ("cadetblue", 0x5F9EA0), ("chartreuse", 0x7FFF00), ("chocolate", 0xD2691E),
    ("coral", 0xFF7F50), ("cornflowerblue", 0x6495ED), ("cornsilk", 0xFFF8DC), ("crimson", 0xDC143C),
    ("cyan", 0x00FFFF), ("darkblue", 0x00008B), ("darkcyan", 0x008B8B), ("darkgoldenrod", 0xB8860B),
    ("darkgray", 0xA9A9A9), ("darkgreen", 0x006400), ("darkkhaki", 0xBDB76B), ("darkmagenta", 0x8B008B),
    ("darkolivegreen", 0x556B2F), ("darkorange", 0xFF8C00), ("darkorchid", 0x9932CC), ("darkred", 0x8B0000),
    ("darksalmon", 0xE9967A), ("darkseagreen", 0x8FBC8F), ("darkslateblue", 0x483D8B),
    ("darkslategray", 0x2F4F4F), ("darkturquoise", 0x00CED1), ("darkviolet", 0x9400D3), ("deeppink", 0xFF1493),
    ("deepskyblue", 0x00BFFF), ("dimgray", 0x696969), ("dodgerblue", 0x1E90FF), ("firebrick", 0xB22222),
    ("floralwhite", 0xFFFAF0), ("forestgreen", 0x228B22), ("fuchsia", 0xFF00FF), ("gainsboro", 0xDCDCDC),
    ("ghostwhite", 0xF8F8FF), ("gold", 0xFFD700), ("goldenrod", 0xDAA520), ("gray", 0x808080),
    ("green", 0x008000), ("greenyellow", 0xADFF2F), ("honeydew", 0xF0FFF0), ("hotpink", 0xFF69B4),
    ("indianred", 0xCD5C5C), ("indigo", 0x4B0082), ("ivory", 0xFFFFF0), ("khaki", 0xF0E68C),
    ("lavender", 0xE6E6FA), ("lavenderblush", 0xFFF0F5), ("lawngreen", 0x7CFC00), ("lemonchiffon", 0xFFFACD),
    ("lightblue", 0xADD8E6), ("lightcoral", 0xF08080), ("lightcyan", 0xE0FFFF),
    ("lightgoldenrodyellow", 0xFAFAD2), ("lightgray", 0xD3D3D3), ("lightgreen", 0x90EE90),
    ("lightpink", 0xFFB6C1), ("lightsalmon", 0xFFA07A), ("lightseagreen", 0x20B2AA), ("lightskyblue", 0x87CEFA),
    ("lightslategray", 0x778899), ("lightsteelblue", 0xB0C4DE), ("lightyellow", 0xFFFFE0), ("lime", 0x00FF00),
    ("limegreen", 0x32CD32), ("linen", 0xFAF0E6), ("magenta", 0xFF00FF), ("maroon", 0x800000),
    ("mediumaquamarine", 0x66CDAA), ("mediumblue", 0x0000CD), ("mediumorchid", 0xBA55D3),
    ("mediumpurple", 0x9370DB), ("mediumseagreen", 0x3CB371), ("mediumslateblue", 0x7B68EE),
    ("mediumspringgreen", 0x00FA9A), ("mediumturquoise", 0x48D1CC), ("mediumvioletred", 0xC71585),
    ("midnightblue", 0x191970), ("mintcream", 0xF5FFFA), ("mistyrose", 0xFFE4E1), ("moccasin", 0xFFE4B5),
    ("navajowhite", 0xFFDEAD), ("navy", 0x000080), ("oldlace", 0xFDF5E6), ("olive", 0x808000),
    ("olivedrab", 0x6B8E23), ("orange", 0xFFA500), ("orangered", 0xFF4500), ("orchid", 0xDA70D6),
    ("palegoldenrod", 0xEEE8AA), ("palegreen", 0x98FB98), ("paleturquoise", 0xAFEEEE),
    ("palevioletred", 0xDB7093), ("papayawhip", 0xFFEFD5), ("peachpuff", 0xFFDAB9), ("peru", 0xCD853F),
    ("pink", 0xFFC0CB), ("plum", 0xDDA0DD), ("powderblue", 0xB0E0E6), ("purple", 0x800080), ("red", 0xFF0000),
    ("rosybrown", 0xBC8F8F), ("royalblue", 0x4169E1), ("saddlebrown", 0x8B4513), ("salmon", 0xFA8072),
    ("sandybrown", 0xF4A460), ("seagreen", 0x2E8B57), ("seashell", 0xFFF5EE), ("sienna", 0xA0522D),
    ("silver", 0xC0C0C0), ("skyblue", 0x87CEEB), ("slateblue", 0x6A5ACD), ("slategray", 0x708090),
    ("snow", 0xFFFAFA), ("springgreen", 0x00FF7F), ("steelblue", 0x4682B4), ("tan", 0xD2B48C),
    ("teal", 0x008080), ("thistle", 0xD8BFD8), ("tomato", 0xFF6347), ("turquoise", 0x40E0D0),
    ("violet", 0xEE82EE), ("wheat", 0xF5DEB3), ("white", 0xFFFFFF), ("whitesmoke", 0xF5F5F5),
    ("yellow", 0xFFFF00), ("yellowgreen", 0x9ACD32),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_body(body: &str) -> Result<Theme> {
        crate::locale::set("en");
        parse(&format!("<{ROOT} Version=\"1\">{body}</{ROOT}>"), Path::new(r"C:\themes\x"))
    }

    #[test]
    fn templates_are_valid() {
        crate::locale::set("en");
        for template in Template::ALL {
            parse(&template.contents(), Path::new(r"C:\x")).unwrap();
        }
        let theme = parse(&Template::Simple.contents(), Path::new(r"C:\x")).unwrap();
        assert_eq!((theme.width, theme.height), (520.0, 320.0));
        assert!(theme.ignore_title_bar_inset);
        assert_eq!(theme.elements.len(), 4);
        assert!(theme.elements[1].is_named("StatusText"));
        let Kind::Button { content: Some(content), .. } = &theme.elements[3].kind else { panic!() };
        assert_eq!(**content, Content::Text("Cancel".into()));
    }

    #[test]
    fn parses_colors() {
        assert_eq!(parse_color("#FF8000"), Some([255, 128, 0, 255]));
        assert_eq!(parse_color("#80FF8000"), Some([255, 128, 0, 128]));
        assert_eq!(parse_color("#F80"), Some([255, 136, 0, 255]));
        assert_eq!(parse_color("Red"), Some([255, 0, 0, 255]));
        assert_eq!(parse_color("transparent").unwrap()[3], 0);
        assert_eq!(parse_color("#12"), None);
        assert_eq!(parse_color("nonsense"), None);
    }

    #[test]
    fn reads_nested_layouts() {
        let theme = parse_body(
            r##"<Grid Margin="1,2"><Grid.RowDefinitions><RowDefinition Height="Auto"/><RowDefinition Height="2*"/>
            <RowDefinition Height="30"/></Grid.RowDefinitions>
            <Border Grid.Row="1" CornerRadius="4" Background="#222"><StackPanel Orientation="Horizontal">
            <TextBlock Text="a"/><Ellipse Fill="Red" Width="5" Height="5"/></StackPanel></Border></Grid>"##,
        )
        .unwrap();
        let Kind::Grid { rows, children, .. } = &theme.elements[0].kind else { panic!() };
        let lengths: Vec<Length> = rows.iter().map(|r| r.length).collect();
        assert_eq!(lengths, [Length::Auto, Length::Star(2.0), Length::Pixels(30.0)]);
        assert_eq!(children[0].row, 1);
        let Kind::Border { child: Some(child), .. } = &children[0].kind else { panic!() };
        assert!(matches!(&child.kind, Kind::Stack { horizontal: true, children } if children.len() == 2));
    }

    #[test]
    fn brushes_and_effects() {
        let theme = parse_body(
            r##"<Rectangle Width="1"><Rectangle.Fill><LinearGradientBrush><GradientStop Color="Red" Offset="1"/>
            <GradientStop Color="Blue"/></LinearGradientBrush></Rectangle.Fill><Rectangle.Effect>
            <DropShadowEffect Direction="270" ShadowDepth="4"/></Rectangle.Effect></Rectangle>"##,
        )
        .unwrap();
        let Kind::Rectangle { fill: Some(Brush::Gradient { stops, .. }), .. } = &theme.elements[0].kind else {
            panic!()
        };
        assert_eq!(stops[0], (0.0, [0, 0, 255, 255]));
        let shadow = theme.elements[0].shadow.unwrap();
        assert!(shadow.offset[0].abs() < 0.01 && (shadow.offset[1] - 4.0).abs() < 0.01);
    }

    #[test]
    fn mistakes_are_reported() {
        for (body, expected) in [
            ("<Nonsense/>", "Unknown element Nonsense"),
            ("<Button Width=\"abc\"/>", "Button.Width is not a valid Double"),
            ("<Image/>", "Element Image is missing the Source attribute"),
            ("<GradientStop/>", "cannot have a child of GradientStop"),
            ("<Border><Button/><Button/></Border>", "Border can only have one child"),
            ("<Button Name=\"a\"/><Button Name=\"a\"/>", "duplicate name a"),
            ("<Image Source=\"https://a.b/c.png\"/>", "blacklisted scheme https"),
            ("<Image Source=\"\\\\server\\c.png\"/>", "blacklisted scheme unc"),
            ("<Button", "Failed to parse the theme file"),
        ] {
            let error = parse_body(body).unwrap_err();
            assert!(error.contains(expected), "{body}: {error}");
        }
        assert!(parse("<a/>", Path::new("")).is_err());
        assert!(parse(&format!("<{ROOT}/>"), Path::new("")).unwrap_err().contains("version is not set"));
        assert!(parse_body(&"<Button/>".repeat(101)).is_err());
    }
}
