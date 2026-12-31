//! Side panel which previews all files of a duplicate group.

use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use adw::prelude::*;
use image::{DynamicImage, ImageDecoder, ImageReader};
use relm4::gtk;
use relm4::gtk::{gdk, gio, glib};

const MAX_FILES: usize = 20;
const PREVIEW_PX: u32 = 360;
const TEXT_BYTES: u64 = 4096;
const TEXT_LINES: usize = 30;

/// Preview data produced on a background thread.
enum Content {
    Image {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    Text(String),
    Unavailable,
}

pub struct PreviewPanel {
    pub root: gtk::Box,
    list: gtk::Box,
    title: gtk::Label,
}

impl PreviewPanel {
    pub fn new() -> PreviewPanel {
        let title = gtk::Label::builder().hexpand(true).xalign(0.0).build();
        title.add_css_class("heading");
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text("Close preview")
            .has_frame(false)
            .build();
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.set_margin_start(12);
        header.set_margin_end(6);
        header.set_margin_top(6);
        header.append(&title);
        header.append(&close);

        let list = gtk::Box::new(gtk::Orientation::Vertical, 18);
        list.set_margin_start(12);
        list.set_margin_end(12);
        list.set_margin_top(6);
        list.set_margin_bottom(12);
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&list)
            .build();

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_width_request(400);
        root.append(&header);
        root.append(&scroll);
        root.set_visible(false);

        let panel = root.clone();
        close.connect_clicked(move |_| panel.set_visible(false));
        PreviewPanel { root, list, title }
    }

    pub fn hide(&self) {
        self.root.set_visible(false);
        self.clear();
    }

    fn clear(&self) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
    }

    pub fn show(&self, title: &str, files: Vec<PathBuf>) {
        self.clear();
        self.title.set_label(title);
        self.root.set_visible(true);

        let mut slots = Vec::new();
        let mut jobs = Vec::new();
        for path in files.iter().take(MAX_FILES) {
            slots.push(self.add_card(path));
            jobs.push(path.clone());
        }
        if files.len() > MAX_FILES {
            let more = format!("{} more files not shown", files.len() - MAX_FILES);
            self.list.append(&gtk::Label::new(Some(&more)));
        }

        // Cards of an earlier group are removed from the list, so filling them late is harmless.
        let (tx, rx) = glib::MainContext::channel(glib::PRIORITY_DEFAULT);
        std::thread::spawn(move || {
            for (i, path) in jobs.into_iter().enumerate() {
                if tx.send((i, load(&path))).is_err() {
                    break;
                }
            }
        });
        let list = self.list.clone();
        rx.attach(None, move |(i, content)| {
            let slot: &gtk::Box = &slots[i];
            // stop loading if the user has moved to another group
            let current = slot
                .parent()
                .and_then(|card| card.parent())
                .map_or(false, |p| p == list);
            if !current {
                return glib::Continue(false);
            }
            fill(slot, content);
            glib::Continue(true)
        });
    }

    /// Adds a card for one file and returns the box where its preview goes.
    fn add_card(&self, path: &Path) -> gtk::Box {
        let name = gtk::Label::builder()
            .label(&path.to_string_lossy())
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .max_width_chars(36)
            .xalign(0.0)
            .hexpand(true)
            .selectable(true)
            .build();
        let open = gtk::Button::builder()
            .label("Open")
            .valign(gtk::Align::Start)
            .tooltip_text("Open with the default application")
            .build();
        let uri = gio::File::for_path(path).uri();
        open.connect_clicked(move |_| {
            if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE) {
                eprintln!("Failed to open {uri}: {e}");
            }
        });
        let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        header.append(&name);
        header.append(&open);

        let slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        slot.append(&gtk::Label::new(Some("Loading...")));

        let card = gtk::Box::new(gtk::Orientation::Vertical, 6);
        card.append(&header);
        card.append(&slot);
        self.list.append(&card);
        slot
    }
}

fn fill(slot: &gtk::Box, content: Content) {
    while let Some(child) = slot.first_child() {
        slot.remove(&child);
    }
    match content {
        Content::Image {
            width,
            height,
            rgba,
        } => {
            let texture = gdk::MemoryTexture::new(
                width as i32,
                height as i32,
                gdk::MemoryFormat::R8g8b8a8,
                &glib::Bytes::from_owned(rgba),
                width as usize * 4,
            );
            let picture = gtk::Picture::for_paintable(&texture);
            picture.set_can_shrink(false);
            picture.set_halign(gtk::Align::Center);
            slot.append(&picture);
        }
        Content::Text(text) => {
            let label = gtk::Label::builder()
                .label(&text)
                .xalign(0.0)
                .yalign(0.0)
                .selectable(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .max_width_chars(44)
                .build();
            label.add_css_class("monospace");
            label.add_css_class("card");
            slot.append(&label);
        }
        Content::Unavailable => {
            let label = gtk::Label::new(Some("No preview for this file type"));
            label.add_css_class("dim-label");
            slot.append(&label);
        }
    }
}

fn load(path: &Path) -> Content {
    // never open pipes or devices, reading them could block forever
    if !path.metadata().map_or(false, |m| m.is_file()) {
        return Content::Unavailable;
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let result = match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" => load_image(path),
        "pdf" => load_pdf(path),
        _ => load_text(path),
    };
    result.unwrap_or(Content::Unavailable)
}

fn thumbnail(image: DynamicImage) -> Content {
    let image = if image.width() > PREVIEW_PX || image.height() > PREVIEW_PX {
        image.thumbnail(PREVIEW_PX, PREVIEW_PX)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    Content::Image {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    }
}

fn load_image(path: &Path) -> Option<Content> {
    let mut decoder = ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_decoder()
        .ok()?;
    // refuse huge images instead of exhausting memory
    if decoder.total_bytes() > 512 * 1024 * 1024 {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    Some(thumbnail(image))
}

/// Renders the first page using `pdftoppm` from poppler.
fn load_pdf(path: &Path) -> Option<Content> {
    let output = Command::new("pdftoppm")
        .args(["-png", "-f", "1", "-l", "1", "-scale-to"])
        .arg(PREVIEW_PX.to_string())
        .arg(path)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let image = image::load_from_memory_with_format(&output.stdout, image::ImageFormat::Png);
    Some(thumbnail(image.ok()?))
}

fn load_text(path: &Path) -> Option<Content> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(TEXT_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.contains(&0) {
        return None;
    }
    let text = match std::str::from_utf8(&bytes) {
        Ok(s) => s,
        // the read may have cut the last character in half
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&bytes[..e.valid_up_to()]).ok()?,
        Err(_) => return None,
    };
    let lines: Vec<&str> = text.lines().take(TEXT_LINES).collect();
    Some(Content::Text(lines.join("\n")))
}
