//! Media icons rune-kit doesn't ship, drawn on its 16-point grid in `currentColor` so they take
//! a button's ink like the kit's own.

use rune::Icon;

pub static PLAY: Icon = Icon {
    name: "jellocal-play",
    view: 16.0,
    body: r#"<path d="M5 3.2v9.6a.6.6 0 0 0 .9.5l7.6-4.8a.6.6 0 0 0 0-1L5.9 2.7a.6.6 0 0 0-.9.5Z" fill="currentColor"/>"#,
};

pub static PAUSE: Icon = Icon {
    name: "jellocal-pause",
    view: 16.0,
    body: r#"<rect x="3.5" y="2.5" width="3" height="11" rx="1" fill="currentColor"/><rect x="9.5" y="2.5" width="3" height="11" rx="1" fill="currentColor"/>"#,
};

pub static VOLUME: Icon = Icon {
    name: "jellocal-volume",
    view: 16.0,
    body: r#"<path d="M2.5 6v4h2.5l3.5 3V3L5 6H2.5Z" fill="currentColor"/><path d="M10.5 5.5a3.5 3.5 0 0 1 0 5M12.5 3.5a6.3 6.3 0 0 1 0 9" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#,
};

pub static MUTED: Icon = Icon {
    name: "jellocal-muted",
    view: 16.0,
    body: r#"<path d="M2.5 6v4h2.5l3.5 3V3L5 6H2.5Z" fill="currentColor"/><path d="M10.5 6l3.5 4M14 6l-3.5 4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#,
};

pub static FULL_SCREEN: Icon = Icon {
    name: "jellocal-full-screen",
    view: 16.0,
    body: r#"<path d="M2.5 6V2.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

pub static DOWNLOAD: Icon = Icon {
    name: "jellocal-download",
    view: 16.0,
    body: r#"<path d="M8 2.5v8M4.5 7.5 8 11l3.5-3.5M3 13.5h10" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#,
};

/// A gear, for the player's options (audio track, quality).
pub static OPTIONS: Icon = Icon {
    name: "jellocal-options",
    view: 16.0,
    body: r#"<path d="M6.9 1.8h2.2l.4 1.8 1.3.7 1.7-.7 1.1 1.9-1.3 1.2v1.5l1.3 1.2-1.1 1.9-1.7-.7-1.3.7-.4 1.8H6.9l-.4-1.8-1.3-.7-1.7.7-1.1-1.9 1.3-1.2V6.5L2.4 5.3l1.1-1.9 1.7.7 1.3-.7.4-1.8Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/><circle cx="8" cy="7.9" r="2" stroke="currentColor" stroke-width="1.2" fill="none"/>"#,
};

pub static CHAPTERS: Icon = Icon {
    name: "jellocal-chapters",
    view: 16.0,
    body: r#"<path d="M6 4h7.5M6 8h7.5M6 12h7.5" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" fill="none"/><circle cx="3" cy="4" r="1" fill="currentColor"/><circle cx="3" cy="8" r="1" fill="currentColor"/><circle cx="3" cy="12" r="1" fill="currentColor"/>"#,
};

pub static PREVIOUS: Icon = Icon {
    name: "jellocal-previous",
    view: 16.0,
    body: r#"<rect x="2.5" y="3" width="1.6" height="10" rx=".8" fill="currentColor"/><path d="M13.5 3.7v8.6a.6.6 0 0 1-.9.5L5.8 8.5a.6.6 0 0 1 0-1l6.8-4.3a.6.6 0 0 1 .9.5Z" fill="currentColor"/>"#,
};

pub static NEXT: Icon = Icon {
    name: "jellocal-next",
    view: 16.0,
    body: r#"<rect x="11.9" y="3" width="1.6" height="10" rx=".8" fill="currentColor"/><path d="M2.5 3.7v8.6a.6.6 0 0 0 .9.5l6.8-4.3a.6.6 0 0 0 0-1L3.4 3.2a.6.6 0 0 0-.9.5Z" fill="currentColor"/>"#,
};
