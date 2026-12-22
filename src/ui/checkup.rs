//! Library Check-Up: a page that says what the library could use, and a
//! list of the songs behind each line. It only looks; putting things right
//! is up to the person, with the tools Raag already has.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use super::widgets::plural;
use crate::app::Ctx;
use crate::library::checkup::{Checkup, Copy};

/// More rows than this take long to make, and nobody reads them.
const MOST: usize = 200;

/// One line of the check-up, when there's something to say.
struct Finding {
    title: &'static str,
    about: &'static str,
    count: String,
    /// Shown over its songs.
    advice: &'static str,
    /// Where pressing a song goes: its details, or its folder.
    edit: bool,
    ids: Vec<i64>,
}

fn findings(c: &Checkup) -> Vec<Finding> {
    let finding = |title, about, advice, edit, ids: &Vec<i64>| Finding {
        title,
        about,
        count: ids.len().to_string(),
        advice,
        edit,
        ids: ids.clone(),
    };
    [
        finding(
            "Files that can’t be opened",
            "Moved, deleted, empty or not allowed to be read",
            "Rescan Library finds files that were moved. The others need a look in your file manager.",
            false,
            &c.unreadable,
        ),
        finding(
            "Missing tags",
            "No title, artist or album in the file",
            "Choose a song to fill in what’s missing. Organize Library can fill in many at once from their file names.",
            true,
            &c.untagged,
        ),
        finding(
            "No cover",
            "Neither in the file nor in its folder",
            "Choose a song to give it a cover.",
            true,
            &c.no_cover,
        ),
        finding(
            "No lyrics",
            "Nothing in the file, beside it or found online",
            "Fix lyrics for all songs, in Preferences → Lyrics, can look for these.",
            false,
            &c.no_lyrics,
        ),
    ]
    .into_iter()
    .filter(|f| !f.ids.is_empty())
    .collect()
}

pub fn open(ctx: &Rc<Ctx>, parent: &impl IsA<gtk::Widget>) -> adw::Dialog {
    let nav = adw::NavigationView::new();
    let holder = adw::Bin::new();
    let first = adw::NavigationPage::new(&page(&holder), "Library Check-Up");
    nav.add(&first);
    let dialog = adw::Dialog::builder()
        .title("Library Check-Up")
        .content_width(560)
        .content_height(560)
        .child(&nav)
        .build();
    look(ctx, &nav, &holder);
    // Back from a list, where something may have been put right.
    let (c, h) = (ctx.clone(), holder.downgrade());
    nav.connect_popped(move |nav, _| {
        if let Some(h) = h.upgrade() {
            look(&c, nav, &h);
        }
    });
    dialog.present(Some(parent));
    dialog
}

fn page(child: &impl IsA<gtk::Widget>) -> adw::ToolbarView {
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(child));
    view
}

fn look(ctx: &Rc<Ctx>, nav: &adw::NavigationView, holder: &adw::Bin) {
    if holder.child().is_none() {
        let busy = adw::Spinner::builder()
            .width_request(32)
            .height_request(32)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        busy.update_property(&[gtk::accessible::Property::Label("Looking at your songs…")]);
        holder.set_child(Some(&busy));
    }
    let (c, nav, holder) = (ctx.clone(), nav.downgrade(), holder.downgrade());
    glib::spawn_future_local(async move {
        let found = c.checkup().await;
        if let (Some(nav), Some(holder)) = (nav.upgrade(), holder.upgrade()) {
            holder.set_child(Some(&overview(&c, &nav, found)));
        }
    });
}

fn overview(ctx: &Rc<Ctx>, nav: &adw::NavigationView, c: Checkup) -> gtk::Widget {
    if c.songs == 0 {
        return adw::StatusPage::builder()
            .icon_name("folder-music-symbolic")
            .title("No Songs Yet")
            .description("Add a music folder first, and Raag can look it over.")
            .build()
            .upcast();
    }
    if c.all_well() {
        return adw::StatusPage::builder()
            .icon_name("emblem-ok-symbolic")
            .title("Everything’s in Tune")
            .description(format!(
                "{}, each with its tags, cover and lyrics.",
                plural(c.songs, "song")
            ))
            .build()
            .upcast();
    }
    let group = adw::PreferencesGroup::builder()
        .description(format!(
            "Raag looked at {}. Nothing here changes anything by itself.",
            plural(c.songs, "song")
        ))
        .build();
    if !c.copies.is_empty() {
        let row = line(
            "Songs you have twice",
            "Raag shows only the best copy of each",
            &c.copies.len().to_string(),
        );
        let (ctx, nav, copies) = (ctx.clone(), nav.downgrade(), Rc::new(c.copies.clone()));
        row.connect_activated(move |_| {
            if let Some(nav) = nav.upgrade() {
                nav.push(&copies_page(&ctx, &copies));
            }
        });
        group.add(&row);
    }
    for f in findings(&c) {
        let row = line(f.title, f.about, &f.count);
        let (ctx, nav, f) = (ctx.clone(), nav.downgrade(), Rc::new(f));
        row.connect_activated(move |_| {
            if let Some(nav) = nav.upgrade() {
                nav.push(&songs_page(&ctx, &f));
            }
        });
        group.add(&row);
    }
    let page = adw::PreferencesPage::new();
    page.add(&group);
    page.upcast()
}

fn line(title: &str, about: &str, count: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(about)
        .activatable(true)
        .build();
    row.add_suffix(&super::common::label(count, &["dim-label", "numeric"]));
    let arrow = gtk::Image::from_icon_name("go-next-symbolic");
    arrow.set_accessible_role(gtk::AccessibleRole::Presentation);
    row.add_suffix(&arrow);
    row
}

fn list_page(title: &str, group: &adw::PreferencesGroup, left_out: usize) -> adw::NavigationPage {
    if left_out > 0 {
        group.add(
            &adw::ActionRow::builder()
                .title(format!("…and {left_out} more"))
                .build(),
        );
    }
    let p = adw::PreferencesPage::new();
    p.add(group);
    adw::NavigationPage::new(&page(&p), title)
}

fn songs_page(ctx: &Rc<Ctx>, f: &Finding) -> adw::NavigationPage {
    let group = adw::PreferencesGroup::builder()
        .description(f.advice)
        .build();
    for id in f.ids.iter().take(MOST) {
        let Some(t) = ctx.lib.borrow().get(*id).cloned() else {
            continue;
        };
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&t.title))
            .subtitle(glib::markup_escape_text(&t.artist_line()))
            .title_lines(1)
            .subtitle_lines(1)
            .build();
        row.add_suffix(&folder_button(&t.path));
        if f.edit {
            let edit = gtk::Button::builder()
                .icon_name("document-edit-symbolic")
                .tooltip_text("Edit Details")
                .valign(gtk::Align::Center)
                .css_classes(["flat", "circular"])
                .action_name("app.edit-details")
                .action_target(&vec![*id].to_variant())
                .build();
            edit.update_property(&[gtk::accessible::Property::Label(&format!(
                "Edit details of {}",
                t.title
            ))]);
            row.add_suffix(&edit);
            row.set_activatable_widget(Some(&edit));
        }
        group.add(&row);
    }
    list_page(f.title, &group, f.ids.len().saturating_sub(MOST))
}

fn copies_page(ctx: &Rc<Ctx>, copies: &[Vec<Copy>]) -> adw::NavigationPage {
    let group = adw::PreferencesGroup::builder()
        .description("The first of each is the one Raag plays. The others stay where they are; if you don’t need one, its folder is a press away.")
        .build();
    for song in copies.iter().take(MOST) {
        let Some(t) = song
            .first()
            .and_then(|c| ctx.lib.borrow().get(c.id).cloned())
        else {
            continue;
        };
        let more = adw::ExpanderRow::builder()
            .title(glib::markup_escape_text(&t.title))
            .subtitle(glib::markup_escape_text(&format!(
                "{} · {}",
                t.artist_line(),
                plural(song.len(), "file")
            )))
            .title_lines(1)
            .subtitle_lines(1)
            .build();
        for (i, c) in song.iter().enumerate() {
            let name = c.path.file_name().unwrap_or_default().to_string_lossy();
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&name))
                .subtitle(glib::markup_escape_text(&about_copy(c, i == 0)))
                .subtitle_lines(3)
                .build();
            row.add_suffix(&folder_button(&c.path));
            more.add_row(&row);
        }
        group.add(&more);
    }
    list_page(
        "Songs you have twice",
        &group,
        copies.len().saturating_sub(MOST),
    )
}

/// "The one Raag plays · 256 kbps · 8.1 MB · ~/Music/Noor".
fn about_copy(c: &Copy, shown: bool) -> String {
    let mut said = Vec::new();
    if shown {
        said.push("The one Raag plays".to_string());
    }
    if c.bitrate > 0 {
        said.push(format!("{} kbps", c.bitrate));
    }
    if c.size > 0 {
        said.push(glib::format_size(c.size).to_string());
    }
    if let Some(dir) = c.path.parent() {
        said.push(match dir.strip_prefix(glib::home_dir()) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => dir.display().to_string(),
        });
    }
    said.join(" · ")
}

fn folder_button(path: &std::path::Path) -> gtk::Button {
    let b = gtk::Button::builder()
        .icon_name("folder-symbolic")
        .tooltip_text("Open Containing Folder")
        .valign(gtk::Align::Center)
        .css_classes(["flat", "circular"])
        .action_name("app.open-folder")
        .action_target(&path.to_string_lossy().to_variant())
        .build();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    b.update_property(&[gtk::accessible::Property::Label(&format!(
        "Open the folder of {name}"
    ))]);
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_says_what_there_is_to_say() {
        let mut c = Checkup {
            songs: 3,
            ..Default::default()
        };
        assert!(findings(&c).is_empty());
        c.no_cover = vec![1, 2];
        let f = findings(&c);
        assert_eq!(
            (f.len(), f[0].title, f[0].count.as_str()),
            (1, "No cover", "2")
        );
    }

    #[test]
    fn a_copy_in_a_line() {
        let c = Copy {
            id: 1,
            path: "/music/Noor/a.m4a".into(),
            size: 0,
            bitrate: 256,
        };
        assert_eq!(
            about_copy(&c, true),
            "The one Raag plays · 256 kbps · /music/Noor"
        );
        assert_eq!(about_copy(&c, false), "256 kbps · /music/Noor");
    }
}
