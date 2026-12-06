//! Folders' items as the server pages them out. Sorting or filtering a folder lists it again
//! from the top, and any page still on its way from before (the first or a later one) is
//! dropped when it lands, so it can't mix into the new list.

use crate::app::Loadable;
use crate::jellyfin::{BaseItem, ItemsResult};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub items: Vec<BaseItem>,
    pub total: usize,
    pub loading_more: bool,
}

/// One request for a folder's items: which folder, which listing of it, and where it starts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub id: String,
    pub start: usize,
    load: u64,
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
        }
    }

    /// Asks for `id`'s next page, unless one is on its way, every item is here, or it isn't
    /// listed.
    pub fn start_more(&mut self, id: &str) -> Option<Page> {
        let load = *self.loads.get(id)?;
        let Some(Loadable::Ready(folder)) = self.lists.get_mut(id) else {
            return None;
        };
        if folder.loading_more || folder.items.len() >= folder.total {
            return None;
        }
        folder.loading_more = true;
        Some(Page {
            id: id.to_owned(),
            start: folder.items.len(),
            load,
        })
    }

    /// Whether `page` belongs to the listing in use.
    fn current(&self, page: &Page) -> bool {
        self.loads.get(&page.id) == Some(&page.load)
    }

    /// The first page's answer (`Err` with what to show instead). Returns whether it was
    /// kept: a stale one isn't.
    pub fn finish(&mut self, page: &Page, res: Result<ItemsResult, String>) -> bool {
        if !self.current(page) {
            return false;
        }
        let list = match res {
            Ok(r) => Loadable::Ready(Folder {
                items: r.items,
                total: r.total_record_count,
                loading_more: false,
            }),
            Err(why) => Loadable::Failed(why),
        };
        self.lists.insert(page.id.clone(), list);
        true
    }

    /// A later page's answer, added to the list (`None` when asking failed). Items already
    /// listed aren't added twice, which a random order can repeat. Returns whether it was
    /// kept: a stale one isn't.
    pub fn finish_more(&mut self, page: &Page, res: Option<ItemsResult>) -> bool {
        if !self.current(page) {
            return false;
        }
        let Some(Loadable::Ready(folder)) = self.lists.get_mut(&page.id) else {
            return false;
        };
        if !folder.loading_more || folder.items.len() != page.start {
            return false;
        }
        folder.loading_more = false;
        if let Some(r) = res {
            let mut seen: HashSet<String> = folder.items.iter().map(|i| i.id.clone()).collect();
            folder
                .items
                .extend(r.items.into_iter().filter(|i| seen.insert(i.id.clone())));
            folder.total = r.total_record_count;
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
        assert!(folders.finish(&first, Ok(items(&["a", "b"], 3))));
        let more = folders.start_more("lib").unwrap();
        assert_eq!(more.start, 2);
        assert_eq!(folders.start_more("lib"), None, "one page at a time");
        assert!(folders.finish_more(&more, Some(items(&["c"], 3))));
        assert_eq!(ids(&folders, "lib"), ["a", "b", "c"]);
        assert_eq!(folders.start_more("lib"), None, "everything is here");
    }

    #[test]
    fn a_new_listing_drops_pages_from_the_old_one() {
        let mut folders = Folders::default();
        let old = folders.start("lib");
        assert!(folders.finish(&old, Ok(items(&["a", "b"], 4))));
        let old_more = folders.start_more("lib").unwrap();

        // Sorted again while the next page is on its way, and again before the first answer.
        let stale = folders.start("lib");
        let new = folders.start("lib");
        assert!(!folders.finish_more(&old_more, Some(items(&["c", "d"], 4))));
        assert_eq!(folders.get("lib"), Some(&Loadable::Loading));
        assert!(folders.finish(&new, Ok(items(&["d", "c"], 4))));
        assert!(!folders.finish(&stale, Ok(items(&["a", "b"], 4))));
        assert!(!folders.finish_more(&old_more, Some(items(&["x"], 4))));
        assert_eq!(ids(&folders, "lib"), ["d", "c"]);

        // The new listing pages on from its own first page.
        let more = folders.start_more("lib").unwrap();
        assert_eq!(more.start, 2);
        assert!(folders.finish_more(&more, Some(items(&["b", "a"], 4))));
        assert_eq!(ids(&folders, "lib"), ["d", "c", "b", "a"]);
    }

    #[test]
    fn forgetting_drops_pages_on_their_way() {
        let mut folders = Folders::default();
        let page = folders.start("lib");
        folders.clear();
        assert!(!folders.finish(&page, Ok(items(&["a"], 1))));
        assert_eq!(folders.get("lib"), None);
        let page = folders.start("lib");
        folders.forget("lib");
        assert!(!folders.finish(&page, Ok(items(&["a"], 1))));
        assert_eq!(folders.get("lib"), None);
    }

    #[test]
    fn a_failed_page_can_be_asked_for_again() {
        let mut folders = Folders::default();
        let page = folders.start("lib");
        assert!(folders.finish(&page, Ok(items(&["a"], 2))));
        let more = folders.start_more("lib").unwrap();
        assert!(folders.finish_more(&more, None));
        assert_eq!(ids(&folders, "lib"), ["a"]);
        assert_eq!(folders.start_more("lib").map(|p| p.start), Some(1));
    }

    #[test]
    fn repeated_items_are_listed_once() {
        let mut folders = Folders::default();
        let page = folders.start("lib");
        assert!(folders.finish(&page, Ok(items(&["a", "b"], 4))));
        let more = folders.start_more("lib").unwrap();
        assert!(folders.finish_more(&more, Some(items(&["b", "c"], 4))));
        assert_eq!(ids(&folders, "lib"), ["a", "b", "c"]);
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
        assert_eq!(folders.start_more("lib"), None);
    }
}
