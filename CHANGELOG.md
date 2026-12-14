# Changelog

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
