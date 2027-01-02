# Changelog

## [0.3.10](https://github.com/udondan/review-loop/compare/v0.3.9...v0.3.10) (2027-01-02)


### Features

* add the overview of a window to rlp ([#253](https://github.com/udondan/review-loop/issues/253)) ([95a7ec1](https://github.com/udondan/review-loop/commit/95a7ec16b649d7bcb4d0c830bf6820927f2fba3d))
* run the VS Code extension on the overview of rlp ([#254](https://github.com/udondan/review-loop/issues/254)) ([fd2c780](https://github.com/udondan/review-loop/commit/fd2c78090370aef7f433207b58ea6acec52b9e5e))
* show pull requests in VS Code like in the Claude Code plugin ([#251](https://github.com/udondan/review-loop/issues/251)) ([a9847c1](https://github.com/udondan/review-loop/commit/a9847c143498999bf1453b2df66fe0b0143936af))
* show the overview in cmux ([#255](https://github.com/udondan/review-loop/issues/255)) ([404ccfe](https://github.com/udondan/review-loop/commit/404ccfe075e9f76290ba15573ee53780db90812a))


### Bug Fixes

* read again when GitHub answers with an internal error ([#259](https://github.com/udondan/review-loop/issues/259)) ([d73c7b8](https://github.com/udondan/review-loop/commit/d73c7b8c9904da11c909ac580c11ff4248f7b083))


### Dependencies

* **deps:** update rust crate serde_json to v1.0.158 ([#256](https://github.com/udondan/review-loop/issues/256)) ([1a5c87a](https://github.com/udondan/review-loop/commit/1a5c87aa0728b79bca5d3229b46fbd497ac9fbb8))

## [0.3.9](https://github.com/udondan/review-loop/compare/v0.3.8...v0.3.9) (2027-01-02)


### Features

* list the pull requests rlp worked on, with checkout and session ([#248](https://github.com/udondan/review-loop/issues/248)) ([b340377](https://github.com/udondan/review-loop/commit/b34037795ec87b8c5c5d42a8ded6e1ff0da17805))
* open the VS Code extension from the Claude Code plugin ([#250](https://github.com/udondan/review-loop/issues/250)) ([128af7d](https://github.com/udondan/review-loop/commit/128af7d15a2fa60516b3cc880638557a2963246d))
* show the pull requests of a window in VS Code ([#249](https://github.com/udondan/review-loop/issues/249)) ([195005f](https://github.com/udondan/review-loop/commit/195005fd72256ec7a101b19fb746c32d9e26e1d9))


### Bug Fixes

* keep what was read of a merged pull request ([#245](https://github.com/udondan/review-loop/issues/245)) ([091f472](https://github.com/udondan/review-loop/commit/091f472e61014ac88188e0588518118aca5531ba))
* remove kept answers of GitHub that nobody uses ([#247](https://github.com/udondan/review-loop/issues/247)) ([b14701a](https://github.com/udondan/review-loop/commit/b14701a585cf257b6410cb46dc36b6ece1b74740))

## [0.3.8](https://github.com/udondan/review-loop/compare/v0.3.7...v0.3.8) (2027-01-02)


### Bug Fixes

* accept a fix that came in through the base branch ([#240](https://github.com/udondan/review-loop/issues/240)) ([ef4621f](https://github.com/udondan/review-loop/commit/ef4621f8ff2228037f4f56eb25842288cc1af0eb))
* notice in the band when a pull request is closed without rlp ([#242](https://github.com/udondan/review-loop/issues/242)) ([c8217ba](https://github.com/udondan/review-loop/commit/c8217ba1783bf05baa147c4b93650ae257d04d92))
* read again when GitHub closes the connection ([#239](https://github.com/udondan/review-loop/issues/239)) ([9bbe124](https://github.com/udondan/review-loop/commit/9bbe124910c4c78dd0b8b287c1fff4da102ad8fd))
* try again when a download of the action loses its connection ([#243](https://github.com/udondan/review-loop/issues/243)) ([a4ac7e8](https://github.com/udondan/review-loop/commit/a4ac7e8d68134a90940e8ad18dcefd0b14018543))
* try again when GitHub refuses to list the release tags ([#238](https://github.com/udondan/review-loop/issues/238)) ([d9a2d75](https://github.com/udondan/review-loop/commit/d9a2d75141e4587461a49e40bd819fd5feec0cc7))
* wait for required checks whose run waits for approval ([#241](https://github.com/udondan/review-loop/issues/241)) ([a88f156](https://github.com/udondan/review-loop/commit/a88f156fa7a23a5394de2edde2b5136462c1dc9b))


### Dependencies

* **deps:** update rust crate reqwest to v0.13.6 ([#233](https://github.com/udondan/review-loop/issues/233)) ([44ca4fb](https://github.com/udondan/review-loop/commit/44ca4fb9f3bb265936fb5176f9465a4d82bd0939))

## [0.3.7](https://github.com/udondan/review-loop/compare/v0.3.6...v0.3.7) (2027-01-01)


### Features

* say when the repository updates a branch behind its base itself ([#231](https://github.com/udondan/review-loop/issues/231)) ([8f71fde](https://github.com/udondan/review-loop/commit/8f71fde97a5f645b746a08c351205399f58fdc7a))


### Bug Fixes

* ask a bot once when GitHub lists a new comment late ([#229](https://github.com/udondan/review-loop/issues/229)) ([1f9f95b](https://github.com/udondan/review-loop/commit/1f9f95bcec13cd95c94d383bcacdf6b162324715))
* honor the repository's exceptions from reviews in every command ([#224](https://github.com/udondan/review-loop/issues/224)) ([b0044b0](https://github.com/udondan/review-loop/commit/b0044b032e583fab7c07bd75b4fa21f7562f4367))
* open pull requests from the terminal with a click ([#230](https://github.com/udondan/review-loop/issues/230)) ([94a4b5c](https://github.com/udondan/review-loop/commit/94a4b5cf4718a9b69690c4ab8a998d176ff03dc6))
* show the button that removes a pull request in a neutral color ([#232](https://github.com/udondan/review-loop/issues/232)) ([c00c82c](https://github.com/udondan/review-loop/commit/c00c82c207748f69ae55f58e8e4feb0302b7815c))


### Dependencies

* **deps:** update rust crate rmcp to v3.17.1 ([#226](https://github.com/udondan/review-loop/issues/226)) ([94efc9a](https://github.com/udondan/review-loop/commit/94efc9a9a2a0b80f5d63bc3dd3305394b5fc88da))
* **deps:** update rust crate tokio to v1.55.1 ([#220](https://github.com/udondan/review-loop/issues/220)) ([aeed7fe](https://github.com/udondan/review-loop/commit/aeed7fe953360bf342b9bc79f6152de058375b84))

## [0.3.6](https://github.com/udondan/review-loop/compare/v0.3.5...v0.3.6) (2026-12-27)


### Dependencies

* **deps:** update rust crate rmcp to v3.17.0 ([#207](https://github.com/udondan/review-loop/issues/207)) ([2acf657](https://github.com/udondan/review-loop/commit/2acf657ac17bce7f281add29a87e3671515b48b3))
* **deps:** update rust crate tokio to v1.55.0 ([#204](https://github.com/udondan/review-loop/issues/204)) ([c960037](https://github.com/udondan/review-loop/commit/c960037cf8ef6c4a3d450d9ac2e409e7aa06f4f4))

## [0.3.5](https://github.com/udondan/review-loop/compare/v0.3.4...v0.3.5) (2026-12-22)


### Features

* remove an ended pull request from the band ([#199](https://github.com/udondan/review-loop/issues/199)) ([6bf5939](https://github.com/udondan/review-loop/commit/6bf5939bedd5a60f3546daabaa3e0f74d25cff51))

## [0.3.4](https://github.com/udondan/review-loop/compare/v0.3.3...v0.3.4) (2026-12-22)


### Features

* line up the pull requests of the pane ([#195](https://github.com/udondan/review-loop/issues/195)) ([8986aff](https://github.com/udondan/review-loop/commit/8986affc272d3933d72e8a3988baea6ea76c0273))
* warn when a review check is done without a result ([#190](https://github.com/udondan/review-loop/issues/190)) ([a6bab18](https://github.com/udondan/review-loop/commit/a6bab18d44a2cbbbcc4a9d59cf2f040e071c57dd))


### Bug Fixes

* keep the tables and tabs of the pane in place ([#193](https://github.com/udondan/review-loop/issues/193)) ([fb519eb](https://github.com/udondan/review-loop/commit/fb519ebd8a0d8d115b2529b2a24a145a98314aa3))
* read again when no connection to GitHub is made ([#194](https://github.com/udondan/review-loop/issues/194)) ([3478acf](https://github.com/udondan/review-loop/commit/3478acfcd03490ece941ccdfb09b71f26b9efe71))
* show a merge before the bots and findings of the pane are read ([#189](https://github.com/udondan/review-loop/issues/189)) ([cb15724](https://github.com/udondan/review-loop/commit/cb15724ac643feb6c1caac457fff2b62ea1d1be1))

## [0.3.3](https://github.com/udondan/review-loop/compare/v0.3.2...v0.3.3) (2026-12-21)


### Features

* show the titles of the pull requests in the band ([#179](https://github.com/udondan/review-loop/issues/179)) ([c93beaa](https://github.com/udondan/review-loop/commit/c93beaabe37c6b3a0b557a52b5f4bbe7553eb36c))
* wake rlp watch on GitHub events ([#180](https://github.com/udondan/review-loop/issues/180)) ([009e7b3](https://github.com/udondan/review-loop/commit/009e7b3d8a0c3d2673659821b362d414c725d30f))


### Bug Fixes

* keep the remove button of the pane beside its pull request ([#176](https://github.com/udondan/review-loop/issues/176)) ([a4526bb](https://github.com/udondan/review-loop/commit/a4526bba2e010f5dfcad075c0e10fccbc5889006))


### Dependencies

* **deps:** update rust crate rmcp to v3.16.0 ([#178](https://github.com/udondan/review-loop/issues/178)) ([280dfdc](https://github.com/udondan/review-loop/commit/280dfdcb9b33991f67799531365a9d8ff6c893f5))

## [0.3.2](https://github.com/udondan/review-loop/compare/v0.3.1...v0.3.2) (2026-12-20)


### Features

* ask the bots with a token of its own in the gate ([#173](https://github.com/udondan/review-loop/issues/173)) ([dde2f29](https://github.com/udondan/review-loop/commit/dde2f2961247fe1373def816c058dd53c37a825c))

## [0.3.1](https://github.com/udondan/review-loop/compare/v0.3.0...v0.3.1) (2026-12-20)


### Features

* correct a rejected finding with --amend ([#164](https://github.com/udondan/review-loop/issues/164)) ([1f43104](https://github.com/udondan/review-loop/commit/1f431043484db6a9e3f0efc03d9c3ce7c0cd95ad))
* fold the legend of the pane behind a button ([#170](https://github.com/udondan/review-loop/issues/170)) ([7467e96](https://github.com/udondan/review-loop/commit/7467e961fd18f2ce561b5e08a597bff0ba55a8ae))
* keep merged pull requests in the band and the pane ([#171](https://github.com/udondan/review-loop/issues/171)) ([ac9657e](https://github.com/udondan/review-loop/commit/ac9657eb0432979d60ca6dd423f3dd0741b28dc3))
* show the titles of the pull requests in the pane ([#167](https://github.com/udondan/review-loop/issues/167)) ([91df77b](https://github.com/udondan/review-loop/commit/91df77bae70448272fb5afbcf01714ef9dc5da0a))


### Bug Fixes

* keep the band and watch from using up the GitHub API limit ([#156](https://github.com/udondan/review-loop/issues/156)) ([f227f96](https://github.com/udondan/review-loop/commit/f227f96ff83e12fb90f7fea8ab9dcbc417f596f3))
* keep the open pane on its pull request while others join ([#166](https://github.com/udondan/review-loop/issues/166)) ([5aaff67](https://github.com/udondan/review-loop/commit/5aaff675e27c2783e5bfa7804309db9047114e7d))
* leave the installed plugin alone in a development build ([#161](https://github.com/udondan/review-loop/issues/161)) ([d31dc7f](https://github.com/udondan/review-loop/commit/d31dc7f4178f78ec6d70b6718bfcfae958f6a6ad))
* let only the user read what the store keeps from GitHub ([#158](https://github.com/udondan/review-loop/issues/158)) ([b84e534](https://github.com/udondan/review-loop/commit/b84e5349ad332db835643874d7534a671774d62f))
* list the architecture findings of a CodeRabbit review ([#157](https://github.com/udondan/review-loop/issues/157)) ([7cdc287](https://github.com/udondan/review-loop/commit/7cdc287a205db61f03701959d91def246fb7b0ba))
* read again when GitHub can't answer for the moment ([#169](https://github.com/udondan/review-loop/issues/169)) ([10759e5](https://github.com/udondan/review-loop/commit/10759e5a034fe5892bcd8f2e166dddcb718f5565))
* treat a result without its findings as a finding ([#165](https://github.com/udondan/review-loop/issues/165)) ([7c8f372](https://github.com/udondan/review-loop/commit/7c8f3724905a09a32a748b7b96ba5dfd6f745a2c))
* wait for required checks that have not started ([#162](https://github.com/udondan/review-loop/issues/162)) ([2556ef5](https://github.com/udondan/review-loop/commit/2556ef5b893b5deae45e9440822b06b0e8473cfd))
* wait in watch for the new run of a check that was run again ([#159](https://github.com/udondan/review-loop/issues/159)) ([1939f2a](https://github.com/udondan/review-loop/commit/1939f2a3ab6e3a9849d9eb7c1e009e3a9622fd92))


### Dependencies

* **deps:** update rust crate rmcp to v3.15.0 ([#143](https://github.com/udondan/review-loop/issues/143)) ([1bcee53](https://github.com/udondan/review-loop/commit/1bcee5331ed8aac9939e7981f5e70e37c4544918))
* **deps:** update rust crate toml_edit to v0.25.22 ([#154](https://github.com/udondan/review-loop/issues/154)) ([394dcf6](https://github.com/udondan/review-loop/commit/394dcf6d0988091e6cc4bb539109904893bd94ac))

## [0.3.0](https://github.com/udondan/review-loop/compare/v0.2.0...v0.3.0) (2026-12-18)


### ⚠ BREAKING CHANGES

* open the review loop pane with /rlp ([#139](https://github.com/udondan/review-loop/issues/139))

### Features

* open the review loop pane with /rlp ([#139](https://github.com/udondan/review-loop/issues/139)) ([dbcd2db](https://github.com/udondan/review-loop/commit/dbcd2dbe5e4261d0044da6b560e931e6b24c35ba))


### Bug Fixes

* poll sooner near the end of rlp watch, and keep the band when rlp can't start ([#141](https://github.com/udondan/review-loop/issues/141)) ([c321249](https://github.com/udondan/review-loop/commit/c321249d51bb7da6376db8bfd15408df705728fa))

## [0.2.0](https://github.com/udondan/review-loop/compare/v0.1.10...v0.2.0) (2026-12-18)


### ⚠ BREAKING CHANGES

* switch bots per pull request with labels the gate counts ([#137](https://github.com/udondan/review-loop/issues/137))

### Features

* switch bots per pull request with labels the gate counts ([#137](https://github.com/udondan/review-loop/issues/137)) ([5473d03](https://github.com/udondan/review-loop/commit/5473d032dbf58052c86efdb80b90326209231ed8))


### Bug Fixes

* don't hang in rlp plugin update when codex can't reach its remote marketplaces ([#135](https://github.com/udondan/review-loop/issues/135)) ([7dbb91b](https://github.com/udondan/review-loop/commit/7dbb91bf01a126c11a40994ca9b7cec74304fc63))

## [0.1.10](https://github.com/udondan/review-loop/compare/v0.1.9...v0.1.10) (2026-12-18)


### Bug Fixes

* wait in rlp fixed for a commit that was just pushed ([#133](https://github.com/udondan/review-loop/issues/133)) ([66ea68d](https://github.com/udondan/review-loop/commit/66ea68d1161c249e8c05500f34c2c3a34bcdc487))

## [0.1.9](https://github.com/udondan/review-loop/compare/v0.1.8...v0.1.9) (2026-12-17)


### Features

* install the plugins for Claude Code and Codex with rlp plugin ([#131](https://github.com/udondan/review-loop/issues/131)) ([ce10b93](https://github.com/udondan/review-loop/commit/ce10b9387332a48a26eaa47065359fe1e63f5c37))


### Bug Fixes

* draw the band and the pane so they work in VS Code ([#126](https://github.com/udondan/review-loop/issues/126)) ([4726749](https://github.com/udondan/review-loop/commit/4726749edea2e3af312abfd46f3d391f579bc8e3))


### Dependencies

* **deps:** update rust crate rmcp to v3.14.0 ([#130](https://github.com/udondan/review-loop/issues/130)) ([7e94b11](https://github.com/udondan/review-loop/commit/7e94b1151736af61dc0ecf00a507e010c0f2429d))

## [0.1.8](https://github.com/udondan/review-loop/compare/v0.1.7...v0.1.8) (2026-12-17)


### Features

* put the badges of the band in columns across its lines ([#125](https://github.com/udondan/review-loop/issues/125)) ([c02fb76](https://github.com/udondan/review-loop/commit/c02fb76ca56ca43498f43f8a3f36ad4fd17c5a89))
* show the checks and findings of a pull request in tabs of the pane ([#124](https://github.com/udondan/review-loop/issues/124)) ([f9a70e3](https://github.com/udondan/review-loop/commit/f9a70e36903d91bb7efdae2281d166f89e0dc2ac))
* waive bots for a pull request with rlp waive ([#123](https://github.com/udondan/review-loop/issues/123)) ([318bd38](https://github.com/udondan/review-loop/commit/318bd38ff798eb0ce5a8f373802acfd4d1ed2459))


### Bug Fixes

* name the bot that will not review in the band, not waiting for reviews ([#119](https://github.com/udondan/review-loop/issues/119)) ([48842d9](https://github.com/udondan/review-loop/commit/48842d943391be12d4c19b3247e289e281fea5c4))
* remove what the store no longer needs ([#122](https://github.com/udondan/review-loop/issues/122)) ([71af4cf](https://github.com/udondan/review-loop/commit/71af4cf5d7918e91247365ba118265a3766d0bf7))
* report a rerun check with its new run in watch ([#121](https://github.com/udondan/review-loop/issues/121)) ([a280c90](https://github.com/udondan/review-loop/commit/a280c90e47eb30fb562fe1075012ead6104dd44e))

## [0.1.7](https://github.com/udondan/review-loop/compare/v0.1.6...v0.1.7) (2026-12-17)


### Features

* refresh the band as soon as rlp keeps something new of a pull request ([#115](https://github.com/udondan/review-loop/issues/115)) ([8e3bc95](https://github.com/udondan/review-loop/commit/8e3bc951e4fdf4cb685a2a07c03d1279a4f8a6c8))


### Bug Fixes

* show codex as reviewing while its summary comment says running ([#116](https://github.com/udondan/review-loop/issues/116)) ([79902fd](https://github.com/udondan/review-loop/commit/79902fd3bc2b6d877ffeb3c8d1370bc6e673ef22))
* show the background of the band's bots button in VS Code ([#110](https://github.com/udondan/review-loop/issues/110)) ([0170bff](https://github.com/udondan/review-loop/commit/0170bffabdbc289e74187135af969f8cd88157d4))

## [0.1.6](https://github.com/udondan/review-loop/compare/v0.1.5...v0.1.6) (2026-12-16)


### Bug Fixes

* show the review-bots band and pane in VS Code and other SDK hosts ([#104](https://github.com/udondan/review-loop/issues/104)) ([e2bc3f9](https://github.com/udondan/review-loop/commit/e2bc3f92c0ae2baf373bc83dd541e6686e4d4eae))


### Dependencies

* **deps:** update rust crate tokio to v1.54.2 ([#97](https://github.com/udondan/review-loop/issues/97)) ([3100398](https://github.com/udondan/review-loop/commit/3100398c30b0948858ab4080068c4b6e139217b0))

## [0.1.5](https://github.com/udondan/review-loop/compare/v0.1.4...v0.1.5) (2026-12-16)


### Features

* Codex plugin with the skill and the MCP server ([#83](https://github.com/udondan/review-loop/issues/83)) ([ff4961a](https://github.com/udondan/review-loop/commit/ff4961a9b49fd31033f37700994cb78a296108ff))
* count the check of a bot that another app runs as the bot's ([#89](https://github.com/udondan/review-loop/issues/89)) ([f59e2d5](https://github.com/udondan/review-loop/commit/f59e2d50414a7f554f884d3b9a2f2b92537c32de))
* waive a bot for pull requests from forks ([#92](https://github.com/udondan/review-loop/issues/92)) ([c131b26](https://github.com/udondan/review-loop/commit/c131b26c5ccec99f8c1737d063fadd87aaf7f6bb))


### Bug Fixes

* check the commit of a fix and let a wrong one be corrected ([#93](https://github.com/udondan/review-loop/issues/93)) ([87aefe5](https://github.com/udondan/review-loop/commit/87aefe518ba865ad4c128798bbb308fb24aad097))
* let a quota of an earlier head hold for later heads ([#91](https://github.com/udondan/review-loop/issues/91)) ([2df5d0f](https://github.com/udondan/review-loop/commit/2df5d0fe3de20a89f6c635a16f13f324748015d3))
* read the parts of a pull request at the same time ([#86](https://github.com/udondan/review-loop/issues/86)) ([1b52ea6](https://github.com/udondan/review-loop/commit/1b52ea6c03db2ba2ac09abd4606d00338b56b71d))
* read the review limit of Sourcery as a quota ([#90](https://github.com/udondan/review-loop/issues/90)) ([275e785](https://github.com/udondan/review-loop/commit/275e7857f6c6e1a524771fa5545944e3b7db91d4))
* refuse a max_reviews of 0 and stop counting at the limit ([#95](https://github.com/udondan/review-loop/issues/95)) ([e937b3d](https://github.com/udondan/review-loop/commit/e937b3d006e2cb8c8ccc4a586ea2483a57bc6a22))
* shorten the description of the action to fit the Marketplace ([#87](https://github.com/udondan/review-loop/issues/87)) ([869bdc2](https://github.com/udondan/review-loop/commit/869bdc2a98e11b7ea2cb08a952b7b39e6c81c1fd))
* take free texts that start with a hyphen ([#94](https://github.com/udondan/review-loop/issues/94)) ([efb5e50](https://github.com/udondan/review-loop/commit/efb5e5057c5fafe8fc78b47f48718bc2473d8119))

## [0.1.4](https://github.com/udondan/review-loop/compare/v0.1.3...v0.1.4) (2026-12-16)


### Features

* cap the reviews a bot gets on a pull request with max_reviews ([#63](https://github.com/udondan/review-loop/issues/63)) ([f8c2cf3](https://github.com/udondan/review-loop/commit/f8c2cf31ac2b1d9533a5edf7ec9466270224f9d5))
* Claude Code plugin with a pane to see and switch the review bots ([#61](https://github.com/udondan/review-loop/issues/61)) ([456a9bc](https://github.com/udondan/review-loop/commit/456a9bcd2bdf983ba50f4408f0fd15514761193c))
* keep every part rlp reads of a pull request for --max-age ([#65](https://github.com/udondan/review-loop/issues/65)) ([ffe0bd8](https://github.com/udondan/review-loop/commit/ffe0bd8158c4081bd2831df423bec9d3bc20d0ac))
* remove a local choice of bots that only repeats the bots beneath it ([#80](https://github.com/udondan/review-loop/issues/80)) ([609905f](https://github.com/udondan/review-loop/commit/609905f44dba36e29739dbd03c5e86fa299339b8))


### Bug Fixes

* name the choice of bots for a checkout by a resolved path in a worktree ([#79](https://github.com/udondan/review-loop/issues/79)) ([3a75856](https://github.com/udondan/review-loop/commit/3a7585680138a354acc250dffe0f1044657a73bd))
* recognize the out-of-credits notice of Greptile as quota ([#64](https://github.com/udondan/review-loop/issues/64)) ([0e8b0e6](https://github.com/udondan/review-loop/commit/0e8b0e6d6d6ce9e54c61d0da5644e0498c2727ee))
* resolve the release of the action without the GitHub API ([#82](https://github.com/udondan/review-loop/issues/82)) ([0bff14f](https://github.com/udondan/review-loop/commit/0bff14f36a07cc33a683681a38cc50051e542a16))

## [0.1.3](https://github.com/udondan/review-loop/compare/v0.1.2...v0.1.3) (2026-12-16)


### Features

* ask a bot again for the same head with rlp request --again ([#62](https://github.com/udondan/review-loop/issues/62)) ([d39e846](https://github.com/udondan/review-loop/commit/d39e84625716547a55f0a46afbd5a65ec43600ae))
* ask the bots for a review from the gate ([#47](https://github.com/udondan/review-loop/issues/47)) ([873309e](https://github.com/udondan/review-loop/commit/873309eb75b21e0674674d7d77ee1a5d17d381e5))
* choose the active bots globally or per repository ([#51](https://github.com/udondan/review-loop/issues/51)) ([8a33e65](https://github.com/udondan/review-loop/commit/8a33e651d64d4712d97a3fe0cd27dca4d8d973f3))
* recognize reviews of the Claude Code GitHub Action ([#69](https://github.com/udondan/review-loop/issues/69)) ([21887e2](https://github.com/udondan/review-loop/commit/21887e273df5d01a1ec6ff13eaf5610378045b58))
* show how each bot reviewed a pull request in rlp bots ([#57](https://github.com/udondan/review-loop/issues/57)) ([eeb6a92](https://github.com/udondan/review-loop/commit/eeb6a921d2f3bf238d90e757840edc64610fb193))
* show when a bot is reviewing the head ([#59](https://github.com/udondan/review-loop/issues/59)) ([e092df8](https://github.com/udondan/review-loop/commit/e092df8e450ffb9f7cef35c8d164b98820a007d7))


### Bug Fixes

* ask a bot again that got no result after request.retry_secs ([#55](https://github.com/udondan/review-loop/issues/55)) ([fee5ff0](https://github.com/udondan/review-loop/commit/fee5ff01a2edab6e5f1026dd18230ce1650a41e6))
* ask a bot again while its clean streak lacks reviews ([#49](https://github.com/udondan/review-loop/issues/49)) ([b5ce2e5](https://github.com/udondan/review-loop/commit/b5ce2e57131845f0343586d1f11f46d15cb54d47))
* report a pull request that is behind a base that wants it up to date ([#56](https://github.com/udondan/review-loop/issues/56)) ([c7ea754](https://github.com/udondan/review-loop/commit/c7ea754b167ee7eaa122737bdeb3154f7ff58338))
* show Greptile as reviewing while its check runs ([#60](https://github.com/udondan/review-loop/issues/60)) ([3816980](https://github.com/udondan/review-loop/commit/3816980f14ab72cb18be0917b1942b4790f04e1a))
* treat the reply of Sourcery that too few reviewed lines are left as a quota ([#50](https://github.com/udondan/review-loop/issues/50)) ([16f2c1a](https://github.com/udondan/review-loop/commit/16f2c1a2ad338e5ac58fec9307f9003fe5d4b61d))
* treat the summary comment of CodeRabbit that the review limit is reached as a quota ([#52](https://github.com/udondan/review-loop/issues/52)) ([b3c7beb](https://github.com/udondan/review-loop/commit/b3c7beb2b1e2889ddd4630ee94e239d18a438d59))
* treat the summary of a Greptile security review as no finding ([#54](https://github.com/udondan/review-loop/issues/54)) ([50cbb81](https://github.com/udondan/review-loop/commit/50cbb8104c86e4c9ed564845b932c367dd72a37d))

## [0.1.2](https://github.com/udondan/review-loop/compare/v0.1.1...v0.1.2) (2026-12-14)


### Features

* waive the bots for pull requests by given authors or branches ([#44](https://github.com/udondan/review-loop/issues/44)) ([31355b8](https://github.com/udondan/review-loop/commit/31355b81e94b3e2445994c7d9c0e84c3057e8839))

## [0.1.1](https://github.com/udondan/review-loop/compare/v0.1.0...v0.1.1) (2026-12-14)


### Features

* a merge conflict keeps a pull request from being ready ([#35](https://github.com/udondan/review-loop/issues/35)) ([4e013b6](https://github.com/udondan/review-loop/commit/4e013b66e2acc906bc6fd9d2c3ab5c810acd2eda))
* built-in adapter for Graphite ([#29](https://github.com/udondan/review-loop/issues/29)) ([1c1de31](https://github.com/udondan/review-loop/commit/1c1de315dcfbe32f3f179319883d450e2fe99030))
* count results of rebased commits whose changes are the same ([#37](https://github.com/udondan/review-loop/issues/37)) ([50fc794](https://github.com/udondan/review-loop/commit/50fc794c3cffb7e11515bb1373ba79e50995203a))
* GitHub Action for the merge gate ([#34](https://github.com/udondan/review-loop/issues/34)) ([0f77079](https://github.com/udondan/review-loop/commit/0f77079b672de08d73da10e505434a32d9e982fb))
* identify bots by account ID and ignore comments that others edited ([#32](https://github.com/udondan/review-loop/issues/32)) ([7113d0b](https://github.com/udondan/review-loop/commit/7113d0b958e8d9d40c7910df4a6b03bbe9c5496f))
* rlp gate, the readiness of a pull request as a commit status ([#33](https://github.com/udondan/review-loop/issues/33)) ([fd0ba30](https://github.com/udondan/review-loop/commit/fd0ba30f99ff77fdf0464063126b8fba6d1fb90c))
* rlp merge, merges a pull request only if it is ready ([#36](https://github.com/udondan/review-loop/issues/36)) ([e6f4a58](https://github.com/udondan/review-loop/commit/e6f4a5841647b0bb2ae8146fbc214d48d78f497f))
* serve the commands as MCP server ([#19](https://github.com/udondan/review-loop/issues/19)) ([#25](https://github.com/udondan/review-loop/issues/25)) ([b5bbe00](https://github.com/udondan/review-loop/commit/b5bbe00d9c39e8f1b96d95d5796162fe2810b786))


### Bug Fixes

* a closed pull request is never ready ([#40](https://github.com/udondan/review-loop/issues/40)) ([7899e20](https://github.com/udondan/review-loop/commit/7899e20a8a388ca9cf5bce8c0adfc0772eb13e9f))
* a finding that raises a further problem is no repeat ([#39](https://github.com/udondan/review-loop/issues/39)) ([9f46683](https://github.com/udondan/review-loop/commit/9f46683fc610098fd4a26586c5a0f94dc794e83c))
* answer a finding once when watch and reject meet on it ([#38](https://github.com/udondan/review-loop/issues/38)) ([0bc6fc0](https://github.com/udondan/review-loop/commit/0bc6fc0fb918127a4f73a90a0d6a9f00ea229dff))
* read the Sourcery check of linked issues and its review budget ([#23](https://github.com/udondan/review-loop/issues/23)) ([45d40d6](https://github.com/udondan/review-loop/commit/45d40d6b7ee790f811f340c36b39eaa24fa69512))

## 0.1.0 (2026-12-12)


### Features

* bots that decline a review, and waivers ([#15](https://github.com/udondan/review-loop/issues/15)) ([4a90171](https://github.com/udondan/review-loop/commit/4a90171b6a3fc02314bcecb5d98e6497c4a32cb6))
* config and finding store ([#2](https://github.com/udondan/review-loop/issues/2)) ([a42f907](https://github.com/udondan/review-loop/commit/a42f9079b308f3996ce80349492e7f0cb61a773f))
* findings in reviews and comments with several ([#6](https://github.com/udondan/review-loop/issues/6)) ([7352066](https://github.com/udondan/review-loop/commit/7352066cc8a9963ecc8df5f041c6b35c41264fae))
* github forge with reject, fixed and record ([#4](https://github.com/udondan/review-loop/issues/4)) ([9e3daa6](https://github.com/udondan/review-loop/commit/9e3daa61b08159c48a004c61f0fbb9a98ef8cf28))
* read the results of all built-in bots ([#22](https://github.com/udondan/review-loop/issues/22)) ([ad2aea2](https://github.com/udondan/review-loop/commit/ad2aea2668f8564fe7e4f64b28f9a922507a1651))
* ready to merge check ([#9](https://github.com/udondan/review-loop/issues/9)) ([d49c4e2](https://github.com/udondan/review-loop/commit/d49c4e23626b0f261dc5b3508a71baa686c15c17))
* report how the findings of a pull request were handled ([#12](https://github.com/udondan/review-loop/issues/12)) ([b29940f](https://github.com/udondan/review-loop/commit/b29940fc02bf4a015206b5ada0cc05735198167c))
* request reviews from bots ([#8](https://github.com/udondan/review-loop/issues/8)) ([f42e7c9](https://github.com/udondan/review-loop/commit/f42e7c909cd3626cad0ce305fc0d097110efafcb))
* review state per bot and rlp status ([#7](https://github.com/udondan/review-loop/issues/7)) ([45e2d46](https://github.com/udondan/review-loop/commit/45e2d469b5e1b825f951753e1a12858fc0dc964c))
* rules that answer findings on every pull request ([#11](https://github.com/udondan/review-loop/issues/11)) ([f94d93e](https://github.com/udondan/review-loop/commit/f94d93ee2d1d990de393169b583f5525aa51789b))
* semantic repeat check ([#5](https://github.com/udondan/review-loop/issues/5)) ([c231132](https://github.com/udondan/review-loop/commit/c231132622e0577ca88e06841089381da2ad71a4))
* skill and instructions for coding agents ([#13](https://github.com/udondan/review-loop/issues/13)) ([3d3e3e6](https://github.com/udondan/review-loop/commit/3d3e3e6f1637b6a5c698b04a184ee5f89fc6f217))
* watch a pull request until it is ready ([#10](https://github.com/udondan/review-loop/issues/10)) ([fa3abb6](https://github.com/udondan/review-loop/commit/fa3abb6fa4c88009148d6cbf937eb15220c71696))


### Bug Fixes

* a withdrawn Sourcery approval is no finding ([#16](https://github.com/udondan/review-loop/issues/16)) ([aa29f50](https://github.com/udondan/review-loop/commit/aa29f50f64058e21d47164797a8ad55aecfe4114))
