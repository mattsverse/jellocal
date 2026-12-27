//! Views. Plain Rune elements over `tok` theme colours, light or dark with the system.

use crate::app::{
    App, Connection, FilterSection, Loadable, Menu, Page, PlayerSection, Quitting, SignIn,
};
use crate::artwork::{Art, longest_side};
use crate::chapters::{self, SKIPPABLE, SegmentAction};
use crate::details;
use crate::downloads::format_bytes;
use crate::folders::Folder;
use crate::icons;
use crate::jellyfin::BaseItem;
use crate::jellyfin::Quality;
use crate::jellyfin::audio::AudioTrack;
use crate::jellyfin::browse::{FilterOptions, Filters, Library, View};
use crate::nav::{self, Nav, leave_on_arrows};
use crate::player::{Speed, Status, format_time};
use crate::updater::{Phase as UpdatePhase, Updater};
use crate::updates::{self, Track};
use crate::util::best_effort;
use rune::tok::{self, TextStyle, Theme, type_};
use rune::{
    Align, Beat, ChromeInsets, Color, Cursor, Cx, Easing, El, ImageLimits, Key, KeyEvent, MediaKey,
    ScrollSpec, Sequence, SurfaceFit, Transition, Tx, col, el, row, text,
};
use rune_kit::shell::WindowTitlebar;
use rune_kit::{
    Button, ButtonVariant, ControlSize, Dialog, IconButton, IconButtonVariant, Kit, Markdown,
    Menu as KitMenu, MenuEntry, MenuItem, Placement, Progress, SegmentedControl, Select,
    SelectAppearance, Slider, Spinner, Switch, TextField, Toast, ToastRegion,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::Path;

const QC_HOW_TO: &str =
    "On a device that's already signed in, open your profile → Quick Connect and enter this code:";
const OFFLINE_BODY: &str = "The server can't be reached. Everything you've downloaded still plays.";
const NO_DOWNLOADS_BODY: &str =
    "Download a movie, series, season, episode or song to keep it on this computer.";

/// Body text with room between lines for long descriptions. `lh` takes points, not a ratio.
const OVERVIEW: TextStyle = TextStyle::new(13.0, 400.0).lh(20.0);
const HERO: TextStyle = TextStyle::new(24.0, 700.0);
const HEADING: TextStyle = TextStyle::new(17.0, 650.0);
const CODE: TextStyle = TextStyle::new(40.0, 700.0).tracking(6.0);

/// How tall the app's titlebar band is (`App::titlebar` in main.rs).
pub const TITLEBAR_HEIGHT: f32 = 56.0;

/// The window's titlebar band: a drag region as tall as the titlebar that keeps its controls
/// clear of the window's own (the traffic lights, or the caption buttons Rune draws).
fn titlebar(insets: ChromeInsets, fill: Color) -> WindowTitlebar {
    WindowTitlebar::from_insets(insets)
        .height(TITLEBAR_HEIGHT)
        .leading_padding(20.0)
        .trailing_padding(20.0)
        .gap(10.0)
        .fill(fill)
}

fn accent(dark: bool) -> Color {
    tok::accent(0, dark)
}

fn danger(dark: bool) -> Color {
    rune::oklch(if dark { 0.7 } else { 0.58 }, 0.19, 25.0)
}

thread_local! {
    /// Overlays (menus, dialogs, toasts) the views add this frame; `view` mounts them above the
    /// page with `rune_kit::root`, as rune-kit overlays expect.
    static LAYER: RefCell<Vec<El>> = const { RefCell::new(Vec::new()) };
}

/// The layer rune-kit overlay builders draw into, for the length of `f`.
fn with_layer<T>(f: impl FnOnce(&mut Vec<El>) -> T) -> T {
    LAYER.with(|layer| f(&mut layer.borrow_mut()))
}

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = cx.system_dark();
    let t = tok::theme(dark);
    let scale = cx.env().scale;
    let insets = cx.chrome_insets();
    s.full_screen.set(cx.is_full_screen());
    s.nav.see_window(cx.window_size());
    // Return presses the focused control, as Space does (AppKit leaves it to a default button):
    // a controller's A is Return.
    cx.press_on_return();
    if s.quitting != Quitting::No {
        return quitting_view(s.quitting == Quitting::Slow);
    }
    let body = match &s.playing {
        Some(np) => player_view(s, np, &t, dark, scale, insets, cx),
        None if s.adding_server || (s.session.is_none() && !s.browse_offline) => {
            sign_in_view(s, &t, dark, insets)
        }
        None => shell(s, &t, dark, scale, insets, cx.window_size().0),
    };
    let base = col()
        .w_full()
        .h_full()
        .fill(if s.playing.is_some() {
            Color::BLACK
        } else {
            t.bg
        })
        .child(body);
    if let Some(server_id) = &s.confirm_sign_out {
        sign_out_dialog(s, server_id, dark);
    } else if s.updater.dialog && s.playing.is_none() {
        // Not over the player: it waits until playback stops.
        update_dialog(s, &t, dark);
    }
    if let Some(msg) = &s.toast {
        // The title is one line: a message of several sentences puts the rest in the
        // description, which wraps, so what to do next isn't cut off.
        let (title, rest) = msg
            .split_once(". ")
            .map_or((msg.as_str(), None), |(first, rest)| (first, Some(rest)));
        let mut toast = Toast::new("toast", title.to_owned());
        if let Some(rest) = rest {
            toast = toast.description(rest.to_owned());
        }
        let toast = toast
            .closable()
            .on_close(|s: &mut App| s.toast = None)
            .build(kit(dark));
        with_layer(|layer| layer.push(ToastRegion::new().toast(toast).build(kit(dark))));
    }
    let overlays = with_layer(std::mem::take);
    rune_kit::root(base, overlays)
}

/// What shows while the app quits: the player's black, and, once it's `slow`, what it waits for.
fn quitting_view(slow: bool) -> El {
    let mut screen = col().w_full().h_full().center().fill(Color::BLACK);
    if slow {
        screen = screen
            .child(waiting("Saving where you stopped…", &tok::theme(true), true).key("quitting"));
    }
    rune_kit::root(screen, Vec::new())
}

/// Asks before signing out of the account on `server_id`, over the page.
fn sign_out_dialog(s: &App, server_id: &str, dark: bool) {
    let k = kit(dark);
    let title = if s.sessions.len() > 1 {
        format!("Sign out of {}?", s.server_name(server_id))
    } else {
        "Sign out?".to_owned()
    };
    let actions = row()
        .w_full()
        .gap(8.0)
        .justify_end()
        .directional_focus()
        .child(
            Button::new("Cancel")
                .on_press(|s: &mut App| s.confirm_sign_out = None)
                .build(k)
                .key("signout-cancel")
                // Focus starts on the actions, where the arrows move, not the header's Close.
                .autofocus(),
        )
        .child(
            Button::new("Sign out")
                .variant(ButtonVariant::Danger)
                .on_press(|s: &mut App| s.sign_out())
                .build(k)
                .key("signout-confirm"),
        );
    with_layer(|layer| {
        Dialog::new("signout-dialog", &title)
            .description("Your downloads stay on this computer and keep playing.")
            .open(true)
            .width(380.0)
            .fit()
            .on_close(|s: &mut App| s.confirm_sign_out = None)
            .child(actions)
            .build(k, layer);
    });
}

// --- Shared pieces -------------------------------------------------------------------------------

/// rune-kit's tokens for the system appearance, made once per appearance.
fn kit(dark: bool) -> &'static Kit {
    static LIGHT: std::sync::OnceLock<Kit> = std::sync::OnceLock::new();
    static DARK: std::sync::OnceLock<Kit> = std::sync::OnceLock::new();
    if dark {
        DARK.get_or_init(|| Kit::neutral(true))
    } else {
        LIGHT.get_or_init(|| Kit::neutral(false))
    }
}

/// A rune-kit button: the accent-coloured `Submit` for the main action, `Neutral` otherwise.
fn button(key: impl rune::IntoMemoKey, label: &str, _t: &Theme, primary: bool, dark: bool) -> El {
    let variant = if primary {
        ButtonVariant::Submit
    } else {
        ButtonVariant::Neutral
    };
    Button::new(label)
        .variant(variant)
        .build(kit(dark))
        .key(key)
}

fn spacer() -> El {
    el().grow(1.0)
}

/// The main Play button, with the play icon.
fn play_button(key: impl rune::IntoMemoKey, label: &str, dark: bool) -> El {
    Button::new(label)
        .variant(ButtonVariant::Submit)
        .icon(&icons::PLAY)
        .build(kit(dark))
        .key(key)
}

/// A spinner beside what it's waiting for.
fn waiting(label: &str, t: &Theme, dark: bool) -> El {
    row()
        .gap(8.0)
        .items_center()
        .role("status")
        .label(label.to_owned())
        .child(Spinner::new().size(14.0).build(kit(dark)))
        .child(
            text(label.to_owned())
                .font(type_::BODY)
                .color(t.text_secondary),
        )
}

/// A picker for a streaming or download quality, as a rune-kit `Select` whose menu is mounted
/// in the overlay layer. `key` is its element key; `menu` says which setting it changes.
fn quality_select(s: &App, key: &str, menu: Menu, k: &Kit, appearance: SelectAppearance) -> El {
    let (placement, menu_width) = match appearance {
        SelectAppearance::Field => (Placement::BottomEnd, 170.0),
        SelectAppearance::Inline => (Placement::BottomStart, 200.0),
    };
    let download = menu == Menu::DownloadQuality;
    let (current, title) = if download {
        (s.settings.download_quality, "Download quality")
    } else {
        (s.settings.stream_quality, "Streaming quality")
    };
    let labels: Vec<&str> = Quality::ALL.iter().map(|q| q.label()).collect();
    let select = with_layer(|layer| {
        Select::new(key, &labels)
            .label(title)
            .appearance(appearance)
            .current(Some(current.label()))
            .width(170.0)
            .menu_width(menu_width)
            .placement(placement)
            .open(s.menu.as_ref() == Some(&menu))
            .on_toggle(move |s: &mut App| s.toggle_menu(menu.clone()))
            .on_close(|s: &mut App| s.menu = None)
            .on_choose(move |s: &mut App, label: &str, _: &mut Tx| {
                if let Some(q) = Quality::ALL.into_iter().find(|q| q.label() == label) {
                    if download {
                        s.set_download_quality(q);
                    } else {
                        s.set_stream_quality(q);
                    }
                }
            })
            .build(k, layer)
    });
    let select = match appearance {
        SelectAppearance::Field => {
            let field = select.focus_visible_within_ring(2.0, 1.0, k.c.border_focus);
            field.border(1.0, k.c.text_base.alpha(0.18))
        }
        SelectAppearance::Inline => select,
    };
    select_on_page(select, key, title)
}

/// A rune-kit select on a page, where Up and Down move past it rather than open it. Its trigger
/// is keyed `{key}-trigger`.
fn select_on_page(select: El, key: &str, label: &str) -> El {
    leave_on_arrows::<App>(select, &format!("{key}-trigger"), label)
}

/// A picker for an audio track, like [`quality_select`]. `choose` gets the picked track's
/// stream index.
fn audio_select(
    s: &App,
    key: &str,
    menu: Menu,
    (tracks, current): (&[AudioTrack], Option<i32>),
    (k, placement): (&Kit, Placement),
    choose: impl Fn(&mut App, i32) + Clone + 'static,
) -> El {
    let labels: Vec<&str> = tracks.iter().map(|t| t.label.as_str()).collect();
    let current = tracks
        .iter()
        .find(|t| Some(t.index) == current)
        .map(|t| t.label.as_str());
    let by_label: Vec<(String, i32)> = tracks.iter().map(|t| (t.label.clone(), t.index)).collect();
    let select = with_layer(|layer| {
        Select::new(key, &labels)
            .label("Audio track")
            .current(current)
            .placeholder("Audio")
            .width(170.0)
            .menu_width(300.0)
            .placement(placement)
            .open(s.menu.as_ref() == Some(&menu))
            .on_toggle(move |s: &mut App| s.toggle_menu(menu.clone()))
            .on_close(|s: &mut App| s.menu = None)
            .on_choose(move |s: &mut App, label: &str, _: &mut Tx| {
                if let Some((_, index)) = by_label.iter().find(|(l, _)| l == label) {
                    choose(s, *index);
                }
            })
            .build(k, layer)
    });
    select_on_page(select, key, "Audio track")
}

/// Whether the player's options button shows: not while a stream with another track or quality
/// is on its way. There's always the speed to choose.
fn has_player_options(s: &App, np: &crate::app::NowPlaying) -> bool {
    // A seek keeps the controls in place, including the width of the timeline.
    np.retry_seek.is_some() || s.opening.as_deref() != Some(np.item.id.as_str())
}

/// The player's options button: one menu with a row per option (audio track, subtitles, speed,
/// streaming quality) that shows its current value and opens its list beside it, so neither the
/// control bar nor the menu grows much as options are added. It hides while a stream with
/// another track or quality is on its way, and when there's nothing to choose.
fn player_options(s: &App, np: &crate::app::NowPlaying, k: &Kit, button: El) -> El {
    if !has_player_options(s, np) {
        return el();
    }
    let audio = np.audio.switchable(np.local);
    let subtitles = if np.subtitles.tracks.is_empty() || np.player.is_audio() {
        Vec::new()
    } else {
        crate::subtitles::menu(&np.subtitles.tracks)
    };
    let open = s.menu == Some(Menu::Player);
    // One row: its value on the right, its list (`entries`) opening to the left, as the menu
    // sits at the window's right edge.
    let section = |name: &str, value: &str, section: PlayerSection, entries: Vec<MenuEntry>| {
        MenuItem::new(name)
            .key(format!("player/options/{}", name.to_lowercase()))
            .shortcut(value)
            .submenu(entries, open && s.player_section == Some(section))
            .on_submenu(move |s: &mut App, show: bool| {
                if show {
                    s.player_section = Some(section);
                } else if s.player_section == Some(section) {
                    s.player_section = None;
                }
            })
            // A click opens it too, not only resting the pointer on it or the arrow keys.
            .on_select(move |s: &mut App| s.player_section = Some(section))
            .submenu_placement(Placement::LeftStart)
            .submenu_min_width(200.0)
    };
    // A row's value is the start of the chosen entry's label (a track's language, say); the
    // list shows the rest.
    let short = |label: &str| label.split(" · ").next().unwrap_or(label).to_owned();
    let mut menu = KitMenu::new("player/options")
        .label("Playback options")
        .trigger(button.on_press(|s: &mut App| s.toggle_menu(Menu::Player)))
        .placement(Placement::TopEnd)
        .min_width(220.0)
        .open(open)
        .on_close(|s: &mut App| s.menu = None);
    if audio {
        let value = np
            .audio
            .tracks
            .iter()
            .find(|t| Some(t.index) == np.audio.current)
            .map_or_else(|| "Default".to_owned(), |t| short(&t.label));
        let tracks = np
            .audio
            .tracks
            .iter()
            .map(|track| {
                let index = track.index;
                MenuEntry::item(
                    MenuItem::new(&track.label)
                        .key(format!("player/audio/{index}"))
                        .checked(np.audio.current == Some(index))
                        .on_select(move |s: &mut App| s.set_audio(index)),
                )
            })
            .collect();
        menu = menu.item(section("Audio", &value, PlayerSection::Audio, tracks));
    }
    if !subtitles.is_empty() {
        let value = subtitles
            .iter()
            .find(|(_, pick)| np.subtitles.chosen == *pick)
            .map_or_else(|| "Off".to_owned(), |(label, _)| short(label));
        let entries = subtitles
            .into_iter()
            .enumerate()
            .map(|(i, (label, pick))| {
                MenuEntry::item(
                    MenuItem::new(label)
                        .key(format!("player/subtitles/{i}"))
                        .checked(np.subtitles.chosen == pick)
                        .on_select(move |s: &mut App| s.choose_subtitle(pick)),
                )
            })
            .collect();
        menu = menu.item(section(
            "Subtitles",
            &value,
            PlayerSection::Subtitles,
            entries,
        ));
    }
    let current = np.player.speed();
    let speeds = Speed::ALL
        .into_iter()
        .map(|speed| {
            let label = speed.label();
            MenuEntry::item(
                MenuItem::new(&label)
                    .key(format!("player/speed/{label}"))
                    .checked(current == speed)
                    .on_select(move |s: &mut App| s.set_speed(speed)),
            )
        })
        .collect();
    menu = menu.item(section(
        "Speed",
        &current.label(),
        PlayerSection::Speed,
        speeds,
    ));
    if !np.local {
        let current = s.settings.stream_quality;
        let qualities = Quality::ALL
            .into_iter()
            .map(|q| {
                MenuEntry::item(
                    MenuItem::new(q.label())
                        .key(format!("player/quality/{}", q.label()))
                        .checked(current == q)
                        .on_select(move |s: &mut App| s.set_stream_quality(q)),
                )
            })
            .collect();
        menu = menu.item(section(
            "Quality",
            current.label(),
            PlayerSection::Quality,
            qualities,
        ));
    }
    with_layer(|layer| menu.build(k, layer))
}

fn poster_size(item: &BaseItem) -> (f32, f32) {
    match item.kind.as_str() {
        "Episode" | "Video" | "CollectionFolder" | "UserView" | "Folder" | "MusicVideo" => {
            (240.0, 135.0)
        }
        "MusicAlbum" | "Audio" | "MusicArtist" | "Playlist" | "AudioBook" => (170.0, 170.0),
        _ => (160.0, 240.0),
    }
}

/// An animated cover whose frames take more than this is decoded as it plays, not kept whole.
const ANIMATION_BYTES: u64 = 4 * 1024 * 1024;

/// The picture at `path`, decoded just big enough to fill `frame`: what's cropped is why its
/// own shape matters.
fn load(s: &App, path: &Path, frame: (f32, f32), scale: f32) -> Option<rune::Image> {
    let images = s.images.as_ref()?;
    let Some(shape) = s.artwork.shape(path) else {
        return Some(images.file(path, frame.0, scale));
    };
    let limits = ImageLimits::new().with_stream_animations_over(ANIMATION_BYTES);
    let side = longest_side(shape, frame);
    Some(images.file_scaled_with_limits(path, side, scale, limits))
}

fn poster(s: &App, item: &BaseItem, w: f32, h: f32, scale: f32, t: &Theme) -> El {
    let image = s.poster_path(item).and_then(|p| load(s, &p, (w, h), scale));
    // Keyed per item and size, as the same poster shows at several sizes.
    let key = format!("art/{}/{}x{}", item.id, w.round(), h.round());
    picture(image, s.poster_pending(item), &key, (w, h), &item.name, t)
}

/// A picture in a rounded frame: it fades in on a layer of its own when it first shows, breathes
/// while it's on its way (`pending`, or decoding), and is `name`'s initial when there's none.
fn picture(
    image: Option<rune::Image>,
    pending: bool,
    key: &str,
    (w, h): (f32, f32),
    name: &str,
    t: &Theme,
) -> El {
    let frame = el()
        .size(w, h)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(t.card)
        .center();
    match image {
        Some(img) if img.is_ready() && img.error().is_none() => frame.child(
            el().key(key.to_owned())
                .absolute(0.0, 0.0)
                .size(w, h)
                .pixels_fit(img.pixels(), SurfaceFit::Fill)
                .transition(Transition::opacity())
                .a11y_hidden(),
        ),
        // Decoding: the same breath as the loading grid. An invisible layer holds the picture,
        // which is what keeps the image (and its decode) alive until it can fade in.
        Some(img) if !img.is_ready() => frame.sequence(Sequence::new(&PULSE).repeating()).child(
            el().key(format!("{key}/loading"))
                .absolute(0.0, 0.0)
                .size(w, h)
                .opacity(0.0)
                .pixels_fit(img.pixels(), SurfaceFit::Fill)
                .a11y_hidden(),
        ),
        // Downloading: the same breath, until the file lands and decoding starts.
        None if pending => frame.sequence(Sequence::new(&PULSE).repeating()),
        // No artwork, it failed, or it can't be fetched offline: the initial.
        _ => {
            let initial: String = name
                .chars()
                .next()
                .map_or_default(|c| c.to_uppercase().collect());
            frame.child(text(initial).font(HERO).color(t.text_secondary))
        }
    }
}

fn card(s: &App, item: &BaseItem, scale: f32, t: &Theme, dark: bool) -> El {
    card_keyed(s, item, card_key(s, item), false, scale, t, dark)
}

/// A "Continue watching" card: keyed apart from the item's other cards (it can show in
/// "Downloaded" on the same page), with a bar for how far in it is, and playing on from there
/// when pressed.
fn resume_card(s: &App, item: &BaseItem, scale: f32, t: &Theme, dark: bool) -> El {
    card_keyed(s, item, resume_key(s, item), true, scale, t, dark)
}

fn resume_key(s: &App, item: &BaseItem) -> String {
    format!("resume/{}", s.key_of(item).file_stem())
}

/// A card keyed `key`, which opens its item's page; with `resume`, it plays the item on from
/// where it was left instead, with a bar along its artwork's foot for how far in it is. A download
/// running shows its progress there instead.
fn card_keyed(
    s: &App,
    item: &BaseItem,
    key: String,
    resume: bool,
    scale: f32,
    t: &Theme,
    dark: bool,
) -> El {
    let watched = resume
        .then(|| details::progress(item, s.playable_download(item)).and_then(|p| p.fraction))
        .flatten();
    let (width, height) = poster_size(item);
    let downloaded = s.download_of(item).is_some();
    let mut art = poster(s, item, width, height, scale, t);
    if downloaded {
        art = art.child(
            el().absolute(width - 30.0, 6.0)
                .size(24.0, 24.0)
                .radius(12.0)
                .center()
                .fill(accent(dark))
                .a11y_hidden()
                .child(text("↓").font(type_::LABEL).color(Color::WHITE)),
        );
    }
    let job = s
        .jobs
        .get(&s.key_of(item))
        .filter(|j| j.is_running() && !j.queued);
    let bar = job.map(|j| j.fraction().unwrap_or(0.05)).or(watched);
    if let Some(fraction) = bar {
        art = art.child(
            el().absolute(0.0, height - 4.0)
                .size(width, 4.0)
                .fill(t.control_track)
                .a11y_hidden()
                .child(el().w_frac(fraction).h_full().fill(accent(dark))),
        );
    }
    let title = item.display_title();
    // Another server's download, among several servers' (on Home, or in an offline search).
    let elsewhere = (s.server_names.len() > 1 && !s.is_active_server(item))
        .then(|| s.server_name(&item.server_id).to_owned());
    let mut label = if downloaded {
        format!("{title}, downloaded")
    } else {
        title.clone()
    };
    if let Some(server) = &elsewhere {
        label = format!("{label} from {server}");
    }
    if resume {
        label = format!("Resume {label}");
    }
    if let Some(fraction) = watched.filter(|_| job.is_none()) {
        label = format!("{label}, {}% watched", (fraction * 100.0).round());
    }
    let mut card = col()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .focus_ring_radius(12.0)
        .w(width)
        .gap(6.0)
        .on_press({
            let item = item.clone();
            move |s: &mut App, tx: &mut Tx| {
                // A click focuses the card too: it's the one to come back to.
                s.nav.note_focus(tx);
                if resume {
                    // From where the card says, which the server just told: details kept from
                    // an earlier visit to its page may be older.
                    let at = details::resume_position(&item, s.playable_download(&item));
                    s.play_at(&item, at);
                } else {
                    s.open(&item);
                }
            }
        })
        .child(art)
        .child(
            text(title)
                .font(type_::TITLE)
                .color(t.text)
                .truncate()
                .w(width),
        );
    // Its own line, so a long subtitle can't clip it.
    for sub in item.subtitle().into_iter().chain(elsewhere) {
        card = card.child(
            text(sub)
                .font(type_::LABEL)
                .color(t.text_secondary)
                .truncate()
                .w(width),
        );
    }
    card
}

fn grid(children: impl IntoIterator<Item = El>) -> El {
    row().w_full().flex_wrap().gap(22.0).children(children)
}

/// A folder's cards. Only the rows in view (and a few either side) are built, so a library of
/// thousands costs what a screenful does. Their pictures go when they scroll away.
fn folder_grid(
    s: &App,
    parent: &BaseItem,
    folder: &Folder,
    scale: f32,
    t: &Theme,
    dark: bool,
) -> El {
    let Some(first) = folder.items.first() else {
        return el();
    };
    // Every row is as tall as its tallest card could be: a folder's items are of a kind, but some
    // may lack the line under the title.
    let size = poster_size(first);
    let mixed = folder.items.iter().any(|i| poster_size(i) != size);
    if mixed {
        return grid(folder.items.iter().map(|i| card(s, i, scale, t, dark)));
    }
    let (id, keys_id, theme) = (parent.id.clone(), parent.id.clone(), *t);
    row().key("folder/grid").w_full().gap(22.0).virtual_grid(
        folder.items.len(),
        (size.0, size.1 + CARD_TEXT_HEIGHT),
        move |s: &App, i| {
            listed(s, &keys_id, i)
                .map_or_else(|| format!("gone/{i}"), |item| card_key(s, item))
                .into()
        },
        move |s: &App, i| {
            listed(s, &id, i).map_or_else(el, |item| card(s, item, scale, &theme, dark))
        },
    )
}

/// A card's title and the line under it, with their gaps.
const CARD_TEXT_HEIGHT: f32 = 43.0;

/// The `i`th item listed in the folder `id`.
fn listed<'a>(s: &'a App, id: &str, i: usize) -> Option<&'a BaseItem> {
    match s.folders.get(id) {
        Some(Loadable::Ready(f)) => f.items.get(i),
        _ => None,
    }
}

/// Cards in one row that scrolls sideways (cast, "More like this").
/// A card's key: one per item, on every page that shows it.
fn card_key(s: &App, item: &BaseItem) -> String {
    format!("card/{}", s.key_of(item).file_stem())
}

/// A cast or crew member's key, by their place in the list (one person can hold two parts).
fn person_key(index: usize, person: &crate::jellyfin::Person) -> String {
    format!("person/{index}/{}", person.id)
}

fn strip(children: impl IntoIterator<Item = El>) -> El {
    el().w_full()
        .scroll_x()
        .scroll_edge_fade(24.0)
        .child(row().gap(22.0).items_start().children(children))
}

/// A slow breath for loading placeholders (held still under Reduce Motion).
static PULSE: [Beat; 3] = [
    Beat::new(0.0).opacity(0.55).easing(Easing::EASE_IN_OUT),
    Beat::new(0.8).opacity(1.0).easing(Easing::EASE_IN_OUT),
    Beat::new(1.6).opacity(0.55),
];

/// The size of the cards that will fill a folder, guessed from the folder: posters for movies
/// and shows, squares for music, wide thumbnails for a season's episodes.
fn expected_card(parent: &BaseItem) -> (f32, f32) {
    let shape = match (parent.kind.as_str(), parent.collection_type.as_deref()) {
        ("Season", _) => "Episode",
        ("MusicAlbum" | "MusicArtist", _) | (_, Some("music")) => "MusicAlbum",
        (_, Some("homevideos" | "musicvideos")) => "Video",
        _ => "Movie",
    };
    poster_size(&BaseItem {
        kind: shape.to_owned(),
        ..BaseItem::default()
    })
}

/// Placeholder cards shaped like the ones on their way, breathing in a ripple across the grid.
/// They show only once loading has taken a moment, so a quick load doesn't flash them.
fn skeleton_grid(key: &str, size: (f32, f32), count: usize, t: &Theme) -> El {
    loading(grid(skeleton_cards(key, size, count, t)), key)
}

/// [`skeleton_grid`] in a single row, for a strip of cards still loading.
fn skeleton_strip(key: &str, size: (f32, f32), count: usize, t: &Theme) -> El {
    loading(strip(skeleton_cards(key, size, count, t)), key)
}

fn skeleton_cards(
    key: &str,
    (width, height): (f32, f32),
    count: usize,
    t: &Theme,
) -> impl Iterator<Item = El> {
    let block = |w: f32, h: f32| el().size(w, h).radius(6.0).fill(t.card);
    (0..count).map(move |i| {
        col()
            .key(format!("{key}/{i}"))
            .w(width)
            .gap(8.0)
            .a11y_hidden()
            .sequence(Sequence::new(&PULSE).repeating().delay(i as f64 * 0.09))
            .child(el().size(width, height).radius(8.0).fill(t.card))
            .child(block(width * 0.75, 12.0))
            .child(block(width * 0.4, 10.0))
    })
}

/// Placeholders, announced as loading, that fade in after a moment (a quick load never shows
/// them).
fn loading(placeholders: El, key: &str) -> El {
    placeholders
        .key(key.to_owned())
        .role("status")
        .label("Loading")
        .transition(Transition::opacity())
        .enter_delay(0.25)
}

fn section(title: &str, t: &Theme) -> El {
    text(title.to_owned())
        .font(HEADING)
        .color(t.text)
        .role("heading")
}

/// The page showing, in its scroll view.
fn scroll_page(s: &App, content: El) -> El {
    page_view(
        s,
        col()
            .key(nav::page_key(s.page()))
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(content.w_full().padding(28.0).gap(26.0)),
    )
}

/// The page showing's scroll `view`, put back where it was left as it appears (see
/// [`nav::page_view`]): once its list is there, for a library still being listed.
fn page_view(s: &App, view: El) -> El {
    nav::page_view(
        view,
        &s.nav,
        listing(s),
        |s: &mut App| &mut s.nav,
        |s: &mut App, tx: &mut Tx| {
            let menu_open = s.menu.is_some();
            s.nav.arrive(tx, !menu_open);
        },
    )
}

/// Whether the library showing is waiting for its list from the server.
fn listing(s: &App) -> bool {
    matches!(s.page(), Page::Folder(parent)
        if s.is_online() && matches!(s.folders.get(&parent.id), None | Some(Loadable::Loading)))
}

/// "Quick Connect code 1 2 3 4 5 6": spaced so a screen reader reads digits, not a number.
fn spelled_code(code: &str) -> String {
    let digits: Vec<String> = code.chars().map(String::from).collect();
    format!("Quick Connect code {}", digits.join(" "))
}

// --- Sign in -------------------------------------------------------------------------------------

fn sign_in_view(s: &App, t: &Theme, dark: bool, insets: ChromeInsets) -> El {
    let mut card = col()
        .key("signin")
        .w(400.0)
        .padding(28.0)
        .gap(16.0)
        .radius(14.0)
        .fill(t.card)
        .border(1.0, t.card_border);
    card = card.child(text("Jellocal").font(HERO).color(t.text).role("heading"));
    match &s.sign_in {
        SignIn::Server { checking, error } => {
            card = card
                .child(
                    text(if s.adding_server {
                        "Sign in to another Jellyfin server with Quick Connect. You stay signed \
                         in to the others."
                    } else {
                        "Sign in to your Jellyfin server with Quick Connect."
                    })
                    .font(type_::BODY)
                    .color(t.text_secondary)
                    .wrap(),
                )
                .child({
                    let mut field = TextField::new("Server address", &s.server_input)
                        .placeholder("https://jellyfin.example.com")
                        .on_edit(|s: &mut App| &mut s.server_input)
                        .on_submit(|s: &mut App, _: &mut Tx| s.submit_server());
                    if let Some(e) = error {
                        field = field.error(e.clone());
                    }
                    // Up and Down go on to the buttons, as a controller has no Tab.
                    leave_on_arrows::<App>(
                        field.build(kit(dark)).key("server-url"),
                        "server-url",
                        "Server address",
                    )
                    .w_full()
                });
            let mut actions = row().w_full().gap(10.0).items_center();
            if s.adding_server {
                actions = actions.child(
                    button("add-cancel", "Cancel", t, false, dark)
                        .on_press(|s: &mut App| s.cancel_add_server()),
                );
            } else if !s.downloads.items.is_empty() || !s.jobs.is_empty() {
                actions = actions.child(
                    button(
                        "offline",
                        &format!("Downloads ({})", s.downloads.items.len() + s.jobs.len()),
                        t,
                        false,
                        dark,
                    )
                    .on_press(|s: &mut App| {
                        s.browse_offline = true;
                        s.nav = Nav::new(Page::Downloads);
                    }),
                );
            }
            actions = actions.child(spacer());
            actions = if *checking {
                actions.child(waiting("Connecting…", t, dark))
            } else {
                actions.child(
                    button("connect", "Continue", t, true, dark)
                        .on_press(|s: &mut App| s.submit_server()),
                )
            };
            card = card.child(actions);
        }
        SignIn::Code {
            server_name,
            code,
            error,
            ..
        } => {
            card = card
                .child(
                    text(format!("Connecting to {server_name}"))
                        .font(type_::TITLE)
                        .color(t.text),
                )
                .child(
                    text(QC_HOW_TO)
                        .font(type_::BODY)
                        .color(t.text_secondary)
                        .wrap(),
                )
                .child(
                    el().key("qc-code")
                        .w_full()
                        .py(14.0)
                        .center()
                        .radius(10.0)
                        .fill(t.bg)
                        .role("status")
                        .label(spelled_code(code))
                        .child(text(code.clone()).font(CODE.mono()).color(t.text)),
                );
            card = match error {
                Some(e) => card.child(
                    text(e.clone())
                        .font(type_::BODY)
                        .color(danger(dark))
                        .wrap()
                        .role("alert"),
                ),
                None => card.child(waiting("Waiting for approval…", t, dark)),
            };
            card = card.child(
                row()
                    .w_full()
                    .gap(10.0)
                    .child(button("qc-copy", "Copy code", t, false, dark).on_press(
                        |s: &mut App, tx: &mut Tx| {
                            copy_code(s, tx);
                        },
                    ))
                    .child(spacer())
                    .child(
                        button("qc-cancel", "Back", t, false, dark)
                            .on_press(|s: &mut App| s.cancel_quick_connect()),
                    ),
            );
        }
    }
    let mut page = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .gap(16.0)
        .child(card);
    if let Some(control) = update_control(s, t, dark) {
        page = page.child(control);
    }
    // An empty band, so the window drags by its top and its controls sit where they do elsewhere.
    let band = titlebar(insets, t.bg)
        .key("signin/titlebar")
        .build(kit(dark));
    col()
        .w_full()
        .h_full()
        .directional_focus()
        .child(band)
        .child(page)
}

// --- Shell: header + pages -----------------------------------------------------------------------

fn shell(s: &App, t: &Theme, dark: bool, scale: f32, insets: ChromeInsets, width: f32) -> El {
    let page = match s.page() {
        Page::Home => home(s, t, dark, scale),
        Page::Folder(item) => folder(s, item, t, dark, scale),
        Page::Detail(item) => detail(s, item, t, dark, scale),
        Page::Downloads => downloads_page(s, t, dark, scale),
        Page::Settings => settings_page(s, t, dark),
        Page::Search => search_page(s, t, dark, scale),
    };
    // Arrows (and a controller's d-pad) move focus to the nearest control their way, across the
    // header and the page. Each key notes where focus is, to bring it back with the page.
    col()
        .w_full()
        .h_full()
        .directional_focus()
        .on_key_preview(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            // Only a key that moves or presses: one that does nothing here (a bumper's Shift+→)
            // leaves where focus was, and a page waiting for its list, as they were.
            if nav::moves(ev) {
                s.nav.note_focus(tx);
            }
            false
        })
        .child(header(s, t, dark, insets, width))
        .child(el().w_full().h(1.0).fill(t.separator))
        .child(page)
}

fn page_title(s: &App) -> String {
    match s.page() {
        Page::Home => s
            .session
            .as_ref()
            .map(|x| x.server_name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Jellocal".into()),
        Page::Folder(i) | Page::Detail(i) => i.name.clone(),
        Page::Downloads => "Downloads".into(),
        Page::Settings => "Settings".into(),
        Page::Search => "Search".into(),
    }
}

fn header(s: &App, t: &Theme, dark: bool, insets: ChromeInsets, width: f32) -> El {
    let mut bar = titlebar(insets, t.bg).key("header");
    let settings = s.page() == &Page::Settings;
    if settings {
        // Follow the centered column while always leaving room for native window controls.
        let margin = ((width - SETTINGS_WIDTH) / 2.0).max(28.0);
        bar = bar
            .leading_padding((margin - insets.leading - 34.0).max(20.0))
            .trailing_padding((margin - insets.trailing).max(20.0));
    }
    let nav_button = |key: &'static str, label: &str| {
        if settings {
            settings_button(key, label, t, dark)
        } else {
            button(key, label, t, false, dark)
        }
    };
    if s.nav.len() > 1 {
        bar = bar.leading(
            IconButton::new(&rune_kit::glyphs::CHEVRON_LEFT)
                .variant(IconButtonVariant::Ghost)
                .label("Back")
                .on_press(|s: &mut App| s.back())
                .build(kit(dark))
                .key("back"),
        );
        if s.nav.len() > 2 {
            bar = bar.leading(nav_button("home", "Home").on_press(|s: &mut App| s.go_home()));
        }
    }

    let mut right = row().gap(10.0).items_center();
    // The server menu sits with the title, which gives way first when the window is narrow. On
    // Home, whose title is the server's name, it is the title.
    let title = text(page_title(s))
        .font(HEADING)
        .color(t.text)
        .truncate()
        .role("heading");
    let tabs = match (&s.session, s.page()) {
        (None, _) | (_, Page::Settings) => title,
        (Some(_), Page::Home) => server_switcher(s, t.text, t, dark),
        (Some(_), _) => row()
            .gap(10.0)
            .items_center()
            .shrink()
            .min_w(0.0)
            .child(title.shrink().min_w(0.0))
            .child(server_switcher(s, t.text_secondary, t, dark)),
    };
    let bar = bar.tabs(tabs);
    match (&s.connection, s.session.is_some()) {
        (_, false) => {
            right = right.child(button("signin", "Sign in", t, true, dark).on_press(
                |s: &mut App| {
                    s.browse_offline = false;
                    s.nav = Nav::new(Page::Home);
                },
            ));
        }
        (Connection::Online, true) => {
            right = right.child(connection_pill("Online", t, dark));
        }
        (Connection::Checking, true) => {
            right = right.child(pill("Connecting…", t.text_secondary, t));
        }
        (Connection::Offline(why), true) => {
            right = right
                .child(pill("Offline", tok::accent(3, dark), t).a11y_value(why.clone()))
                .child(nav_button("retry", "Retry").on_press(|s: &mut App| s.refresh()));
        }
    }
    if s.update_track() == Track::Nightly {
        right = right.child(pill("Nightly", accent(dark), t));
    }
    if let Some(control) = update_control(s, t, dark) {
        right = right.child(control);
    }
    if s.page() != &Page::Search {
        right = right.child(
            nav_button("search", "Search").on_press(|s: &mut App, tx: &mut Tx| {
                s.nav.note_focus(tx);
                s.open_search(tx);
            }),
        );
    }
    let active = s
        .jobs
        .values()
        .filter(|j| j.is_running() && !j.queued)
        .count();
    let queued = s.jobs.values().filter(|j| j.queued).count();
    let dl_label = if queued > 0 {
        format!("Downloads · {active} active · {queued} queued")
    } else if active > 0 {
        format!("Downloads · {active} active")
    } else {
        format!("Downloads ({})", s.downloads.items.len())
    };
    right = right.child(
        nav_button("downloads", &dl_label).on_press(|s: &mut App, tx: &mut Tx| {
            s.nav.note_focus(tx);
            s.open_downloads();
        }),
    );
    if !settings {
        right = right.child(button("settings", "Settings", t, false, dark).on_press(
            |s: &mut App, tx: &mut Tx| {
                s.nav.note_focus(tx);
                s.open_settings();
            },
        ));
    }
    bar.trailing(right).build(kit(dark))
}

/// The header's server menu: the server in use, the others to switch to, and a way to add one.
fn server_switcher(s: &App, ink: Color, t: &Theme, dark: bool) -> El {
    let k = kit(dark);
    let open = s.menu == Some(Menu::Servers);
    let current = s
        .session
        .as_ref()
        .map_or("", |x| s.server_name(&x.server_id));
    // Set like the title, and cut short like it when the window is narrow, before the header's
    // buttons are; the menu shows every name whole.
    let trigger = row()
        .key("servers")
        .shrink()
        .min_w(0.0)
        .gap(6.0)
        .px(6.0)
        .py(4.0)
        .radius(8.0)
        .items_center()
        .role("button")
        .label(format!("Server: {current}. Switch server"))
        .expanded(open)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .hover_fill(t.hover)
        .on_press(|s: &mut App| s.toggle_menu(Menu::Servers))
        .child(
            text(current.to_owned())
                .font(HEADING)
                .color(ink)
                .truncate()
                .shrink()
                .min_w(0.0),
        )
        .child(text("▾").font(type_::LABEL).color(t.text_secondary));
    let mut menu = KitMenu::new("servers/menu")
        .label("Servers")
        .trigger(trigger)
        .open(open)
        .placement(Placement::BottomStart)
        .min_width(240.0)
        .on_close(|s: &mut App| s.menu = None);
    for session in &s.sessions {
        let id = session.server_id.clone();
        menu = menu.item(
            MenuItem::new(s.server_name(&session.server_id))
                .key(format!("servers/{id}"))
                .shortcut(session.user_name.clone())
                .checked(id == s.active_server_id())
                .on_select(move |s: &mut App| s.switch_server(&id)),
        );
    }
    menu = menu
        .separator()
        .item(
            MenuItem::new("Add server…")
                .key("servers/add")
                .on_select(|s: &mut App| s.add_server()),
        )
        .item(
            MenuItem::new("Manage servers…")
                .key("servers/manage")
                .on_select(|s: &mut App| {
                    s.menu = None;
                    s.open_settings();
                }),
        );
    // The menu's anchor gives way with the trigger inside it.
    with_layer(|layer| menu.build(k, layer)).shrink().min_w(0.0)
}

/// The header's update button: it opens the update dialog, shows the download's progress, or
/// restarts, depending on where it's at.
fn update_control(s: &App, t: &Theme, dark: bool) -> Option<El> {
    let u = &s.updater;
    let version = u.latest()?;
    match &u.phase {
        UpdatePhase::Available | UpdatePhase::InstallFailed(_) => Some(
            button("update", &format!("{version} available"), t, true, dark)
                .on_press(|s: &mut App| s.updater.dialog = true),
        ),
        UpdatePhase::Downloading(percent) => {
            let label = percent.map_or_else(
                || format!("Downloading {version}…"),
                |p| format!("Downloading {version}… {p}%"),
            );
            Some(pill(&label, accent(dark), t))
        }
        UpdatePhase::Ready => Some(
            button(
                "update-restart",
                &format!("Restart for {version}"),
                t,
                true,
                dark,
            )
            .on_press(|s: &mut App, tx: &mut Tx| s.restart_for_update(tx)),
        ),
        _ => None,
    }
}

fn connection_pill(label: &str, t: &Theme, dark: bool) -> El {
    let green = tok::accent(4, dark);
    pill(label, green, t).fill(green.alpha(if dark { 0.14 } else { 0.10 }))
}

fn pill(label: &str, dot: Color, t: &Theme) -> El {
    row()
        .role("status")
        .label(label.to_owned())
        .gap(6.0)
        .items_center()
        .px(10.0)
        .h(26.0)
        .radius(13.0)
        .fill(t.control_off)
        .child(el().size(8.0, 8.0).radius(4.0).fill(dot).a11y_hidden())
        .child(text(label.to_owned()).font(type_::LABEL).color(t.text))
}

fn home(s: &App, t: &Theme, dark: bool, scale: f32) -> El {
    let mut content = col();
    if let Connection::Offline(_) = s.connection {
        content = content.child(
            row()
                .key("offline-banner")
                .w_full()
                .padding(16.0)
                .gap(12.0)
                .items_center()
                .radius(10.0)
                .fill(t.card)
                .border(1.0, t.card_border)
                .child(
                    col()
                        .grow(1.0)
                        .gap(4.0)
                        .child(text("You're offline").font(type_::TITLE).color(t.text))
                        .child(
                            text(OFFLINE_BODY)
                                .font(type_::BODY)
                                .color(t.text_secondary)
                                .wrap(),
                        ),
                )
                .child(
                    button("banner-retry", "Retry", t, true, dark)
                        .on_press(|s: &mut App| s.refresh()),
                ),
        );
    }
    if let Some(section) = continue_watching(s, t, dark, scale) {
        content = content.child(section);
    }
    match &s.libraries {
        Loadable::Ready(libs) => content = content.child(home_libraries(s, libs, t, dark, scale)),
        Loadable::Loading if s.session.is_some() => {
            content = content.child(section("Libraries", t)).child(skeleton_grid(
                "loading/libraries",
                (240.0, 135.0),
                4,
                t,
            ));
        }
        Loadable::Failed(e) if !matches!(s.connection, Connection::Offline(_)) => {
            content = content.child(text(e.clone()).font(type_::BODY).color(danger(dark)).wrap());
        }
        _ => {}
    }
    if !s.downloads.items.is_empty() {
        content = content
            .child(
                row()
                    .w_full()
                    .items_center()
                    .child(section("Downloaded", t))
                    .child(spacer())
                    .child(button("see-downloads", "See all", t, false, dark).on_press(
                        |s: &mut App, tx: &mut Tx| {
                            s.nav.note_focus(tx);
                            s.open_downloads();
                        },
                    )),
            )
            .child(grid(recent_downloads(s).into_iter().map(|item| {
                with_card_menu(card(s, item, scale, t, dark), s, item, false)
            })));
    }
    card_menu(s, dark);
    scroll_page(s, content)
}

/// Home's "Downloaded": the latest downloads.
fn recent_downloads(s: &App) -> Vec<&BaseItem> {
    let mut recent: Vec<_> = s.downloads.items.values().collect();
    recent.sort_by_key(|r| std::cmp::Reverse(r.completed_at));
    recent.into_iter().take(12).map(|r| &r.item).collect()
}

/// Opens `item`'s menu from its `card` on Home, by a right-click or the Menu key; `resume` for a
/// "Continue watching" card.
fn with_card_menu(card: El, s: &App, item: &BaseItem, resume: bool) -> El {
    let key = if resume {
        resume_key(s, item)
    } else {
        card_key(s, item)
    };
    let item = item.clone();
    card.on_secondary_press(move |s: &mut App, point, _| {
        s.menu = Some(Menu::Card {
            card: key.clone(),
            item: Box::new(item.clone()),
            resume,
            point,
        });
    })
}

/// The keys of Home's movie, episode and song cards, in order.
fn item_cards(s: &App) -> Vec<String> {
    let resume = s.continue_watching().unwrap_or_default();
    resume
        .iter()
        .map(|i| resume_key(s, i))
        .chain(recent_downloads(s).into_iter().map(|i| card_key(s, i)))
        .collect()
}

/// A choice in the menu of Home's `card`: does `act`, and when that takes the card away, moves
/// focus to the one after it (or before, for the last).
fn card_action(
    label: impl Into<String>,
    key: &str,
    card: &str,
    act: impl Fn(&mut App) + 'static,
) -> MenuItem {
    let card = card.to_owned();
    MenuItem::new(label)
        .key(format!("card-menu/{key}"))
        .on_select_tx(move |s: &mut App, tx| {
            s.menu = None;
            // Where to come back to, if this leaves Home.
            s.nav.note_control(&card);
            let before = item_cards(s);
            act(s);
            let after = item_cards(s);
            if after.contains(&card) {
                return;
            }
            let at = before.iter().position(|k| *k == card).unwrap_or(0);
            let (earlier, later) = before.split_at(at);
            if let Some(next) = later
                .iter()
                .chain(earlier.iter().rev())
                .find(|k| after.contains(k))
            {
                tx.focus_when_shown(next.clone(), tx.focus_visible());
            }
        })
}

/// The open context menu of one of Home's movie, episode or song cards. Drawn apart from its
/// card, which a refresh may take away while the menu is open.
fn card_menu(s: &App, dark: bool) {
    let Some(Menu::Card {
        card,
        item,
        resume,
        point,
    }) = &s.menu
    else {
        return;
    };
    // As pressing each card would play or open it.
    let item = if *resume {
        (**item).clone()
    } else {
        s.best_item(item)
    };
    let mut menu = KitMenu::new("home/card-menu")
        .label(item.display_title())
        .at(point.x, point.y)
        .focus_return(card.clone())
        .open(true)
        .on_close(|s: &mut App| s.menu = None);

    if s.can_play_now(&item) {
        let at = details::resume_position(&item, s.playable_download(&item));
        let label = at.map_or_else(
            || "Play".to_owned(),
            |at| format!("Resume from {}", format_time(at)),
        );
        let it = item.clone();
        menu = menu.item(card_action(label, "play", card, move |s| {
            s.play_at(&it, at);
        }));
        if at.is_some() {
            let it = item.clone();
            menu = menu.item(card_action(
                "Play from start",
                "play-start",
                card,
                move |s| {
                    s.play_at(&it, Some(0.0));
                },
            ));
        }
        menu = menu.separator();
    }

    let it = item.clone();
    menu = menu.item(card_action("Go to details", "details", card, move |s| {
        s.open(&it);
    }));
    if let Some(series) = series_of(&item).filter(|_| s.is_online() && s.is_active_server(&item)) {
        menu = menu.item(card_action("Go to series", "series", card, move |s| {
            s.open(&series);
        }));
    }

    if s.can_mark(&item) {
        let watched = s.is_watched(&item);
        let label = match (item.is_audio(), watched) {
            (false, false) => "Mark as watched",
            (false, true) => "Mark as unwatched",
            (true, false) => "Mark as played",
            (true, true) => "Mark as unplayed",
        };
        let it = item.clone();
        menu = menu
            .separator()
            .item(card_action(label, "watched", card, move |s| {
                s.set_watched(&it, !watched);
            }));
        if *resume {
            let it = item.clone();
            menu = menu.item(
                card_action("Remove from Continue watching", "forget", card, move |s| {
                    s.set_watched(&it, watched);
                })
                .description("Clears your place on every device"),
            );
        }
    }

    let downloads = download_actions(s, &item, card);
    if !downloads.is_empty() {
        menu = menu.separator();
        for action in downloads {
            menu = menu.item(action);
        }
    }
    with_layer(|layer| menu.build_overlay(kit(dark), layer));
}

/// The series `item`, an episode, is from: enough of it to open its page, which fetches the rest.
fn series_of(item: &BaseItem) -> Option<BaseItem> {
    let id = item.series_id.clone().filter(|_| item.kind == "Episode")?;
    Some(BaseItem {
        id,
        server_id: item.server_id.clone(),
        name: item.series_name.clone().unwrap_or_default(),
        kind: "Series".to_owned(),
        is_folder: true,
        ..BaseItem::default()
    })
}

/// What the menu of Home's `card` offers for `item`'s download, as its page does (see
/// [`download_control`]).
fn download_actions(s: &App, item: &BaseItem, card: &str) -> Vec<MenuItem> {
    let key = s.key_of(item);
    if s.downloads.get(&key).is_some() {
        return vec![
            card_action("Remove download", "dl-delete", card, move |s| {
                s.delete_download(&key);
            })
            .danger(true),
        ];
    }
    let it = item.clone();
    if let Some(job) = s.jobs.get(&key) {
        if job.is_running() {
            return vec![card_action(
                "Cancel download",
                "dl-cancel",
                card,
                move |s| {
                    s.cancel_download(&key);
                },
            )];
        }
        let mut actions = Vec::new();
        if s.is_active_server(item) {
            actions.push(card_action("Retry download", "dl-retry", card, move |s| {
                s.start_download(&it);
            }));
        }
        actions.push(card_action(
            "Remove failed download",
            "dl-discard",
            card,
            move |s| s.cancel_download(&key),
        ));
        return actions;
    }
    if !s.is_online() || !s.is_active_server(item) || !s.can_download() {
        return Vec::new();
    }
    vec![card_action("Download", "dl-start", card, move |s| {
        s.start_download(&it);
    })]
}

/// The switch reveals hidden cards in their original places so they can be opened or restored.
fn home_libraries(s: &App, libraries: &[BaseItem], t: &Theme, dark: bool, scale: f32) -> El {
    let home = s.home_libraries.as_ref();
    let hidden = |library: &BaseItem| home.is_some_and(|h| !h.selected.contains(&library.id));
    let show_all = home.is_some_and(|h| h.show_all);
    let mut heading = row().w_full().items_center().child(section("Libraries", t));
    // The choice also applies to libraries the server adds after this page loads.
    if home.is_some() && !libraries.is_empty() {
        heading = heading.child(spacer()).child(
            Switch::new(show_all)
                .label("Show all")
                .on_toggle(move |s: &mut App| s.set_show_all_libraries(!show_all))
                .build(kit(dark))
                .key("home/show-all"),
        );
    }
    let mut cards = libraries
        .iter()
        .filter(|l| show_all || !hidden(l))
        .peekable();
    let body = if cards.peek().is_none() {
        text(if libraries.is_empty() {
            "Your account has no libraries."
        } else {
            "All libraries are hidden. Turn on Show all to see them."
        })
        .font(type_::BODY)
        .color(t.text_secondary)
    } else {
        grid(cards.map(|l| library_card(s, l, hidden(l), scale, t, dark)))
    };
    col().w_full().gap(26.0).child(heading).child(body)
}

fn library_card(
    s: &App,
    library: &BaseItem,
    hidden: bool,
    scale: f32,
    t: &Theme,
    dark: bool,
) -> El {
    let mut tile = card(s, library, scale, t, dark);
    if hidden {
        tile = tile.description("Hidden from Home").child(
            text("Hidden from Home")
                .font(type_::LABEL)
                .color(t.text_secondary),
        );
    }
    if let Some(Menu::Library { id, point }) = &s.menu
        && id == &library.id
    {
        let action = if hidden {
            "Show on Home"
        } else {
            "Hide from Home"
        };
        let id = id.clone();
        let menu = KitMenu::new("home/library-menu")
            .label(&library.name)
            .at(point.x, point.y)
            .focus_return(card_key(s, library))
            .open(true)
            .item(MenuItem::new(action).key("home/visibility").on_select_tx(
                move |s: &mut App, tx| {
                    s.set_library_visible(&id, hidden);
                    if !hidden {
                        tx.focus_when_shown("home/show-all", tx.focus_visible());
                    }
                },
            ))
            .on_close(|s: &mut App| s.menu = None);
        with_layer(|layer| menu.build_overlay(kit(dark), layer));
    }
    let id = library.id.clone();
    tile.on_secondary_press(move |s: &mut App, point, _| {
        s.menu = Some(Menu::Library {
            id: id.clone(),
            point,
        });
    })
}

/// Home's "Continue watching": a row of what's started and not finished, the latest first.
/// Placeholders while the server's list is on its way; nothing when there's nothing to resume.
fn continue_watching(s: &App, t: &Theme, dark: bool, scale: f32) -> Option<El> {
    let items = s.continue_watching();
    // Only once the libraries are there, so a first load shows one set of placeholders.
    let placeholders = items.is_none() && matches!(s.libraries, Loadable::Ready(_));
    // What the row draws: nothing, placeholders, or these cards. When that changed since Home
    // last drew (a watch, a deletion, going offline, all while another page showed), the rows
    // below have moved, so Home reveals its focused control rather than restoring its offset.
    let drawn = match &items {
        Some(items) => items
            .iter()
            .map(|i| resume_key(s, i))
            .collect::<Vec<_>>()
            .join(" "),
        None if placeholders => "loading".to_owned(),
        None => String::new(),
    };
    if *s.home_row.borrow() != drawn {
        s.home_row.replace(drawn);
        s.nav.relisted();
    }
    let body = match items {
        None if placeholders => skeleton_strip("loading/resume", (240.0, 135.0), 4, t),
        None => return None,
        Some(items) if items.is_empty() => return None,
        Some(items) => nav::stop_at_ends(
            strip(
                items
                    .iter()
                    .map(|i| with_card_menu(resume_card(s, i, scale, t, dark), s, i, true)),
            ),
            items.first().map(|i| resume_key(s, i)),
            items.last().map(|i| resume_key(s, i)),
        ),
    };
    Some(
        col()
            .key("home/resume")
            .w_full()
            .gap(12.0)
            .child(section("Continue watching", t))
            .child(body),
    )
}

fn folder(s: &App, parent: &BaseItem, t: &Theme, dark: bool, scale: f32) -> El {
    let mut content = col();
    let library = Library::of(parent).filter(|_| s.is_online());
    let view = s.views.get(&parent.id).cloned().unwrap_or_default();
    if let Some(library) = library {
        content = content.child(folder_toolbar(s, parent, library, &view, t, dark));
    }
    match s.folders.get(&parent.id) {
        Some(Loadable::Ready(f)) => {
            if f.items.is_empty() && library.is_some() && !view.filters.is_empty() {
                content = content.child(
                    col()
                        .key("folder/no-matches")
                        .gap(12.0)
                        .child(
                            text("Nothing matches these filters.")
                                .font(type_::BODY)
                                .color(t.text_secondary),
                        )
                        .child(row().child(clear_filters_button(
                            "folder/empty/clear",
                            parent,
                            t,
                            dark,
                        ))),
                );
            } else if f.items.is_empty() {
                content = content.child(
                    text("Nothing here yet.")
                        .font(type_::BODY)
                        .color(t.text_secondary),
                );
            }
            content = content.child(folder_grid(s, parent, f, scale, t, dark));
            if f.has_more() {
                let p = parent.clone();
                let label = if f.loading_more {
                    "Loading more…".to_owned()
                } else {
                    format!("Load more ({} of {})", f.items.len(), f.total)
                };
                content = content.child(
                    button("load-more", &label, t, false, dark)
                        .on_press(move |s: &mut App| s.load_more(&p)),
                );
            }
        }
        Some(Loadable::Failed(e)) => {
            let msg = if matches!(s.connection, Connection::Offline(_)) {
                "This library isn't available offline. Your downloads are under Downloads."
                    .to_owned()
            } else {
                e.clone()
            };
            let p = parent.clone();
            content = content
                .child(text(msg).font(type_::BODY).color(t.text_secondary).wrap())
                .child(button("folder-retry", "Retry", t, false, dark).on_press(
                    move |s: &mut App| {
                        if s.is_online() {
                            s.load_folder(&p);
                        } else {
                            s.refresh();
                        }
                    },
                ));
        }
        _ if !s.is_online() => {
            content = content.child(
                text("This library isn't available offline.")
                    .font(type_::BODY)
                    .color(t.text_secondary),
            );
        }
        _ => {
            content = content.child(skeleton_grid(
                "loading/folder",
                expected_card(parent),
                12,
                t,
            ));
        }
    }
    let key = format!("page/folder/{}", parent.id);
    if !crate::app::has_details_page(parent) {
        return scroll_page(s, content);
    }
    // A series, season, album or artist: a page about it, its list under its own heading.
    let item = s.best_item(parent);
    let mut below = Vec::new();
    if matches!(item.kind.as_str(), "Series" | "Season") {
        below.push(
            collection_download_control(s, &item, t, dark)
                .key("actions")
                .mt(6.0),
        );
    }
    let mut sections = vec![
        item_header(s, &item, below, t, scale),
        col()
            .key("item/children")
            .gap(12.0)
            .child(section(children_heading(&item), t))
            .child(content.w_full().gap(26.0)),
    ];
    sections.extend(cast_section(s, &item, t, scale));
    sections.extend(similar_section(s, &item, t, dark, scale));
    item_page(s, &key, &item, sections, t, scale)
}

/// What a series', season's, album's or artist's list is of.
fn children_heading(item: &BaseItem) -> &'static str {
    match item.kind.as_str() {
        "Series" => "Seasons",
        "Season" => "Episodes",
        "MusicAlbum" => "Tracks",
        "MusicArtist" => "Albums",
        _ => "Titles",
    }
}

/// How tall the backdrop behind the top of an item's page is.
const BACKDROP_HEIGHT: f32 = 440.0;
/// A cast or crew member's photo.
const PERSON_PHOTO: (f32, f32) = (110.0, 165.0);
const TAGLINE: TextStyle = TextStyle::new(15.0, 500.0).italic();

fn clear_filters_button(key: &str, library: &BaseItem, t: &Theme, dark: bool) -> El {
    let library = library.clone();
    button(key, "Clear filters", t, false, dark).on_press(move |s: &mut App, tx: &mut Tx| {
        s.menu = None;
        // Gone once the filters are: focus goes on to the Filter button.
        tx.focus("folder/filter", tx.focus_visible());
        s.change_view(&library, |v| v.filters = Filters::default());
    })
}

/// A library's sort and filter menus, a way to clear its filters, and how many items it lists.
fn folder_toolbar(
    s: &App,
    parent: &BaseItem,
    library: Library,
    view: &View,
    t: &Theme,
    dark: bool,
) -> El {
    let k = kit(dark);
    let mut bar = row()
        .key("folder/toolbar")
        .w_full()
        .gap(8.0)
        .items_center()
        .child(sort_menu(s, parent, library, view, k))
        .child(filter_menu(s, parent, library, view, k));
    if !view.filters.is_empty() {
        bar = bar.child(clear_filters_button(
            "folder/clear-filters",
            parent,
            t,
            dark,
        ));
    }
    if let Some(Loadable::Ready(f)) = s.folders.get(&parent.id) {
        let count = match f.total {
            1 => "1 item".to_owned(),
            n => format!("{n} items"),
        };
        bar = bar.child(spacer()).child(
            text(count)
                .font(type_::LABEL)
                .color(t.text_secondary)
                .role("status"),
        );
    }
    bar
}

/// The library's sort, and its direction when it has one.
fn sort_menu(s: &App, parent: &BaseItem, library: Library, view: &View, k: &Kit) -> El {
    let open = s.menu == Some(Menu::Sort);
    let direction = view
        .sort
        .directions()
        .map_or("", |(up, down)| if view.descending { down } else { up });
    let label = if direction.is_empty() {
        format!("Sort: {}", view.sort.label())
    } else {
        format!("Sort: {} · {direction}", view.sort.label())
    };
    let trigger = Button::new(label)
        .variant(ButtonVariant::Neutral)
        .build(k)
        .key("folder/sort")
        .on_press(|s: &mut App, tx: &mut Tx| {
            s.nav.note_focus(tx);
            s.toggle_menu(Menu::Sort);
        });
    let mut menu = KitMenu::new("folder/sort-menu")
        .label("Sort by")
        .trigger(trigger)
        .placement(Placement::BottomStart)
        .min_width(200.0)
        .open(open)
        .on_close(|s: &mut App| s.menu = None);
    for &sort in library.sorts() {
        let p = parent.clone();
        menu = menu.item(
            MenuItem::new(sort.label())
                .key(format!("folder/sort/{sort:?}"))
                .checked(view.sort == sort)
                .on_select(move |s: &mut App| {
                    s.menu = None;
                    s.change_view(&p, |v| v.choose_sort(sort));
                }),
        );
    }
    if let Some((up, down)) = view.sort.directions() {
        menu = menu.separator();
        for (label, descending) in [(up, false), (down, true)] {
            let p = parent.clone();
            menu = menu.item(
                MenuItem::new(label)
                    .key(format!("folder/order/{descending}"))
                    .checked(view.descending == descending)
                    .on_select(move |s: &mut App| {
                        s.menu = None;
                        s.change_view(&p, |v| v.descending = descending);
                    }),
            );
        }
    }
    with_layer(|layer| menu.build(k, layer))
}

/// The library's filters: its watched state and favourites, and the genres, years and ratings
/// the server says its items have, each a list beside the menu.
fn filter_menu(s: &App, parent: &BaseItem, library: Library, view: &View, k: &Kit) -> El {
    let open = s.menu == Some(Menu::Filter);
    let filters = &view.filters;
    let label = if filters.is_empty() {
        "Filter".to_owned()
    } else {
        format!("Filter · {}", filters.count())
    };
    let target = parent.clone();
    let trigger = Button::new(label)
        .variant(ButtonVariant::Neutral)
        .build(k)
        .key("folder/filter")
        .on_press(move |s: &mut App, tx: &mut Tx| {
            s.nav.note_focus(tx);
            s.toggle_filter_menu(&target);
        });
    let section = |name: &str, value: String, which: FilterSection, entries: Vec<MenuEntry>| {
        MenuItem::new(name)
            .key(format!("folder/filter/{}", name.to_lowercase()))
            .shortcut(value)
            .submenu(entries, open && s.filter_section == Some(which))
            .on_submenu(move |s: &mut App, show: bool| {
                if show {
                    s.filter_section = Some(which);
                } else if s.filter_section == Some(which) {
                    s.filter_section = None;
                }
            })
            .on_select(move |s: &mut App| s.filter_section = Some(which))
            .submenu_placement(Placement::RightStart)
            .submenu_min_width(180.0)
    };
    let mut menu = KitMenu::new("folder/filter-menu")
        .label("Filters")
        .trigger(trigger)
        .placement(Placement::BottomStart)
        .min_width(240.0)
        .open(open)
        .on_close(|s: &mut App| s.menu = None);
    if !library.statuses().is_empty() {
        let choices = std::iter::once(None).chain(library.statuses().iter().copied().map(Some));
        let entries = choices
            .map(|status| {
                let target = parent.clone();
                MenuEntry::item(
                    MenuItem::new(status.map_or("All", |st| st.label()))
                        .key(format!("folder/status/{status:?}"))
                        .checked(filters.status == status)
                        .on_select(move |s: &mut App| {
                            s.change_view(&target, |v| v.filters.status = status);
                        }),
                )
            })
            .collect();
        let value = filters.status.map_or("All", |st| st.label()).to_owned();
        menu = menu.item(section("Status", value, FilterSection::Status, entries));
    }
    let target = parent.clone();
    menu = menu.item(
        MenuItem::new("Favourites")
            .key("folder/filter/favorites")
            .checked(filters.favorites)
            .on_select(move |s: &mut App| {
                s.change_view(&target, |v| v.filters.favorites = !v.filters.favorites);
            }),
    );
    if !library.has_lists() {
        return finish_filter_menu(menu, parent, filters, k);
    }
    let options = s.filter_options.get(&parent.id);
    let offered = match options {
        Some(Loadable::Ready(opts)) => opts.clone(),
        _ => FilterOptions::default(),
    };
    let genres = filter_rows(parent, "genre", &offered.genres, &filters.genres, |f| {
        &mut f.genres
    });
    let mut years = filter_rows(parent, "year", &offered.years, &filters.years, |f| {
        &mut f.years
    });
    years.reverse(); // newest first
    let mut lists = vec![
        (
            "Genres",
            FilterSection::Genres,
            genres,
            picked(&filters.genres),
        ),
        ("Years", FilterSection::Years, years, picked(&filters.years)),
    ];
    if library.has_ratings() {
        let ratings = filter_rows(
            parent,
            "rating",
            &offered.official_ratings,
            &filters.ratings,
            |f| &mut f.ratings,
        );
        let value = picked(&filters.ratings);
        lists.push(("Parental rating", FilterSection::Ratings, ratings, value));
    }
    for (name, which, entries, value) in lists {
        if !entries.is_empty() {
            menu = menu.item(section(name, value, which, entries));
        }
    }
    let note = match options {
        Some(Loadable::Ready(_)) => None,
        Some(Loadable::Failed(_)) => Some("Couldn't load genres and years"),
        _ => Some("Loading genres and years…"),
    };
    if let Some(note) = note {
        menu = menu.item(MenuItem::new(note).key("folder/filter/note").disabled(true));
    }
    finish_filter_menu(menu, parent, filters, k)
}

/// The filter menu's way to clear its filters, when any are on, and the menu built.
fn finish_filter_menu(mut menu: KitMenu, parent: &BaseItem, filters: &Filters, k: &Kit) -> El {
    if !filters.is_empty() {
        let target = parent.clone();
        menu = menu.separator().item(
            MenuItem::new("Clear filters")
                .key("folder/filter/clear")
                .on_select(move |s: &mut App| {
                    s.menu = None;
                    s.change_view(&target, |v| v.filters = Filters::default());
                }),
        );
    }
    with_layer(|layer| menu.build(k, layer))
}

/// A filter list's rows: what the server offers, and anything picked it no longer lists (so it
/// can be unpicked). Each is a checkbox that adds its value to the set `field` picks out of the
/// filters, or takes it out.
fn filter_rows<T: Ord + Clone + ToString + 'static>(
    parent: &BaseItem,
    kind: &str,
    offered: &[T],
    chosen: &BTreeSet<T>,
    field: fn(&mut Filters) -> &mut BTreeSet<T>,
) -> Vec<MenuEntry> {
    let all: BTreeSet<&T> = offered.iter().chain(chosen).collect();
    all.into_iter()
        .map(|value| {
            let label = value.to_string();
            let target = parent.clone();
            let value = value.clone();
            MenuEntry::item(
                MenuItem::new(&label)
                    .key(format!("folder/{kind}/{label}"))
                    .checked(chosen.contains(&value))
                    .on_select(move |s: &mut App| {
                        let value = value.clone();
                        s.change_view(&target, move |v| {
                            let set = field(&mut v.filters);
                            if !set.remove(&value) {
                                set.insert(value);
                            }
                        });
                    }),
            )
        })
        .collect()
}

/// A filter list's value beside its name: "Any", the one picked, or how many.
fn picked<T: ToString>(chosen: &BTreeSet<T>) -> String {
    match chosen.len() {
        0 => "Any".to_owned(),
        1 => chosen.iter().map(ToString::to_string).collect(),
        n => format!("{n} picked"),
    }
}

/// The page of something that plays: its header with Play and Download, its file, its cast, and
/// what's like it.
fn detail(s: &App, item: &BaseItem, t: &Theme, dark: bool, scale: f32) -> El {
    let item = s.best_item(item);
    let resume = details::resume_position(&item, s.playable_download(&item));
    let play_label = resume.map_or_else(
        || "Play".to_owned(),
        |p| format!("Resume from {}", format_time(p)),
    );
    // Without a download, it streams from its own server, which has to be the one in use.
    // A download plays when its file is there (its drive plugged in); otherwise it streams,
    // from its own server, which has to be the one in use.
    let key = s.key_of(&item);
    let available = s.downloads.local_path(&s.paths, &key).is_some()
        || (s.is_online() && s.is_active_server(&item));
    // Streams open only from the server in use: another's copy of the item isn't starting.
    let opening = s.opening.as_deref() == Some(item.id.as_str()) && s.is_active_server(&item);
    let mut actions = row().gap(10.0).items_center().flex_wrap();
    if opening {
        actions = actions.child(waiting("Starting…", t, dark));
    } else if available {
        let it = item.clone();
        actions = actions.child(play_button("play", &play_label, dark).on_press(
            move |s: &mut App, tx: &mut Tx| {
                s.nav.note_focus(tx);
                s.play(&it);
            },
        ));
        if resume.is_some() {
            let it = item.clone();
            actions = actions.child(
                button("play-start", "Play from start", t, false, dark).on_press(
                    // Nothing is saved until it plays: where it gets to is, when it stops.
                    move |s: &mut App, tx: &mut Tx| {
                        s.nav.note_focus(tx);
                        s.play_at(&it, Some(0.0));
                    },
                ),
            );
        }
    }
    actions = actions.child(download_control(s, &item, t, dark));

    let mut below = Vec::new();
    // Why it can't play, on its own line: wrapped to the column, beside nothing it could push
    // out of the window.
    if !opening && !available {
        below.push(
            text(s.unavailable_reason(&item))
                .font(type_::BODY)
                .color(t.text_secondary)
                .wrap()
                .mt(6.0),
        );
    }
    below.push(actions.key("actions").mt(6.0));
    if let Some(job) = s.jobs.get(&key) {
        below.push(job_progress(job, dark));
    }

    let mut sections = vec![item_header(s, &item, below, t, scale)];
    sections.extend(file_section(s, &item, t));
    sections.extend(cast_section(s, &item, t, scale));
    sections.extend(similar_section(s, &item, t, dark, scale));
    item_page(
        s,
        &format!("page/detail/{}", item.id),
        &item,
        sections,
        t,
        scale,
    )
}

/// An item's page: its backdrop behind the top, edge to edge, under `sections`.
fn item_page(s: &App, key: &str, item: &BaseItem, sections: Vec<El>, t: &Theme, scale: f32) -> El {
    let backdrop = backdrop(s, item, t, scale);
    // With a backdrop, the header starts partway down it, over the scrim.
    let top = if backdrop.is_some() {
        BACKDROP_HEIGHT * 0.42
    } else {
        28.0
    };
    // Keyed down to each section, so a part arriving late (a tagline, a backdrop, a section in
    // place of its placeholder) doesn't move the focused control to another element.
    let body = col()
        .key("item/body")
        .w_full()
        .px(28.0)
        .pt(top)
        .pb(28.0)
        .gap(32.0)
        .children(sections);
    page_view(
        s,
        col()
            .key(key.to_owned())
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .scroll(ScrollSpec::default())
            .child(col().w_full().children(backdrop).child(body)),
    )
}

/// `item`'s backdrop (or its series'), fading into the page below. `None` when it has none, or
/// it isn't cached and can't be fetched: the page starts at the top then.
fn backdrop(s: &App, item: &BaseItem, t: &Theme, scale: f32) -> Option<El> {
    let (owner, tag) = item.backdrop()?;
    let art = Art::backdrop(owner, tag);
    let path = s.art_path(item, art);
    if path.is_none() && !s.art_pending(item, art) {
        return None;
    }
    let image = path.and_then(|p| s.images.as_ref().map(|c| c.file(p, 1600.0, scale)));
    if image.as_ref().is_some_and(|i| i.error().is_some()) {
        return None;
    }
    let key = format!("backdrop/{owner}/{tag}");
    let layer = || {
        el().absolute(0.0, 0.0)
            .w_full()
            .h(BACKDROP_HEIGHT)
            .a11y_hidden()
    };
    let mut band = layer().key(key.clone());
    // On its way, the space is kept, so the header doesn't jump down when it lands.
    if let Some(img) = image {
        band = band.child(if img.is_ready() {
            layer()
                .key(format!("{key}/image"))
                .pixels_fit(img.pixels(), SurfaceFit::Fill)
                .transition(Transition::opacity())
        } else {
            // Holds the image (and its decode) until it can fade in.
            layer()
                .key(format!("{key}/loading"))
                .opacity(0.0)
                .pixels_fit(img.pixels(), SurfaceFit::Fill)
        });
    }
    // A scrim from the page's colour, so the title and the text under it read over any picture.
    let scrim = [
        (0.0, t.bg.alpha(0.25)),
        (0.35, t.bg.alpha(0.45)),
        (0.7, t.bg.alpha(0.85)),
        (1.0, t.bg),
    ];
    Some(band.child(layer().linear_gradient(std::f32::consts::PI, scrim)))
}

/// The top of an item's page: poster, title, tagline, facts, where the user is in it, `below`
/// (actions), the overview and credits.
fn item_header(s: &App, item: &BaseItem, below: Vec<El>, t: &Theme, scale: f32) -> El {
    // Where it's at and when it would end, as playing it starts: from the download it plays.
    let plays_from = s.playable_download(item);
    let (pw, ph) = match poster_size(item) {
        (w, h) if w > h => (360.0, 202.5),
        (w, h) if (w - h).abs() < f32::EPSILON => (260.0, 260.0),
        _ => (240.0, 360.0),
    };
    let mut info = col()
        .key("item/info")
        .grow(1.0)
        .min_w(0.0)
        .gap(10.0)
        .max_w(760.0)
        .child(
            text(item.display_title())
                .font(HERO)
                .color(t.text)
                .wrap()
                .role("heading"),
        );
    if let Some(tagline) = item.tagline() {
        info = info.child(
            text(tagline.to_owned())
                .font(TAGLINE)
                .color(t.text_secondary)
                .wrap(),
        );
    }
    if let Some(sub) = item
        .series_name
        .clone()
        .or_else(|| item.album_artist.clone())
    {
        info = info.child(text(sub).font(type_::TITLE).color(t.text_secondary));
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    let mut facts = details::facts_line(item, plays_from, now);
    if let Some(rec) = s.download_of(item) {
        facts.push(format!("Downloaded · {}", format_bytes(rec.size)));
    }
    // Each fact on its own, so a narrow window wraps the line between them.
    let mut line = row().w_full().gap(12.0).items_center().flex_wrap();
    if let Some(rating) = item.official_rating.as_deref().filter(|r| !r.is_empty()) {
        line = line.child(badge(rating, t));
    }
    let last = facts.len().saturating_sub(1);
    line = line.children(facts.into_iter().enumerate().map(|(n, fact)| {
        let fact = if n < last {
            format!("{fact}  ·")
        } else {
            fact
        };
        text(fact).font(type_::LABEL).color(t.text_secondary)
    }));
    info = info.child(line);
    if let Some(progress) = details::progress(item, plays_from) {
        info = info.child(progress_line(&progress, t));
    }
    info = info.children(below);
    if let Some(o) = item.overview.as_deref().filter(|o| !o.is_empty()) {
        // Reachable from the keys, as the facts below it, when nothing follows it.
        info = info.child(
            text(o.to_owned())
                .key("item/overview")
                .focusable(true)
                .keyboard_focus_only()
                .focus_ring_radius(6.0)
                .font(OVERVIEW)
                .color(t.text)
                .wrap()
                .mt(8.0),
        );
    }
    let credits = details::credits(item);
    if !credits.is_empty() {
        info = info.child(facts_table("credits", &credits, t).mt(4.0));
    } else if s.details_pending(item) {
        info = info.child(skeleton_lines("loading/credits", 3, t).mt(4.0));
    }
    row()
        .key("item/header")
        .w_full()
        .gap(28.0)
        .items_start()
        .child(poster(s, item, pw, ph, scale, t))
        .child(info)
}

/// The age rating, in a small outlined box.
fn badge(label: &str, t: &Theme) -> El {
    el().px(6.0)
        .py(2.0)
        .radius(4.0)
        .border(1.0, t.text_secondary)
        .label(format!("Rated {label}"))
        .child(
            text(label.to_owned())
                .font(type_::LABEL)
                .color(t.text_secondary),
        )
}

/// "1h 7m left" with a bar showing how far in, or "Watched".
fn progress_line(progress: &details::Progress, t: &Theme) -> El {
    let mut line = row().gap(10.0).items_center();
    if let Some(fraction) = progress.fraction {
        line = line.child(
            el().w(160.0)
                .h(4.0)
                .radius(2.0)
                .fill(t.control_track)
                .a11y_hidden()
                .child(el().w_frac(fraction).h_full().radius(2.0).fill(t.text)),
        );
    }
    line.child(
        text(progress.label.clone())
            .font(type_::LABEL)
            .color(t.text_secondary),
    )
}

/// Rows of a heading and its value, the headings in a column of their own.
fn facts_table(key: &str, rows: &[(&'static str, String)], t: &Theme) -> El {
    col()
        .key(key.to_owned())
        .gap(6.0)
        // Each row takes focus from the keys (nothing to press), so the arrows step through a
        // table taller than the window, or one with nothing focusable after it.
        .children(rows.iter().enumerate().map(|(i, (heading, value))| {
            row()
                .key(format!("{key}/{i}"))
                .label(format!("{heading}: {value}"))
                .focusable(true)
                .keyboard_focus_only()
                .focus_ring_radius(6.0)
                .w_full()
                .gap(16.0)
                .items_start()
                .child(
                    text((*heading).to_owned())
                        .font(type_::LABEL)
                        .color(t.text_secondary)
                        .w(110.0),
                )
                .child(
                    text(value.clone())
                        .font(type_::BODY)
                        .color(t.text)
                        .wrap()
                        .grow(1.0)
                        .min_w(0.0),
                )
        }))
}

/// Lines of placeholder text, breathing, while details load.
fn skeleton_lines(key: &str, count: usize, t: &Theme) -> El {
    let lines = (0..count).map(|i| {
        el().key(format!("{key}/{i}"))
            .size(if i % 2 == 0 { 320.0 } else { 240.0 }, 12.0)
            .radius(6.0)
            .fill(t.card)
            .a11y_hidden()
            .sequence(Sequence::new(&PULSE).repeating().delay(i as f64 * 0.09))
    });
    loading(col().gap(10.0).children(lines), key)
}

/// What its file holds (the download's, when there is one).
fn file_section(s: &App, item: &BaseItem, t: &Theme) -> Option<El> {
    let record = s.download_of(item);
    let rows = details::file_info(item, record);
    let body = if !rows.is_empty() {
        facts_table("file", &rows, t)
    } else if s.details_pending(item) {
        skeleton_lines("loading/file", 3, t)
    } else {
        return None;
    };
    let title = if record.is_some() {
        "Downloaded file"
    } else {
        "Media info"
    };
    Some(
        col()
            .key("item/file")
            .gap(12.0)
            .child(section(title, t))
            .child(body),
    )
}

/// Cast and crew, with their photos, in a row that scrolls sideways.
fn cast_section(s: &App, item: &BaseItem, t: &Theme, scale: f32) -> Option<El> {
    let body = if !item.people.is_empty() {
        let key = |n: usize, p: &crate::jellyfin::Person| person_key(n, p);
        nav::stop_at_ends(
            strip(
                item.people
                    .iter()
                    .enumerate()
                    .map(|(n, p)| person_card(s, item, n, p, t, scale)),
            ),
            item.people.first().map(|p| key(0, p)),
            item.people.last().map(|p| key(item.people.len() - 1, p)),
        )
    } else if s.details_pending(item) {
        skeleton_strip("loading/cast", PERSON_PHOTO, 8, t)
    } else {
        return None;
    };
    Some(
        col()
            .key("item/cast")
            .gap(12.0)
            .child(section("Cast & crew", t))
            .child(body),
    )
}

/// Someone in the cast or crew: their photo, name and part. (Opening a person's own page is
/// left for later.)
fn person_card(
    s: &App,
    owner: &BaseItem,
    index: usize,
    person: &crate::jellyfin::Person,
    t: &Theme,
    scale: f32,
) -> El {
    let (w, h) = PERSON_PHOTO;
    let art = person
        .primary_image_tag
        .as_deref()
        .map(|tag| Art::primary(&person.id, tag));
    let image = art
        .and_then(|a| s.art_path(owner, a))
        .and_then(|p| load(s, &p, (w, h), scale));
    let pending = art.is_some_and(|a| s.art_pending(owner, a));
    let credit = person.credit();
    let label = credit
        .as_ref()
        .map_or_else(|| person.name.clone(), |c| format!("{}, {c}", person.name));
    let key = person_key(index, person);
    // Nothing to press, but the arrows reach it, so a row of them scrolls into view.
    let mut card = col()
        .key(key.clone())
        .w(w)
        .gap(4.0)
        .label(label)
        .focusable(true)
        .keyboard_focus_only()
        .focus_ring_radius(12.0)
        .child(picture(
            image,
            pending,
            &format!("{key}/photo"),
            (w, h),
            &person.name,
            t,
        ))
        .child(
            text(person.name.clone())
                .font(type_::TITLE)
                .color(t.text)
                .truncate()
                .w(w)
                .mt(2.0),
        );
    if let Some(credit) = credit {
        card = card.child(
            text(credit)
                .font(type_::LABEL)
                .color(t.text_secondary)
                .truncate()
                .w(w),
        );
    }
    card
}

/// "More like this": titles the server finds similar, while it's online.
fn similar_section(s: &App, item: &BaseItem, t: &Theme, dark: bool, scale: f32) -> Option<El> {
    let body = match s.similar_to(item)? {
        Loadable::Loading => skeleton_strip("loading/similar", (160.0, 240.0), 8, t),
        Loadable::Ready(items) if !items.is_empty() => nav::stop_at_ends(
            strip(items.iter().map(|i| card(s, i, scale, t, dark))),
            items.first().map(|i| card_key(s, i)),
            items.last().map(|i| card_key(s, i)),
        ),
        // None, or it couldn't be asked: the page is complete without it.
        Loadable::Ready(_) | Loadable::Failed(_) => return None,
    };
    Some(
        col()
            .key("item/similar")
            .gap(12.0)
            .child(section("More like this", t))
            .child(body),
    )
}

fn search_page(s: &App, t: &Theme, dark: bool, scale: f32) -> El {
    let placeholder = if s.is_online() {
        "Films, shows, episodes, music…"
    } else {
        "Search your downloads"
    };
    let field = TextField::new("Search", &s.search_input)
        .hide_label()
        .placeholder(placeholder)
        .on_edit(|s: &mut App| &mut s.search_input)
        .on_submit(|s: &mut App, _: &mut Tx| s.run_search())
        .build(kit(dark))
        .key("search-field");
    let bar = row()
        .w_full()
        .max_w(560.0)
        .gap(8.0)
        .items_center()
        .child(
            el().grow(1.0)
                .min_w(0.0)
                // Down goes on to the results.
                .child(leave_on_arrows::<App>(field, "search-field", "Search").w_full()),
        )
        .child(button("search-go", "Search", t, true, dark).on_press(|s: &mut App| s.run_search()));
    let mut content = col().child(bar);
    if let Some(search) = &s.search {
        match &search.results {
            Loadable::Loading => {
                content = content.child(skeleton_grid("loading/search", (160.0, 240.0), 8, t));
            }
            Loadable::Failed(e) => {
                content =
                    content.child(text(e.clone()).font(type_::BODY).color(danger(dark)).wrap());
            }
            Loadable::Ready(items) if items.is_empty() => {
                let msg = if search.offline {
                    format!("None of your downloads match “{}”.", search.term)
                } else {
                    format!("Nothing matches “{}”.", search.term)
                };
                content = content.child(text(msg).font(type_::BODY).color(t.text_secondary));
            }
            Loadable::Ready(items) => {
                if search.offline {
                    content = content.child(
                        text("You're offline, so only your downloads were searched.")
                            .font(type_::LABEL)
                            .color(t.text_secondary),
                    );
                }
                content = content.child(grid(items.iter().map(|i| card(s, i, scale, t, dark))));
            }
        }
    }
    scroll_page(s, content)
}

fn download_control(s: &App, item: &BaseItem, t: &Theme, dark: bool) -> El {
    let key = s.key_of(item);
    if s.downloads.get(&key).is_some() {
        return button("dl-delete", "Remove download", t, false, dark)
            .on_press(move |s: &mut App| s.delete_download(&key));
    }
    if let Some(job) = s.jobs.get(&key) {
        return if job.is_running() {
            button("dl-cancel", "Cancel download", t, false, dark)
                .on_press(move |s: &mut App| s.cancel_download(&key))
        } else {
            let mut controls = row().gap(6.0).items_center();
            // Another server's download retries once it's the one in use.
            if s.is_active_server(item) {
                let it = item.clone();
                controls = controls.child(
                    button("dl-retry", "Retry download", t, false, dark).on_press(
                        move |s: &mut App| {
                            s.start_download(&it);
                        },
                    ),
                );
            }
            controls.child(
                button("dl-discard", "Remove", t, false, dark)
                    .on_press(move |s: &mut App| s.cancel_download(&key)),
            )
        };
    }
    if !s.is_online() || !s.is_active_server(item) {
        return el();
    }
    if !s.can_download() {
        return text("Downloads are turned off for your account.")
            .font(type_::LABEL)
            .color(t.text_secondary);
    }
    let it = item.clone();
    let start = Button::new("Download")
        .icon(&icons::DOWNLOAD)
        .on_press(move |s: &mut App| s.start_download(&it))
        .build(kit(dark))
        .key("dl-start");
    if item.is_audio() {
        return start;
    }
    let mut controls = row()
        .gap(6.0)
        .items_center()
        .child(start)
        .child(quality_select(
            s,
            "dl-quality",
            Menu::DownloadQuality,
            kit(dark),
            SelectAppearance::Inline,
        ));
    let tracks = item
        .media_sources
        .first()
        .map_or_default(crate::jellyfin::audio::tracks);
    if tracks.len() > 1 {
        let it = item.clone();
        controls = controls.child(audio_select(
            s,
            "dl-audio",
            Menu::DownloadAudio,
            (&tracks, s.download_audio(item)),
            (kit(dark), Placement::BottomStart),
            move |s: &mut App, index| s.set_download_audio(&it, index),
        ));
    }
    controls
}

fn collection_download_control(s: &App, item: &BaseItem, t: &Theme, dark: bool) -> El {
    let (downloaded, running, failed) = s.collection_download_counts(item);
    let mut controls = row().gap(8.0).items_center().flex_wrap();
    let active_online = s.is_online() && s.is_active_server(item);
    if active_online && !s.can_download() {
        controls = controls.child(
            text("Downloads are turned off for your account.")
                .font(type_::LABEL)
                .color(t.text_secondary),
        );
    } else if active_online {
        if s.loading_episodes.contains_key(&s.key_of(item)) {
            controls = controls.child(waiting("Loading episodes…", t, dark));
        } else {
            let it = item.clone();
            let label = if item.kind == "Season" {
                "Download season"
            } else {
                "Download series"
            };
            controls = controls
                .child(
                    Button::new(label)
                        .icon(&icons::DOWNLOAD)
                        .on_press(move |s: &mut App| s.start_download(&it))
                        .build(kit(dark))
                        .key("dl-collection-start"),
                )
                .child(quality_select(
                    s,
                    "dl-quality",
                    Menu::DownloadQuality,
                    kit(dark),
                    SelectAppearance::Inline,
                ));
        }
    }
    if running > 0 {
        controls = controls.child(
            text(format!("{running} pending"))
                .font(type_::LABEL)
                .color(t.text_secondary),
        );
    }
    if failed > 0 {
        controls = controls.child(
            text(format!("{failed} failed"))
                .font(type_::LABEL)
                .color(danger(dark)),
        );
    }
    if running + failed > 0 || s.listing_includes(item) {
        let it = item.clone();
        let cancel_label = if running + failed <= 1 {
            "Cancel download"
        } else {
            "Cancel downloads"
        };
        controls = controls.child(
            button("dl-collection-cancel", cancel_label, t, false, dark)
                .on_press(move |s: &mut App| s.cancel_collection_download(&it)),
        );
    }
    if downloaded > 0 {
        controls = controls.child(
            text(format!("{downloaded} downloaded"))
                .font(type_::LABEL)
                .color(t.text_secondary),
        );
    }
    controls
}

fn job_progress(job: &crate::downloads::Job, dark: bool) -> El {
    if let Some(e) = &job.error {
        return text(format!("Download failed: {e}"))
            .font(type_::BODY)
            .color(danger(dark))
            .wrap()
            .role("alert");
    }
    let at = if job.quality == Quality::Original {
        String::new()
    } else {
        format!(" at {}", job.quality.label())
    };
    if job.queued {
        return text(format!("Queued{at}"))
            .font(type_::LABEL)
            .color(tok::theme(dark).text_secondary);
    }
    let label = match job.total {
        Some(total) => format!(
            "Downloading{at} · {} of {}",
            format_bytes(job.done),
            format_bytes(total)
        ),
        None if job.done == 0 => "Preparing download…".to_owned(),
        None => format!(
            "Downloading{at} (converting on the server) · {}",
            format_bytes(job.done)
        ),
    };
    col()
        .w_full()
        .max_w(420.0)
        .child(Progress::new(job.fraction()).label(label).build(kit(dark)))
}

fn downloads_page(s: &App, t: &Theme, dark: bool, scale: f32) -> El {
    let mut content = col();
    // With more than one server known, each download says which it's from.
    let several_servers = s.server_names.len() > 1;
    if !s.jobs.is_empty() {
        content = content.child(section("In progress", t));
        for (key, job) in s.download_jobs() {
            let it = BaseItem {
                server_id: key.server_id.clone(),
                ..job.item.clone()
            };
            content = content.child(
                row()
                    .key(format!("job/{}", key.file_stem()))
                    .w_full()
                    .gap(16.0)
                    .items_center()
                    .child(poster(
                        s,
                        &job.item,
                        64.0,
                        64.0 * poster_size(&job.item).1 / poster_size(&job.item).0,
                        scale,
                        t,
                    ))
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(6.0)
                            .child(
                                text(job.item.display_title())
                                    .font(type_::TITLE)
                                    .color(t.text)
                                    .truncate(),
                            )
                            .children(job.item.series_name.as_ref().map(|name| {
                                text(name.clone())
                                    .font(type_::LABEL)
                                    .color(t.text_secondary)
                                    .truncate()
                            }))
                            .children(several_servers.then(|| {
                                text(s.server_name(&key.server_id).to_owned())
                                    .font(type_::LABEL)
                                    .color(t.text_secondary)
                                    .wrap_anywhere()
                            }))
                            .child(job_progress(job, dark)),
                    )
                    .child(download_control(s, &it, t, dark)),
            );
        }
    }
    if s.downloads.items.is_empty() && s.jobs.is_empty() {
        content = content.child(
            col()
                .gap(6.0)
                .child(text("Nothing downloaded yet").font(HEADING).color(t.text))
                .child(
                    text(NO_DOWNLOADS_BODY)
                        .font(type_::BODY)
                        .color(t.text_secondary)
                        .wrap(),
                ),
        );
    }
    let total: u64 = s.downloads.items.values().map(|r| r.size).sum();
    if total > 0 {
        content = content.child(
            text(format!(
                "{} downloaded · {}",
                s.downloads.items.len(),
                format_bytes(total)
            ))
            .font(type_::LABEL)
            .color(t.text_secondary),
        );
    }
    for (group, records) in s.downloads.grouped() {
        content = content.child(section(&group, t));
        let mut list = col().w_full().gap(4.0);
        for rec in records {
            let (pw, ph) = poster_size(&rec.item);
            let thumb_w = 96.0;
            let key = rec.key();
            let id = key.file_stem();
            let it = rec.item.clone();
            let mut info = col().grow(1.0).min_w(0.0).gap(4.0).child(
                text(rec.item.display_title())
                    .font(type_::TITLE)
                    .color(t.text)
                    .truncate(),
            );
            let mut meta = Vec::new();
            if several_servers {
                meta.push(s.server_name(&rec.server_id).to_owned());
            }
            meta.push(format_bytes(rec.size));
            if rec.quality != Quality::Original {
                meta.push(rec.quality.label().to_owned());
            }
            // A converted file keeps one track: say which, when it was picked.
            if let [track] = rec
                .item
                .media_sources
                .first()
                .map_or_default(crate::jellyfin::audio::tracks)
                .as_slice()
                && rec.audio == Some(track.index)
            {
                meta.push(track.label.clone());
            }
            if rec.unavailable(&s.paths) {
                meta.push(format!(
                    "unavailable: {} isn't there",
                    rec.dir(&s.paths).display()
                ));
            }
            if rec.position > 0.0 {
                meta.push(format!("watched to {}", format_time(rec.position)));
            }
            info = info.child(
                text(meta.join(" · "))
                    .font(type_::LABEL)
                    .color(t.text_secondary)
                    .wrap_anywhere(),
            );
            list = list.child(
                row()
                    .key(format!("dl/{id}"))
                    .w_full()
                    .gap(16.0)
                    .padding(8.0)
                    .radius(10.0)
                    .items_center()
                    .hover_fill(t.hover)
                    .child(poster(s, &rec.item, thumb_w, thumb_w * ph / pw, scale, t))
                    .child(info)
                    .child(play_button(format!("dl/{id}/play"), "Play", dark).on_press(
                        move |s: &mut App, tx: &mut Tx| {
                            s.nav.note_focus(tx);
                            s.play(&it);
                        },
                    ))
                    .child(
                        button(format!("dl/{id}/delete"), "Remove", t, false, dark)
                            .on_press(move |s: &mut App| s.delete_download(&key)),
                    ),
            );
        }
        content = content.child(list);
    }
    scroll_page(s, content)
}

/// Neutral buttons share the card colour in dark mode. Keep their edges visible.
fn settings_button(key: impl rune::IntoMemoKey, label: &str, t: &Theme, dark: bool) -> El {
    let action = button(key, label, t, false, dark);
    if dark {
        action.fill(t.card.mix(t.text, 0.052))
    } else {
        action
    }
}

/// Every server signed in to: the one in use, a way to switch to each other, sign out of
/// each, and add another.
fn servers_section(s: &App, t: &Theme, dark: bool) -> El {
    let mut list = col().gap(10.0);
    for (index, session) in s.sessions.iter().enumerate() {
        if index != 0 {
            list = list.child(divider(t));
        }
        let id = session.server_id.clone();
        let active = id == s.active_server_id();
        let name = s.server_name(&id);
        let account = format!("{} · {}", session.user_name, session.server_url);
        let mut actions = row().gap(8.0).items_center();
        if active {
            actions = actions.child(connection_pill("In use", t, dark));
        } else {
            let to = id.clone();
            actions = actions.child(
                settings_button(format!("server/{id}/switch"), "Switch", t, dark)
                    .on_press(move |s: &mut App| s.switch_server(&to)),
            );
        }
        let out = id.clone();
        actions = actions.child(
            settings_button(format!("server/{id}/signout"), "Sign out", t, dark)
                .on_press(move |s: &mut App| s.request_sign_out(&out)),
        );
        list = list.child(
            row()
                .key(format!("server/{id}"))
                .w_full()
                .gap(12.0)
                .items_center()
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(2.0)
                        .child(
                            text(name.to_owned())
                                .help_when_truncated(name.to_owned())
                                .font(type_::TITLE)
                                .color(t.text)
                                .truncate(),
                        )
                        .child(
                            text(account.clone())
                                .help_when_truncated(account)
                                .font(type_::LABEL)
                                .color(t.text_secondary)
                                .truncate(),
                        ),
                )
                .child(actions),
        );
    }
    list.child(divider(t)).child(
        row()
            .gap(16.0)
            .items_center()
            .child(
                setting_hint("Switch between servers without signing out.", t)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                settings_button("server-add", "Add server", t, dark)
                    .on_press(|s: &mut App| s.add_server()),
            ),
    )
}

fn divider(t: &Theme) -> El {
    el().w_full().h(1.0).fill(t.separator)
}

fn setting_hint(hint: &str, t: &Theme) -> El {
    text(hint.to_owned())
        .font(type_::LABEL.lh(17.0))
        .color(t.text_secondary.mix(t.text, 0.12))
        .wrap()
}

fn settings_group(title: &str, body: El, t: &Theme) -> El {
    let panel = body.padding(16.0).radius(12.0).fill(t.card);
    col().gap(10.0).child(section(title, t)).child(panel)
}

fn setting_row(label: &str, hint: El, control: El, t: &Theme) -> El {
    row()
        .items_center()
        .flex_wrap()
        .gap(12.0)
        .child(
            col()
                .w(180.0)
                .grow(1.0)
                .gap(3.0)
                .child(
                    text(label.to_owned())
                        .font(type_::TITLE)
                        .color(t.text)
                        .wrap(),
                )
                .child(hint),
        )
        .child(control)
}

const SETTINGS_WIDTH: f32 = 840.0;

fn settings_page(s: &App, t: &Theme, dark: bool) -> El {
    let k = kit(dark);
    // A selected segment normally has the same surface as the surrounding card.
    let mut controls = k.clone();
    controls.c.bg_base = rune::oklch(0.50, 0.075, 257.0);
    controls.c.text_base = Color::WHITE;
    controls.c.bg_accent = controls.c.bg_base;
    if dark {
        controls.c.layer_01 = t.bg.mix(Color::BLACK, 0.62);
    } else {
        // Hover uses the selected label colour too.
        controls.c.hover = controls.c.bg_base.mix(t.text, 0.26);
        controls.c.layer_04 = t.card.mix(t.text, 0.62);
    }
    let version = format!("Jellocal {}", updates::current());
    let updates_col = if Updater::enabled() {
        let current = s.update_track();
        let tracks = [Track::Stable, Track::Nightly];
        let picker = SegmentedControl::new(
            &tracks.map(Track::label),
            tracks.iter().position(|t| *t == current),
        )
        .label("Update channel")
        .fit()
        .description(0, STABLE_BLURB)
        .description(1, NIGHTLY_BLURB)
        .on_pick(move |s: &mut App, i: usize, _: &mut Tx| s.set_update_track(tracks[i]))
        .build(&controls)
        .key("update-channel");
        let hint = if current == Track::Nightly {
            NIGHTLY_BLURB
        } else {
            STABLE_BLURB
        };
        col()
            .gap(12.0)
            .child(setting_row(
                "Update channel",
                setting_hint(hint, t),
                leave_on_arrows::<App>(picker, "update-channel", "Update channel"),
                t,
            ))
            .child(divider(t))
            .child(update_status(s, t, dark, version))
    } else {
        col()
            .gap(3.0)
            .child(text(version).font(type_::TITLE).color(t.text))
            .child(setting_hint(LOCAL_BUILD_BLURB, t))
    };
    let mut content = col().w_full().max_w(SETTINGS_WIDTH).gap(22.0);
    if !s.sessions.is_empty() {
        content = content.child(settings_group("Servers", servers_section(s, t, dark), t));
    }
    let quality = |key, menu| quality_select(s, key, menu, k, SelectAppearance::Field);
    let toggle = |label: &str, hint: &str, switch: Switch, key: &str, pending: bool| {
        let control = switch
            .label(label)
            .hide_label()
            .build(&controls)
            .key(key.to_owned())
            .description(hint.to_owned())
            .py(10.0)
            .pl(10.0);
        let mut actions = row().gap(6.0).items_center();
        if pending && s.can_restart_for_hdr() {
            actions = actions.child(
                settings_button("hdr-restart", "Restart now", t, dark)
                    .on_press(|s: &mut App, tx: &mut Tx| s.restart_for_hdr(tx)),
            );
        }
        let caption = setting_hint(hint, t);
        let caption = if pending {
            caption.color(if dark {
                tok::accent(3, dark).mix(t.text, 0.25)
            } else {
                tok::accent(3, dark).mix(t.text, 0.66)
            })
        } else {
            caption
        };
        setting_row(label, caption, actions.child(control), t)
    };
    let running = crate::player::hdr_video_running();
    let hdr_hint = match (s.settings.hdr_video, running) {
        (true, false) => "Restart Jellocal to turn on full HDR brightness.",
        (false, true) => "Restart Jellocal to turn off full HDR brightness.",
        _ => "Brighter highlights use more power. Requires an HDR display and a restart.",
    };
    let playback = col()
        .gap(11.0)
        .child(setting_row(
            "Streaming quality",
            setting_hint("Lower the quality if your connection is slow.", t),
            quality("stream-quality", Menu::StreamQuality),
            t,
        ))
        .child(divider(t))
        .child(toggle(
            "Autoplay",
            "Start the next episode after a countdown, or play the next album track.",
            Switch::new(s.settings.autoplay)
                .on_toggle(|s: &mut App| s.set_autoplay(!s.settings.autoplay)),
            "autoplay",
            false,
        ))
        .child(divider(t))
        .child(toggle(
            "Full brightness for HDR",
            hdr_hint,
            Switch::new(s.settings.hdr_video)
                .on_toggle(|s: &mut App| s.set_hdr_video(!s.settings.hdr_video)),
            "hdr-video",
            s.settings.hdr_video != running,
        ));
    let limit_label = "Simultaneous downloads";
    let limits: [&str; crate::store::Settings::MAX_DOWNLOADS] = ["1", "2", "3", "4"];
    let limit = SegmentedControl::new(&limits, Some(s.settings.simultaneous_downloads() - 1))
        .label(limit_label)
        .fit()
        .on_pick(|s: &mut App, index: usize, _: &mut Tx| s.set_download_limit(index + 1))
        .build(&controls)
        .key("download-limit");
    let downloads = col()
        .gap(12.0)
        .child(setting_row(
            "Download quality",
            setting_hint("Lower quality saves space on new downloads.", t),
            quality("download-quality", Menu::DownloadQuality),
            t,
        ))
        .child(divider(t))
        .child(setting_row(
            limit_label,
            setting_hint("Lower the limit to leave more bandwidth for streaming.", t),
            leave_on_arrows::<App>(limit, "download-limit", limit_label),
            t,
        ))
        .child(divider(t))
        .child(storage_section(s, t, dark));
    content = content
        .child(settings_group("Playback", playback, t))
        .child(settings_group(
            "Skipping",
            skipping_section(s, t, &controls),
            t,
        ))
        .child(settings_group("Downloads", downloads, t))
        .child(settings_group("Updates", updates_col, t));
    scroll_page(s, col().items_center().child(content))
}

/// What the player does at each kind of marked segment: offer a button, skip, or play it.
fn skipping_section(s: &App, t: &Theme, segments: &Kit) -> El {
    let labels = SegmentAction::ALL.map(SegmentAction::label);
    let mut group = col().gap(6.0);
    for (index, kind) in SKIPPABLE.into_iter().enumerate() {
        if index != 0 {
            group = group.child(divider(t));
        }
        let current = s.settings.skip.action(kind);
        let name = chapters::kind_label(kind);
        let picker = SegmentedControl::new(
            &labels,
            SegmentAction::ALL.iter().position(|a| *a == current),
        )
        .label(name)
        .fit()
        .on_pick(move |s: &mut App, i: usize, _: &mut Tx| {
            if let Some(action) = SegmentAction::ALL.get(i) {
                s.set_segment_action(kind, *action);
            }
        })
        .build(segments)
        .key(format!("skip/{name}"));
        // Up and Down go on to the next kind, rather than through its options.
        let picker = leave_on_arrows::<App>(picker, &format!("skip/{name}"), name);
        group = group.child(
            row()
                .flex_wrap()
                .gap(8.0)
                .items_center()
                .child(
                    text(name)
                        .font(type_::TITLE)
                        .color(t.text)
                        .min_w(90.0)
                        .grow(1.0),
                )
                .child(picker),
        );
    }
    group.child(divider(t)).child(
        setting_hint(
            "Requires Jellyfin 10.10 or later with a plugin that marks these segments.",
            t,
        )
        .pt(4.0),
    )
}

/// Where downloads are stored, and the controls to change or open it.
fn storage_section(s: &App, t: &Theme, dark: bool) -> El {
    let dir = s.settings.downloads_dir(&s.paths);
    let custom = s.settings.download_dir.is_some();
    let mut actions = row().gap(8.0).items_center().child(
        settings_button("download-dir/change", "Change…", t, dark)
            .on_press(|s: &mut App, tx: &mut Tx| s.choose_download_dir(tx)),
    );
    let open = dir.clone();
    actions = actions.child(
        settings_button("download-dir/open", "Open folder", t, dark).on_press(
            move |s: &mut App, tx: &mut Tx| {
                if let Err(e) = std::fs::create_dir_all(&open)
                    .map_err(|e| e.to_string())
                    .and_then(|()| tx.open_path(&open).map_err(|e| format!("{e:?}")))
                {
                    s.toast = Some(format!("Couldn't open the folder: {e}"));
                }
            },
        ),
    );
    if custom {
        actions = actions.child(
            settings_button("download-dir/default", "Use default", t, dark)
                .on_press(|s: &mut App| s.set_download_dir(None)),
        );
    }
    let mut group = col()
        .gap(8.0)
        .child(setting_row(
            "Download folder",
            setting_hint("Also moves existing downloads.", t),
            actions.flex_wrap(),
            t,
        ))
        .child(
            text(dir.display().to_string())
                .key("download-dir/path")
                .font(type_::LABEL.mono().lh(17.0))
                .color(t.text)
                .wrap_anywhere()
                .px(10.0)
                .py(7.0)
                .radius(6.0)
                .fill(t.bg),
        );
    if let Some(to) = &s.moving_downloads {
        group = group.child(waiting(
            &format!("Moving your downloads to {}…", to.display()),
            t,
            dark,
        ));
    }
    group
}

const STABLE_BLURB: &str = "Tested releases.";
const NIGHTLY_BLURB: &str =
    "Get new builds as often as every six hours when the app changes. May break.";
const LOCAL_BUILD_BLURB: &str =
    "Local builds don't update automatically. Install a release to get updates.";

/// The update section's status line, actions, how to update a copy the app can't replace, and
/// what changed since the running version.
fn update_status(s: &App, t: &Theme, dark: bool, version: String) -> El {
    let u = &s.updater;
    let mut details = col()
        .gap(3.0)
        .w(180.0)
        .grow(1.0)
        .child(text(version).font(type_::TITLE).color(t.text));
    let status = u.status();
    if !status.is_empty() {
        details = details.child(setting_hint(&status, t));
    }
    let mut line = row()
        .key("update-status")
        .flex_wrap()
        .justify_end()
        .gap(12.0)
        .items_center()
        .child(details);
    if u.can_install() {
        line = line.child(
            button("update", "Update", t, true, dark).on_press(|s: &mut App| s.install_update()),
        );
    } else if u.phase == UpdatePhase::Ready {
        line = line.children(update_control(s, t, dark));
    }
    if u.can_check() {
        line = line.child(
            settings_button("update-check", "Check for updates", t, dark)
                .on_press(|s: &mut App| s.check_for_updates(true)),
        );
    }
    let mut section = col().gap(12.0).child(line);
    if let Some(available) = &u.available {
        if let Some(how) = u.install.instructions() {
            section = section.child(
                row()
                    .flex_wrap()
                    .gap(12.0)
                    .items_center()
                    .child(
                        text(how)
                            .font(type_::BODY)
                            .color(t.text_secondary)
                            .wrap()
                            .max_w(560.0),
                    )
                    .child(
                        settings_button("update-page", "Open the release page", t, dark)
                            .on_press(|s: &mut App, tx: &mut Tx| s.open_release_page(tx)),
                    ),
            );
        }
        if let Some(notes) = release_notes(available, dark) {
            section = section.child(
                col()
                    .key("update-changelog")
                    .max_w(640.0)
                    .max_h(480.0)
                    .padding(14.0)
                    .radius(10.0)
                    .fill(t.card)
                    .scroll(ScrollSpec::default())
                    .child(notes),
            );
        }
    }
    section
}

/// What changed since the running version, drawn from its Markdown; links open in the browser.
fn release_notes(available: &updates::Available, dark: bool) -> Option<El> {
    let changelog = available.changelog();
    if changelog.trim().is_empty() {
        return None;
    }
    Some(
        Markdown::new(changelog)
            .on_link_tx(|_: &mut App, url: &str, tx: &mut Tx| {
                best_effort("opening a link", tx.open_url(url));
            })
            .selectable(true)
            .wrap_anywhere(true)
            .build(kit(dark))
            .key("update-notes"),
    )
}

/// rune-kit's dialog header padding, which the update dialog's body matches.
const DIALOG_PADDING: f32 = 16.0;

/// Says a new version is out, with what changed, and installs it (or says how to), shows the
/// download, then offers to restart.
fn update_dialog(s: &App, t: &Theme, dark: bool) {
    let u = &s.updater;
    let (Some(available), Some(version)) = (&u.available, u.latest()) else {
        return;
    };
    let k = kit(dark);
    let mut actions = row()
        .w_full()
        .gap(8.0)
        .justify_end()
        .items_center()
        .directional_focus();
    // What the dialog says past its description; the actions go last.
    let mut body = col().w_full().gap(16.0).shrink().min_h(0.0);
    let (title, description) = match &u.phase {
        UpdatePhase::Downloading(percent) => {
            let label = percent.map_or_else(
                || format!("Downloading Jellocal {version}…"),
                |p| format!("Downloading Jellocal {version}… {p}%"),
            );
            body = body.child(
                Progress::new(percent.map(|p| f32::from(p) / 100.0))
                    .label(label)
                    .build(k)
                    .key("update-dialog-progress"),
            );
            actions = actions.child(
                Button::new("Hide")
                    .on_press(|s: &mut App| s.updater.dismiss())
                    .build(k)
                    .key("update-dialog-later")
                    .autofocus(),
            );
            (
                "Updating Jellocal".to_owned(),
                "You can keep using Jellocal while it downloads.".to_owned(),
            )
        }
        UpdatePhase::Ready => {
            actions = actions
                .child(
                    Button::new("Later")
                        .on_press(|s: &mut App| s.updater.dismiss())
                        .build(k)
                        .key("update-dialog-later")
                        .autofocus(),
                )
                .child(
                    Button::new("Restart now")
                        .variant(ButtonVariant::Submit)
                        .on_press(|s: &mut App, tx: &mut Tx| s.restart_for_update(tx))
                        .build(k)
                        .key("update-dialog-restart"),
                );
            (
                "Update installed".to_owned(),
                format!("Jellocal {version} is installed. Restart to start using it."),
            )
        }
        _ => {
            if let UpdatePhase::InstallFailed(error) = &u.phase {
                body = body.child(
                    text(format!("Couldn't install the update: {error}"))
                        .font(type_::BODY)
                        .color(danger(dark))
                        .wrap()
                        .role("alert"),
                );
            }
            if let Some(how) = u.install.instructions() {
                body = body.child(text(how).font(type_::BODY).color(t.text_secondary).wrap());
            }
            if let Some(notes) = release_notes(available, dark) {
                body = body.child(
                    col()
                        .key("update-dialog-notes")
                        .w_full()
                        .shrink()
                        .min_h(0.0)
                        .padding(14.0)
                        .radius(10.0)
                        .fill(t.card)
                        .scroll(ScrollSpec::default())
                        .child(notes),
                );
            }
            actions = actions.child(
                Button::new("Later")
                    .on_press(|s: &mut App| s.updater.dismiss())
                    .build(k)
                    .key("update-dialog-later")
                    .autofocus(),
            );
            actions = if u.can_install() {
                actions.child(
                    Button::new(if matches!(u.phase, UpdatePhase::InstallFailed(_)) {
                        "Try again"
                    } else {
                        "Update"
                    })
                    .variant(ButtonVariant::Submit)
                    .on_press(|s: &mut App| s.install_update())
                    .build(k)
                    .key("update-dialog-install"),
                )
            } else {
                actions.child(
                    Button::new("Open the release page")
                        .variant(ButtonVariant::Submit)
                        .on_press(|s: &mut App, tx: &mut Tx| s.open_release_page(tx))
                        .build(k)
                        .key("update-dialog-page"),
                )
            };
            (
                "A new version of Jellocal is available".to_owned(),
                format!("Jellocal {version} is out. You have {}.", available.current),
            )
        }
    };
    with_layer(|layer| {
        Dialog::new("update-dialog", title)
            .description(description)
            .open(true)
            .width(560.0)
            .fit()
            .on_close(|s: &mut App| s.updater.dismiss())
            // The dialog pads only its header; this lines the body up with it.
            .child(
                col()
                    .w_full()
                    .shrink()
                    .min_h(0.0)
                    .px(DIALOG_PADDING)
                    .pb(DIALOG_PADDING)
                    .child(body.child(actions)),
            )
            .build(k, layer);
    });
}

// --- Player --------------------------------------------------------------------------------------

fn player_view(
    s: &App,
    np: &crate::app::NowPlaying,
    t: &Theme,
    dark: bool,
    scale: f32,
    insets: ChromeInsets,
    cx: &Cx<App>,
) -> El {
    let full_screen = cx.is_full_screen();
    let (window_w, window_h) = cx.window_size();
    let p = &np.player;
    let status = p.status();
    let mut stage = el()
        .key("player/stage")
        .w_full()
        .h_full()
        .center()
        // A click pauses or resumes; a double click toggles full screen. Rune runs `on_press` for
        // both clicks of a double click, so playback pauses and resumes and ends where it was.
        .on_double_press(|_: &mut App, tx: &mut Tx| tx.toggle_full_screen())
        .on_press(App::toggle_playback);
    if p.is_audio() {
        let art = poster(
            s,
            &np.item,
            280.0,
            280.0 * poster_size(&np.item).1 / poster_size(&np.item).0,
            scale,
            t,
        );
        stage = stage.child(
            col()
                .items_center()
                .gap(14.0)
                .child(art)
                .child(
                    text(np.item.display_title())
                        .font(HEADING)
                        .color(Color::WHITE),
                )
                .child(
                    text(np.item.subtitle().unwrap_or_default())
                        .font(type_::BODY)
                        .color(Color::WHITE.alpha(0.7)),
                ),
        );
    } else {
        stage = p.attach(
            stage.role("img").label(format!("Video: {}", np.item.name)),
            SurfaceFit::Fit,
        );
    }
    let stage_h = if full_screen {
        window_h
    } else {
        (window_h - TITLEBAR_HEIGHT).max(0.0)
    };
    if let Some((pixels, [x, y, w, h])) = np
        .subtitles
        .ass
        .as_ref()
        .and_then(|ass| ass.overlay(window_w, stage_h))
    {
        stage = stage.child(
            el().key("player/ass")
                .absolute(x, y)
                .w(w)
                .h(h)
                .pixels(pixels),
        );
    }
    let overlay_msg = match &status {
        Status::Loading if p.frame_id().is_none() => Some("Loading…".to_owned()),
        Status::Failed(e) if np.retry_seek.is_none() => Some(format!("Couldn't play this: {e}")),
        _ => None,
    };
    if np.seek_loading {
        let badge = waiting("Loading…", &tok::theme(true), true)
            .px(16.0)
            .py(10.0)
            .radius(10.0)
            .fill(Color::BLACK.alpha(0.75));
        stage = stage.child(badge.key("player/seek-loading"));
    } else if let Some(msg) = overlay_msg {
        stage = stage.child(
            el().absolute(0.0, 0.0).w_full().h_full().center().child(
                el().px(16.0)
                    .py(10.0)
                    .radius(10.0)
                    .fill(Color::BLACK.alpha(0.6))
                    .max_w(560.0)
                    .child(
                        text(msg)
                            .font(type_::BODY)
                            .color(Color::WHITE)
                            .wrap()
                            .role("status"),
                    ),
            ),
        );
    }

    if let Some(line) = &np.subtitles.line {
        // Sized with the window, as a TV's are, and lifted clear of the controls when they show.
        let size = (window_h * 0.045).clamp(18.0, 48.0);
        let bottom = if np.controls {
            CONTROLS_HEIGHT + 16.0
        } else {
            (window_h * 0.06).max(24.0)
        };
        let pad = size * 0.4;
        // The text gets its own wrap width as well as the box: capping only the box left the
        // text sized on its own terms, running past the box or wrapping a letter to a line.
        let wrap_w = window_w.mul_add(0.85, -2.0 * pad).max(size);
        stage = stage.child(
            col()
                .key("player/subtitle")
                .pin(Some(0.0), None, Some(0.0), Some(bottom))
                .items_center()
                .child(
                    el().px(pad)
                        .py(size * 0.15)
                        .radius(6.0)
                        .fill(Color::BLACK.alpha(0.55))
                        .max_w(window_w * 0.85)
                        .child(
                            text(line.clone())
                                .font(TextStyle::new(size, 600.0).lh(size * 1.3))
                                .color(Color::WHITE)
                                .align(Align::Center)
                                .wrap()
                                .max_w(wrap_w)
                                .role("status"),
                        ),
                ),
        );
    }

    let time = np.timeline_position();
    let duration = p
        .duration()
        .or_else(|| np.item.runtime_seconds())
        .unwrap_or(0.0);
    let playing = np
        .retry_seek
        .map_or_else(|| p.wants_playback(), |seek| seek.resume);
    let chapter_list = np.chapters();
    // A mark where each chapter after the first begins.
    let marks: Vec<f64> = chapter_list
        .iter()
        .map(|c| c.start)
        .filter(|start| *start > 0.0)
        .collect();
    let fg = Color::WHITE;
    // The player's chrome is black whatever the system appearance, so it takes the dark kit.
    let pk = kit(true);
    let ctl = |key: &str, icon: &'static rune::Icon, a11y: &str| {
        IconButton::new(icon)
            .variant(IconButtonVariant::Ghost)
            .label(a11y)
            .build(pk)
            .key(key.to_owned())
    };
    let (previous, next) = s.neighbours();
    let level = if p.muted() { 0.0 } else { s.volume };
    let volume = Slider::new("player/volume", level)
        .label("Volume")
        .hide_label()
        .value_text(format!("{}%", (level * 100.0).round()))
        .width(90.0)
        .control_size(ControlSize::Small)
        .on_change(|s: &mut App, v: f32, _done: bool| s.set_volume(v))
        .build(pk);
    // Keep the track still under the pointer when the elapsed time gains a digit or an hour.
    let total = format_time(duration);
    let elapsed = format!("{:>width$}", format_time(time), width = total.len());
    let bar = row()
        .key("player/controls")
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        .h(CONTROLS_HEIGHT)
        .px(14.0)
        .gap(8.0)
        .items_center()
        .fill(CHROME)
        .transition(Transition::opacity())
        .child(
            ctl("player/close", &rune_kit::glyphs::CLOSE, "Close player").on_press(
                |s: &mut App, tx: &mut Tx| {
                    tx.set_full_screen(false);
                    s.stop_playback();
                },
            ),
        )
        .children(previous.map(|item| {
            ctl(
                "player/previous",
                &icons::PREVIOUS,
                &format!("Previous: {}", item.display_title()),
            )
            .on_press(|s: &mut App| s.play_previous())
        }))
        .child(
            ctl(
                "player/toggle",
                if playing { &icons::PAUSE } else { &icons::PLAY },
                if playing { "Pause" } else { "Play" },
            )
            .on_press(App::toggle_playback),
        )
        .children(next.map(|item| {
            ctl(
                "player/next",
                &icons::NEXT,
                &format!("Next: {}", item.display_title()),
            )
            .on_press(|s: &mut App| s.play_next())
        }))
        .child(text(elapsed).font(type_::LABEL.mono()).color(fg))
        .child(scrub_bar(time, duration, &marks, s.scrub_width, pk))
        .child(
            text(total)
                .font(type_::LABEL.mono())
                .color(Color::WHITE.alpha(0.7)),
        )
        .child(
            ctl(
                "player/mute",
                if p.muted() {
                    &icons::MUTED
                } else {
                    &icons::VOLUME
                },
                if p.muted() { "Unmute" } else { "Mute" },
            )
            .on_press(|s: &mut App| s.toggle_mute()),
        )
        .child(volume)
        .child(chapter_menu(s, &chapter_list, time, pk));
    let bar = bar
        .child(
            ctl(
                "player/fullscreen",
                &icons::FULL_SCREEN,
                if full_screen {
                    "Exit full screen"
                } else {
                    "Full screen"
                },
            )
            .on_press(|_: &mut App, tx: &mut Tx| tx.toggle_full_screen()),
        )
        .child(if np.local {
            text("Local copy")
                .font(type_::LABEL)
                .color(Color::WHITE.alpha(0.6))
        } else {
            el()
        })
        .child(player_options(
            s,
            np,
            pk,
            ctl("player/options", &icons::OPTIONS, "Options"),
        ));
    let title = titlebar(insets, if full_screen { CHROME } else { Color::BLACK })
        .key("player/titlebar")
        .tabs(
            text(np.item.display_title())
                .font(type_::TITLE)
                .color(fg)
                .truncate(),
        )
        .trailing(
            text(np.item.subtitle().unwrap_or_default())
                .font(type_::LABEL)
                .color(Color::WHITE.alpha(0.6)),
        )
        .build(kit(dark));
    // The controls float over the video and fade out (with the cursor) after a few seconds of
    // playing untouched. Moving the pointer brings them back.
    let mut screen = el()
        .key("player/screen")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(stage);
    if np.controls {
        screen = screen.child(bar);
    }
    if let Some((next, left)) = s.up_next_card() {
        // The card does more than skip the credits, so it takes the skip button's place.
        screen = screen.child(up_next_card(s, &next, left, np.controls, scale, t));
    } else if let Some(segment) = chapters::button(&np.segments, s.settings.skip, p.time()) {
        // Over the video's bottom right, clear of the controls, whether or not they show.
        screen = screen.child(
            Button::new(chapters::skip_label(segment.kind))
                .variant(ButtonVariant::Neutral)
                .on_press(|s: &mut App| s.skip_segment())
                .build(pk)
                .key("player/skip")
                .pin(None, None, Some(24.0), Some(CONTROLS_HEIGHT + 16.0))
                .transition(Transition::opacity()),
        );
    }
    let player = col()
        .key("player")
        .w_full()
        .h_full()
        .fill(Color::BLACK)
        .cursor(if np.controls {
            Cursor::Default
        } else {
            Cursor::Hidden
        })
        .on_pointer_move(|s: &mut App, _| s.show_player_controls());
    if full_screen {
        // Full screen has no traffic lights, so the video takes the whole screen and the title
        // floats over it with the controls.
        let mut player = player.child(screen);
        if np.controls {
            player = player.child(
                title
                    .pin(Some(0.0), Some(0.0), Some(0.0), None)
                    .transition(Transition::opacity()),
            );
        }
        player
    } else {
        // In a window the traffic lights stay put, so the title band holds them above the video
        // instead of letting them sit over the picture.
        player.child(title).child(screen)
    }
}

/// The player's chapter list, behind one icon so the bar stays compact: the chapter playing now
/// is checked, and picking one plays from its start. Nothing for an item without chapters.
fn chapter_menu(s: &App, list: &[chapters::Chapter], time: f64, k: &Kit) -> El {
    if list.is_empty() {
        return el();
    }
    let current = chapters::current(list, time);
    let trigger = IconButton::new(&icons::CHAPTERS)
        .variant(IconButtonVariant::Ghost)
        .label("Chapters")
        .build(k)
        .on_press(|s: &mut App| s.toggle_menu(Menu::Chapters));
    let mut menu = KitMenu::new("player/chapters")
        .label("Chapters")
        .trigger(trigger)
        .open(s.menu == Some(Menu::Chapters))
        .placement(Placement::TopEnd)
        .min_width(220.0)
        .on_close(|s: &mut App| s.menu = None);
    for (i, chapter) in list.iter().enumerate() {
        let start = chapter.start;
        menu = menu.item(
            MenuItem::new(chapter.title.clone())
                .key(format!("player/chapter-{i}"))
                .shortcut(format_time(start))
                .checked(current == Some(i))
                .on_select(move |s: &mut App| s.jump_to(start)),
        );
    }
    with_layer(|layer| menu.build(k, layer))
}

/// How tall the player's control bar is.
const CONTROLS_HEIGHT: f32 = 56.0;

/// The "Up next" card in the bottom corner, over the credits: the next item, its countdown, and
/// buttons to start it now or keep watching. It sits above the controls while they show.
fn up_next_card(s: &App, next: &BaseItem, left: f64, controls: bool, scale: f32, t: &Theme) -> El {
    let pk = kit(true);
    let (w, h) = poster_size(next);
    let art_h = 90.0;
    let seconds = left.ceil() as u64;
    let what = if next.kind == "Episode" {
        "Next episode"
    } else {
        "Up next"
    };
    let info = col()
        .gap(4.0)
        .w(220.0)
        .child(
            text(format!("{what} in {seconds} s"))
                .font(type_::LABEL)
                .color(Color::WHITE.alpha(0.7))
                .role("timer"),
        )
        .child(
            text(next.display_title())
                .font(HEADING)
                .color(Color::WHITE)
                .wrap()
                .max_lines(2),
        )
        .children(next.subtitle().map(|sub| {
            text(sub)
                .font(type_::LABEL)
                .color(Color::WHITE.alpha(0.6))
                .truncate()
        }))
        .child(
            row()
                .gap(8.0)
                .pt(6.0)
                .child(
                    play_button("up-next/play", "Play now", true)
                        .on_press(|s: &mut App| s.play_next()),
                )
                .child(
                    Button::new("Cancel")
                        .variant(ButtonVariant::Neutral)
                        .build(pk)
                        .key("up-next/cancel")
                        .on_press(|s: &mut App| s.cancel_up_next()),
                ),
        );
    row()
        .key("up-next")
        .role("dialog")
        .label(format!("Up next: {}", next.display_title()))
        // A click on the card stays on it, rather than pausing the video under it.
        .on_press(|_: &mut App| {})
        .pin(
            None,
            None,
            Some(24.0),
            Some(if controls {
                CONTROLS_HEIGHT + 16.0
            } else {
                24.0
            }),
        )
        .px(14.0)
        .py(14.0)
        .gap(14.0)
        .radius(12.0)
        .fill(Color::BLACK.alpha(0.8))
        .transition(Transition::opacity())
        .child(poster(s, next, art_h * w / h, art_h, scale, t))
        .child(info)
}

/// The translucent black the player's bars sit on over the video.
const CHROME: Color = Color {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 0.6,
};

/// The playback position: a rune-kit slider as wide as the room the bar leaves it (measured by
/// its wrapper). Only preview keyframes on disk. A seek on pointer down can still be fetching
/// a remote file's index when the exact seek on release arrives, losing the latter.
fn scrub_bar(time: f64, duration: f64, marks: &[f64], width: f32, k: &Kit) -> El {
    // The slider's knob at its small size, which travels the width less its own.
    const KNOB: f32 = 14.0;
    let width = width.max(40.0);
    let slider = Slider::new("player/scrub", time as f32)
        .range(0.0..=duration.max(1e-3) as f32)
        .label("Playback position")
        .hide_label()
        .value_text(format!(
            "{} of {}",
            format_time(time),
            format_time(duration)
        ))
        .width(width)
        .control_size(ControlSize::Small)
        .on_change_tx(|s: &mut App, v: f32, done: bool, tx: &mut Tx| {
            let Some(np) = s.playing.as_mut() else { return };
            let target = f64::from(v);
            if done {
                np.scrub = None;
                s.jump_to(target);
            } else {
                np.scrub = Some(target);
                if np.local {
                    np.player.seek_fast(target);
                }
                tx.instant();
            }
        })
        .build(k);
    // Chapter marks sit just above the track, where the knob doesn't pass over them, lined up
    // with the knob's centre.
    let travel = (width - KNOB).max(0.0);
    let ticks = marks
        .iter()
        .filter(|_| duration > 0.0)
        .map(|at| (at / duration) as f32)
        .filter(|f| (0.0..1.0).contains(f))
        .map(|f| {
            el().absolute(f.mul_add(travel, KNOB * 0.5) - 1.0, 0.0)
                .size(2.0, 5.0)
                .radius(1.0)
                .fill(Color::WHITE.alpha(0.75))
        });
    let strip = el()
        .key("player/chapter-marks")
        .size(width, 5.0)
        .a11y_hidden()
        .children(ticks);
    row()
        .key("player/scrub-room")
        // A click focuses the slider. Keep the same seek and chapter shortcuts
        // there instead of letting the slider step by a percentage of the movie.
        .on_key_preview(|s: &mut App, ev: &KeyEvent, tx: &mut Tx| {
            matches!(ev.key, Key::Left | Key::Right | Key::PageUp | Key::PageDown)
                && on_key(s, ev, tx)
        })
        .grow(1.0)
        .min_w(80.0)
        .items_center()
        .on_layout(|s: &mut App, rect: [f32; 4]| s.scrub_width = rect[2])
        .child(col().gap(1.0).child(strip).child(slider))
}

// --- Keys ----------------------------------------------------------------------------------------

pub fn on_key(s: &mut App, event: &KeyEvent, tx: &mut Tx) -> bool {
    if s.quitting != Quitting::No {
        return true;
    }
    // With nothing focused the shell's key preview doesn't run: note a key that moves or presses
    // here, so a page waiting for its list knows the user has started moving.
    if tx.focused().is_none() && nav::moves(event) {
        s.nav.note_focus(tx);
    }
    // Backspace goes back as Escape does, when no text field has it: it closes what's open first.
    let back = matches!(event.key, Key::Escape)
        || (matches!(event.key, Key::Backspace)
            && !(event.mods.cmd || event.mods.ctrl || event.mods.alt));
    if s.confirm_sign_out.is_some() && back {
        s.confirm_sign_out = None;
        return true;
    }
    if s.updater.dialog && s.playing.is_none() {
        if back {
            s.updater.dismiss();
            return true;
        }
        // The page's shortcuts (Search, Back) stay off under the dialog; it and Rune get the key.
        return false;
    }
    if s.menu.is_some() && back {
        s.menu = None;
        return true;
    }
    if s.playing.is_some() {
        s.show_player_controls();
    }
    if let Some(np) = &s.playing {
        let shift = event.mods.shift;
        match &event.key {
            Key::PageDown => s.step_chapter(true),
            Key::PageUp => s.step_chapter(false),
            Key::Right if shift => s.step_chapter(true),
            Key::Left if shift => s.step_chapter(false),
            // Return reaches here when no control has focus: a controller's A plays and pauses.
            Key::Text(c) if c == " " || c == "k" => s.toggle_playback(),
            // Once a press: a held Return doesn't flicker between play and pause.
            Key::Enter if !tx.key_repeat() => s.toggle_playback(),
            Key::Enter => {}
            // The Menu key (a controller's X) opens and closes the options: audio, subtitles,
            // speed and quality.
            Key::ContextMenu if has_player_options(s, np) => s.toggle_menu(Menu::Player),
            Key::Left => s.jump_to(np.timeline_position() - 10.0),
            Key::Right => s.jump_to(np.timeline_position() + 30.0),
            Key::Up => {
                let up = s.volume + 0.1;
                s.set_volume(up);
            }
            Key::Down => {
                let down = s.volume - 0.1;
                s.set_volume(down);
            }
            Key::Text(c) if c == "m" => s.toggle_mute(),
            Key::Text(c) if c == "<" => s.step_speed(false),
            Key::Text(c) if c == ">" => s.step_speed(true),
            Key::Text(c) if c == "f" => tx.toggle_full_screen(),
            Key::Text(c) if c == "N" => s.play_next(),
            Key::Text(c) if c == "P" => s.play_previous(),
            Key::Media(MediaKey::Next) => s.play_next(),
            Key::Media(MediaKey::Previous) => s.play_previous(),
            // The first Escape leaves full screen; only one in a window closes the player.
            Key::Escape if s.full_screen.get() => tx.set_full_screen(false),
            Key::Escape => {
                s.nav.keys_drove();
                s.stop_playback();
            }
            _ => return false,
        }
        return true;
    }
    if event.is_command('c') && copy_code(s, tx) {
        return true;
    }
    if event.is_command('f') && (s.session.is_some() || s.browse_offline) && !s.adding_server {
        s.nav.note_focus(tx);
        s.open_search(tx);
        return true;
    }
    match &event.key {
        // On the Quick Connect code, back to the server's address.
        _ if back && matches!(s.sign_in, SignIn::Code { .. }) => s.cancel_quick_connect(),
        _ if back && s.adding_server => s.cancel_add_server(),
        _ if back && s.nav.len() > 1 => {
            // Through the app, which also fetches details the page is missing.
            s.nav.keys_drove();
            s.back();
        }
        _ => return nav::unhandled_arrow(event, tx, landing(s)),
    }
    true
}

/// Copies the Quick Connect code showing, to enter on a device that's signed in; false when
/// none shows.
fn copy_code(s: &mut App, tx: &mut Tx) -> bool {
    let SignIn::Code { code, .. } = &s.sign_in else {
        return false;
    };
    if s.playing.is_some() || !(s.adding_server || (s.session.is_none() && !s.browse_offline)) {
        return false;
    }
    tx.copy(code.clone());
    s.toast = Some("Code copied".to_owned());
    true
}

/// Where the arrows start when nothing has focus: the sign-in card, or the page showing, else
/// its header.
fn landing(s: &App) -> nav::Landing {
    if s.adding_server || (s.session.is_none() && !s.browse_offline) {
        nav::Landing {
            page: "signin".to_owned(),
            header: None,
        }
    } else {
        nav::Landing {
            page: nav::page_key(s.page()),
            header: Some("header"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{Paths, Session, Store};
    use rune::Runtime;

    fn home_with(paths: Paths, ids: &[&str]) -> Runtime<App> {
        Store::open(&paths)
            .unwrap()
            .save_session(&Session {
                server_id: "server".into(),
                user_id: "alice".into(),
                ..Session::default()
            })
            .unwrap();
        let size = (1100.0, 720.0);
        let app = rune::App::new(rune::AppSpec {
            on_key: Some(on_key),
            ..rune::AppSpec::new("Libraries", size, crate::replaced_by_init, view)
        });
        let handle = app.handle();
        let mut rt = app
            .init(move || App::new(paths, handle))
            .headless_runtime(size, rune::Env::default());
        rt.state.connection = Connection::Online;
        rt.state.libraries = Loadable::Ready(
            ids.iter()
                .map(|&id| BaseItem {
                    id: id.into(),
                    name: id.into(),
                    kind: "CollectionFolder".into(),
                    is_folder: true,
                    ..BaseItem::default()
                })
                .collect(),
        );
        rt.frame(0.0);
        rt.settle_all();
        rt
    }

    fn visibility(rt: &mut Runtime<App>, card: &str, action: &str) {
        let key = card.to_owned();
        rt.update(move |_, tx| tx.scroll_into_view(key));
        rt.frame(0.0);
        rt.settle_all();
        let (x, y) = rt.find(card).expect("card");
        rt.secondary_down(x, y);
        rt.secondary_up(x, y);
        rt.frame(0.0);
        rt.settle_all();
        assert_eq!(rt.state.page(), &Page::Home, "right-click stays on Home");
        rt.click_by_role("menuitem", action);
        rt.settle_all();
        assert!(rt.state.menu.is_none(), "the context menu closes");
    }

    fn movie(id: &str, position: i64) -> BaseItem {
        BaseItem {
            id: id.into(),
            server_id: "server".into(),
            name: id.into(),
            kind: "Movie".into(),
            media_type: Some("Video".into()),
            run_time_ticks: Some(6_000_000_000),
            user_data: Some(crate::jellyfin::UserItemData {
                playback_position_ticks: position,
                ..Default::default()
            }),
            ..BaseItem::default()
        }
    }

    /// Home online, its server answering nothing, with `ids` left a minute in.
    fn watching(paths: Paths, ids: &[&str]) -> Runtime<App> {
        let mut rt = home_with(paths, &["movies"]);
        rt.state.client = Some(
            crate::jellyfin::Client::new("http://127.0.0.1:1".into(), "test".into())
                .with_session("alice".into(), "token".into()),
        );
        rt.state.resume = Loadable::Ready(ids.iter().map(|id| movie(id, 600_000_000)).collect());
        rt.frame(0.0);
        rt.settle_all();
        rt
    }

    fn download(rt: &mut Runtime<App>, id: &str, position: f64) -> crate::store::DownloadKey {
        let rec = crate::store::DownloadRecord {
            item: movie(id, (position * crate::jellyfin::TICKS_PER_SECOND) as i64),
            server_id: "server".into(),
            file: format!("{id}.mp4"),
            size: 1,
            image: None,
            position,
            completed_at: 1,
            quality: Quality::Original,
            dir: None,
            played: false,
            position_at: 1,
            pending_sync: false,
            audio: None,
            subtitles: Vec::new(),
            segments: Vec::new(),
        };
        let path = rec.path(&rt.state.paths);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"x").unwrap();
        rt.state.store.put_download(&rec).unwrap();
        let key = rec.key();
        rt.state.downloads.items.insert(key.clone(), rec);
        rt.frame(0.0);
        rt.settle_all();
        key
    }

    #[test]
    fn cancelling_a_season_leaves_other_seasons_and_saved_episodes_alone() {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = watching(
            Paths {
                root: dir.path().to_owned(),
            },
            &[],
        );
        rt.state.session.as_mut().unwrap().can_download = true;
        rt.state.set_download_limit(1);
        let series = BaseItem {
            kind: "Series".into(),
            ..movie("show", 0)
        };
        let season = BaseItem {
            kind: "Season".into(),
            series_id: Some(series.id.clone()),
            ..movie("first", 0)
        };
        let episode = |id: &str, parent: &str| BaseItem {
            kind: "Episode".into(),
            series_id: Some(series.id.clone()),
            season_id: Some(parent.into()),
            ..movie(id, 0)
        };
        let saved = download(&mut rt, "saved", 0.0);
        rt.state.downloads.items.get_mut(&saved).unwrap().item = episode("saved", "first");
        for (id, parent) in [("a", "first"), ("b", "first"), ("c", "second")] {
            rt.state.start_download(&episode(id, parent));
        }
        assert_eq!(rt.state.collection_download_counts(&season), (1, 2, 0));
        assert_eq!(rt.state.collection_download_counts(&series), (1, 3, 0));
        rt.state.start_download(&series);
        assert!(
            rt.state.listing_includes(&season),
            "the series lookup covers this season"
        );
        rt.state.cancel_collection_download(&season);
        assert!(
            !rt.state.listing_includes(&season),
            "exclude it from the late response"
        );
        assert_eq!(rt.state.collection_download_counts(&season), (1, 0, 0));
        assert_eq!(rt.state.collection_download_counts(&series), (1, 1, 0));
        assert_eq!(rt.state.downloads.pending.len(), 1);
        rt.state.start_download(&season);
        rt.state.cancel_collection_download(&series);
        assert!(
            rt.state.loading_episodes.is_empty(),
            "both requests were cancelled"
        );
        assert_eq!(rt.state.collection_download_counts(&series), (1, 0, 0));
        assert!(rt.state.downloads.pending.is_empty(), "nothing will resume");
    }

    #[test]
    fn a_truncated_stream_does_not_block_the_next_download() {
        let info = r#"{"MediaSources":[{"Container":"mp4","SupportsDirectPlay":true,"Size":100}]}"#;
        let base = crate::jellyfin::tests::serve_with_lengths(vec![
            ("200 OK", info, info.len()),
            ("200 OK", "short", 100),
            ("200 OK", "{}", 2),
            ("404 Not Found", "", 0),
        ]);
        let dir = tempfile::tempdir().unwrap();
        let mut rt = watching(
            Paths {
                root: dir.path().to_owned(),
            },
            &[],
        );
        rt.state.client = Some(
            crate::jellyfin::Client::new(base, "test".into())
                .with_session("alice".into(), "token".into()),
        );
        rt.state.session.as_mut().unwrap().can_download = true;
        rt.state.set_download_limit(1);
        rt.state.set_download_quality(Quality::Original);
        rt.state.start_download(&movie("broken", 0));
        rt.state.start_download(&movie("next", 0));
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while rt
            .state
            .jobs
            .values()
            .any(crate::downloads::Job::is_running)
        {
            rt.frame(0.0);
            assert!(
                rt.state.is_online(),
                "a truncated response only fails one item"
            );
            assert!(std::time::Instant::now() < end, "second download started");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let error = |id| {
            rt.state.jobs[&rt.state.key_of(&movie(id, 0))]
                .error
                .as_deref()
                .unwrap()
        };
        assert!(
            error("broken").contains("interrupted"),
            "{}",
            error("broken")
        );
        assert!(error("next").contains("404"), "{}", error("next"));
    }

    #[test]
    fn tv_downloads_queue_only_new_episodes_and_respect_limit_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = watching(
            Paths {
                root: dir.path().to_owned(),
            },
            &[],
        );
        rt.state.session.as_mut().unwrap().can_download = true;
        download(&mut rt, "saved", 0.0);
        let episode = |id: &str| BaseItem {
            kind: "Episode".into(),
            series_id: Some("show".into()),
            ..movie(id, 0)
        };
        // Worker replies only reach the app on the next frame.
        for id in ["saved", "c", "b", "a", "c", "d"] {
            rt.state.start_download(&episode(id));
        }
        assert_eq!(rt.state.jobs.len(), 4);
        assert_eq!(rt.state.jobs.values().filter(|j| j.queued).count(), 2);
        rt.state.set_download_limit(3);
        assert_eq!(rt.state.jobs.values().filter(|j| j.queued).count(), 1);
        rt.state.set_download_limit(1);
        assert_eq!(
            rt.state.jobs.values().filter(|j| j.queued).count(),
            1,
            "active downloads keep running"
        );
        let key = rt.state.key_of(&episode("d"));
        rt.state.cancel_download(&key);
        assert!(!rt.state.stopping.contains_key(&key), "no thread to stop");
        assert!(
            !rt.state.downloads.pending.contains_key(&key),
            "cancelled episode forgotten"
        );
    }

    #[test]
    fn reconnect_resumes_in_order_and_failed_episodes_can_be_cancelled() {
        check_reconnect(vec![("401 Unauthorized", "")]);
        check_reconnect(vec![("502 Bad Gateway", ""), ("504 Gateway Timeout", "")]);
    }

    fn check_reconnect(mut responses: Vec<(&'static str, &'static str)>) {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = watching(
            Paths {
                root: dir.path().to_owned(),
            },
            &[],
        );
        rt.state.session.as_mut().unwrap().can_download = true;
        rt.state.set_download_limit(1);
        responses.push(("503 Service Unavailable", ""));
        let base = crate::jellyfin::tests::serve(responses);
        rt.state.client = Some(
            crate::jellyfin::Client::new(base, "test".into())
                .with_session("alice".into(), "expired".into()),
        );
        let episode = |id: &str| BaseItem {
            kind: "Episode".into(),
            series_id: Some("show".into()),
            ..movie(id, 0)
        };
        for id in ["c", "b", "a"] {
            rt.state.start_download(&episode(id));
        }
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while rt.state.jobs.values().any(|j| !j.queued) {
            assert!(
                rt.state.jobs.values().all(|j| j.error.is_none()),
                "server outage must not fail individual episodes"
            );
            assert!(std::time::Instant::now() < end, "the server queue paused");
            rt.frame(0.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        rt.state.refresh();
        while rt.state.connection == Connection::Checking {
            assert!(std::time::Instant::now() < end, "refresh finished");
            rt.frame(0.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            matches!(rt.state.connection, Connection::Offline(_)),
            "Retry stays available after HTTP 503"
        );
        let paths = rt.state.paths.clone();
        drop(rt);
        let mut rt = home_with(paths, &[]);
        rt.state.connection = Connection::Offline("Disconnected".into());
        assert_eq!(
            rt.state
                .download_jobs()
                .map(|(k, _)| k.item_id.as_str())
                .collect::<Vec<_>>(),
            ["c", "b", "a"]
        );
        rt.state.updater.install = updates::Install::Binary {
            exe: dir.path().join("jellocal"),
        };
        rt.state.settings.hdr_video = !crate::player::hdr_video_running();
        assert!(
            rt.state.can_restart_for_hdr(),
            "queued work survives a restart"
        );
        rt.state.session.as_mut().unwrap().can_download = true;
        let base = crate::jellyfin::tests::serve(vec![("404 Not Found", ""); 3]);
        rt.state.client = Some(
            crate::jellyfin::Client::new(base, "test".into())
                .with_session("alice".into(), "token".into()),
        );
        rt.state.connection = Connection::Online;
        rt.state.resume_pending_downloads();
        assert!(
            !rt.state.jobs[&rt.state.key_of(&episode("c"))].queued,
            "first transfer resumed"
        );
        assert!(!rt.state.can_restart_for_hdr(), "wait for active workers");
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while rt
            .state
            .jobs
            .values()
            .any(crate::downloads::Job::is_running)
        {
            assert!(std::time::Instant::now() < end, "workers finished");
            rt.frame(0.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(rt.state.jobs.len(), 3);
        assert!(
            rt.state.jobs.values().all(|j| !j.queued),
            "the queue drained"
        );
        let show = BaseItem {
            kind: "Series".into(),
            ..movie("show", 0)
        };
        assert_eq!(rt.state.collection_download_counts(&show), (0, 0, 3));
        rt.state.cancel_collection_download(&show);
        assert!(
            rt.state
                .store
                .downloads(&rt.state.paths)
                .unwrap()
                .pending
                .is_empty(),
            "failed transfers do not restart"
        );
    }

    #[test]
    fn cancelled_season_refresh_retries_and_excludes_new_specials() {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = watching(
            Paths {
                root: dir.path().to_owned(),
            },
            &[],
        );
        let base = crate::jellyfin::tests::serve(vec![
            (
                "200 OK",
                r#"{"Items":[{"Id":"extra","Type":"Episode","SeasonId":"specials"},{"Id":"keep","Type":"Episode","SeasonId":"second"}],"TotalRecordCount":2}"#,
            ),
            ("503 Service Unavailable", ""),
            (
                "200 OK",
                r#"{"Items":[{"Id":"extra","Type":"Episode","SeasonId":"specials"}],"TotalRecordCount":1}"#,
            ),
            ("404 Not Found", ""),
        ]);
        rt.state.client = Some(
            crate::jellyfin::Client::new(base, "test".into())
                .with_session("alice".into(), "token".into()),
        );
        rt.state.session.as_mut().unwrap().can_download = true;
        let season = BaseItem {
            kind: "Season".into(),
            series_id: Some("show".into()),
            ..movie("first", 0)
        };
        // The saved season predates Jellyfin adding the special.
        rt.state
            .downloads
            .collection_members
            .insert(rt.state.key_of(&season), BTreeSet::new());
        rt.state.start_download(&BaseItem {
            kind: "Series".into(),
            ..movie("show", 0)
        });
        rt.state.cancel_collection_download(&season);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !rt.state.loading_episodes.is_empty() {
            assert!(std::time::Instant::now() < end, "episode lists arrived");
            rt.frame(0.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            rt.state
                .jobs
                .keys()
                .map(|k| k.item_id.as_str())
                .collect::<Vec<_>>(),
            ["keep"]
        );
    }

    #[test]
    fn season_membership_survives_reopening_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let mut rt = watching(
            Paths {
                root: dir.path().to_owned(),
            },
            &[],
        );
        rt.state.session.as_mut().unwrap().can_download = true;
        let key = download(&mut rt, "saved", 0.0);
        let rec = rt.state.downloads.items.get_mut(&key).unwrap();
        rec.item.kind = "Episode".into();
        rec.item.season_id = Some("specials".into());
        rt.state.store.put_download(rec).unwrap();
        let season = BaseItem {
            kind: "Season".into(),
            series_id: Some("show".into()),
            is_folder: true,
            ..movie("Season", 0)
        };
        rt.state.nav.push(Page::Folder(season.clone()));
        rt.frame(0.0);
        rt.settle_all();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let base = crate::jellyfin::tests::serve(vec![(
            "200 OK",
            r#"{"Items":[{"Id":"new","Type":"Episode"},{"Id":"saved","Type":"Episode"}],"TotalRecordCount":2}"#,
        )]);
        rt.state.client = Some(
            crate::jellyfin::Client::new(base, "test".into())
                .with_session("alice".into(), "token".into()),
        );
        rt.click_by_role("button", "Download season");
        while !rt.state.loading_episodes.is_empty() {
            assert!(std::time::Instant::now() < end, "episode list arrived");
            rt.frame(0.0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let restored = rt.state.store.downloads(&rt.state.paths).unwrap();
        assert_eq!(restored.pending.len(), 1);
        rt.state.downloads = restored;
        assert_eq!(
            rt.state.collection_download_counts(&season).0,
            1,
            "server-listed specials count even without a matching season id"
        );
    }

    #[test]
    fn marking_a_started_film_watched_takes_it_off_home() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_owned(),
        };
        let mut rt = watching(paths, &["one", "two", "three"]);
        visibility(&mut rt, "resume/server_two", "Mark as watched");
        assert!(rt.find("resume/server_two").is_none(), "it leaves the row");
        assert!(rt.find("resume/server_one").is_some(), "the others stay");
        assert_eq!(
            rt.presented_focus_key(),
            Some("resume/server_three"),
            "focus moves to the next card"
        );
        visibility(
            &mut rt,
            "resume/server_three",
            "Remove from Continue watching",
        );
        assert!(rt.find("resume/server_three").is_none(), "removed");
        assert_eq!(
            rt.presented_focus_key(),
            Some("resume/server_one"),
            "from the last card, focus moves to the one before"
        );
    }

    #[test]
    fn a_download_is_marked_offline_and_left_to_sync() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_owned(),
        };
        let mut rt = home_with(paths.clone(), &[]);
        rt.state.connection = Connection::Offline("unplugged".into());
        let key = download(&mut rt, "film", 60.0);
        assert!(rt.find("resume/server_film").is_some(), "left partway");

        visibility(&mut rt, "card/server_film", "Mark as watched");
        assert!(rt.find("resume/server_film").is_none(), "finished");
        let saved = rt.state.store.downloads(&paths).unwrap();
        let rec = saved.get(&key).unwrap();
        assert!(rec.played && rec.pending_sync, "saved for the next sync");
        assert!(rec.position.abs() < f64::EPSILON, "starts over");

        visibility(&mut rt, "card/server_film", "Mark as unwatched");
        assert!(!rt.state.is_watched(&movie("film", 0)), "and back");
        visibility(&mut rt, "card/server_film", "Remove download");
        assert!(rt.find("card/server_film").is_none(), "removed");
    }

    #[test]
    fn a_started_film_opens_its_page_from_its_menu() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_owned(),
        };
        let mut rt = watching(paths, &["one"]);
        // From the keyboard, as a controller's X does too.
        rt.update(|_, tx| tx.focus("resume/server_one", true));
        rt.frame(0.0);
        rt.key(KeyEvent {
            key: Key::ContextMenu,
            mods: rune::Mods::default(),
        });
        rt.frame(0.0);
        rt.settle_all();
        rt.click_by_role("menuitem", "Go to details");
        rt.settle_all();
        assert!(
            matches!(rt.state.page(), Page::Detail(item) if item.id == "one"),
            "its page opens"
        );
        assert!(rt.state.menu.is_none(), "the menu closes");
        rt.state.back();
        rt.frame(0.0);
        rt.settle_all();
        assert_eq!(
            rt.presented_focus_key(),
            Some("resume/server_one"),
            "back on the card it was opened from"
        );
    }

    #[test]
    fn hdr_restart_requires_a_saved_change() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_owned(),
        };
        let mut rt = home_with(paths.clone(), &[]);
        rt.state.updater.install = updates::Install::Binary {
            exe: dir.path().join("jellocal"),
        };
        rt.state.open_settings();
        rt.frame(0.0);
        rt.settle_all();

        // Simulate the fallback used when opening the database fails.
        let disk = std::mem::replace(&mut rt.state.store, Store::in_memory());
        rt.click_by_role("switch", "Full brightness for HDR");
        assert!(!rt.state.settings.hdr_video);
        assert!(rt.find("hdr-restart").is_none());

        rt.state.store = disk;
        rt.click_by_role("switch", "Full brightness for HDR");
        assert!(Store::startup_settings(&paths).hdr_video);
        assert!(rt.find("hdr-restart").is_some());
        rt.click_by_role("switch", "Full brightness for HDR");
        assert!(rt.find("hdr-restart").is_none());
    }

    #[test]
    fn home_can_hide_every_library_and_restore_just_one() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_owned(),
        };
        let mut rt = home_with(paths, &["movies", "shows"]);
        visibility(&mut rt, "card/server_movies", "Hide from Home");
        assert!(rt.find("card/server_movies").is_none(), "movies hidden");
        visibility(&mut rt, "card/server_shows", "Hide from Home");
        assert!(rt.find("card/server_shows").is_none(), "shows hidden too");
        assert_eq!(
            rt.presented_focus_key(),
            Some("home/show-all"),
            "focus moves to the switch"
        );
        rt.click_by_role("switch", "Show all");
        assert!(
            rt.find("card/server_shows").is_some(),
            "all libraries visible"
        );
        visibility(&mut rt, "card/server_movies", "Show on Home");
        rt.click_by_role("switch", "Show all");
        assert!(rt.find("card/server_shows").is_none(), "shows still hidden");
        assert!(rt.find("card/server_movies").is_some(), "movies restored");
        rt.click_by_role("switch", "Show all");
        visibility(&mut rt, "card/server_movies", "Hide from Home");
        assert!(
            rt.find("card/server_movies").is_none(),
            "hiding leaves Show all"
        );
    }

    #[test]
    fn home_remembers_the_selected_libraries_per_account() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths {
            root: dir.path().to_owned(),
        };
        let ids = ["movies", "shows", "books"];
        let mut rt = home_with(paths.clone(), &ids);
        let mut other = home_with(paths.clone(), &ids);
        visibility(&mut rt, "card/server_shows", "Hide from Home");
        // A second instance still has its original settings when it saves a playback change.
        other.state.set_autoplay(false);
        drop(other);
        let mut other = home_with(paths.clone(), &ids);
        assert!(
            other.find("card/server_shows").is_none(),
            "Autoplay kept the selection"
        );
        visibility(&mut rt, "card/server_books", "Hide from Home");
        // Show all in the other instance still knows only about the first hide.
        other.click_by_role("switch", "Show all");
        other.click_by_role("switch", "Show all");
        drop(other);
        drop(rt);
        let mut rt = home_with(paths, &["shows", "music", "movies", "books"]);
        assert!(
            rt.find("card/server_books").is_none(),
            "Show all kept the second hide"
        );
        assert!(
            rt.find("card/server_movies").is_some(),
            "selection survives restart and reorder"
        );
        assert!(rt.find("card/server_shows").is_none(), "shows stay hidden");
        assert!(
            rt.find("card/server_music").is_none(),
            "new library isn't selected"
        );
        rt.click_by_role("switch", "Show all");
        rt.click("card/server_shows");
        assert!(
            matches!(rt.state.page(), Page::Folder(item) if item.id == "shows"),
            "a revealed library can still be opened"
        );
        let mut session = rt.state.session.clone().unwrap();
        session.user_id = "bob".into();
        assert!(
            rt.state.store.home_libraries(&session).is_none(),
            "another user's own Home"
        );
        session.user_id = "alice".into();
        session.server_id = "other".into();
        assert!(
            rt.state.store.home_libraries(&session).is_none(),
            "another server's own Home"
        );
    }
}
