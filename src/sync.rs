//! Keeping a downloaded item's watched position in step with the server.
//!
//! Watching a download records the position locally with the time it changed, and flags it to
//! sync (offline, or before the server hears). When the server can be reached, each download's
//! local state is compared with the server's: the side that changed more recently wins, judged by
//! the server's `LastPlayedDate` against the local change time. A local win is pushed (with its
//! own time, so the server keeps when it was watched); a server win (watched further on the TV,
//! say) is adopted, so the download resumes from there.

use crate::jellyfin::{TICKS_PER_SECOND, UserItemData};
use crate::store::DownloadRecord;
use crate::util::parse_rfc3339;

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    /// Tell the server the local position and played state.
    Push,
    /// Take the server's: it changed after the local copy did.
    Adopt {
        position: f64,
        played: bool,
        at: u64,
    },
    /// Already in step, or nothing newer either side.
    Nothing,
}

/// What to do for `local` given the server's user data for it.
pub fn decide(local: &DownloadRecord, server: &UserItemData) -> Decision {
    let server_at = server
        .last_played_date
        .as_deref()
        .and_then(parse_rfc3339)
        .unwrap_or(0);
    let server_position = server.playback_position_ticks as f64 / TICKS_PER_SECOND;
    let same = (server_position - local.position).abs() < 1.0 && server.played == local.played;
    if local.pending_sync {
        // A tie goes to the local change: it's the one nobody has heard about.
        return if server_at > local.position_at {
            Decision::Adopt {
                position: server_position,
                played: server.played,
                at: server_at,
            }
        } else {
            Decision::Push
        };
    }
    // A tie goes to the server: its position was changed (cleared, say) without being played.
    if !same && server_at >= local.position_at {
        return Decision::Adopt {
            position: server_position,
            played: server.played,
            at: server_at,
        };
    }
    Decision::Nothing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jellyfin::BaseItem;

    fn local(position: f64, at: u64, pending: bool) -> DownloadRecord {
        DownloadRecord {
            item: BaseItem::default(),
            server_id: String::new(),
            file: String::new(),
            size: 0,
            image: None,
            position,
            completed_at: 0,
            quality: crate::jellyfin::Quality::Original,
            dir: None,
            played: false,
            position_at: at,
            subtitles: Vec::new(),
            pending_sync: pending,
            audio: None,
            segments: Vec::new(),
        }
    }

    fn server(position: f64, played: bool, at: Option<&str>) -> UserItemData {
        UserItemData {
            playback_position_ticks: (position * TICKS_PER_SECOND) as i64,
            played,
            last_played_date: at.map(str::to_owned),
            ..UserItemData::default()
        }
    }

    const T: &str = "2026-12-02T18:00:00Z";
    const T_SECS: u64 = 1_796_234_400;

    #[test]
    fn an_offline_watch_newer_than_the_server_is_pushed() {
        let d = decide(
            &local(600.0, T_SECS + 60, true),
            &server(100.0, false, Some(T)),
        );
        assert_eq!(d, Decision::Push);
        assert_eq!(
            decide(&local(600.0, T_SECS, true), &server(100.0, false, Some(T))),
            Decision::Push,
            "a tie pushes"
        );
        assert_eq!(
            decide(&local(5.0, 10, true), &server(0.0, false, None)),
            Decision::Push,
            "never played there"
        );
    }

    #[test]
    fn a_later_watch_elsewhere_wins_over_an_older_local_one() {
        let d = decide(
            &local(600.0, T_SECS - 3600, true),
            &server(1200.0, false, Some(T)),
        );
        assert_eq!(
            d,
            Decision::Adopt {
                position: 1200.0,
                played: false,
                at: T_SECS
            }
        );
    }

    #[test]
    fn without_local_changes_the_server_is_followed_only_when_it_moved_on() {
        let newer = decide(
            &local(100.0, T_SECS - 10, false),
            &server(900.0, true, Some(T)),
        );
        assert_eq!(
            newer,
            Decision::Adopt {
                position: 900.0,
                played: true,
                at: T_SECS
            }
        );
        let in_step = decide(
            &local(900.0, T_SECS - 10, false),
            &server(900.2, false, Some(T)),
        );
        assert_eq!(
            in_step,
            Decision::Nothing,
            "the same position needs nothing"
        );
        let older = decide(
            &local(100.0, T_SECS + 10, false),
            &server(900.0, false, Some(T)),
        );
        assert_eq!(
            older,
            Decision::Nothing,
            "an older server state doesn't overwrite"
        );
        assert_eq!(
            decide(&local(100.0, T_SECS, false), &server(0.0, false, Some(T))),
            Decision::Adopt {
                position: 0.0,
                played: false,
                at: T_SECS
            },
            "cleared on another device, which keeps when it was last played"
        );
    }
}
