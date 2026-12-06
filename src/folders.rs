//! Folders' items as the server pages them out. Sorting or filtering a folder lists it again
//! from the top, and any page still on its way from before (the first or a later one) is
//! dropped when it lands, so it can't mix into the new list.

use crate::app::Loadable;
use crate::jellyfin::{BaseItem, ItemsResult};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub items: Vec<BaseItem>,
    pub total: usize,
    pub loading_more: bool,
    /// A random listing's every item id, in the order drawn, which its pages follow.
    order: Option<Arc<[String]>>,
    /// Where the next page starts: in `order` when there is one, else in the server's listing.
    next: usize,
}

impl Folder {
    /// A listing whose first page holds `items`, of `total`.
    pub const fn new(items: Vec<BaseItem>, total: usize) -> Self {
        let next = items.len();
        Self {
            items,
            total,
            loading_more: false,
            order: None,
            next,
        }
    }

    /// A random listing: `order` is every item's id as drawn, and `items` the first `asked`
    /// of them (fewer, if some have gone since).
    pub fn shuffled(order: Vec<String>, items: Vec<BaseItem>, asked: usize) -> Self {
        Self {
            items,
            total: order.len(),
            loading_more: false,
            order: Some(order.into()),
            next: asked,
        }
    }

    /// Whether there's another page to ask for.
    pub const fn has_more(&self) -> bool {
        self.next < self.total
    }
}

/// One request for a folder's items: which folder, which listing of it, and which part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub id: String,
    pub start: usize,
    load: u64,
    /// For a random listing, the ids this page asks for.
    ids: Option<Arc<[String]>>,
}

impl Page {
    /// The ids to ask for, for a random listing's page; `None` to ask the server for its
    /// listing from `start`.
    pub fn ids(&self) -> Option<&[String]> {
        self.ids.as_deref()
    }
}

/// Every folder listed, by id.
#[derive(Debug, Default)]
pub struct Folders {
    lists: HashMap<String, Loadable<Folder>>,
    /// The listing in use for each folder; pages for any other are stale.
    loads: HashMap<String, u64>,
    /// Counts listings, so none is ever reused (not even across `clear`).
    started: u64,
}

impl Folders {
    pub fn get(&self, id: &str) -> Option<&Loadable<Folder>> {
        self.lists.get(id)
    }

    /// Forgets every folder, and the pages on their way.
    pub fn clear(&mut self) {
        self.lists.clear();
        self.loads.clear();
    }

    /// Forgets `id`'s listing, and the pages on their way for it.
    pub fn forget(&mut self, id: &str) {
        self.lists.remove(id);
        self.loads.remove(id);
    }

    /// Lists `id` again from the top: it shows as loading, and pages for any earlier listing
    /// are dropped from now on.
    pub fn start(&mut self, id: &str) -> Page {
        self.started += 1;
        self.loads.insert(id.to_owned(), self.started);
        self.lists.insert(id.to_owned(), Loadable::Loading);
        Page {
            id: id.to_owned(),
            start: 0,
            load: self.started,
            ids: None,
        }
    }

    /// Asks for `id`'s next page of up to `size` items, unless one is on its way, every item is
    /// here, or it isn't listed.
    pub fn start_more(&mut self, id: &str, size: usize) -> Option<Page> {
        let load = *self.loads.get(id)?;
        let Some(Loadable::Ready(folder)) = self.lists.get_mut(id) else {
            return None;
        };
        if folder.loading_more || !folder.has_more() {
            return None;
        }
        folder.loading_more = true;
        let start = folder.next;
        let ids = folder.order.as_ref().map(|order| {
            let end = order.len().min(start + size);
            order[start..end].into()
        });
        Some(Page {
            id: id.to_owned(),
            start,
            load,
            ids,
        })
    }

    /// Whether `page` belongs to the listing in use.
    pub fn is_current(&self, page: &Page) -> bool {
        self.loads.get(&page.id) == Some(&page.load)
    }

    /// The first page's answer (`Err` with what to show instead). Returns whether it was
    /// kept: a stale one isn't.
    pub fn finish(&mut self, page: &Page, res: Result<Folder, String>) -> bool {
        if !self.is_current(page) {
            return false;
        }
        let list = res.map_or_else(Loadable::Failed, Loadable::Ready);
        self.lists.insert(page.id.clone(), list);
        true
    }

    /// A later page's answer, added to the list (`None` when asking failed, to ask again).
    /// Returns whether it was kept: a stale one isn't.
    pub fn finish_more(&mut self, page: &Page, res: Option<ItemsResult>) -> bool {
        if !self.is_current(page) {
            return false;
        }
        let Some(Loadable::Ready(folder)) = self.lists.get_mut(&page.id) else {
            return false;
        };
        if !folder.loading_more || folder.next != page.start {
            return false;
        }
        folder.loading_more = false;
        if let Some(r) = res {
            if let Some(ids) = page.ids() {
                folder.next = page.start + ids.len();
            } else {
                folder.next = page.start + r.items.len();
                folder.total = r.total_record_count;
            }
            folder.items.extend(r.items);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(ids: &[&str], total: usize) -> ItemsResult {
        ItemsResult {
            items: ids
                .iter()
                .map(|id| BaseItem {
                    id: (*id).to_owned(),
                    ..BaseItem::default()
                })
                .collect(),
            total_record_count: total,
        }
    }

    fn listed(ids: &[&str], total: usize) -> Folder {
        Folder::new(items(ids, total).items, total)
    }

    fn ids(folders: &Folders, id: &str) -> Vec<String> {
        match folders.get(id) {
            Some(Loadable::Ready(f)) => f.items.iter().map(|i| i.id.clone()).collect(),
            other => panic!("not listed: {other:?}"),
        }
    }

    #[test]
    fn pages_add_up() {
        let mut folders = Folders::default();
        let first = folders.start("lib");
        assert_eq!(folders.get("lib"), Some(&Loadable::Loading));
        assert!(folders.finish(&first, Ok(listed(&["a", "b"], 3))));
        let more = folders.start_more("lib", 10).unwrap();
        assert_eq!((more.start, more.ids()), (2, None));
        assert_eq!(folders.start_more("lib", 10), None, "one page at a time");
        assert!(folders.finish_more(&more, Some(items(&["c"], 3))));
        assert_eq!(ids(&folders, "lib"), ["a", "b", "c"]);
        assert_eq!(folders.start_more("lib", 10), None, "everything is here");
    }

    #[test]
    fn a_new_listing_drops_pages_from_the_old_one() {
        let mut folders = Folders::default();
        let old = folders.start("lib");
        assert!(folders.finish(&old, Ok(listed(&["a", "b"], 4))));
        let old_more = folders.start_more("lib", 10).unwrap();

        // Sorted again while the next page is on its way, and again before the first answer.
        let stale = folders.start("lib");
        let new = folders.start("lib");
        assert!(!folders.is_current(&stale));
        assert!(!folders.finish_more(&old_more, Some(items(&["c", "d"], 4))));
        assert_eq!(folders.get("lib"), Some(&Loadable::Loading));
        assert!(folders.finish(&new, Ok(listed(&["d", "c"], 4))));
        assert!(!folders.finish(&stale, Err("Offline".into())));
        assert!(!folders.finish_more(&old_more, Some(items(&["x"], 4))));
        assert_eq!(ids(&folders, "lib"), ["d", "c"]);

        // The new listing pages on from its own first page.
        let more = folders.start_more("lib", 10).unwrap();
        assert_eq!(more.start, 2);
        assert!(folders.finish_more(&more, Some(items(&["b", "a"], 4))));
        assert_eq!(ids(&folders, "lib"), ["d", "c", "b", "a"]);
    }

    #[test]
    fn a_random_listing_pages_through_the_order_drawn() {
        let order: Vec<String> = ["e", "b", "d", "a", "c"].map(str::to_owned).into();
        let mut folders = Folders::default();
        let first = folders.start("lib");
        let shuffled = Folder::shuffled(order, items(&["e", "b"], 5).items, 2);
        assert!(folders.finish(&first, Ok(shuffled)));
        let more = folders.start_more("lib", 2).unwrap();
        assert_eq!(more.ids(), Some(&["d".to_owned(), "a".to_owned()][..]));
        // "a" was deleted since: the next page still starts after it.
        assert!(folders.finish_more(&more, Some(items(&["d"], 0))));
        let last = folders.start_more("lib", 2).unwrap();
        assert_eq!(last.ids(), Some(&["c".to_owned()][..]));
        assert!(folders.finish_more(&last, Some(items(&["c"], 0))));
        assert_eq!(ids(&folders, "lib"), ["e", "b", "d", "c"]);
        assert_eq!(folders.start_more("lib", 2), None, "every id was asked for");
    }

    #[test]
    fn forgetting_drops_pages_on_their_way() {
        let mut folders = Folders::default();
        let page = folders.start("lib");
        folders.clear();
        assert!(!folders.finish(&page, Ok(listed(&["a"], 1))));
        assert_eq!(folders.get("lib"), None);
        let page = folders.start("lib");
        folders.forget("lib");
        assert!(!folders.finish(&page, Ok(listed(&["a"], 1))));
        assert_eq!(folders.get("lib"), None);
    }

    #[test]
    fn a_failed_page_can_be_asked_for_again() {
        let mut folders = Folders::default();
        let page = folders.start("lib");
        assert!(folders.finish(&page, Ok(listed(&["a"], 2))));
        let more = folders.start_more("lib", 10).unwrap();
        assert!(folders.finish_more(&more, None));
        assert_eq!(ids(&folders, "lib"), ["a"]);
        assert_eq!(folders.start_more("lib", 10).map(|p| p.start), Some(1));
    }

    #[test]
    fn a_failed_listing_shows_why() {
        let mut folders = Folders::default();
        let page = folders.start("lib");
        assert!(folders.finish(&page, Err("Offline".into())));
        assert_eq!(
            folders.get("lib"),
            Some(&Loadable::Failed("Offline".into()))
        );
        assert_eq!(folders.start_more("lib", 10), None);
    }
}
