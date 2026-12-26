# Benchmarks

The same five scenes, driven by the app itself (`../src/bench.rs`, behind the `bench` feature; `../blood/app/bench.blood`), against a
stand-in for Jellyfin that always answers the same.

```sh
python3 bench/mock_server.py --assets /tmp/jellocal-assets &     # makes a film and pictures with ffmpeg the first time
cargo build --release --features bench
python3 bench/run.py --runs 5 --out results.json rust=target/release/jellocal blood=blood/jellocal
python3 bench/run.py --quick --runs 1 rust=target/release/jellocal   # do the scenes work? under a minute
python3 bench/builds.py rust . /tmp/target --clean                   # build times; without --clean, one line of a view changed
```

Builds take turns within each round, and scroll the same distance in the same time. Frames aren't counted: Blood UI doesn't say when one
is shown. Profiles are temporary and signed in with a token in the database, so neither your data nor the
Keychain is touched. Nothing else should be running: a build in the background shows.

`results/` has the last round: `base` is the Rust app as it is here, `opt` the same with only the library rows in view built, pictures
decoded no larger than they're shown and fewer dependencies, and `blood` the one in `../blood`. `linux` is a rented machine without a
graphics card and with busy neighbours: its memory figures hold, its speeds don't. It has no scrolling: that round scrolled
each build a different distance. `m1_mac` is an M1, for builds only.
`macbook-runtime-blood-0.0.23.json` is a later round, of today's Rust app and of the Blood one before and after moving to Blood 0.0.23.
