//! Game controllers, read with `gilrs` (Rune has no controller input): each press becomes the
//! key it stands for, sent to the window as if typed, so a controller goes wherever the keyboard
//! does. The d-pad or left stick are the arrows (repeating while held), A is Return, B is
//! Escape, X (or View) is the Menu key, Y is Search, Start is Space, and the bumpers are
//! Shift+← and Shift+→ (chapters in the player).

use crate::app::App;
use crate::util::best_effort;
use gilrs::{Axis, Button, EventType, Gilrs};
use rune::{AppHandle, Key, KeyEvent, Mods};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// How long a direction is held before it repeats, then how often it does, in seconds: about
/// what a keyboard's key repeat does.
const REPEAT_DELAY: f64 = 0.4;
const REPEAT_EVERY: f64 = 0.1;
/// How far the stick tips before it points somewhere, and how far back it comes before it
/// stops, so a stick resting near the line doesn't flicker on and off.
const STICK_ON: f32 = 0.6;
const STICK_OFF: f32 = 0.4;

/// Whether the window is in front, taking input: a controller drives the app only then, not
/// while it's playing a game in another.
static WINDOW_FOCUSED: AtomicBool = AtomicBool::new(true);

/// Notes the window coming to the front (`true`) or going behind another.
pub fn window_focused(focused: bool) {
    WINDOW_FOCUSED.store(focused, Ordering::Relaxed);
}

/// Listens for controllers on a thread of its own, for as long as the app runs. Without any
/// (or on a system `gilrs` can't read them on), nothing happens.
pub fn listen(handle: AppHandle<App>) {
    let spawned =
        std::thread::Builder::new()
            .name("gamepad".into())
            .spawn(move || match Gilrs::new() {
                Ok(gilrs) => pump(gilrs, &handle),
                Err(e) => eprintln!("jellocal: controllers can't be read: {e}"),
            });
    best_effort("starting the controller thread", spawned);
}

fn pump(mut gilrs: Gilrs, handle: &AppHandle<App>) -> ! {
    let start = Instant::now();
    let mut pad = Pad::default();
    loop {
        let now = start.elapsed().as_secs_f64();
        let wait = pad
            .next_repeat()
            .map(|at| Duration::from_secs_f64((at - now).max(0.0)));
        let event = gilrs.next_event_blocking(wait).and_then(|e| input(e.event));
        let now = start.elapsed().as_secs_f64();
        let mut keys = event.map_or_else(Vec::new, |input| pad.input(input, now));
        keys.extend(pad.tick(now));
        if !keys.is_empty() && WINDOW_FOCUSED.load(Ordering::Relaxed) {
            handle.update(move |_: &mut App, tx| {
                // Checked again: the window may have gone behind another since.
                if WINDOW_FOCUSED.load(Ordering::Relaxed) {
                    for key in keys {
                        tx.send_key(key);
                    }
                }
            });
        }
    }
}

/// What a controller did, as far as moving around the app goes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Input {
    Press(Button),
    Release(Button),
    Axis(Axis, f32),
    /// A controller went away: whatever it held is let go.
    Gone,
}

const fn input(event: EventType) -> Option<Input> {
    match event {
        EventType::ButtonPressed(button, _) => Some(Input::Press(button)),
        EventType::ButtonReleased(button, _) => Some(Input::Release(button)),
        EventType::AxisChanged(axis, value, _) => Some(Input::Axis(axis, value)),
        EventType::Disconnected => Some(Input::Gone),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Dir {
    Up,
    Down,
    Left,
    Right,
}

impl Dir {
    fn key(self) -> KeyEvent {
        plain(match self {
            Self::Up => Key::Up,
            Self::Down => Key::Down,
            Self::Left => Key::Left,
            Self::Right => Key::Right,
        })
    }

    const fn of_dpad(button: Button) -> Option<Self> {
        match button {
            Button::DPadUp => Some(Self::Up),
            Button::DPadDown => Some(Self::Down),
            Button::DPadLeft => Some(Self::Left),
            Button::DPadRight => Some(Self::Right),
            _ => None,
        }
    }

    /// How far the stick at `[x, y]` (up is positive) tips this way.
    fn along(self, [x, y]: [f32; 2]) -> f32 {
        match self {
            Self::Up => y,
            Self::Down => -y,
            Self::Left => -x,
            Self::Right => x,
        }
    }
}

fn plain(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods::default(),
    }
}

fn shifted(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        mods: Mods {
            shift: true,
            ..Mods::default()
        },
    }
}

/// The key a (non-direction) button stands for.
fn button_key(button: Button) -> Option<KeyEvent> {
    Some(match button {
        Button::South => plain(Key::Enter),
        Button::East => plain(Key::Escape),
        Button::Start => plain(Key::Text(" ".into())),
        // Shift+←/→: chapters in the player. Paging (Page Up/Down) would scroll the page from
        // under a focused card that A could still press.
        Button::LeftTrigger => shifted(Key::Left),
        Button::RightTrigger => shifted(Key::Right),
        Button::West | Button::Select => plain(Key::ContextMenu),
        Button::North => KeyEvent {
            key: Key::Command('f'),
            mods: Mods {
                cmd: true,
                ..Mods::default()
            },
        },
        _ => return None,
    })
}

/// Turns a controller's input into keys, at `now` seconds: a direction from the d-pad, else the
/// stick, sends its arrow at once and again while held.
#[derive(Debug, Default)]
struct Pad {
    /// The d-pad directions held, in the order they were pressed: the last one counts.
    dpad: Vec<Dir>,
    /// Where the left stick is, `[x, y]`.
    stick: [f32; 2],
    stick_dir: Option<Dir>,
    /// The direction held, and when it next repeats.
    held: Option<(Dir, f64)>,
}

impl Pad {
    fn input(&mut self, input: Input, now: f64) -> Vec<KeyEvent> {
        match input {
            Input::Press(button) => match Dir::of_dpad(button) {
                Some(dir) => {
                    self.dpad.retain(|d| *d != dir);
                    self.dpad.push(dir);
                    self.steer(now)
                }
                None => button_key(button).into_iter().collect(),
            },
            Input::Release(button) => {
                if let Some(dir) = Dir::of_dpad(button) {
                    self.dpad.retain(|d| *d != dir);
                }
                self.steer(now)
            }
            Input::Axis(axis @ (Axis::LeftStickX | Axis::LeftStickY), value) => {
                self.stick[usize::from(axis == Axis::LeftStickY)] = value;
                self.stick_dir = stick_dir(self.stick, self.stick_dir);
                self.steer(now)
            }
            Input::Axis(..) => Vec::new(),
            Input::Gone => {
                *self = Self::default();
                Vec::new()
            }
        }
    }

    /// The arrow for a direction that just started; a held one waits for [`Self::tick`].
    fn steer(&mut self, now: f64) -> Vec<KeyEvent> {
        match (self.dpad.last().copied().or(self.stick_dir), self.held) {
            (Some(dir), Some((held, _))) if dir == held => Vec::new(),
            (Some(dir), _) => {
                self.held = Some((dir, now + REPEAT_DELAY));
                vec![dir.key()]
            }
            (None, _) => {
                self.held = None;
                Vec::new()
            }
        }
    }

    /// The held direction's arrow again, once it's due.
    fn tick(&mut self, now: f64) -> Option<KeyEvent> {
        let (dir, at) = self.held?;
        (now >= at).then(|| {
            self.held = Some((dir, now + REPEAT_EVERY));
            dir.key()
        })
    }

    /// When the held direction repeats next.
    fn next_repeat(&self) -> Option<f64> {
        self.held.map(|(_, at)| at)
    }
}

/// Where the stick at `[x, y]` points, given where it pointed (`was`): it keeps pointing there
/// until it comes back past [`STICK_OFF`]; otherwise its stronger axis, once past [`STICK_ON`].
fn stick_dir(at: [f32; 2], was: Option<Dir>) -> Option<Dir> {
    if let Some(dir) = was.filter(|d| d.along(at) >= STICK_OFF) {
        return Some(dir);
    }
    let [x, y] = at;
    let dir = match (x.abs() >= y.abs(), x > 0.0, y > 0.0) {
        (true, true, _) => Dir::Right,
        (true, false, _) => Dir::Left,
        (false, _, true) => Dir::Up,
        (false, _, false) => Dir::Down,
    };
    (dir.along(at) >= STICK_ON).then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(events: &[KeyEvent]) -> Vec<Key> {
        events.iter().map(|e| e.key.clone()).collect()
    }

    #[test]
    fn buttons_are_keys() {
        let mut pad = Pad::default();
        let mut press = |b| keys(&pad.input(Input::Press(b), 0.0));
        assert_eq!(press(Button::South), [Key::Enter], "A presses");
        assert_eq!(press(Button::East), [Key::Escape], "B goes back");
        assert_eq!(press(Button::Start), [Key::Text(" ".into())], "Start plays");
        assert_eq!(press(Button::North), [Key::Command('f')], "Y searches");
        assert_eq!(
            press(Button::RightTrigger),
            [Key::Right],
            "a bumper is Shift+→"
        );
        assert_eq!(press(Button::West), [Key::ContextMenu], "X is the Menu key");
        assert!(
            press(Button::Mode).is_empty(),
            "the guide button is the system's"
        );
        assert!(
            pad.input(Input::Release(Button::South), 0.1).is_empty(),
            "a release sends nothing"
        );
    }

    #[test]
    fn a_held_direction_repeats_until_let_go() {
        let mut pad = Pad::default();
        let down = pad.input(Input::Press(Button::DPadDown), 0.0);
        assert_eq!(keys(&down), [Key::Down], "at once");
        assert_eq!(pad.tick(0.2), None, "not yet");
        assert_eq!(
            pad.next_repeat(),
            Some(REPEAT_DELAY),
            "it waits for the delay"
        );
        assert_eq!(
            pad.tick(0.4).map(|e| e.key.clone()),
            Some(Key::Down),
            "then repeats"
        );
        assert_eq!(pad.tick(0.45), None, "at its own pace");
        assert_eq!(
            pad.tick(0.5).map(|e| e.key.clone()),
            Some(Key::Down),
            "again"
        );
        assert!(
            pad.input(Input::Release(Button::DPadDown), 0.55).is_empty(),
            "letting go sends nothing"
        );
        assert_eq!(pad.tick(2.0), None, "and stops it");
        assert_eq!(pad.next_repeat(), None, "nothing to wake for");
    }

    #[test]
    fn a_new_direction_takes_over() {
        let mut pad = Pad::default();
        pad.input(Input::Press(Button::DPadDown), 0.0);
        let right = pad.input(Input::Press(Button::DPadRight), 0.1);
        assert_eq!(keys(&right), [Key::Right], "the newest direction");
        assert!(
            pad.input(Input::Release(Button::DPadDown), 0.2).is_empty(),
            "letting go of the old one changes nothing"
        );
        assert_eq!(
            pad.tick(0.5).map(|e| e.key.clone()),
            Some(Key::Right),
            "right repeats"
        );
    }

    #[test]
    fn letting_go_of_the_newer_direction_goes_back_to_the_one_still_held() {
        let mut pad = Pad::default();
        pad.input(Input::Press(Button::DPadDown), 0.0);
        pad.input(Input::Press(Button::DPadRight), 0.1);
        let down = pad.input(Input::Release(Button::DPadRight), 0.2);
        assert_eq!(keys(&down), [Key::Down], "down again, still held");
        assert_eq!(
            pad.tick(0.7).map(|e| e.key.clone()),
            Some(Key::Down),
            "and repeating"
        );
        pad.input(Input::Release(Button::DPadDown), 0.8);
        assert_eq!(pad.next_repeat(), None, "until it's let go too");
    }

    #[test]
    fn the_stick_points_past_a_threshold_and_holds_steady() {
        let mut pad = Pad::default();
        assert!(
            pad.input(Input::Axis(Axis::LeftStickX, 0.3), 0.0)
                .is_empty(),
            "a nudge is nothing"
        );
        let right = pad.input(Input::Axis(Axis::LeftStickX, 0.8), 0.1);
        assert_eq!(keys(&right), [Key::Right], "tipped right");
        assert!(
            pad.input(Input::Axis(Axis::LeftStickX, 0.5), 0.2)
                .is_empty(),
            "easing off a little keeps it"
        );
        assert!(
            pad.input(Input::Axis(Axis::LeftStickY, 0.45), 0.25)
                .is_empty(),
            "drifting up a little keeps it too"
        );
        assert!(
            pad.input(Input::Axis(Axis::LeftStickX, 0.2), 0.3)
                .is_empty(),
            "back to the middle"
        );
        assert_eq!(pad.next_repeat(), None, "and let go");
        let up = pad.input(Input::Axis(Axis::LeftStickY, 0.9), 0.4);
        assert_eq!(keys(&up), [Key::Up], "up is positive");
    }

    #[test]
    fn a_controller_going_away_lets_go() {
        let mut pad = Pad::default();
        pad.input(Input::Press(Button::DPadUp), 0.0);
        assert!(pad.input(Input::Gone, 0.1).is_empty(), "nothing sent");
        assert_eq!(pad.tick(1.0), None, "and nothing repeats");
    }

    #[test]
    fn a_disconnect_is_read_as_letting_go() {
        assert_eq!(input(EventType::Disconnected), Some(Input::Gone), "gone");
        assert_eq!(input(EventType::Connected), None, "a connection is nothing");
    }
}
