//! Drives the app through a fixed scene for `bench/run.py`, so every build does the same work.
//! Only in builds with the `bench` feature. `JELLOCAL_BENCH` picks the scene:
//!
//! - `home`: Home, with every picture fetched;
//! - `library`: a library's first page (200 of its 1,000 films);
//! - `scroll`: all 1,000 films listed, then five seconds of steady scrolling;
//! - `detail`: a film's page;
//! - `play`: a film streaming, with its controls faded out.
//!
//! Each step writes a line to stderr (`bench: ready`), which the harness times and measures from.

use crate::app::{App, Connection, Loadable, Page};
use crate::jellyfin::BaseItem;
use crate::nav;
use crate::player::Status;
use rune::Tx;
use std::time::Duration;

/// Fast enough to see a step finish within a frame; it stops once the scene is ready.
const STEP: Duration = Duration::from_millis(4);
/// One frame at 120 Hz, and how far each moves the page.
const FRAME: Duration = Duration::from_micros(8_333);
const SCROLL_STEP: f64 = 24.0;
const SCROLL_SECS: f64 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene {
    Home,
    Library,
    Scroll,
    Detail,
    Play,
}

#[derive(Debug)]
enum Step {
    Connecting,
    Opened,
    Playing,
    Scrolling { since: f64, at: f64, frames: u32 },
    Done,
}

#[derive(Debug)]
pub struct Bench {
    scene: Option<Scene>,
    step: Step,
}

fn mark(what: &str) {
    eprintln!("bench: {what}");
}

impl Bench {
    pub fn from_env() -> Self {
        let scene = match std::env::var("JELLOCAL_BENCH").as_deref() {
            Ok("home") => Some(Scene::Home),
            Ok("library") => Some(Scene::Library),
            Ok("scroll") => Some(Scene::Scroll),
            Ok("detail") => Some(Scene::Detail),
            Ok("play") => Some(Scene::Play),
            _ => None,
        };
        Self {
            scene,
            step: Step::Connecting,
        }
    }

    /// One look at the scene, before each poll of the app. True when it changed something.
    pub fn poll(&mut self, s: &mut App, now: f64, tx: &mut Tx) -> bool {
        let Some(scene) = self.scene else {
            return false;
        };
        let next = match &mut self.step {
            Step::Done => return false,
            Step::Scrolling { since, at, frames } => {
                if now - *since >= SCROLL_SECS {
                    mark(&format!("scrolled {frames}"));
                    Step::Done
                } else {
                    *at += SCROLL_STEP;
                    *frames += 1;
                    tx.scroll_to_instant_f64(nav::page_key(s.page()), 0.0, *at);
                    tx.wake_after(FRAME);
                    // As a wheel does: the page moves without the view running again.
                    return false;
                }
            }
            Step::Connecting => {
                let ready = s.connection == Connection::Online
                    && matches!(s.resume, Loadable::Ready(_))
                    && (scene != Scene::Home || s.artwork.settled());
                let Some(films) = films(s).filter(|_| ready) else {
                    tx.wake_after(STEP);
                    return false;
                };
                if scene == Scene::Home {
                    mark("ready");
                    Step::Done
                } else {
                    s.open(&films);
                    Step::Opened
                }
            }
            Step::Opened => {
                let Some((parent, first, more)) = listed(s, scene) else {
                    tx.wake_after(STEP);
                    return false;
                };
                match scene {
                    Scene::Scroll if more => {
                        s.load_more(&parent);
                        tx.wake_after(STEP);
                        return true;
                    }
                    Scene::Detail if !matches!(s.page(), Page::Detail(_)) => {
                        s.open(&first);
                        tx.wake_after(STEP);
                        return true;
                    }
                    Scene::Play => {
                        s.play_at(&first, Some(0.0));
                        Step::Playing
                    }
                    _ if !s.artwork.settled() => {
                        tx.wake_after(STEP);
                        return false;
                    }
                    Scene::Scroll => {
                        mark("ready");
                        Step::Scrolling {
                            since: now,
                            at: 0.0,
                            frames: 0,
                        }
                    }
                    _ => {
                        mark("ready");
                        Step::Done
                    }
                }
            }
            Step::Playing => {
                let shown = s.playing.as_ref().is_some_and(|np| {
                    np.player.status() == Status::Playing && np.player.frame_id().is_some()
                });
                if shown {
                    mark("ready");
                    Step::Done
                } else {
                    tx.wake_after(STEP);
                    return false;
                }
            }
        };
        self.step = next;
        tx.wake_after(STEP);
        true
    }
}

/// The film library, once Home lists it.
fn films(s: &App) -> Option<BaseItem> {
    let Loadable::Ready(libraries) = &s.libraries else {
        return None;
    };
    libraries
        .iter()
        .find(|l| l.collection_type.as_deref() == Some("movies"))
        .cloned()
}

/// The film library, its first film, and whether there's more to ask for, once it's listed (and,
/// for a film's page, once that has its details).
fn listed(s: &App, scene: Scene) -> Option<(BaseItem, BaseItem, bool)> {
    let parent = films(s)?;
    let Some(Loadable::Ready(folder)) = s.folders.get(&parent.id) else {
        return None;
    };
    if folder.loading_more {
        return None;
    }
    let first = folder.items.first()?.clone();
    if scene == Scene::Detail
        && matches!(s.page(), Page::Detail(_))
        && !(s.details.contains_key(&first.id)
            && matches!(s.similar.get(&first.id), Some(Loadable::Ready(_))))
    {
        return None;
    }
    Some((parent, first, folder.has_more()))
}
