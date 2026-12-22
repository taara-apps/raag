//! Phones: press and hold a song or an album, and it lifts off the blurred
//! page with its menu under it.

use adw::prelude::*;
use gtk::{gdk, gio, glib, graphene};

use super::menus;

/// Between the lifted card, its menu and the window's edges.
const GAP: i32 = 8;
const EDGE: i32 = 24;
const PADDING: i32 = 12;
/// How soft the page behind gets.
const BLUR: f64 = 12.0;

/// What's behind it all: `widget` as it looks now, blurred.
fn blurred(widget: &gtk::Widget) -> Option<gdk::Texture> {
    let (w, h) = (widget.width(), widget.height());
    if w == 0 || h == 0 {
        return None;
    }
    // Half the size is plenty once it's blurred.
    let snap = gtk::Snapshot::new();
    let half = graphene::Rect::new(0.0, 0.0, w as f32 / 2.0, h as f32 / 2.0);
    snap.push_clip(&half);
    snap.push_blur(BLUR / 2.0);
    gtk::WidgetPaintable::new(Some(widget)).snapshot(&snap, w as f64 / 2.0, h as f64 / 2.0);
    snap.pop();
    snap.pop();
    let renderer = widget.native()?.renderer()?;
    Some(renderer.render_texture(snap.to_node()?, Some(&half)))
}

/// The overlay around the whole page, and where `widget` is in it. None
/// inside a dialog, which lies over that.
fn page_of(widget: &gtk::Widget) -> Option<(gtk::Overlay, graphene::Rect)> {
    let mut page = None;
    let mut at = widget.parent();
    while let Some(w) = at {
        if w.is::<adw::Dialog>() {
            return None;
        }
        if let Some(o) = w.downcast_ref::<gtk::Overlay>() {
            page = Some(o.clone());
        }
        at = w.parent();
    }
    let page = page?;
    let place = widget.compute_bounds(&page)?;
    Some((page, place))
}

/// How big something `w` by `h` is when it may be no wider than `most`.
fn shrunk(w: f32, h: f32, most: f32) -> (i32, i32) {
    let by = (most / w.max(1.0)).min(1.0);
    ((w * by).round() as i32, (h * by).round() as i32)
}

/// Where the card's top goes: where the item was, unless its menu would
/// then end below the window.
fn top_of(was: i32, card: i32, menu: i32, window: i32) -> i32 {
    let lowest = window - EDGE - menu - GAP - card;
    was.min(lowest).max(EDGE)
}

/// Lift `widget` with `menu` under it. False when it can't be done here, so
/// the plain menu should open.
pub fn lift(widget: &gtk::Widget, menu: &gio::Menu) -> bool {
    let Some((page, place)) = page_of(widget) else {
        return false;
    };
    let Some(behind) = blurred(page.upcast_ref()) else {
        return false;
    };
    // As it is now: the row itself may be showing another song by the time
    // the menu closes.
    let item = gtk::WidgetPaintable::new(Some(widget)).current_image();
    let most = (page.width() - 2 * (EDGE + PADDING)) as f32;
    let (w, h) = shrunk(place.width(), place.height(), most);

    let back = gtk::Picture::builder()
        .paintable(&behind)
        .content_fit(gtk::ContentFit::Fill)
        .can_shrink(true)
        .css_classes(["lift-page"])
        .build();
    let picture = gtk::Picture::builder()
        .paintable(&item)
        .can_shrink(true)
        .width_request(w)
        .height_request(h)
        .build();
    let card = gtk::Box::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Start)
        .css_classes(["lift-card"])
        .build();
    card.append(&picture);
    let all = gtk::Overlay::builder().child(&back).build();
    all.add_overlay(&card);

    let pop = gtk::PopoverMenu::from_model(Some(menu));
    menus::ready(&pop);
    pop.set_has_arrow(false);
    pop.set_position(gtk::PositionType::Bottom);
    pop.set_offset(0, GAP);
    page.add_overlay(&all);
    pop.set_parent(&card);
    menus::show_whole(&pop);
    let tall = h + 2 * PADDING;
    let menu_tall = pop.measure(gtk::Orientation::Vertical, -1).1;
    card.set_margin_top(top_of(
        place.y() as i32 - PADDING,
        tall,
        menu_tall,
        page.height(),
    ));
    pop.connect_closed(move |p| {
        // Once the chosen item has done its work: it looks for its action
        // from here up.
        let (p, page, all) = (p.clone(), page.clone(), all.clone());
        glib::idle_add_local_once(move || {
            p.unparent();
            page.remove_overlay(&all);
        });
    });
    // Once the card has its place, or the menu would open in the corner.
    let p = pop.downgrade();
    card.add_tick_callback(move |card, _| {
        if card.width() == 0 {
            return glib::ControlFlow::Continue;
        }
        if let Some(p) = p.upgrade() {
            p.popup();
        }
        glib::ControlFlow::Break
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_stays_put_when_there_is_room() {
        assert_eq!(top_of(200, 80, 300, 820), 200);
        // Near the end of the page it moves up for its menu.
        assert_eq!(top_of(700, 80, 300, 820), 820 - 24 - 300 - 8 - 80);
        // A menu taller than the window: the card stays in sight.
        assert_eq!(top_of(300, 80, 900, 820), EDGE);
        assert_eq!(top_of(-40, 80, 100, 820), EDGE);
    }

    #[test]
    fn wide_rows_shrink_and_keep_their_shape() {
        assert_eq!(shrunk(368.0, 56.0, 320.0), (320, 49));
        assert_eq!(shrunk(160.0, 200.0, 320.0), (160, 200));
    }
}
