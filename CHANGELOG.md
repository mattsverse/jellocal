# Changelog

## [0.9.0](https://github.com/mattsverse/jellocal/compare/v0.8.0...v0.9.0) (2026-12-27)


### Features

* add a context menu to Home's cards ([7d3650e](https://github.com/mattsverse/jellocal/commit/7d3650e0ce59673022708ac667b1dccf76ac521e))
* add download button for full seasons and series ([d9edc6f](https://github.com/mattsverse/jellocal/commit/d9edc6f7742a741e6928e46f5a2174c091b82790))
* make simultaneous downloads configurable and paginate episode lists ([238af9a](https://github.com/mattsverse/jellocal/commit/238af9ac1a44c07d547545bf2003939b86ed48bd))


### Bug Fixes

* avoid double-counting resumed downloads in header ([bb13dc7](https://github.com/mattsverse/jellocal/commit/bb13dc780041950b6dd1e7661ef80159833eb35a))
* bound concurrent downloads and address review findings ([f640b97](https://github.com/mattsverse/jellocal/commit/f640b97bb8f5d6612b0e0ed1c1268a52d4605125))
* clear a download's place when another device cleared it ([e27c092](https://github.com/mattsverse/jellocal/commit/e27c0927b1349282c4adf7f5e9942cf10a969c8f))
* count stopping jobs, clean queued partials, and show waiting downloads ([efdca1c](https://github.com/mattsverse/jellocal/commit/efdca1c0605227a087e1b3d1c5f51fdd4bd8f91e))
* isolate interrupted streams and cancel overlapping episode requests ([59dde93](https://github.com/mattsverse/jellocal/commit/59dde9311d0cfdaefda1a41552eb62110b57926a))
* keep a late start from undoing the stop on quitting ([28f5e65](https://github.com/mattsverse/jellocal/commit/28f5e658042f76ec35ea559ea7b0b33057c8788e))
* keep a stuck progress report from holding up the stop ([3bcc902](https://github.com/mattsverse/jellocal/commit/3bcc902594e0d2859cc62b5d15c748dff3ce7854))
* keep cropped pictures sharp and animated covers moving ([20b4952](https://github.com/mattsverse/jellocal/commit/20b4952ae12ff239cd58eda34398158d367865fb))
* keep the last mark made and when an item was played ([e8f0e04](https://github.com/mattsverse/jellocal/commit/e8f0e042cdeb18fdf56d29e6c0ab30a4914730b5))
* keep the place when quitting while something plays ([e656f39](https://github.com/mattsverse/jellocal/commit/e656f399d38280d4ab0b6c90b7840b3491725faa))
* pause downloads during proxy outages and respect cancelled episodes ([fbfcf6a](https://github.com/mattsverse/jellocal/commit/fbfcf6addad17f8b0aef979f9c6d4de7fdd79519))
* preserve episode membership and resume downloads after reconnecting ([2b27e6f](https://github.com/mattsverse/jellocal/commit/2b27e6fccf6b9e4f66dcd18a2612ce6b26933334))
* refresh cancelled season membership and retry transient lookups ([916eee7](https://github.com/mattsverse/jellocal/commit/916eee7783ee833ecbefec703369c3640abd6ed5))
* resolve cancelled season specials before queueing a series ([f22cfac](https://github.com/mattsverse/jellocal/commit/f22cfaca8367d804815ac36e0b6ba0761e616f23))
* restore queued downloads before reconnecting ([9d2c49a](https://github.com/mattsverse/jellocal/commit/9d2c49a25cc444b515e984e2df176fd32d8ad7d3))
* send playback reports through one queue ([3c2df56](https://github.com/mattsverse/jellocal/commit/3c2df5664f3f926265e30ddd62f895916df4ec60))
* send the stop after any progress still on its way ([c7d1344](https://github.com/mattsverse/jellocal/commit/c7d13444abde1bc6c6455ddacae560217318e2af))
* wait for a stop still being sent when quitting ([59b03cb](https://github.com/mattsverse/jellocal/commit/59b03cb6f6d6af9c85cf11fa35d89c96267121fd))


### Performance Improvements

* build only the library rows in view ([fecb164](https://github.com/mattsverse/jellocal/commit/fecb1646d78e8e583c9a4a4e6d3fd332c7d4c552))

## [0.8.0](https://github.com/mattsverse/jellocal/compare/v0.7.0...v0.8.0) (2026-12-14)


### Features

* group settings and clarify playback and download controls ([ca9d510](https://github.com/mattsverse/jellocal/commit/ca9d5106c84d286ff6bdf03e1ff119748485574b))


### Bug Fixes

* mark downloads failed when their worker cannot start ([8dd25d0](https://github.com/mattsverse/jellocal/commit/8dd25d07454c9b609dba19a4a7cb2e8f4f0ddc87))
* require saved HDR settings before offering a restart ([8d1ee81](https://github.com/mattsverse/jellocal/commit/8d1ee811d39cc971326fb0c0fccf4452ec85cf91))
* wait for download cleanup and check macOS relaunch status ([a85ef73](https://github.com/mattsverse/jellocal/commit/a85ef7334690b23d840c30411fb2ad14449dedc1))

## [0.7.0](https://github.com/mattsverse/jellocal/compare/v0.6.0...v0.7.0) (2026-12-13)


### Features

* install on Windows with a per-user installer ([72eb94b](https://github.com/mattsverse/jellocal/commit/72eb94bd57857fc5bbf6cc9c94377cb9a3e0acd5))
* let users choose which libraries appear on Home ([02793ca](https://github.com/mattsverse/jellocal/commit/02793cad465d302dac9c0e7723b657987ecfa8e9))
* resume playback straight from a Continue watching card ([7d03063](https://github.com/mattsverse/jellocal/commit/7d030634cdaec2f09d7aa7fa59497a0ec8010861))
* show a Continue watching row on Home ([195459e](https://github.com/mattsverse/jellocal/commit/195459e95140c631b966e76d1ff406354f30edf2))
* **updates:** summarize releases and avoid duplicate nightly notes ([e60f404](https://github.com/mattsverse/jellocal/commit/e60f404a294269dcabfc40cf4b3244ff788fc3b0))


### Bug Fixes

* keep Continue watching current and Home's focus in view ([51aa91c](https://github.com/mattsverse/jellocal/commit/51aa91c5a2b6bf782f4613ef4073cfe460c1976f))
* keep Home selections independent of global settings ([2aa1ef1](https://github.com/mattsverse/jellocal/commit/2aa1ef19880b0e1172fc51d6fdc2ff1e95fc7f24))
* keep Home's offset when its row changed while it showed ([cce20c5](https://github.com/mattsverse/jellocal/commit/cce20c53adcd471e9fc5536afa3cd240b416a74d))
* keep Show all enabled across different library lists ([a2f1cad](https://github.com/mattsverse/jellocal/commit/a2f1cad2da3a2be621b2b2b6d68115a36ab7cfca))
* keep the license notice and stop on an unreadable file list in the installer ([0ae129c](https://github.com/mattsverse/jellocal/commit/0ae129cb50475c68faef869d86c4dc920b152736))
* open no console window with the app on Windows ([3b6b680](https://github.com/mattsverse/jellocal/commit/3b6b680670968e6d6b129100a732d5d5cfabd2f6))
* preserve Home edits from other running instances ([4c50eae](https://github.com/mattsverse/jellocal/commit/4c50eae2e33ed59fb61fbb08c50d373896702426))
* resume from the card's position and keep Home's offset under the player ([10c94b0](https://github.com/mattsverse/jellocal/commit/10c94b091044ad1c863d3a357902082f71d99822))
* reveal Home's focus whenever Continue watching changed ([9f76892](https://github.com/mattsverse/jellocal/commit/9f76892431cae6888ff38b0453a388a954711c0d))
* show 10-bit video on Windows with Rune's 16-bit texture support ([2b34267](https://github.com/mattsverse/jellocal/commit/2b34267c7deda2a49475621c43386022d12e80a2))
* **updates:** show highlights once in shipped clients and preserve nightly comparisons ([cfb75f0](https://github.com/mattsverse/jellocal/commit/cfb75f0e0db93f1447ab7b7b20450e40caf455e5))
* wait for the server before showing Continue watching ([888e3c3](https://github.com/mattsverse/jellocal/commit/888e3c3d366fa647daf82420ac4a5e0082f5fdfd))

## [0.6.0](https://github.com/mattsverse/jellocal/compare/v0.5.0...v0.6.0) (2026-12-12)


### Features

* let users show HDR video at full brightness ([b16ddd1](https://github.com/mattsverse/jellocal/commit/b16ddd10c16c74048596e7217d5f0df6e21ee3b0))
* play HDR as it is and show hardware-decoded frames without a copy ([55961f8](https://github.com/mattsverse/jellocal/commit/55961f83b4165c29c1a35723fe93504190722ae6))
* play through GStreamer on macOS and Windows behind a feature ([2012500](https://github.com/mattsverse/jellocal/commit/201250057a659747748bd91913d2ad86c0cdd7d4))
* **player:** render ASS subtitles with libass and keep one viewing across seeks ([40c7910](https://github.com/mattsverse/jellocal/commit/40c7910686e6963f74273ac61aa65864381f5268))
* ship GStreamer with the macOS and Windows releases ([70edc3f](https://github.com/mattsverse/jellocal/commit/70edc3f43101c6e0ae4c7b23accaed290d954f7d))
* tell the server exactly what the GStreamer plugins play ([1732015](https://github.com/mattsverse/jellocal/commit/1732015de2d0b015b57ecb2e9494df496207a47d))


### Bug Fixes

* convert music without a video decoder and keep 8-bit limits on downloads ([484131e](https://github.com/mattsverse/jellocal/commit/484131e6a93b66a87d81611653b00d53e04f1023))
* convert only into formats the installed plugins play ([25dfe6a](https://github.com/mattsverse/jellocal/commit/25dfe6a2eb4d1b5d6041f2b6b487574553ee1924))
* match retired file names without regard to case on Windows ([f93f579](https://github.com/mattsverse/jellocal/commit/f93f579e3bee99a3d15ff83f76bffd22507a61ad))
* move the running exe aside on Windows instead of self-replace ([a4a75bc](https://github.com/mattsverse/jellocal/commit/a4a75bc8f36654d29a30375b51b1851c911f8211))
* pack frames by their own strides and keep their colours right ([f6ec4e2](https://github.com/mattsverse/jellocal/commit/f6ec4e2b430174cdf6b99a0ed46141bdb30b61ab))
* play Dolby Vision profile 7 from its HDR10 base layer ([38e544f](https://github.com/mattsverse/jellocal/commit/38e544f4871ba39c6511c5cf4f6de614bc4ba868))
* **player:** keep streaming seeks on target and filter subtitle effects ([dd820ae](https://github.com/mattsverse/jellocal/commit/dd820ae6721228ae5159ea9df9bd88da53d8ecf2))
* **player:** keep the subtitle box capped so long cues stay centred ([79839e5](https://github.com/mattsverse/jellocal/commit/79839e5a282ee8f0b0abdb088e1aa448ef20946e))
* **player:** land exactly on a scrub let go while the stream loads ([1fe4cd5](https://github.com/mattsverse/jellocal/commit/1fe4cd5b7517287f867b10dde7b38fde373c33c5))
* **player:** ship hlsdemux and count only it as HLS support ([c981af5](https://github.com/mattsverse/jellocal/commit/c981af50bf0e4f115c4c7057d8e7001c60f45ce4))
* **player:** skip an hlsdemux turned off, and tighten the scrub test ([4248965](https://github.com/mattsverse/jellocal/commit/4248965ba3a56f9ed39265e6f8e63cc402384632))
* **player:** stream conversions as HLS so they can be scrubbed ([25540e1](https://github.com/mattsverse/jellocal/commit/25540e110a9c6e845218ec3a111874a4f468b1e1))
* **player:** wrap subtitles inside their box ([929855c](https://github.com/mattsverse/jellocal/commit/929855c77da21d79cb8a6a5d1179942639d673f9))
* retire only the files the last Windows release listed ([eca59f2](https://github.com/mattsverse/jellocal/commit/eca59f2e22539378a59e9fbe26834a0d805104d3))
* retire the last release's files before putting the new ones in ([b324ffe](https://github.com/mattsverse/jellocal/commit/b324ffe9a1cd5e741e426b041ac7b2118e9b8bb8))
* **subtitles:** preserve native SSA styles in streams and downloads ([244d090](https://github.com/mattsverse/jellocal/commit/244d09010f64e9249cd9f6830487f8d4d4ca7732))
* **website:** offer only published releases, and deploy main's site on release ([7520fcf](https://github.com/mattsverse/jellocal/commit/7520fcf97465171245f847594cf52f361c1bce0c))

## [0.5.0](https://github.com/mattsverse/jellocal/compare/v0.4.0...v0.5.0) (2026-12-06)


### Features

* **browse:** sort and filter libraries ([9a55877](https://github.com/mattsverse/jellocal/commit/9a5587704eaaf370294203e05479b997dac19125))
* copy the Quick Connect code ([2201824](https://github.com/mattsverse/jellocal/commit/22018249470d70351eeaeb533416782c7a65e41c))
* **detail:** show backdrop, cast, ratings, file info and similar titles ([189e775](https://github.com/mattsverse/jellocal/commit/189e775ffa3e337bd51e56bafd35b68cb4a10ae4))
* navigate the app with the keyboard or a game controller ([5e77abe](https://github.com/mattsverse/jellocal/commit/5e77abe06b81acda5654a75c7152f437f4e79a0f))
* **release:** publish a Homebrew cask and formula with each release ([edfe35b](https://github.com/mattsverse/jellocal/commit/edfe35ba9063b2e8dec1ebe0cd96e1ae9fcf2327))


### Bug Fixes

* bring a page back in view and on the chosen option ([d34864e](https://github.com/mattsverse/jellocal/commit/d34864e21492b9340a2fa64d4fd16c801549d208))
* **browse:** ask for a library's filter lists once at a time ([c2cbef1](https://github.com/mattsverse/jellocal/commit/c2cbef13e4e0a7db326a1072b75798e11c1f6771))
* **browse:** drop date played from music, read big random scans ([cec102f](https://github.com/mattsverse/jellocal/commit/cec102fb3baa4aa7c39cd395c1dadceaf2b9d1ef))
* **browse:** page through one random order, and ignore stale failures ([efd8799](https://github.com/mattsverse/jellocal/commit/efd8799cb4531d3646faf7ceb69ebbc1be6b1b61))
* **browse:** refresh a library's filter lists when the menu opens ([ad83c75](https://github.com/mattsverse/jellocal/commit/ad83c751780324ee84f217926cfeef451839e0c8))
* **browse:** relist after a download's watch syncs ([0b02728](https://github.com/mattsverse/jellocal/commit/0b027281a1271a43ca43e9d1acae209b74af122b))
* **browse:** relist after playback, and no nested-only filter values ([b47749e](https://github.com/mattsverse/jellocal/commit/b47749e32177e3dbd41ca448877ce95a0916eff6))
* count the first key during a wait, restore a hidden-loaded page once ([03a820a](https://github.com/mattsverse/jellocal/commit/03a820aeec229a1bcac48367377bc599b33a4e64))
* **detail:** don't call a song's download converted to a video quality ([8af96a5](https://github.com/mattsverse/jellocal/commit/8af96a51d54ab125ad3628c1c6aff4df4ed0998a))
* **detail:** keep full details with downloads and scope page state to its server ([c721fd0](https://github.com/mattsverse/jellocal/commit/c721fd0ae02f7e32888bf4ae039ee4cb9b01ef66))
* **detail:** let the latest watch win, and keep series counts and "ends at" current ([f2f7ff2](https://github.com/mattsverse/jellocal/commit/f2f7ff2a9d5e7a20e31bd51f8544129e613eb9a7))
* **detail:** resume a finished download from the start and keep details through sync ([1deebc0](https://github.com/mattsverse/jellocal/commit/1deebc034bd77162f52e4cbd85ce27a5396b7e14))
* **detail:** show loading placeholders only until a page's first details land ([ed08725](https://github.com/mattsverse/jellocal/commit/ed08725c4b7d3e553dc33c414909ce6d2e62a387))
* focus Filter as the page's Clear filters is pressed ([16dc075](https://github.com/mattsverse/jellocal/commit/16dc0751d8d0c31c28387cc6676501bb15e7f8e2))
* keep a landing from scrolling another page, and reach the media info ([3107daf](https://github.com/mattsverse/jellocal/commit/3107daff68d40834fd430da1c48a316aa55e0b05))
* keep a library on its toolbar when its sort or filters change ([0853cf9](https://github.com/mattsverse/jellocal/commit/0853cf9ff5c25d8b0ee94a713765b0e0ff929d7d))
* keep focus and rows in view on the new detail pages ([ebfa51f](https://github.com/mattsverse/jellocal/commit/ebfa51f70d3e2784ac93108b9e89d08ca0477bde))
* keep Left and Right in a sideways row, and count a scroll while a page waits ([dc07608](https://github.com/mattsverse/jellocal/commit/dc076084d6e83d96873900f99a4b5a4b49121cf7))
* keep the arrows in a scrolled page before the header ([d6c269f](https://github.com/mattsverse/jellocal/commit/d6c269f11b3c5408dd4fff011792c45738abd759))
* keep the Filter button as the target when its menu clears filters ([e9c6a33](https://github.com/mattsverse/jellocal/commit/e9c6a33fcfbdbf344c620d88117dab4dd3c5b4df))
* keep tracking a page too short to scroll back to where it was ([47d8720](https://github.com/mattsverse/jellocal/commit/47d8720885bdff6d22c19f774eba4482723ae285))
* leave focus in an open menu when its pick lists the library again ([7d275b6](https://github.com/mattsverse/jellocal/commit/7d275b61a9b55b241d2c121e22ea55957ddedcc1))
* leave focus where the user took it while a page waits for its list ([54dba88](https://github.com/mattsverse/jellocal/commit/54dba88ddc5edcbd50e1c6f8ba322599142d9fc5))
* let a move to another toolbar button replace the one remembered ([e49668d](https://github.com/mattsverse/jellocal/commit/e49668d01bde84b788d5ed947aa877ab330b8179))
* only keys that move count as the user moving, and momentum only after a scroll ([aa2dfb3](https://github.com/mattsverse/jellocal/commit/aa2dfb3d1ebc021a4f41ff7b4d348cdbc70e7c84))
* open the player's options from a key only when they show ([8b49de8](https://github.com/mattsverse/jellocal/commit/8b49de8cd8e30ad374dcf878121c61cd262e82bd))
* put a library back once it's listed again ([1b57775](https://github.com/mattsverse/jellocal/commit/1b577751d2c1e5f2a957d94c6c70795a30a22e55))
* reach dialog actions, empty pages and held directions from a controller ([bfd9c90](https://github.com/mattsverse/jellocal/commit/bfd9c904f56cb5300f920393eb1733f1253f1e62))
* reach the player's options from a controller and stop paging focus away ([da43e13](https://github.com/mattsverse/jellocal/commit/da43e139e904c61a647269225f62509d5fa8f871))
* **release:** let the tap update run for older tags and retry lost pushes ([fb6b843](https://github.com/mattsverse/jellocal/commit/fb6b843c4e58f45a2677aaae15a2d4624bff1c03))
* show a relisted library's card, and keep focus when filters clear ([1952d08](https://github.com/mattsverse/jellocal/commit/1952d08816bbb004cd838450685a6a27c762cf79))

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
