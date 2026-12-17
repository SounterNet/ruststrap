//! The launch menu, which opens when Ruststrap is started by itself.

use std::{
    cell::Cell,
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
};

use chrono::DateTime;
use eframe::egui::{
    self, pos2, vec2, Align, CentralPanel, Frame, Layout, Margin, RichText, TextureHandle, Ui, UiBuilder, Vec2,
};

use crate::{
    app::{PROJECT_NAME, VERSION},
    http,
    launch_handler::NextAction,
    locale::{t, tf},
    logger,
    settings::settings,
    win,
};

use super::{about::About, card_frame, glyph, icon_text, palette, title, ButtonKind, FluentButton, Window};

const NEWS_PAGE: &str = "https://corestrap.app/newsletter/";
const NEWS_FEED: &str = "https://corestrap.app/newsletter/rss.xml";
const COMMUNITY: &str = "https://www.roblox.com/communities/32380007/Corestrap";
const HELP: &str = "https://corestrap.app/wiki/help/";

#[derive(Clone)]
struct News {
    title: String,
    url: String,
    date: String,
}

struct MenuWindow {
    action: Rc<Cell<NextAction>>,
    logo: Option<TextureHandle>,
    player: Option<TextureHandle>,
    studio: Option<TextureHandle>,
    news: Option<Arc<Mutex<Vec<News>>>>,
    about: About,
}

pub fn show() -> NextAction {
    let settings = settings();
    let action = Rc::new(Cell::new(NextAction::Terminate));
    let result = action.clone();
    let width = if settings.show_newsfeed { 790.0 } else { 512.0 };
    let dark = settings.theme.is_dark();
    super::run_required(super::fixed_window(PROJECT_NAME, vec2(width, 400.0)), |context| {
        let context = &context.egui_ctx;
        let logo: &[u8] = if dark {
            include_bytes!("../../assets/logo/wordmark-dark.png")
        } else {
            include_bytes!("../../assets/logo/wordmark-light.png")
        };
        MenuWindow {
            action,
            logo: super::load_texture(context, "logo", logo),
            player: super::load_texture(context, "player", include_bytes!("../../assets/images/RobloxPlayer.png")),
            studio: super::load_texture(context, "studio", include_bytes!("../../assets/images/RobloxStudio.png")),
            news: settings.show_newsfeed.then(|| fetch_news(context)),
            about: About::default(),
        }
    });
    result.get()
}

fn parse_feed(xml: &str) -> Option<Vec<News>> {
    let document = roxmltree::Document::parse(xml).ok()?;
    let items = document.descendants().filter(|n| n.has_tag_name("item")).take(2);
    Some(
        items
            .filter_map(|item| {
                let text = |tag: &str| item.children().find(|n| n.has_tag_name(tag))?.text().map(str::trim);
                let date = text("pubDate").and_then(|date| DateTime::parse_from_rfc2822(date).ok());
                Some(News {
                    title: text("title")?.to_string(),
                    url: text("link").filter(|url| url.starts_with("https://"))?.to_string(),
                    date: date.map(|date| date.format("%Y-%m-%d").to_string()).unwrap_or_default(),
                })
            })
            .collect(),
    )
}

fn fetch_news(context: &egui::Context) -> Arc<Mutex<Vec<News>>> {
    let news = Arc::new(Mutex::new(Vec::new()));
    let (target, context) = (news.clone(), context.clone());
    thread::spawn(move || match http::get_text(NEWS_FEED) {
        Ok(xml) => {
            *target.lock().unwrap() = parse_feed(&xml).unwrap_or_default();
            context.request_repaint();
        }
        Err(error) => logger::error("Ui::FetchNews", &error),
    });
    news
}

fn small_link(ui: &mut Ui, text: &str) -> bool {
    let color = palette(ui).accent_hover;
    ui.link(RichText::new(text).size(12.0).color(color)).clicked()
}

impl Window for MenuWindow {
    fn ui(&mut self, ui: &mut Ui) {
        let frame = Frame::new().fill(palette(ui).background).inner_margin(Margin::same(16));
        CentralPanel::default().frame(frame).show(ui, |ui| {
            let full = ui.max_rect();
            let main = egui::Rect::from_min_size(full.min, vec2(480.0, full.height()));
            ui.scope_builder(UiBuilder::new().max_rect(main), |ui| self.main(ui));
            if let Some(news) = &self.news {
                let side = egui::Rect::from_min_max(pos2(main.right() + 16.0, full.top()), full.max);
                let news = news.lock().unwrap().clone();
                ui.scope_builder(UiBuilder::new().max_rect(side), |ui| show_news(ui, &news));
            }
        });
        self.about.show(ui.ctx());
    }
}

impl MenuWindow {
    fn choose(&self, ui: &Ui, action: NextAction) {
        self.action.set(action);
        super::close_window(ui);
    }

    fn main(&mut self, ui: &mut Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(24.0);
            if let Some(logo) = &self.logo {
                let size = logo.resolution_vec2();
                ui.image((logo.id(), vec2(250.0, 250.0 * size.y / size.x)));
            }
            ui.add_space(24.0);
            for (image, name, action) in [
                (&self.player, t("Common.RobloxPlayer"), NextAction::LaunchRoblox),
                (&self.studio, t("Common.RobloxStudio"), NextAction::LaunchRobloxStudio),
            ] {
                ui.allocate_ui(vec2(360.0, 64.0), |ui| {
                    card_frame(ui).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Some(image) = image {
                                ui.image((image.id(), Vec2::splat(36.0)));
                            }
                            ui.add_space(4.0);
                            ui.label(RichText::new(name).size(17.0));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let button =
                                    FluentButton::new(t("Ruststrap.Launch")).glyph(glyph::PLAY).kind(ButtonKind::Accent);
                                if ui.add(button).clicked() {
                                    self.choose(ui, action);
                                }
                            });
                        });
                    });
                });
            }
            ui.add_space(8.0);
            if ui.add(FluentButton::new(t("Common.Settings")).glyph(glyph::SETTINGS)).clicked() {
                self.choose(ui, NextAction::LaunchSettings);
            }
        });
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.horizontal(|ui| {
                let color = palette(ui).text_tertiary;
                ui.label(RichText::new(tf("Menu.About.Version", &[&VERSION])).size(12.0).color(color));
                if small_link(ui, t("Menu.About.Title")) {
                    self.about.open();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if small_link(ui, t("Common.Help")) {
                        win::open(HELP);
                    }
                    if small_link(ui, t("LaunchMenu.RobloxCommunity")) {
                        win::open(COMMUNITY);
                    }
                });
            });
        });
    }
}

fn show_news(ui: &mut Ui, news: &[News]) {
    ui.horizontal(|ui| {
        ui.label(icon_text(glyph::INFO, 18.0));
        ui.label(title(t("LaunchMenu.News.WhatsNew"), 22.0));
    });
    ui.add_space(8.0);
    for item in news {
        if ui.link(RichText::new(&item.title).size(15.0)).clicked() {
            win::open(&item.url);
        }
        let color = palette(ui).text_tertiary;
        ui.label(RichText::new(&item.date).size(12.0).color(color));
        ui.separator();
    }
    if small_link(ui, t("LaunchMenu.News.More")) {
        win::open(NEWS_PAGE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_news_feed() {
        let feed = r#"<rss><channel><title>x</title>
            <item><title>First</title><link>https://a.b/1</link><pubDate>Sat, 28 Nov 2026 00:00:00 GMT</pubDate></item>
            <item><title>Bad</title><link>file:///c:/x.exe</link></item>
            <item><title>Third</title><link>https://a.b/3</link></item></channel></rss>"#;
        let news = parse_feed(feed).unwrap();
        assert_eq!(news.len(), 1);
        assert_eq!((news[0].title.as_str(), news[0].date.as_str()), ("First", "2026-11-28"));
        assert!(parse_feed("not xml").is_none());
    }
}
