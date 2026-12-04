# Changelog

## [0.3.0](https://github.com/mattsverse/jellocal/compare/v0.2.0...v0.3.0) (2026-12-04)


### Features

* choose the audio track while playing and downloading ([40fdb61](https://github.com/mattsverse/jellocal/commit/40fdb61ffb510d3d2dee687e63bcf5cca4277764))
* **player:** change playback speed ([225b00c](https://github.com/mattsverse/jellocal/commit/225b00cb4f63333c21c43a41cb4beb437542f10b))
* **player:** chapters, and skipping intros and credits ([cf77d54](https://github.com/mattsverse/jellocal/commit/cf77d5444f04ad57edf8d217ca77f6a1a778f139))
* **player:** play the next episode with an Up next countdown ([78a3268](https://github.com/mattsverse/jellocal/commit/78a326896b3e793ed23e5242ef608261e3753cf9))
* **subtitles:** choose, show and download subtitle tracks ([947e7b4](https://github.com/mattsverse/jellocal/commit/947e7b44b8b150e705a7f734246211e16b603a54))


### Bug Fixes

* **player:** apply every Linux seek in order, and settle early speeds ([8a24f23](https://github.com/mattsverse/jellocal/commit/8a24f23525837ceea2cf07723f90c1456cc494f1))
* **player:** confirm a speed only once it plays, and keep seeks' places ([c1aee49](https://github.com/mattsverse/jellocal/commit/c1aee49f6d8ad51ad8206b4e3982fbafb70f1639))
* **player:** hold the time at a seek's target while it lands ([e0430e4](https://github.com/mattsverse/jellocal/commit/e0430e49b0b8ec6af2dd88b45acb833e716e1fe3))
* **player:** keep chapters when segments can't be fetched, and cap the chapter list's width ([e2448ba](https://github.com/mattsverse/jellocal/commit/e2448baaa9b57abe092f809c119dbade67e36a5c))
* **player:** keep speed changes from getting lost or misreported ([0df1759](https://github.com/mattsverse/jellocal/commit/0df17598a4291ee5f2aa6d08642614887018e1df))
* **player:** keep the video clear of the window's traffic lights ([ea1cd15](https://github.com/mattsverse/jellocal/commit/ea1cd15d5aad616421aa9ae2802c7e9f5e8cd7b5))
* **player:** leave full screen on Escape before closing the player ([d044e6b](https://github.com/mattsverse/jellocal/commit/d044e6b0b8eac1b7db41815456d76e651d8b97bd))
* **player:** let a speed change mark where it seeked ([f6b2007](https://github.com/mattsverse/jellocal/commit/f6b20070394b6a9b6881698fca1ba3728714ce81))
* **player:** let each kind of overlapping segment follow its own setting ([d9423ab](https://github.com/mattsverse/jellocal/commit/d9423ab37d37b19c5431cd3ddcef0266ccb57a16))
* **test-server:** scan once every library is added, and wait for it ([dfffc14](https://github.com/mattsverse/jellocal/commit/dfffc14089868d7450868964f3387108593c0feb))

## [0.2.0](https://github.com/mattsverse/jellocal/compare/v0.1.0...v0.2.0) (2026-12-03)


### Features

* search libraries, and fix stuck and unremovable downloads ([f686ad7](https://github.com/mattsverse/jellocal/commit/f686ad78786adc11ef24d10badc3d863039560f0))


### Bug Fixes

* **downloads:** trust the server's response size, not the library's record ([1899d5b](https://github.com/mattsverse/jellocal/commit/1899d5b73971a83fe922aa1770758ba5641a8c5d))

## 0.1.0 (2026-12-02)


### Features

* initial commit ([263afc1](https://github.com/mattsverse/jellocal/commit/263afc173875a1dcfae649889b7df44f565fedc0))
