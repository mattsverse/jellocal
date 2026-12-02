//! Plays one URL or file in a window with Rune's player: a manual check of a stream URL the
//! server hands out. `cargo run --example play_url -- <url>`
use rune::{AppSpec, Cx, El, Player, SurfaceFit, Tx, Waker, col, el, text, tok};

struct S {
    clip: Player,
}

fn view(s: &S, _: &mut Cx<S>) -> El {
    let t = tok::theme(true);
    col()
        .w_full()
        .h_full()
        .fill(t.bg)
        .gap(8.0)
        .padding(8.0)
        .child(
            el().w_full()
                .grow(1.0)
                .min_h(0.0)
                .video(&s.clip, SurfaceFit::Fit),
        )
        .child(text(format!("{:?} · {:.1} s", s.clip.state(), s.clip.time())).color(t.text))
}

fn main() {
    let spec = AppSpec {
        setup: Some(|s: &mut S, w: Waker| s.clip.set_waker(w)),
        poll: Some(|_: &mut S, _, tx: &mut Tx| {
            tx.wake_after(std::time::Duration::from_millis(250));
            true
        }),
        ..AppSpec::new(
            "play_url",
            (800.0, 500.0),
            || {
                let url = rune::extra_args().first().cloned().unwrap_or_default();
                let clip = Player::new(url.into());
                clip.set_muted(false);
                clip.play();
                S { clip }
            },
            view,
        )
    };
    rune::run(spec);
}
