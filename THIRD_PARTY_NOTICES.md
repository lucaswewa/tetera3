# Third-party notices

Tetera3 is under the MIT licence ([LICENSE](LICENSE)). Its Rust dependencies' licences are checked by `cargo deny` against `deny.toml`, and its app's npm packages by the app's own check (ADR-0007). This file holds the notices that some of them ask to be shown with Tetera3 itself, and, last, one for grblHAL's texts, which two commits of its history hold.

## libjpeg-turbo

From P1.05, Tetera3 encodes JPEG with libjpeg-turbo, which the `turbojpeg-sys` crate builds from source and links into Tetera3, as in Tetera. libjpeg-turbo is under three permissive licences: the IJG licence, the Modified (3-clause) BSD licence, and, for its SIMD code, the zlib licence. Their full texts, and the project's own summary of how to comply, are in [licenses/libjpeg-turbo](licenses/libjpeg-turbo/), from libjpeg-turbo 3.1.0 as `turbojpeg-sys` 1.2.0 vendors it, byte for byte:

| File | From | SHA-256 |
|---|---|---|
| `LICENSE.md` | `libjpeg-turbo/LICENSE.md` | `96f5b328adbb78eeaaec6980d73fd558cb1e4d62560ed615646bc3cf5e532430` |
| `README.ijg` | `libjpeg-turbo/README.ijg` | `75815e3bf6484201a3c3d17a1bbf10f2e8e3237f84df10a2357ea896db2a81d6` |

The owner allowed the IJG licence for `turbojpeg-sys` alone on 2026-12-21.

As the IJG licence asks:

> This software is based in part on the work of the Independent JPEG Group.

Tetera3's binaries use the TurboJPEG API, so the Modified BSD licence's text, in `licenses/libjpeg-turbo/LICENSE.md`, goes with them too.

## Zstandard

From P1.07, the dataset store compresses its frames with Zstandard, which the `zstd-sys` crate builds from source and links into Tetera3, as `turbojpeg-sys` does libjpeg-turbo. libzstd is under the BSD licence or the GPL-2.0, as its user chooses, and Tetera3 takes the BSD licence. Its decoders for legacy formats, which the `zstd` crate builds in by default, are under the 2-clause BSD licence. Each asks for its notice to go with the binaries. Both texts are in [licenses/zstd](licenses/zstd/), from `zstd-sys` 2.2.0+zstd.1.6.0, byte for byte:

| File | From | Copyright | SHA-256 |
|---|---|---|---|
| `LICENSE` | `zstd/LICENSE` | Meta Platforms, Inc. and affiliates | `7055266497633c9025b777c78eb7235af13922117480ed5c674677adc381c9d8` |
| `LICENSE.BSD-2-Clause` | `LICENSE.BSD-2-Clause`, for `zstd/lib/legacy/` | Yann Collet, 2013–2016 | `982cd76c8a6b5c597aa999be672c4f16b953eb6d074fe29c0a931d7aae2c8fc2` |

SQLite, which `libsqlite3-sys` builds in for the store's index, is in the public domain and asks for nothing.

## Swagger UI 5.33.0

From P1.00, the server's API pages, `/docs` and `/redoc`, load Swagger UI and ReDoc from the server itself, not from jsDelivr, so that they work without the internet: teta-wot's `docs-offline` feature compiles its copies of them into Tetera3's binaries. `cargo deny` sees only teta-wot's own licence, MIT, so their licences are said here. Each file in [licenses/swagger-ui](licenses/swagger-ui/) and [licenses/redoc](licenses/redoc/) is teta-wot's copy at `v0.2.0`, from `crates/teta-wot-http/assets/`, byte for byte, with the SHA-256 teta-wot's own `THIRD_PARTY_NOTICES.md` gives it.

- **From:** the npm package `swagger-ui-dist@5.33.0` ([swagger-api/swagger-ui](https://github.com/swagger-api/swagger-ui)), its `swagger-ui-bundle.js`, `swagger-ui.css`, `favicon-32x32.png` and `oauth2-redirect.js`.
- **Licence:** Apache-2.0, copyright SmartBear Software Inc. Its text is in `licenses/swagger-ui/LICENSE`, and its `NOTICE`, which the licence asks to go with it, in `licenses/swagger-ui/NOTICE`:

  > swagger-ui
  > Copyright 2020-2021 SmartBear Software Inc.

- **What it bundles:** the notices of the packages built into `swagger-ui-bundle.js` are in `licenses/swagger-ui/swagger-ui-bundle.js.LICENSE.txt`. They are under MIT, but for ieee754, under BSD-3-Clause, and DOMPurify, under Apache-2.0 or MPL-2.0, which Tetera3 takes as Apache-2.0.

| File | SHA-256 |
|---|---|
| `LICENSE` | `cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30` |
| `NOTICE` | `0d20d1adef18aee3f40dd258172155521ce702ac445cb5f7b7d60ed32dad2fb2` |
| `swagger-ui-bundle.js.LICENSE.txt` | `63818894e4b04cd0e3180d9cb20761e227a939121e7484f8e1d528227c756f89` |

## ReDoc 2.5.4

Compiled into Tetera3's binaries with Swagger UI, above, for `/redoc`.

- **From:** the npm package `redoc@2.5.4` ([Redocly/redoc](https://github.com/Redocly/redoc)), its `bundles/redoc.standalone.js`.
- **Licence:** MIT, copyright Rebilly, Inc. Its text is in `licenses/redoc/LICENSE`.
- **What it bundles:** the notices of the packages built into `redoc.standalone.js` are in `licenses/redoc/redoc.standalone.js.LICENSE.txt`. They are under MIT, but for DOMPurify, under Apache-2.0 or MPL-2.0, which Tetera3 takes as Apache-2.0.

| File | SHA-256 |
|---|---|
| `LICENSE` | `d3026d549cf68ab7355bcfa85877bf8f845b3334a7efbfdc63936432fb34ff0e` |
| `redoc.standalone.js.LICENSE.txt` | `eed602ec32e00b2b9df1984fbcc26a687b1b3193ec01961389c4b8439e6edf73` |

## OpenSeadragon 6.1.1

From M4, the app's deep-zoom viewer shows a stitched image with OpenSeadragon, which Vite builds into the app (P4.09). Its licence asks for its notice to go with the documentation of what is built from it, so the notice is here, beside the release's list of the app's packages.

- **From:** the npm package `openseadragon@6.1.1` ([openseadragon/openseadragon](https://github.com/openseadragon/openseadragon)), released on 2026-09-09, with no dependencies of its own. Added to `web/package.json` by M4's kickoff (P4.00).
- **Licence:** BSD-3-Clause, copyright 2009 CodePlex Foundation and 2010–2025 OpenSeadragon contributors. Its text is in `licenses/openseadragon/LICENSE.txt`, the package's own `LICENSE.txt`, byte for byte.

| File | SHA-256 |
|---|---|
| `LICENSE.txt` | `17da96b26ac706d2cbd06d4555dedb43026782f4943faf0156fe7acf89454228` |

## grblHAL's texts, in two commits of the history

Not part of Tetera3, nor used by it, but held by two commits of its history.

- **Where:** `spikes/grbl-probe/session.txt`, as first recorded from grblHAL's simulator, in the commits `00268f6` and `0261214` of 2026-12-27 (P0.06, [#142](https://github.com/lucaswewa/tetera3/pull/142)). It holds 170 lines of grblHAL's own texts: the descriptions of its settings, alarms and errors, as the simulator sends them.
- **Licence:** grblHAL's, the GNU General Public License, version 3 or later, not Tetera3's MIT licence.
- **Removed:** by the next commit, `85f6eb5`. No other commit of `main` holds them, as each was checked on 2026-12-27 and 2026-12-28.
