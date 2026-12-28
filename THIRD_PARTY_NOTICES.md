# Third-party notices and licensing

The repository owner has not designated a license for Syntragram's original source in this milestone.

- [Slint 1.18.1](https://github.com/slint-ui/slint/tree/v1.18.1) offers GPL-3.0-only, the Slint Royalty-free License 2.0, and a separate commercial license. The royalty-free desktop terms provide a path without assigning a project license. A future binary distributor selecting this path must meet Slint's current notice and public badge requirements. No binaries are distributed here. Review the [license terms](https://slint.dev/legal/royalty-free/) before distributing.
- [TDLib 1.8.72](https://github.com/tdlib/td/blob/v1.8.72/LICENSE_1_0.txt) is under the Boost Software License 1.0 and is loaded from a separately provided library. Keep its notice and check licensing requirements for the native dependencies you distribute.
- Cargo resolves third-party dependencies and versions in `Cargo.lock`. Audit that graph and bundle applicable notices when packaging binaries, including fonts and native libraries.
