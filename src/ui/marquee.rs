//! Long titles end with "…" and scroll by once while the pointer is over
//! them, then wait at the end until it leaves. Nothing moves on its own.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

/// Pixels a second: slow enough to read.
const SPEED: f64 = 45.0;

/// Wrap `label` so it scrolls while the pointer is over `area`.
pub fn marquee(label: &gtk::Label, area: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let view = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .overlay_scrolling(true)
        .can_target(false)
        .focusable(false)
        .child(label)
        .build();
    let moving: Rc<RefCell<Option<adw::TimedAnimation>>> = Rc::default();
    let hover = gtk::EventControllerMotion::new();
    let (l, v, m) = (label.downgrade(), view.downgrade(), moving.clone());
    hover.connect_enter(move |_, _, _| {
        let (Some(l), Some(v)) = (l.upgrade(), v.upgrade()) else {
            return;
        };
        if !l.layout().is_ellipsized() {
            return;
        }
        l.set_ellipsize(gtk::pango::EllipsizeMode::None);
        let m = m.clone();
        // Once the label has its full width.
        glib::idle_add_local_once(move || {
            let adj = v.hadjustment();
            let far = adj.upper() - adj.page_size();
            if far <= 0.0 || l.ellipsize() != gtk::pango::EllipsizeMode::None {
                return;
            }
            let target = adw::CallbackAnimationTarget::new(move |x| adj.set_value(x));
            let ms = (far / SPEED * 1000.0) as u32;
            let anim = adw::TimedAnimation::new(&v, 0.0, far, ms.max(350), target);
            anim.set_easing(adw::Easing::Linear);
            anim.play();
            m.replace(Some(anim));
        });
    });
    let (l, v) = (label.downgrade(), view.downgrade());
    hover.connect_leave(move |_| {
        if let Some(a) = moving.take() {
            a.pause();
        }
        if let (Some(l), Some(v)) = (l.upgrade(), v.upgrade()) {
            v.hadjustment().set_value(0.0);
            l.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }
    });
    area.add_controller(hover);
    view
}
