# Changelog

## [0.4.0](https://github.com/mattsverse/jellocal/compare/v0.3.0...v0.4.0) (2026-12-04)


### Features

* **servers:** stay signed in to several servers and keep records in SQLite ([ae069e5](https://github.com/mattsverse/jellocal/commit/ae069e59ade160880132b1fb7e50442bbe2b967c))
* show each player option as one row that opens its list ([361f016](https://github.com/mattsverse/jellocal/commit/361f016cd17dc97ad04b55fb85578e65bba72eb9))
* **updates:** announce a new version in a dialog with its release notes ([df172eb](https://github.com/mattsverse/jellocal/commit/df172ebb7fad189f1acaa8270ac0009388b147b5))


### Bug Fixes

* **servers:** drop cancelled sign-ins and tell same-named servers apart ([583c748](https://github.com/mattsverse/jellocal/commit/583c74836e799129eca20c5ae0bcdd028fb61fee))
* **servers:** follow a server to its new address and sign out unused sign-ins ([49c8cc9](https://github.com/mattsverse/jellocal/commit/49c8cc9a190bc501d9c469357eaf20115138950b))
* **servers:** give the reason an item can't play its own line, and one wording ([388f84f](https://github.com/mattsverse/jellocal/commit/388f84f8299f20864d4b20f5faf34245f5967edf))
* **servers:** guard switches, sign-outs and stored tokens ([365fccc](https://github.com/mattsverse/jellocal/commit/365fccc44d7445dfe6a336ede42fcb777b9cbe35))
* **servers:** keep another server's download playing when the last sign-in expires ([37aae9c](https://github.com/mattsverse/jellocal/commit/37aae9ca5b9cc8cd87e57e86ba1fa1dc16988ec3))
* **servers:** keep sign-in cleanup inside its server's reservation ([2b7ac0f](https://github.com/mattsverse/jellocal/commit/2b7ac0f764e7189a2811ae78d01c7bdc8bdb9692))
* **servers:** keep the header in the window and say which server a card is from ([037a120](https://github.com/mattsverse/jellocal/commit/037a1205b482fd03bd27bb51db7370321f52eea6))
* **servers:** play from the start without saving first, and keep unrelated playback ([3825c9f](https://github.com/mattsverse/jellocal/commit/3825c9f04a63c074642699fe479e781e5c967922))
* **servers:** put the server menu in the title and lead labels with what differs ([f124646](https://github.com/mattsverse/jellocal/commit/f124646e1f8d206c4b2fdb0b649ff4ef16d547bd))
* **servers:** reserve a server through each sign-in and keep accounts in headless runs ([6b807f9](https://github.com/mattsverse/jellocal/commit/6b807f9fd041e4fb3a130c9d4962e81947525fb8))
* **servers:** send a saved token only to its own address ([8fe0784](https://github.com/mattsverse/jellocal/commit/8fe0784315d5cf16ff7ab2318870b2326bdd2860))
* **servers:** serialize sign-out with sign-in and keep memory tokens off disk ([bcbdd8d](https://github.com/mattsverse/jellocal/commit/bcbdd8d9e8c421fe58a7a1e2cdfe42be3ce46ff8))
* **servers:** show long messages whole and keep Add Server in front ([9f0b2b2](https://github.com/mattsverse/jellocal/commit/9f0b2b248b5f79aa87bccbf8b2f68b9601e6811c))
* **servers:** wrap a running download's server and scope "Starting…" to its server ([04d4688](https://github.com/mattsverse/jellocal/commit/04d46884657ed4f9d2c12501149aa2bb7888acde))
* **store:** keep the Windows permissions stub's signature past clippy ([739155d](https://github.com/mattsverse/jellocal/commit/739155df0562859766fb6b9fc373444b4c346ab2))
* **updates:** keep page shortcuts off under the update dialog ([67d31b5](https://github.com/mattsverse/jellocal/commit/67d31b597c53bf4131c23e428d7cc2511fef368d))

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
