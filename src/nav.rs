//! Getting around without a mouse: the stack of pages, each remembering where it was left (how
//! far it was scrolled and which control had focus), so going back finds it as it was; and the
//! pieces that let the arrow keys (or a controller's d-pad) move focus across the page.
//!
//! Rune does the moving: `El::directional_focus` sends unhandled arrows to the nearest control
//! in that direction, and the scroll view jumps (never glides) to show it; `Cx::press_on_return`
//! has Return press the focused control.

use crate::app::Page;
use rune::{El, Key, KeyEvent, ScrollPos, ScrollSource, Tx, el};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The pages opened, Home (or wherever browsing started) first.
#[derive(Debug)]
pub struct Nav {
    stack: Vec<Entry>,
    /// The window's size now, as the view last saw it.
    window: Rc<Cell<(f32, f32)>>,
    /// Whether a key went back (when nothing had focus to show the keyboard was driving).
    by_keys: Cell<bool>,
}

#[derive(Debug)]
struct Entry {
    page: Page,
    /// The key of the control last focused on the page, from the keyboard or a controller.
    focus: Option<String>,
    /// Whether `focus` is inside the page's scroll view (not in the header above it).
    focus_in_page: bool,
    /// How far down the page is scrolled, kept by its scroll view as it moves.
    scroll: Rc<Cell<f32>>,
    /// The window's size while the page last showed, kept with `scroll`.
    window: Rc<Cell<(f32, f32)>>,
    /// Set while the page, shown again, waits for its scroll to be put back: until then its
    /// scroll view, laid out afresh at the top, says nothing about where it was left.
    restoring: Rc<Cell<bool>>,
    /// Whether the page was listed afresh (a library after playback, or sorted another way)
    /// since it was left, so its rows may have moved.
    relisted: Cell<bool>,
    /// Set while the page shows before its content is there (a library being listed): it's put
    /// back where it was left once the content arrives, and its placeholders' layout isn't
    /// where it was left.
    waiting: Rc<Cell<bool>>,
    /// Set when a key or a press moves focus while the page waits: the user went somewhere,
    /// so the page's restore puts back only its scroll.
    moved_meanwhile: Rc<Cell<bool>>,
}

impl Entry {
    fn new(page: Page) -> Self {
        Self {
            page,
            focus: None,
            focus_in_page: false,
            scroll: Rc::new(Cell::new(0.0)),
            window: Rc::new(Cell::new((0.0, 0.0))),
            restoring: Rc::new(Cell::new(false)),
            relisted: Cell::new(false),
            waiting: Rc::new(Cell::new(false)),
            moved_meanwhile: Rc::new(Cell::new(false)),
        }
    }
}

impl Nav {
    pub fn new(page: Page) -> Self {
        Self {
            stack: vec![Entry::new(page)],
            window: Rc::new(Cell::new((0.0, 0.0))),
            by_keys: Cell::new(false),
        }
    }

    /// The page showing.
    pub fn page(&self) -> &Page {
        self.stack.last().map_or(&Page::Home, |e| &e.page)
    }

    /// How many pages deep this is: 1 on the first page, which has nothing to go back to.
    pub const fn len(&self) -> usize {
        self.stack.len()
    }

    pub fn push(&mut self, page: Page) {
        self.left();
        self.stack.push(Entry::new(page));
    }

    /// Notes that the page showing is being covered (by another page, or the player). Rows that
    /// moved while it showed were scrolled from there, so the offset it's left at is good,
    /// unless it's still waiting for its list, which will move them again.
    pub fn left(&self) {
        if let Some(entry) = self.stack.last().filter(|e| !e.waiting.get()) {
            entry.relisted.set(false);
        }
    }

    /// Notes that a key is leaving what shows (the player, a page), so the page that comes back
    /// shows its focus ring, whatever had focus.
    pub fn keys_drove(&self) {
        self.by_keys.set(true);
    }

    /// Back to the page before, as it was left. False on the first page.
    pub fn back(&mut self) -> bool {
        if self.stack.len() > 1 {
            self.stack.pop();
            true
        } else {
            false
        }
    }

    /// Notes that the page showing drew rows that moved since it was left (Home's "Continue
    /// watching" changed while another page covered it), so putting it back reveals the control
    /// it left focused instead of restoring an offset that may no longer show it. The view calls
    /// it as it draws, which is before the page is put back.
    pub fn relisted(&self) {
        if let Some(entry) = self.stack.last() {
            entry.relisted.set(true);
        }
    }

    /// Back to the first page, as it was left.
    pub fn home(&mut self) {
        self.stack.truncate(1);
    }

    /// Notes the control focused on the page showing (`Tx::focused`), to focus it again when the
    /// page is back. Inside a [`leave_on_arrows`] control it's that control, whose key is its
    /// own (a segmented control's options are keyed alike in every one). An unkeyed one (`#n`,
    /// its place among its siblings) can't be found again.
    pub fn note_focus(&mut self, tx: &Tx) {
        if let Some(entry) = self.stack.last().filter(|e| e.waiting.get()) {
            entry.moved_meanwhile.set(true);
        }
        let in_page = self
            .stack
            .last()
            .is_some_and(|e| tx.focus_within(&page_key(&e.page)));
        self.note(tx.focused(), in_page);
    }

    /// [`Nav::note_focus`] of the page's control `key`, when what has focus is a menu opened
    /// from it.
    pub fn note_control(&mut self, key: &str) {
        self.note(Some(key), true);
    }

    /// [`Nav::note_focus`] of `key`, inside the page's scroll view or not.
    fn note(&mut self, key: Option<&str>, in_page: bool) {
        let key = WITHIN
            .with_borrow(Clone::clone)
            .or_else(|| key.map(str::to_owned));
        if key.is_some() {
            // Focus is somewhere: an arrow after a blur tries the page again first.
            LANDED.set(None);
        }
        if let (Some(entry), Some(key)) = (self.stack.last_mut(), key)
            && !key.starts_with('#')
        {
            entry.focus = Some(key);
            entry.focus_in_page = in_page;
        }
    }

    /// How far the page showing is scrolled.
    #[cfg(test)]
    fn scroll(&self) -> Rc<Cell<f32>> {
        self.stack
            .last()
            .map_or_else(|| Rc::new(Cell::new(0.0)), |e| Rc::clone(&e.scroll))
    }

    /// Notes the window's size (`Cx::window_size`), for the view to call each time it runs.
    pub fn see_window(&self, size: (f32, f32)) {
        self.window.set(size);
    }

    /// As the page showing appears (opened, gone back to, or shown again when the player
    /// closes), puts it back where it was left: its scroll, and focus on the control that had
    /// it, with its ring when the keyboard is driving. A page opened from the keyboard focuses
    /// its first control instead, so the next arrow goes on from there. When the window has
    /// changed size meanwhile (full screen in the player, say), the page's rows have moved, so
    /// it scrolls just far enough to show that control instead.
    ///
    /// With `focus` false (a menu open over the page, as a filter's pick lists it afresh), only
    /// the scroll goes back: focus stays in the menu, which hands it to its button as it closes.
    pub fn arrive(&self, tx: &mut Tx, focus: bool) {
        let Some(entry) = self.stack.last() else {
            return;
        };
        let key = page_key(&entry.page);
        // A landing another page asked for, which found nothing to focus, is over.
        LANDING.set(None);
        let ring = self.by_keys.take() || tx.focus_visible();
        // Resized, or listed afresh: its rows have moved, so the saved offset no longer shows
        // what it did.
        let moved = entry.relisted.take();
        entry.waiting.set(false);
        // Somewhere the user went while the page loaded wins over where it was left: its focus,
        // and the scroll that shows it.
        let moved_meanwhile = entry.moved_meanwhile.take();
        if moved_meanwhile {
            entry.restoring.set(false);
            return;
        }
        let resized = moved || entry.window.get() != self.window.get();
        let y = entry.scroll.get();
        // Only a control inside the page can bring its scroll along; one in the header can't.
        let reveal = entry
            .focus
            .as_ref()
            .filter(|_| focus && resized && entry.focus_in_page);
        // The offset goes back whenever the window is the size it was (at the top too), so a
        // reveal below moves only a row that scrolls sideways.
        entry.restoring.set(y > 0.0 && reveal.is_none());
        if reveal.is_none() {
            tx.scroll_to_instant(key.clone(), 0.0, y);
        }
        if !focus {
            return;
        }
        match &entry.focus {
            Some(focus) => {
                tx.focus_when_shown(focus.clone(), ring);
                // Into view, in its row too (a strip that scrolls sideways, whose offset isn't
                // kept). Rune reveals before it restores offsets, so the page's own offset,
                // when restored, still wins.
                if entry.focus_in_page {
                    tx.scroll_into_view(focus.clone());
                }
            }
            None if ring => {
                LANDING.set(Some(key.clone()));
                tx.focus(key, true);
            }
            None => {}
        }
    }
}

/// The key of a page's scroll view.
pub fn page_key(page: &Page) -> String {
    match page {
        Page::Home => "page/home".to_owned(),
        Page::Folder(item) => format!("page/folder/{}", item.id),
        Page::Detail(item) => format!("page/detail/{}", item.id),
        Page::Downloads => "page/downloads".to_owned(),
        Page::Settings => "page/settings".to_owned(),
        Page::Search => "page/search".to_owned(),
    }
}

/// The page showing's scroll `view`, which puts the page back where it was left as it appears
/// (`arrive`, which calls [`Nav::arrive`]; `nav_of` finds the state's [`Nav`]) and keeps track of
/// its scroll after. A page shown while its content is `loading` (a library being listed) waits
/// for it: the restore happens once it's there, as an empty element that mounts with it. A page
/// already showing that lists afresh (sorted or filtered another way) stays as it is, focus and
/// all, so nothing moves what the user is doing. A key or a press while a page waits leaves its
/// focus where the user took it.
pub fn page_view<S: 'static>(
    view: El,
    nav: &Nav,
    loading: bool,
    nav_of: fn(&mut S) -> &mut Nav,
    arrive: fn(&mut S, &mut Tx),
) -> El {
    let Some(entry) = nav.stack.last() else {
        return view;
    };
    let ready = (!loading && entry.waiting.get()).then(|| {
        el().key("nav/arrive")
            .a11y_hidden()
            .on_mount(move |s: &mut S, tx: &mut Tx| {
                // Unless the page was put back already, mounting with its content (shown again
                // after it finished loading while hidden).
                if nav_of(s).stack.last().is_some_and(|e| e.waiting.get()) {
                    arrive(s, tx);
                }
            })
    });
    // A scope of its own inside the window's, so the arrows go to the next control in the
    // page (one scrolled out of view above, say) before the header over it.
    let view = view
        .directional_focus()
        .on_mount(move |s: &mut S, tx: &mut Tx| {
            // A wait left unfinished (the page left before its list came) is over.
            if let Some(entry) = nav_of(s).stack.last() {
                entry.moved_meanwhile.set(false);
            }
            if loading {
                // Its rows are about to be new: where it was left gets revealed, not scrolled
                // back to. (A page already showing that lists afresh is scrolled by the user
                // from there, so its offset stays good.)
                if let Some(entry) = nav_of(s).stack.last() {
                    entry.waiting.set(true);
                    entry.relisted.set(true);
                }
            } else {
                arrive(s, tx);
            }
        })
        .children(ready);
    track_scroll(view, nav)
}

/// Keeps the page showing's scroll up to date as its scroll `view` moves or resizes, with the
/// window's size at the time, except while the page waits for its scroll to be put back.
pub fn track_scroll(view: El, nav: &Nav) -> El {
    let Some(entry) = nav.stack.last() else {
        return view;
    };
    let (scroll, left_at, window, restoring, waiting) = (
        Rc::clone(&entry.scroll),
        Rc::clone(&entry.window),
        Rc::clone(&nav.window),
        Rc::clone(&entry.restoring),
        Rc::clone(&entry.waiting),
    );
    let moved = Rc::clone(&entry.moved_meanwhile);
    let page = page_key(&entry.page);
    view.on_focus_within_change_any(move |within, tx: &mut Tx| {
        // The first focus into this page ends a landing on it; only one from the keys (not a
        // click on content that loaded later) scrolls to the control.
        if within
            && LANDING.take().as_ref() == Some(&page)
            && tx.focus_visible()
            && let Some(key) = tx.focused()
        {
            let key = key.to_owned();
            tx.scroll_into_view(key);
        }
    })
    .on_scroll_offset(move |at: ScrollPos| {
        // A fresh layout at the top before the restore lands; any movement ends the wait, as
        // does a page grown too short to scroll that far (the jump, clamped, goes nowhere).
        if restoring.get() && at.source == ScrollSource::None && at.max[1] + 0.5 >= scroll.get() {
            return;
        }
        // Placeholders laid out while the content loads: not where the page was left. The user
        // scrolling them (a wheel, End, Page Down) is going somewhere, as a key would be.
        // Momentum or a rubber-band return counts only after that: a fling begun on the page
        // before isn't the user moving here.
        if waiting.get() {
            match at.source {
                ScrollSource::Direct => moved.set(true),
                ScrollSource::Momentum | ScrollSource::EdgeReturn if moved.get() => {}
                _ => return,
            }
        }
        restoring.set(false);
        scroll.set(at.offset[1]);
        left_at.set(window.get());
    })
}

/// A row of controls that scrolls sideways (cast, "More like this"): Left and Right move along it
/// as its own arrow scope, and stop at its ends (`first` and `last`, the keys of its first and
/// last controls) rather than jumping to whatever lies that way outside it. Up and Down leave.
pub fn stop_at_ends(row: El, first: Option<String>, last: Option<String>) -> El {
    row.directional_focus()
        .on_key_any(move |ev: &KeyEvent, tx: &mut Tx| {
            let end = match ev.key {
                Key::Left => first.as_deref(),
                Key::Right => last.as_deref(),
                _ => return false,
            };
            is_plain(ev, &[Key::Left, Key::Right]) && end.is_some() && tx.focused() == end
        })
}

/// The suffix of a [`leave_on_arrows`] wrapper's key.
const HOP: &str = "/hop";

thread_local! {
    /// Set while a [`leave_on_arrows`] wrapper takes focus to move on from it, so it doesn't
    /// hand focus straight back.
    static HOPPING: Cell<bool> = const { Cell::new(false) };
    /// The key of the [`leave_on_arrows`] control focus is in, if any.
    static WITHIN: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The page [`unhandled_arrow`] last tried to land on, finding it had nothing to focus.
    static LANDED: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The page whose first control focus is asked to land on, which [`track_scroll`]'s view
    /// then scrolls into view (focusing doesn't, and it may be below a tall header).
    static LANDING: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// Lets Up and Down leave `control` (keyed `key`, named `label`) for the control above or below,
/// as from any other: a select would open on them, a segmented control's options take them, and
/// a text field keeps them for its caret, which would strand a controller there. The arrow
/// moves focus to this wrapper, which Rune's arrow navigation then moves on from, as it covers
/// the control. Focus that arrives at the wrapper any other way goes on to the control (see
/// [`enter`]), and while focus is in the control, the page remembers the wrapper.
pub fn leave_on_arrows<S: 'static>(control: El, key: &str, label: &str) -> El {
    let hop = format!("{key}{HOP}");
    let inner = key.to_owned();
    let remembered = hop.clone();
    el().key(hop.clone())
        .role("group")
        .label(label.to_owned())
        .focusable(true)
        .keyboard_focus_only()
        .tab_index(-1)
        .no_focus_ring()
        .on_focus_change_any(move |focused, tx: &mut Tx| {
            if focused && !HOPPING.with(Cell::take) {
                enter(tx, &inner);
            }
        })
        .on_focus_within_change_any(move |within, _: &mut Tx| {
            WITHIN.with_borrow_mut(|w| {
                if within {
                    *w = Some(remembered.clone());
                } else if w.as_ref() == Some(&remembered) {
                    *w = None;
                }
            });
        })
        .on_key_preview(move |_: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if !is_plain(ev, &[Key::Up, Key::Down]) || tx.focused() == Some(hop.as_str()) {
                return false;
            }
            HOPPING.with(|h| h.set(true));
            tx.focus(hop.clone(), true);
            tx.send_key(ev.clone());
            true
        })
        .child(control)
}

/// Moves focus from a [`leave_on_arrows`] wrapper into its control `inner`: with the keyboard,
/// by Tab, which lands where the control takes it (a segmented control's chosen option, not its
/// first); otherwise on its first control, without a ring.
fn enter(tx: &mut Tx, inner: &str) {
    if tx.focus_visible() {
        tx.send_key(KeyEvent {
            key: Key::Tab,
            mods: rune::Mods::default(),
        });
    } else {
        tx.focus(inner.to_owned(), false);
    }
}

/// Where an arrow puts focus when nothing has it: the first control of `page`, or of `header`
/// for Up, or when the page had none to focus the last time.
#[derive(Debug)]
pub struct Landing {
    pub page: String,
    pub header: Option<&'static str>,
}

/// For an arrow nothing took: when it found no control past a [`leave_on_arrows`] wrapper,
/// focus goes back into the control it covers; when nothing had focus, it lands as `landing`
/// says, so the arrows start from the page. True when it asked for focus.
pub fn unhandled_arrow(ev: &KeyEvent, tx: &mut Tx, landing: Landing) -> bool {
    if !is_plain(ev, &[Key::Up, Key::Down, Key::Left, Key::Right]) {
        return false;
    }
    let target = if let Some(focused) = tx.focused() {
        LANDED.set(None);
        if let Some(inner) = focused.strip_suffix(HOP) {
            let inner = inner.to_owned();
            enter(tx, &inner);
            return true;
        }
        None
    } else {
        let empty = LANDED.with_borrow(|l| l.as_ref() == Some(&landing.page));
        match landing.header {
            Some(header) if empty || ev.key == Key::Up => {
                LANDED.set(None);
                Some(header.to_owned())
            }
            _ => {
                LANDED.set(Some(landing.page.clone()));
                LANDING.set(Some(landing.page.clone()));
                Some(landing.page)
            }
        }
    };
    let Some(target) = target else {
        return false;
    };
    tx.focus(target, true);
    true
}

/// Whether `ev` moves focus or presses something: the keys that count as the user going
/// somewhere (plain arrows, Return and Space, and Tab with or without Shift). A modified arrow (a
/// controller's bumper, Shift+→) or a key that does nothing here doesn't.
pub fn moves(ev: &KeyEvent) -> bool {
    let m = ev.mods;
    let plain = !(m.shift || m.cmd || m.ctrl || m.alt || m.logo);
    match &ev.key {
        Key::Tab => !(m.cmd || m.ctrl || m.alt || m.logo),
        Key::Up | Key::Down | Key::Left | Key::Right | Key::Enter => plain,
        Key::Text(t) => plain && t == " ",
        _ => false,
    }
}

fn is_plain(ev: &KeyEvent, keys: &[Key]) -> bool {
    let m = ev.mods;
    keys.contains(&ev.key) && !(m.shift || m.cmd || m.alt || m.ctrl || m.logo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jellyfin::BaseItem;
    use rune::{Cx, Env, Mods, Runtime, ScrollSpec, col, row};
    use rune_kit::{Kit, SegmentedControl, Select, TextField};

    fn folder(id: &str) -> Page {
        Page::Folder(BaseItem {
            id: id.to_owned(),
            ..BaseItem::default()
        })
    }

    #[test]
    fn the_stack_goes_back_and_home() {
        let mut nav = Nav::new(Page::Home);
        assert!(!nav.back(), "nothing before the first page");
        nav.push(folder("a"));
        nav.push(Page::Downloads);
        assert_eq!(nav.len(), 3, "three deep");
        assert!(nav.back(), "back to the folder");
        assert_eq!(nav.page(), &folder("a"), "the folder shows");
        nav.push(Page::Settings);
        nav.home();
        assert_eq!(nav.len(), 1, "only Home left");
        assert_eq!(nav.page(), &Page::Home, "Home shows");
    }

    #[test]
    fn each_page_keeps_its_own_focus_and_scroll() {
        let mut nav = Nav::new(Page::Home);
        nav.note(Some("card/a"), true);
        nav.scroll().set(300.0);
        nav.push(folder("a"));
        assert!(
            nav.scroll().get() < f32::EPSILON,
            "a new page starts at the top"
        );
        nav.note(Some("card/b"), true);
        nav.note(Some("#3"), true);
        assert_eq!(
            nav.stack[1].focus.as_deref(),
            Some("card/b"),
            "an unkeyed control isn't noted"
        );
        nav.back();
        assert!(
            (nav.scroll().get() - 300.0).abs() < f32::EPSILON,
            "Home's scroll is kept"
        );
        assert_eq!(
            nav.stack[0].focus.as_deref(),
            Some("card/a"),
            "Home's focus is kept"
        );
    }

    #[test]
    fn page_keys_name_the_page() {
        assert_eq!(page_key(&Page::Home), "page/home", "home");
        assert_eq!(page_key(&folder("x")), "page/folder/x", "a folder by id");
    }

    // --- Headless runs of Rune, with these pieces in pages like the app's. -------------------

    #[derive(Default)]
    #[expect(
        clippy::struct_excessive_bools,
        reason = "a test page's switches, one per layout it stands in for"
    )]
    struct S {
        nav: Option<Nav>,
        opened: usize,
        open: bool,
        pick: usize,
        field: rune::TextEdit,
        /// The controls page without the buttons above and below; the cards page without cards.
        bare: bool,
        /// The cards page as a detail page: a tall header, then a row of cards that scrolls
        /// sideways.
        strip: bool,
        /// The cards page's list still on its way (placeholders, as a library being listed).
        loading: bool,
        /// A toolbar button above the cards page's list (as a library's Sort).
        toolbar: bool,
        /// A control up and to the right of the sideways row.
        aside: bool,
        /// A tall row above the cards page's list (as Home's "Continue watching").
        above: bool,
        /// Whether the cards page last drew that row.
        above_drawn: Cell<bool>,
        /// The page hidden, as the player hides it, without a page of its own.
        covered: bool,
    }

    impl S {
        fn nav(&mut self) -> &mut Nav {
            self.nav.get_or_insert_with(|| Nav::new(Page::Home))
        }
    }

    /// A header button over a page of 40 cards, four to a row; a card opens a second page.
    fn cards(s: &S, cx: &mut Cx<S>) -> El {
        cx.press_on_return();
        let nav = s.nav.as_ref();
        let page = nav.map_or(&Page::Home, Nav::page);
        let card = |i: usize| {
            el().key(format!("card/{i}"))
                .size(100.0, 100.0)
                .focusable(true)
                .role("button")
                .label(format!("Card {i}"))
                .on_press(|s: &mut S| {
                    s.opened += 1;
                    s.nav().push(Page::Downloads);
                })
        };
        let content = if s.bare || (s.loading && page == &Page::Home) {
            col().child(el().size(100.0, if s.bare { 100.0 } else { 2000.0 }))
        } else if s.strip && page == &Page::Home {
            col()
                .w_full()
                .child(el().size(100.0, 300.0))
                .child(el().size(100.0, 100.0))
                // The row, with a control beside it (when `aside`) where Right off its end
                // would go.
                .child(
                    row()
                        .w_full()
                        .child(stop_at_ends(
                            el().w(if s.aside { 330.0 } else { 450.0 })
                                .scroll_x()
                                .child(row().gap(10.0).children((0..10).map(card))),
                            Some("card/0".to_owned()),
                            Some("card/9".to_owned()),
                        ))
                        .children(s.aside.then(|| button("aside"))),
                )
        } else if page == &Page::Home {
            row().key("grid").w_full().gap(10.0).virtual_grid(
                40,
                (100.0, 100.0),
                |_: &S, i| format!("card/{i}").into(),
                |_: &S, i| {
                    el().key(format!("card/{i}"))
                        .size(100.0, 100.0)
                        .focusable(true)
                        .role("button")
                        .label(format!("Card {i}"))
                        .on_press(|s: &mut S| {
                            s.opened += 1;
                            s.nav().push(Page::Downloads);
                        })
                },
            )
        } else {
            col().child(button("other"))
        };
        let content = col()
            .w_full()
            .children((s.toolbar && page == &Page::Home).then(|| button("tool")))
            .children((s.above && page == &Page::Home).then(|| el().size(100.0, 250.0)))
            .child(content);
        let nav = nav.expect("run() starts with a Nav");
        nav.see_window(cx.window_size());
        // As ui::continue_watching: a row that comes or goes moves the rows below it.
        if page == &Page::Home && s.above_drawn.replace(s.above) != s.above {
            nav.relisted();
        }
        let view = col()
            .key(page_key(page))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(content);
        let loading = s.loading && page == &Page::Home;
        let view = page_view(view, nav, loading, S::nav, |s: &mut S, tx: &mut Tx| {
            s.nav().arrive(tx, true);
        });
        let view = (!s.covered).then_some(view);
        col()
            .w_full()
            .h_full()
            .directional_focus()
            .on_key_preview(|s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
                if moves(ev) {
                    s.nav().note_focus(tx);
                }
                false
            })
            .child(row().child(button("header")))
            .children(view)
    }

    fn button(key: &str) -> El {
        el().key(key.to_owned())
            .size(80.0, 30.0)
            .focusable(true)
            .role("button")
            .label(key.to_owned())
            .on_press(|_: &mut S| {})
    }

    fn on_key(s: &mut S, ev: &KeyEvent, tx: &mut Tx) -> bool {
        // As ui::on_key: a key with nothing focused (the shell's preview doesn't hear it).
        if tx.focused().is_none() && moves(ev) {
            s.nav().note_focus(tx);
        }
        if ev.key == Key::Escape && s.nav().back() {
            return true;
        }
        let landing = Landing {
            page: page_key(s.nav().page()),
            header: Some("header"),
        };
        unhandled_arrow(ev, tx, landing)
    }

    fn run(mut state: S, view: fn(&S, &mut Cx<S>) -> El) -> Runtime<S> {
        state.nav();
        let mut rt = Runtime::new(state, view, (450.0, 300.0), Env::new(true, 1.0));
        rt.on_key = Some(on_key);
        rt.frame(0.0);
        rt
    }

    fn press(rt: &mut Runtime<S>, key: Key) {
        rt.key(KeyEvent {
            key,
            mods: Mods::default(),
        });
        for _ in 0..40 {
            rt.frame(1.0 / 60.0);
        }
    }

    fn focus<T>(rt: &Runtime<T>) -> Option<&str> {
        rt.presented_focus_key()
    }

    #[test]
    fn arrows_move_through_the_grid_and_up_to_the_header() {
        let mut rt = run(S::default(), cards);
        press(&mut rt, Key::Down);
        assert_eq!(
            focus(&rt),
            Some("card/0"),
            "the first arrow lands on the page"
        );
        press(&mut rt, Key::Right);
        assert_eq!(focus(&rt), Some("card/1"), "right, along the row");
        press(&mut rt, Key::Down);
        assert_eq!(focus(&rt), Some("card/5"), "down, to the card below");
        press(&mut rt, Key::Up);
        press(&mut rt, Key::Up);
        assert_eq!(focus(&rt), Some("header"), "up, out of the page");
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.opened, 1, "Return presses the focused card");
    }

    #[test]
    fn on_an_empty_page_the_arrows_find_the_header() {
        let state = S {
            bare: true,
            ..S::default()
        };
        let mut rt = run(state, cards);
        press(&mut rt, Key::Down);
        assert_eq!(focus(&rt), None, "nothing on the page to land on");
        press(&mut rt, Key::Down);
        assert_eq!(
            focus(&rt),
            Some("header"),
            "so the next arrow tries the header"
        );
        let mut rt = run(
            S {
                bare: true,
                ..S::default()
            },
            cards,
        );
        press(&mut rt, Key::Up);
        assert_eq!(focus(&rt), Some("header"), "as Up does at once");
    }

    #[test]
    fn the_card_focused_again_shows_after_the_window_narrowed() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        assert_eq!(focus(&rt), Some("card/24"), "seven rows down");
        press(&mut rt, Key::Enter);
        rt.set_viewport((230.0, 300.0), 1.0);
        press(&mut rt, Key::Escape);
        assert_eq!(focus(&rt), Some("card/24"), "the same card has focus");
        let (_, y) = rt.find("card/24").expect("the card is shown");
        assert!((0.0..300.0).contains(&y), "and is in view: {y}");
    }

    #[test]
    fn a_page_resized_while_it_showed_comes_back_as_it_then_was() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        // Wider: two more cards a row, so the page is shorter and scrolls less.
        rt.set_viewport((670.0, 300.0), 1.0);
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let shown = rt.find("card/24").expect("the card is shown");
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Escape);
        assert_eq!(focus(&rt), Some("card/24"), "the same card has focus");
        let back = rt.find("card/24").expect("the card is shown");
        assert!(
            (back.1 - shown.1).abs() < 0.5,
            "where it was when the page was left: {back:?} vs {shown:?}"
        );
    }

    #[test]
    fn a_page_too_short_to_scroll_back_keeps_track_after() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        press(&mut rt, Key::Enter);
        // Emptied while away: nothing to scroll back to.
        rt.state.bare = true;
        press(&mut rt, Key::Escape);
        // Filled again at the top, then left and come back to.
        rt.update(|s, _| s.bare = false);
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        rt.update(|s, _| s.nav().push(Page::Downloads));
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        press(&mut rt, Key::Escape);
        let (_, y) = rt.find("card/0").expect("the first card is shown");
        assert!(
            (0.0..300.0).contains(&y),
            "the page is at its top, as left: {y}"
        );
    }

    #[test]
    fn a_page_left_from_its_header_keeps_its_scroll_after_a_resize() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        let scrolled = rt.state.nav().scroll().get();
        rt.update(|_, tx| tx.focus("header", true));
        rt.frame(0.0);
        rt.update(|s, tx| {
            s.nav().note_focus(tx);
            s.nav().push(Page::Downloads);
        });
        rt.set_viewport((440.0, 300.0), 1.0);
        press(&mut rt, Key::Escape);
        assert_eq!(
            focus(&rt),
            Some("header"),
            "the header button has focus again"
        );
        assert!(
            (rt.state.nav().scroll().get() - scrolled).abs() < 0.5,
            "and the page is scrolled as before: {} vs {scrolled}",
            rt.state.nav().scroll().get()
        );
    }

    #[test]
    fn a_card_in_a_sideways_row_shows_again_after_going_back() {
        let state = S {
            strip: true,
            ..S::default()
        };
        let mut rt = run(state, cards);
        press(&mut rt, Key::Down);
        let (_, y) = rt.find("card/0").expect("the first card");
        assert!(
            (0.0..300.0).contains(&y),
            "landing below a tall header shows it: {y}"
        );
        for _ in 0..6 {
            press(&mut rt, Key::Right);
        }
        assert_eq!(focus(&rt), Some("card/6"), "along the row");
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Escape);
        assert_eq!(focus(&rt), Some("card/6"), "the same card has focus");
        let (x, y) = rt.find("card/6").expect("the card is shown");
        assert!(
            (0.0..450.0).contains(&x) && (0.0..300.0).contains(&y),
            "and is in view: {x}, {y}"
        );
    }

    #[test]
    fn a_landing_on_an_empty_page_doesnt_scroll_later_pointer_focus() {
        let state = S {
            bare: true,
            ..S::default()
        };
        let mut rt = run(state, cards);
        press(&mut rt, Key::Down);
        assert_eq!(focus(&rt), None, "nothing to land on yet");
        // The cards arrive; one cut off at the foot of the page takes focus without the keys,
        // as from the pointer.
        rt.update(|s, _| s.bare = false);
        for _ in 0..10 {
            rt.frame(1.0 / 60.0);
        }
        let (_, y) = rt.find("card/8").expect("the third row");
        assert!(y > 270.0, "partly below the page: {y}");
        rt.update(|_, tx| tx.focus("card/8", false));
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(focus(&rt), Some("card/8"), "it has focus");
        assert!(
            rt.state.nav().scroll().get() < 0.5,
            "without scrolling the page: {}",
            rt.state.nav().scroll().get()
        );
    }

    #[test]
    fn a_page_listing_afresh_as_it_shows_keeps_focus_where_it_is() {
        let state = S {
            toolbar: true,
            ..S::default()
        };
        let mut rt = run(state, cards);
        press(&mut rt, Key::Down);
        assert_eq!(focus(&rt), Some("tool"), "on the toolbar, as on Sort");
        // Sorted another way: the list goes, and comes back.
        rt.update(|s, _| s.loading = true);
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        press(&mut rt, Key::Up);
        assert_eq!(
            focus(&rt),
            Some("header"),
            "a move meanwhile, up to the header"
        );
        rt.update(|s, _| s.loading = false);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(focus(&rt), Some("header"), "stays where the user took it");
    }

    #[test]
    fn a_page_shown_while_it_lists_is_put_back_once_it_has() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        assert_eq!(focus(&rt), Some("card/24"), "seven rows down");
        press(&mut rt, Key::Enter);
        // Listed afresh on the way back (as after playback): placeholders first.
        rt.update(|s, _| s.loading = true);
        press(&mut rt, Key::Escape);
        assert_eq!(rt.state.nav().page(), &Page::Home, "back home");
        assert!(
            rt.state.nav().scroll().get() > 0.0,
            "the placeholders didn't overwrite where it was left"
        );
        rt.update(|s, _| s.loading = false);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(focus(&rt), Some("card/24"), "the card has focus again");
        let (_, y) = rt.find("card/24").expect("the card is shown");
        assert!((0.0..300.0).contains(&y), "in view: {y}");
    }

    #[test]
    fn a_move_while_a_page_waits_for_its_list_stays() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        press(&mut rt, Key::Enter);
        rt.update(|s, _| s.loading = true);
        press(&mut rt, Key::Escape);
        // Back on a page still listing: up to the header meanwhile.
        press(&mut rt, Key::Up);
        assert_eq!(focus(&rt), Some("header"), "the header");
        rt.update(|s, _| s.loading = false);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(focus(&rt), Some("header"), "stays where the user took it");
        assert!(
            rt.state.nav().scroll().get() < 0.5,
            "and the page where it was: {}",
            rt.state.nav().scroll().get()
        );
    }

    #[test]
    fn the_first_key_with_nothing_focused_counts_as_a_move_while_waiting() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        press(&mut rt, Key::Enter);
        rt.update(|s, _| s.loading = true);
        press(&mut rt, Key::Escape);
        rt.update(|_, tx| tx.blur());
        rt.frame(0.0);
        press(&mut rt, Key::Up);
        assert_eq!(focus(&rt), Some("header"), "Up from nothing: the header");
        rt.update(|s, _| s.loading = false);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(focus(&rt), Some("header"), "stays there");
    }

    #[test]
    fn a_page_that_finished_loading_while_hidden_comes_back_on_its_card() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        press(&mut rt, Key::Enter);
        rt.update(|s, _| s.loading = true);
        press(&mut rt, Key::Escape);
        // Left again before its list came, which then comes while it's hidden.
        rt.update(|s, _| s.nav().push(Page::Downloads));
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        rt.update(|s, _| s.loading = false);
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        press(&mut rt, Key::Escape);
        assert_eq!(focus(&rt), Some("card/24"), "the card has focus");
        let (_, y) = rt.find("card/24").expect("the card is shown");
        assert!((0.0..300.0).contains(&y), "and is in view: {y}");
    }

    #[test]
    fn a_row_added_over_home_while_hidden_still_shows_its_card() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        press(&mut rt, Key::Enter);
        // Something watched meanwhile: "Continue watching" appears above the card.
        rt.update(|s, _| s.above = true);
        press(&mut rt, Key::Escape);
        assert_eq!(focus(&rt), Some("card/24"), "the card has focus");
        let (_, y) = rt.find("card/24").expect("the card is shown");
        assert!((0.0..300.0).contains(&y), "and is in view: {y}");
    }

    #[test]
    fn a_row_added_while_home_shows_leaves_its_offset_good() {
        let mut rt = run(S::default(), cards);
        // The row comes while Home shows (as its placeholders turn into cards at start-up).
        rt.update(|s, _| s.above = true);
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        for _ in 0..9 {
            press(&mut rt, Key::Down);
        }
        // Scrolled on with the wheel, the focused card now near the top.
        rt.wheel(100.0, 150.0, -150.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let (_, y) = rt.find("card/28").expect("the card is shown");
        assert!((0.0..150.0).contains(&y), "near the top: {y}");
        let scrolled = rt.state.nav().scroll().get();
        press(&mut rt, Key::Enter);
        press(&mut rt, Key::Escape);
        assert!(
            (rt.state.nav().scroll().get() - scrolled).abs() < 0.5,
            "scrolled as far as before: {} then {scrolled}",
            rt.state.nav().scroll().get()
        );
    }

    #[test]
    fn a_row_added_while_home_shows_keeps_its_offset_under_the_player() {
        let mut rt = run(S::default(), cards);
        rt.update(|s, _| s.above = true);
        for _ in 0..9 {
            press(&mut rt, Key::Down);
        }
        rt.wheel(100.0, 150.0, -150.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let scrolled = rt.state.nav().scroll().get();
        // Played from Home: the player covers it, then closes.
        rt.update(|s, _| {
            s.nav().left();
            s.covered = true;
        });
        for _ in 0..5 {
            rt.frame(1.0 / 60.0);
        }
        rt.update(|s, _| s.covered = false);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            (rt.state.nav().scroll().get() - scrolled).abs() < 0.5,
            "scrolled as far as before: {} then {scrolled}",
            rt.state.nav().scroll().get()
        );
    }

    #[test]
    fn up_in_a_scrolled_page_goes_to_the_card_above_before_the_header() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        assert_eq!(focus(&rt), Some("card/24"), "seven rows down");
        for row in (0..6).rev() {
            press(&mut rt, Key::Up);
            let card = format!("card/{}", row * 4);
            assert_eq!(
                focus(&rt),
                Some(card.as_str()),
                "up a row, still in the page"
            );
        }
        press(&mut rt, Key::Up);
        assert_eq!(focus(&rt), Some("header"), "and the header past the top");
    }

    #[test]
    fn a_sideways_row_keeps_left_and_right_at_its_ends() {
        let state = S {
            strip: true,
            aside: true,
            ..S::default()
        };
        let mut rt = run(state, cards);
        rt.update(|_, tx| tx.focus("card/0", true));
        rt.frame(0.0);
        assert_eq!(focus(&rt), Some("card/0"), "the row's first card");
        press(&mut rt, Key::Left);
        assert_eq!(focus(&rt), Some("card/0"), "Left at its start stays");
        for _ in 0..12 {
            press(&mut rt, Key::Right);
        }
        assert_eq!(focus(&rt), Some("card/9"), "Right stops at its end");
        press(&mut rt, Key::Up);
        assert_eq!(focus(&rt), Some("header"), "Up leaves it");
    }

    #[test]
    fn scrolling_a_page_while_it_waits_keeps_where_the_user_scrolled() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        press(&mut rt, Key::Enter);
        rt.update(|s, _| s.loading = true);
        press(&mut rt, Key::Escape);
        rt.update(|_, tx| tx.blur());
        rt.frame(0.0);
        rt.wheel(100.0, 150.0, -200.0);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        let scrolled = rt.state.nav().scroll().get();
        rt.update(|s, _| s.loading = false);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_ne!(focus(&rt), Some("card/24"), "no restore pulled focus back");
        assert!(
            (rt.state.nav().scroll().get() - scrolled).abs() < 0.5,
            "the page stays where the user scrolled it: {} vs {scrolled}",
            rt.state.nav().scroll().get()
        );
    }

    #[test]
    fn a_modified_arrow_while_a_page_waits_leaves_its_restore() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        press(&mut rt, Key::Enter);
        rt.update(|s, _| s.loading = true);
        press(&mut rt, Key::Escape);
        rt.update(|_, tx| tx.focus("header", true));
        rt.frame(0.0);
        // A controller's bumper: Shift+→, which moves nothing here.
        rt.key(KeyEvent {
            key: Key::Right,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        });
        rt.update(|s, _| s.loading = false);
        for _ in 0..30 {
            rt.frame(1.0 / 60.0);
        }
        assert_eq!(focus(&rt), Some("card/24"), "the card is put back");
    }

    #[test]
    fn going_back_finds_the_page_as_it_was_left() {
        let mut rt = run(S::default(), cards);
        for _ in 0..7 {
            press(&mut rt, Key::Down);
        }
        assert_eq!(focus(&rt), Some("card/24"), "seven rows down");
        let scrolled = rt.state.nav().scroll().get();
        assert!(scrolled > 0.0, "the page scrolled to keep it in view");
        press(&mut rt, Key::Enter);
        assert_eq!(rt.state.nav().page(), &Page::Downloads, "the card opened");
        assert_eq!(focus(&rt), Some("other"), "the new page's first control");
        press(&mut rt, Key::Escape);
        assert_eq!(rt.state.nav().page(), &Page::Home, "back home");
        assert_eq!(focus(&rt), Some("card/24"), "the same card has focus");
        assert!(
            (rt.state.nav().scroll().get() - scrolled).abs() < 0.5,
            "scrolled as far as before"
        );
    }

    /// Moving focus moves nothing on screen but the ring: the page jumps to the focused card
    /// rather than gliding, so there's no motion for Reduce Motion to take away.
    #[test]
    fn the_page_jumps_to_the_focused_card() {
        for reduced in [false, true] {
            let mut rt = run(S::default(), cards);
            rt.set_system_reduced_motion(reduced);
            press(&mut rt, Key::Down);
            for _ in 0..6 {
                rt.key(KeyEvent {
                    key: Key::Down,
                    mods: Mods::default(),
                });
                rt.frame(1.0 / 60.0);
            }
            let first = rt.state.nav().scroll().get();
            for _ in 0..30 {
                rt.frame(1.0 / 60.0);
            }
            assert!(first > 0.0, "it scrolled (reduced motion {reduced})");
            assert!(
                (rt.state.nav().scroll().get() - first).abs() < 0.5,
                "in one frame, without gliding (reduced motion {reduced})"
            );
        }
    }

    /// A text field, a select and a segmented control, each in [`leave_on_arrows`], between two
    /// buttons (none when `bare`).
    fn controls(s: &S, cx: &mut Cx<S>) -> El {
        cx.press_on_return();
        let k = Kit::neutral(true);
        let mut layer = Vec::new();
        let field = TextField::new("Search", &s.field)
            .on_edit(|s: &mut S| &mut s.field)
            .build(&k)
            .key("field");
        let select = Select::new("sel", &["One", "Two", "Three"])
            .label("Quality")
            .current(Some("One"))
            .width(170.0)
            .open(s.open)
            .on_toggle(|s: &mut S| s.open = !s.open)
            .on_close(|s: &mut S| s.open = false)
            .build(&k, &mut layer);
        let segments = SegmentedControl::new(&["A", "B", "C"], Some(s.pick))
            .label("Choice")
            .on_pick(|s: &mut S, i: usize, _: &mut Tx| s.pick = i)
            .build(&k)
            .key("seg");
        let base = col()
            .w_full()
            .h_full()
            .gap(20.0)
            .directional_focus()
            .children((!s.bare).then(|| button("top")))
            .child(leave_on_arrows::<S>(field, "field", "Search"))
            .child(leave_on_arrows::<S>(select, "sel-trigger", "Quality"))
            .child(leave_on_arrows::<S>(segments, "seg", "Choice"))
            .children((!s.bare).then(|| button("bottom")));
        rune_kit::root(base, layer)
    }

    #[test]
    fn up_and_down_leave_fields_selects_and_segments() {
        let mut rt = run(S::default(), controls);
        rt.update(|_, tx| tx.focus("top", true));
        rt.frame(0.0);
        press(&mut rt, Key::Down);
        assert_eq!(focus(&rt), Some("input"), "into the text field");
        press(&mut rt, Key::Text("ab".into()));
        press(&mut rt, Key::Backspace);
        press(&mut rt, Key::Left);
        assert_eq!(rt.state.field.text, "a", "typing stays with the field");
        assert_eq!(focus(&rt), Some("input"), "and so does focus");
        press(&mut rt, Key::Down);
        assert_eq!(focus(&rt), Some("sel-trigger"), "down, out of the field");
        press(&mut rt, Key::Down);
        assert!(!rt.state.open, "the select didn't open");
        assert_eq!(focus(&rt), Some("segment0"), "down, into the segments");
        press(&mut rt, Key::Down);
        assert_eq!(rt.state.pick, 0, "no option was picked on the way");
        assert_eq!(focus(&rt), Some("bottom"), "and out");
        for _ in 0..3 {
            press(&mut rt, Key::Up);
        }
        assert_eq!(focus(&rt), Some("input"), "and back up");
        press(&mut rt, Key::Down);
        press(&mut rt, Key::Enter);
        assert!(rt.state.open, "Return opens the select");
    }

    /// Three segmented controls, one under another as on Settings, under a button.
    fn stacked(_: &S, cx: &mut Cx<S>) -> El {
        cx.press_on_return();
        let k = Kit::neutral(true);
        let pickers = ["A", "B", "C"].map(|name| {
            let key = format!("skip/{name}");
            let picker = SegmentedControl::new(&["x", "y", "z"], Some(1))
                .label(name)
                .on_pick(|s: &mut S, i: usize, _: &mut Tx| s.pick = i)
                .build(&k)
                .key(key.clone());
            row()
                .gap(12.0)
                .child(el().size(150.0, 20.0))
                .child(leave_on_arrows::<S>(picker, &key, name))
        });
        col()
            .w_full()
            .h_full()
            .gap(12.0)
            .directional_focus()
            .child(button("top"))
            .children(pickers)
    }

    /// The segmented control holding focus, as the path of its focused option.
    fn focused_path<T>(rt: &Runtime<T>) -> String {
        rt.elements()
            .into_iter()
            .find(|e| e.focused)
            .map_or_else(String::new, |e| e.path)
    }

    #[test]
    fn segmented_controls_one_under_another_go_in_order() {
        let mut rt = run(S::default(), stacked);
        rt.update(|_, tx| tx.focus("top", true));
        rt.frame(0.0);
        for name in ["A", "B", "C"] {
            press(&mut rt, Key::Down);
            assert!(
                focused_path(&rt).contains(&format!("skip%2F{name}/")),
                "down to {name}: {}",
                focused_path(&rt)
            );
        }
        for name in ["B", "A"] {
            press(&mut rt, Key::Up);
            assert!(
                focused_path(&rt).contains(&format!("skip%2F{name}/")),
                "up to {name}: {}",
                focused_path(&rt)
            );
        }
        press(&mut rt, Key::Up);
        assert_eq!(focus(&rt), Some("top"), "and out the top");
        assert_eq!(rt.state.pick, 0, "no option was picked on the way");
    }

    #[test]
    fn focus_in_a_segmented_control_is_remembered_as_that_control() {
        let mut rt = run(S::default(), stacked);
        rt.update(|_, tx| tx.focus("top", true));
        rt.frame(0.0);
        for _ in 0..3 {
            press(&mut rt, Key::Down);
        }
        rt.update(|s, tx| s.nav().note_focus(tx));
        assert_eq!(
            rt.state.nav().stack[0].focus.as_deref(),
            Some("skip/C/hop"),
            "the third control, not an option keyed as in the first"
        );
        rt.update(|_, tx| tx.focus("top", true));
        rt.frame(0.0);
        rt.update(|_, tx| tx.focus("skip/C/hop", true));
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
        assert!(
            focused_path(&rt).ends_with("skip%2FC/segment1"),
            "which focus finds again, on its chosen option: {}",
            focused_path(&rt)
        );
        assert_eq!(rt.state.pick, 0, "without picking anything");
    }

    #[test]
    fn an_arrow_past_the_edge_leaves_focus_on_the_control() {
        let state = S {
            bare: true,
            ..S::default()
        };
        let mut rt = run(state, controls);
        rt.update(|_, tx| tx.focus("field", true));
        rt.frame(0.0);
        press(&mut rt, Key::Up);
        assert_eq!(focus(&rt), Some("input"), "nothing above the field");
        rt.update(|_, tx| tx.focus("seg", true));
        rt.frame(0.0);
        press(&mut rt, Key::Down);
        assert_eq!(focus(&rt), Some("segment0"), "nothing below the segments");
        press(&mut rt, Key::Up);
        assert_eq!(focus(&rt), Some("sel-trigger"), "and up still works");
    }
}
