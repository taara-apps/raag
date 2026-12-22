//! TagEditor: fixing one or more songs' details (title, artist, album,
//! numbers, genre and cover) in their files. See
//! design/raag/components/TagEditor.md. Only fields that change are
//! written; with several songs, fields that differ say "Mixed" and are left
//! alone unless typed in. Saving closes the dialog; a toast offers Undo.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use crate::app::Ctx;
use crate::library::tags::{self, Changes, Details, Field};

/// Shows a cover's bytes in the dialog (None: no cover).
type ShowCover = Rc<dyn Fn(Option<&[u8]>)>;

/// Cover size in the dialog.
const COVER: i32 = 160;

/// Open the editor for the songs `ids` (songs online are left out).
pub fn open(ctx: &Rc<Ctx>, ids: &[i64]) {
    let paths: Vec<PathBuf> = {
        let lib = ctx.lib.borrow();
        ids.iter()
            .filter_map(|id| lib.get(*id))
            .filter(|t| !t.is_online())
            .map(|t| t.path.clone())
            .collect()
    };
    if paths.is_empty() {
        return;
    }
    let ctx = ctx.clone();
    glib::spawn_future_local(async move {
        let p = paths.clone();
        let read = gio::spawn_blocking(move || {
            p.iter()
                .map(|p| match tags::read(p) {
                    Ok(d) => (d, tags::writable(p)),
                    Err(e) => {
                        crate::log::warn(&format!("cannot read {}: {e}", p.display()));
                        (Details::default(), false)
                    }
                })
                .collect::<Vec<_>>()
        })
        .await;
        let Ok(read) = read else { return };
        let dialog = build(&ctx, paths, read);
        dialog.present(Some(&ctx.ui().window));
    });
}

/// The value all the songs share, or None when they differ.
fn common<T: PartialEq + Clone>(values: impl IntoIterator<Item = T>) -> Option<T> {
    let mut it = values.into_iter();
    let first = it.next()?;
    it.all(|v| v == first).then_some(first)
}

/// A field as the dialog holds it: what it showed, and how to read it now.
struct Row {
    field: Field,
    shown: String,
    now: Box<dyn Fn() -> String>,
}

fn build(ctx: &Rc<Ctx>, paths: Vec<PathBuf>, read: Vec<(Details, bool)>) -> adw::Dialog {
    let n = read.len();
    let locked = read.iter().filter(|(_, w)| !w).count();
    let details: Vec<&Details> = read.iter().map(|(d, _)| d).collect();

    let dialog = adw::Dialog::builder()
        .title("Edit Details")
        .content_width(440)
        .content_height(680)
        .build();
    let header = adw::HeaderBar::new();
    let cancel = gtk::Button::with_label("Cancel");
    let save = gtk::Button::builder()
        .label("Save")
        .css_classes(["text-button", "suggested-action"])
        .sensitive(locked == 0)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    view.add_bottom_bar(&super::window::dialog_buttons(&cancel, &save));
    let banner = adw::Banner::new(&match (n, locked) {
        (1, _) => "This song’s file can’t be changed, so nothing can be saved".to_string(),
        (_, l) if l == n => "These songs’ files can’t be changed, so nothing can be saved".into(),
        (_, l) => format!("{l} of these songs’ files can’t be changed, so nothing can be saved"),
    });
    banner.set_revealed(locked > 0);
    view.add_top_bar(&banner);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&view));
    dialog.set_child(Some(&toasts));

    let page = adw::PreferencesPage::new();
    view.set_content(Some(&page));

    // The cover, with its edit button.
    let cover_change: Rc<RefCell<Option<Option<Vec<u8>>>>> = Rc::default();
    let shared_cover = common(details.iter().map(|d| d.cover.clone())).flatten();
    let mixed_covers = n > 1 && common(details.iter().map(|d| d.cover.clone())).is_none();
    let (cover_box, show_cover) = cover_widget(mixed_covers);
    show_cover(shared_cover.as_deref());
    let cover_group = adw::PreferencesGroup::new();
    let overlay = gtk::Overlay::builder()
        .child(&cover_box)
        .halign(gtk::Align::Center)
        .margin_bottom(8)
        .build();
    let edit = gtk::MenuButton::builder()
        .icon_name("document-edit-symbolic")
        .tooltip_text("Change Cover")
        .css_classes(["circular", "osd"])
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .margin_end(8)
        .margin_bottom(8)
        .sensitive(locked == 0)
        .build();
    edit.update_property(&[gtk::accessible::Property::Label("Change Cover")]);
    let menu = gio::Menu::new();
    menu.append(Some("Choose Image…"), Some("cover.choose"));
    menu.append(Some("Paste"), Some("cover.paste"));
    menu.append(Some("Remove"), Some("cover.remove"));
    edit.set_menu_model(Some(&menu));
    overlay.add_overlay(&edit);
    cover_group.add(&overlay);
    page.add(&cover_group);

    let set_cover: Rc<dyn Fn(Option<Vec<u8>>)> = {
        let change = cover_change.clone();
        Rc::new(move |bytes: Option<Vec<u8>>| {
            show_cover(bytes.as_deref());
            *change.borrow_mut() = Some(bytes);
        })
    };
    let actions = gio::SimpleActionGroup::new();
    let say: Rc<dyn Fn(&str)> = {
        let t = toasts.clone();
        Rc::new(move |s: &str| t.add_toast(adw::Toast::new(&glib::markup_escape_text(s))))
    };
    let choose = gio::SimpleAction::new("choose", None);
    let (d, set, s) = (dialog.clone(), set_cover.clone(), say.clone());
    choose.connect_activate(move |_, _| choose_image(&d, set.clone(), s.clone()));
    actions.add_action(&choose);
    let paste = gio::SimpleAction::new("paste", None);
    let (d, set, s) = (dialog.clone(), set_cover.clone(), say.clone());
    paste.connect_activate(move |_, _| paste_image(&d, set.clone(), s.clone()));
    actions.add_action(&paste);
    let remove = gio::SimpleAction::new("remove", None);
    let set = set_cover.clone();
    remove.connect_activate(move |_, _| set(None));
    actions.add_action(&remove);
    dialog.insert_action_group("cover", Some(&actions));

    // The fields.
    let mut rows: Vec<Row> = Vec::new();
    let names = adw::PreferencesGroup::new();
    for field in [
        Field::Title,
        Field::Artist,
        Field::Album,
        Field::AlbumArtist,
    ] {
        let (row, r) = entry_row(field, &details);
        names.add(&row);
        rows.push(r);
    }
    page.add(&names);
    let more = adw::PreferencesGroup::new();
    for (field, max) in [
        (Field::Track, 999.0),
        (Field::Disc, 99.0),
        (Field::Year, 9999.0),
    ] {
        let (row, r) = spin_row(field, max, &details);
        more.add(&row);
        rows.push(r);
    }
    let (genre, r) = entry_row(Field::Genre, &details);
    genre_suggestions(ctx, &genre, &details);
    more.add(&genre);
    rows.push(r);
    page.add(&more);

    let d = dialog.clone();
    cancel.connect_clicked(move |_| {
        d.close();
    });
    let (d, c) = (dialog.clone(), ctx.clone());
    let rows = Rc::new(rows);
    let do_save = Rc::new(move || {
        let mut changes = Changes {
            fields: rows
                .iter()
                .filter_map(|r| {
                    let now = (r.now)();
                    (now.trim() != r.shown.trim()).then_some((r.field, now))
                })
                .collect(),
            cover: cover_change.borrow().clone(),
        };
        changes
            .fields
            .retain(|(f, v)| !f.numeric() || v.chars().all(|c| c.is_ascii_digit()));
        d.close();
        c.save_details(paths.clone(), changes);
    });
    let s = do_save.clone();
    save.connect_clicked(move |_| s());
    // Enter in a field saves, as the default button would.
    activate_saves(page.upcast_ref(), &save);
    dialog
}

/// Enter in any of the dialog's entries presses Save.
fn activate_saves(root: &gtk::Widget, save: &gtk::Button) {
    let mut next = root.first_child();
    while let Some(w) = next {
        if let Some(row) = w.downcast_ref::<adw::EntryRow>() {
            let s = save.clone();
            row.connect_entry_activated(move |_| {
                if s.is_sensitive() {
                    s.emit_clicked();
                }
            });
        } else {
            activate_saves(&w, save);
        }
        next = w.next_sibling();
    }
}

/// The cover picture (or a placeholder) and a way to change what it shows.
fn cover_widget(mixed: bool) -> (gtk::Stack, ShowCover) {
    let stack = gtk::Stack::builder()
        .width_request(COVER)
        .height_request(COVER)
        .css_classes(["card"])
        .overflow(gtk::Overflow::Hidden)
        .build();
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .width_request(COVER)
        .height_request(COVER)
        .build();
    let empty = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .valign(gtk::Align::Center)
        .spacing(8)
        .build();
    empty.append(
        &gtk::Image::builder()
            .icon_name("folder-music-symbolic")
            .pixel_size(64)
            .css_classes(["dim-label"])
            .build(),
    );
    if mixed {
        empty.append(
            &gtk::Label::builder()
                .label("Mixed")
                .css_classes(["dim-label"])
                .build(),
        );
    }
    stack.add_named(&picture, Some("cover"));
    stack.add_named(&empty, Some("empty"));
    let st = stack.clone();
    let show: ShowCover = Rc::new(move |bytes: Option<&[u8]>| {
        let texture = bytes.and_then(|b| gdk::Texture::from_bytes(&glib::Bytes::from(b)).ok());
        match texture {
            Some(t) => {
                picture.set_paintable(Some(&t));
                st.set_visible_child_name("cover");
                st.update_property(&[gtk::accessible::Property::Label("Cover")]);
            }
            None => {
                picture.set_paintable(gdk::Paintable::NONE);
                st.set_visible_child_name("empty");
                st.update_property(&[gtk::accessible::Property::Label(if mixed {
                    "Covers differ"
                } else {
                    "No cover"
                })]);
            }
        }
    });
    (stack, show)
}

/// "Mixed" beside a field the songs disagree on, until something is typed.
fn mixed_label() -> gtk::Label {
    gtk::Label::builder()
        .label("Mixed")
        .css_classes(["dim-label"])
        .valign(gtk::Align::Center)
        .build()
}

/// An entry row's pencil, and the box it's in.
fn edit_icon(w: &gtk::Widget) -> Option<(gtk::Widget, gtk::Widget)> {
    let mut c = w.first_child();
    while let Some(child) = c {
        if child.has_css_class("edit-icon") {
            return Some((child, w.clone()));
        }
        if let Some(found) = edit_icon(&child) {
            return Some(found);
        }
        c = child.next_sibling();
    }
    None
}

fn entry_row(field: Field, details: &[&Details]) -> (adw::EntryRow, Row) {
    let shared = common(details.iter().map(|d| d.get(field).to_string()));
    let shown = shared.clone().unwrap_or_default();
    let row = adw::EntryRow::builder()
        .title(field.label())
        .text(&shown)
        .build();
    if shared.is_none() {
        let mixed = mixed_label();
        row.add_suffix(&mixed);
        // The pencil comes last, after the value.
        if let Some((pencil, all)) = edit_icon(row.upcast_ref()) {
            pencil.insert_before(&all, gtk::Widget::NONE);
        }
        row.connect_changed(move |r| mixed.set_visible(r.text().is_empty()));
    }
    let r = row.clone();
    (
        row,
        Row {
            field,
            shown,
            now: Box::new(move || r.text().to_string()),
        },
    )
}

fn spin_row(field: Field, max: f64, details: &[&Details]) -> (adw::SpinRow, Row) {
    let shared = common(details.iter().map(|d| d.get(field).to_string()));
    let shown = shared.clone().unwrap_or_default();
    let row = adw::SpinRow::with_range(0.0, max, 1.0);
    row.set_title(field.label());
    row.set_value(shown.parse().unwrap_or(0.0));
    // None is shown as nothing, not 0.
    row.connect_output(|r| {
        if r.value() == 0.0 {
            r.set_text("");
            true
        } else {
            false
        }
    });
    if shared.is_none() {
        row.set_subtitle("Mixed");
        row.connect_value_notify(|r| r.set_subtitle(""));
    }
    let r = row.clone();
    (
        row,
        Row {
            field,
            shown,
            now: Box::new(move || match r.value() as u32 {
                0 => String::new(),
                v => v.to_string(),
            }),
        },
    )
}

/// A button beside Genre with the library's most used genres.
fn genre_suggestions(ctx: &Rc<Ctx>, row: &adw::EntryRow, details: &[&Details]) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for t in ctx.lib.borrow().tracks.iter() {
        for g in &t.traits.genres {
            *counts.entry(title_case(g)).or_default() += 1;
        }
    }
    for d in details {
        let g = d.get(Field::Genre).trim();
        if !g.is_empty() {
            *counts.entry(g.to_string()).or_default() += 1000;
        }
    }
    let mut genres: Vec<(String, usize)> = counts.into_iter().collect();
    genres.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    genres.truncate(12);
    if genres.is_empty() {
        return;
    }
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["menu"])
        .build();
    for (g, _) in &genres {
        list.append(
            &gtk::Label::builder()
                .label(g)
                .xalign(0.0)
                .margin_start(8)
                .margin_end(8)
                .margin_top(8)
                .margin_bottom(8)
                .build(),
        );
    }
    let pop = gtk::Popover::builder().child(&list).build();
    let button = gtk::MenuButton::builder()
        .icon_name("pan-down-symbolic")
        .tooltip_text("Genre Suggestions")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .popover(&pop)
        .build();
    button.update_property(&[gtk::accessible::Property::Label("Genre Suggestions")]);
    let (r, p) = (row.clone(), pop.clone());
    list.set_activate_on_single_click(true);
    list.connect_row_activated(move |_, item| {
        if let Some(g) = genres.get(item.index() as usize) {
            r.set_text(&g.0);
            r.set_position(-1);
        }
        p.popdown();
    });
    row.add_suffix(&button);
}

fn title_case(s: &str) -> String {
    s.split(' ')
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Choose Image…: a picture from the user's files.
fn choose_image(dialog: &adw::Dialog, set: Rc<dyn Fn(Option<Vec<u8>>)>, say: Rc<dyn Fn(&str)>) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some("Images"));
    filter.add_mime_type("image/*");
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    let chooser = gtk::FileDialog::builder()
        .title("Choose Cover")
        .modal(true)
        .filters(&filters)
        .default_filter(&filter)
        .build();
    let parent = dialog.root().and_downcast::<gtk::Window>();
    glib::spawn_future_local(async move {
        let Ok(file) = chooser.open_future(parent.as_ref()).await else {
            return;
        };
        let bytes = match file.load_bytes_future().await {
            Ok((b, _)) => b.to_vec(),
            Err(e) => {
                say(&format!("Couldn’t open the image: {e}"));
                return;
            }
        };
        match gio::spawn_blocking(move || tags::prepare_cover(bytes)).await {
            Ok(Ok(b)) => set(Some(b)),
            Ok(Err(e)) => say(&e),
            Err(_) => {}
        }
    });
}

/// Paste: an image on the clipboard.
fn paste_image(dialog: &adw::Dialog, set: Rc<dyn Fn(Option<Vec<u8>>)>, say: Rc<dyn Fn(&str)>) {
    let clipboard = dialog.clipboard();
    glib::spawn_future_local(async move {
        match clipboard.read_texture_future().await {
            Ok(Some(t)) => set(Some(t.save_to_png_bytes().to_vec())),
            _ => say("There’s no image on the clipboard"),
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn shared_values() {
        assert_eq!(super::common(["a", "a"]), Some("a"));
        assert_eq!(super::common(["a", "b"]), None);
        assert_eq!(super::title_case("hip hop"), "Hip Hop");
    }
}
