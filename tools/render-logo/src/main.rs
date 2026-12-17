//! Renders the SVG logo files to the PNG and ICO files the app embeds.
//! Run from the repository root: cargo run --manifest-path tools/render-logo/Cargo.toml

use std::{fmt::Write, fs, path::Path};

use image::codecs::ico::{IcoEncoder, IcoFrame};
use resvg::{tiny_skia, usvg};

fn load(path: &Path) -> usvg::Tree {
    let data = fs::read(path).expect("read svg");
    usvg::Tree::from_data(&data, &usvg::Options::default()).expect("parse svg")
}

/// Collects glyph outlines as SVG path data.
struct Outline {
    path: String,
    x: f32,
    y: f32,
    scale: f32,
}

impl Outline {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.y - y * self.scale)
    }
}

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        write!(self.path, "M{x:.2} {y:.2}").unwrap();
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        write!(self.path, "L{x:.2} {y:.2}").unwrap();
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        write!(self.path, "Q{x1:.2} {y1:.2} {x:.2} {y:.2}").unwrap();
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        write!(self.path, "C{x1:.2} {y1:.2} {x2:.2} {y2:.2} {x:.2} {y:.2}").unwrap();
    }
    fn close(&mut self) {
        self.path.push('Z');
    }
}

/// Text as a path, so the wordmark does not depend on an installed font.
/// Also returns the x position where the text ends.
fn text_path(text: &str, x: f32, y: f32, size: f32, spacing: f32) -> (String, f32) {
    let data = fs::read("assets/fonts/Rubik-VariableFont_wght.ttf").expect("read font");
    let mut face = ttf_parser::Face::parse(&data, 0).expect("parse font");
    face.set_variation(ttf_parser::Tag::from_bytes(b"wght"), 700.0);
    let scale = size / face.units_per_em() as f32;
    let mut outline = Outline { path: String::new(), x, y, scale };
    for c in text.chars() {
        let glyph = face.glyph_index(c).unwrap();
        face.outline_glyph(glyph, &mut outline);
        outline.x += face.glyph_hor_advance(glyph).unwrap() as f32 * scale + spacing;
    }
    (outline.path, outline.x)
}

fn write_wordmark(path: &Path, color: &str) {
    let icon = fs::read_to_string("assets/logo/ruststrap.svg").unwrap();
    let inner = &icon[icon.find("<defs>").unwrap()..icon.rfind("</svg>").unwrap()];
    let (text, end) = text_path("Ruststrap", 106.0, 70.0, 62.0, -0.5);
    let width = (end + 6.0).ceil();
    let svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {width} 96\">\n  <g transform=\"translate(4 4) scale(0.34375)\">\n  {inner}</g>\n  <path fill=\"{color}\" d=\"{text}\"/>\n</svg>\n"
    );
    fs::write(path, svg).unwrap();
}

fn render(tree: &usvg::Tree, width: u32) -> tiny_skia::Pixmap {
    let scale = width as f32 / tree.size().width();
    let height = (tree.size().height() * scale).round() as u32;
    let mut pixmap = tiny_skia::Pixmap::new(width, height).unwrap();
    resvg::render(tree, tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    pixmap
}

fn straight_rgba(pixmap: &tiny_skia::Pixmap) -> Vec<u8> {
    pixmap
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect()
}

fn main() {
    let dir = Path::new("assets/logo");
    let full = load(&dir.join("ruststrap.svg"));
    let small = load(&dir.join("ruststrap-small.svg"));

    render(&full, 512).save_png(dir.join("ruststrap-512.png")).unwrap();

    let frames: Vec<IcoFrame> = [16u32, 20, 24, 32, 40, 48, 64, 128, 256]
        .iter()
        .map(|&size| {
            let tree = if size <= 32 { &small } else { &full };
            let rgba = straight_rgba(&render(tree, size));
            IcoFrame::as_png(&rgba, size, size, image::ExtendedColorType::Rgba8).unwrap()
        })
        .collect();
    let file = fs::File::create(dir.join("ruststrap.ico")).unwrap();
    IcoEncoder::new(file).encode_images(&frames).unwrap();

    for (name, color) in [("wordmark-dark", "#FFFFFF"), ("wordmark-light", "#2A1712")] {
        let svg = dir.join(format!("{name}.svg"));
        write_wordmark(&svg, color);
        let tree = load(&svg);
        render(&tree, 800).save_png(dir.join(format!("{name}.png"))).unwrap();
    }

    // contact sheet, to judge the small sizes at a glance
    let mut sheet = tiny_skia::Pixmap::new(900, 560).unwrap();
    sheet.fill(tiny_skia::Color::from_rgba8(32, 32, 32, 255));
    let mut x = 20;
    for size in [256u32, 128, 64, 48, 32, 24, 16] {
        let tree = if size <= 32 { &small } else { &full };
        let icon = render(tree, size);
        sheet.draw_pixmap(x, 20, icon.as_ref(), &Default::default(), Default::default(), None);
        x += size as i32 + 20;
    }
    let mark = render(&load(&dir.join("wordmark-dark.svg")), 420);
    sheet.draw_pixmap(20, 330, mark.as_ref(), &Default::default(), Default::default(), None);
    let mut light = tiny_skia::Pixmap::new(440, 200).unwrap();
    light.fill(tiny_skia::Color::from_rgba8(243, 243, 243, 255));
    let mark = render(&load(&dir.join("wordmark-light.svg")), 420);
    light.draw_pixmap(10, 10, mark.as_ref(), &Default::default(), Default::default(), None);
    sheet.draw_pixmap(450, 320, light.as_ref(), &Default::default(), Default::default(), None);
    if let Some(path) = std::env::args().nth(1) {
        sheet.save_png(path).unwrap();
    }
}
