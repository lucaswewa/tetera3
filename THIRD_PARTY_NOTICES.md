# Third-party notices

Tetera3 is under the MIT licence ([LICENSE](LICENSE)). Its Rust dependencies' licences are checked by `cargo deny` against `deny.toml`, and its app's npm packages by the app's own check (ADR-0007). This file holds the notices that some of them ask to be shown with Tetera3 itself.

## libjpeg-turbo

From P1.05, Tetera3 encodes JPEG with libjpeg-turbo, which the `turbojpeg-sys` crate builds from source and links into Tetera3, as in Tetera. libjpeg-turbo is under three permissive licences: the IJG licence, the Modified (3-clause) BSD licence, and, for its SIMD code, the zlib licence. Their full texts, and the project's own summary of how to comply, are in [licenses/libjpeg-turbo](licenses/libjpeg-turbo/): `LICENSE.md` and `README.ijg`. The owner allowed the IJG licence for `turbojpeg-sys` alone on 2026-12-21.

As the IJG licence asks:

> This software is based in part on the work of the Independent JPEG Group.

Tetera3's binaries use the TurboJPEG API, so the Modified BSD licence's text, in `licenses/libjpeg-turbo/LICENSE.md`, goes with them too.
