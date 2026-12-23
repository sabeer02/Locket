use std::cell::RefCell;

use gtk4::glib;
use gtk4::subclass::prelude::*;

use crate::model::MediaItem;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct MediaGObject {
        pub item: RefCell<Option<MediaItem>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for MediaGObject {
        const NAME: &'static str = "MediaViewerItem";
        type Type = super::MediaGObject;
    }

    impl ObjectImpl for MediaGObject {}
}

glib::wrapper! {
    pub struct MediaGObject(ObjectSubclass<imp::MediaGObject>);
}

impl MediaGObject {
    pub fn new(item: MediaItem) -> Self {
        let obj: Self = glib::Object::builder().build();
        obj.imp().item.replace(Some(item));
        obj
    }

    pub fn item(&self) -> MediaItem {
        self.imp()
            .item
            .borrow()
            .clone()
            .expect("MediaGObject always holds a MediaItem")
    }

    pub fn item_id(&self) -> i64 {
        self.imp()
            .item
            .borrow()
            .as_ref()
            .map(|i| i.id)
            .unwrap_or(0)
    }

    pub fn update_hearts(&self, hearts: i64) {
        if let Some(ref mut item) = *self.imp().item.borrow_mut() {
            item.hearts = hearts.max(0);
        }
    }

    pub fn update_caption(&self, caption: String) {
        if let Some(ref mut item) = *self.imp().item.borrow_mut() {
            item.caption = caption;
        }
    }

    pub fn update_duration(&self, duration_secs: f64) {
        if let Some(ref mut item) = *self.imp().item.borrow_mut() {
            item.duration_secs = Some(duration_secs);
        }
    }
}
