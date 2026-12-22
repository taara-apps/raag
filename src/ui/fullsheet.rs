//! Now Playing fills the whole window. A bottom sheet always leaves a strip
//! of the page showing above it, so the sheet's widget is made that much
//! taller than the window and starts above its top; the page inside is
//! moved back down by the same amount.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::*;

/// How far above the window things start, shared by the two widgets.
type Above = Rc<Cell<i32>>;

mod imp {
    use std::cell::RefCell;

    use super::*;

    /// Holds the sheet (`sheet` set), or the page inside it.
    #[derive(Default)]
    pub struct Shift {
        pub above: RefCell<Above>,
        /// What should be as tall as the window.
        pub sheet: glib::WeakRef<gtk::Widget>,
        pub outer: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Shift {
        const NAME: &'static str = "RaagShift";
        type Type = super::Shift;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Shift {
        fn dispose(&self) {
            while let Some(c) = self.obj().first_child() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Shift {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            self.obj()
                .first_child()
                .map_or(gtk::SizeRequestMode::ConstantSize, |c| c.request_mode())
        }

        fn measure(&self, o: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match self.obj().first_child() {
                Some(c) => {
                    let (min, nat, _, _) = c.measure(o, for_size);
                    (min, nat, -1, -1)
                }
                None => (0, 0, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, _: i32) {
            let Some(child) = self.obj().first_child() else {
                return;
            };
            let above = self.above.borrow().clone();
            let place = |y: i32, h: i32| {
                let at =
                    gtk::gsk::Transform::new().translate(&gtk::graphene::Point::new(0.0, y as f32));
                child.allocate(width, h, -1, Some(at));
            };
            if !self.outer.get() {
                let y = above.get();
                return place(
                    y,
                    (height - y).max(child.measure(gtk::Orientation::Vertical, width).0),
                );
            }
            // The strip depends on the height: a few tries settle it.
            for _ in 0..5 {
                place(-above.get(), height + above.get());
                let Some(sheet) = self.sheet.upgrade().filter(|s| s.is_child_visible()) else {
                    break;
                };
                let short = height - sheet.height();
                if sheet.height() == 0 || short == 0 {
                    break;
                }
                above.set((above.get() + short).clamp(0, 400));
            }
        }
    }
}

glib::wrapper! {
    pub struct Shift(ObjectSubclass<imp::Shift>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Shift {
    fn new(child: &gtk::Widget, above: &Above, sheet: Option<&gtk::Widget>) -> Self {
        let me: Self = glib::Object::new();
        me.imp().above.replace(above.clone());
        me.imp().outer.set(sheet.is_some());
        me.imp().sheet.set(sheet);
        child.set_parent(&me);
        me
    }
}

/// Make `sheet` (the child of `toasts`) open over the whole window: `inside`
/// is what it shows when open.
pub fn fill_window(
    toasts: &adw::ToastOverlay,
    sheet: &adw::BottomSheet,
    inside: &impl IsA<gtk::Widget>,
) {
    let above: Above = Rc::default();
    if let Some(page) = sheet.content() {
        sheet.set_content(None::<&gtk::Widget>);
        sheet.set_content(Some(&Shift::new(&page, &above, None)));
    }
    toasts.set_child(None::<&gtk::Widget>);
    toasts.set_child(Some(&Shift::new(
        sheet.upcast_ref(),
        &above,
        Some(inside.upcast_ref()),
    )));
}
