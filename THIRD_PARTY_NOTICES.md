# Third-party notices and licensing

The repository owner has not designated a license for Syntragram's original source in this milestone.

- [Slint 1.18.1](https://github.com/slint-ui/slint/tree/v1.18.1) offers GPL-3.0-only, the Slint Royalty-free License 2.0, and a separate commercial license. The royalty-free desktop terms provide a path without assigning a project license. Syntragram’s top-level About page displays the built-in AboutSlint widget for the royalty-free license’s in-app attribution option. The private Linux preview includes the license text and dependency notices. Review the [license terms](https://slint.dev/legal/royalty-free/) before distributing.
- [TDLib 1.8.72](https://github.com/tdlib/td/blob/v1.8.72/LICENSE_1_0.txt) is under the Boost Software License 1.0 and is loaded from a separately provided library. Keep its notice and check licensing requirements for the native dependencies you distribute.
- [zbus 5.19.1](https://crates.io/crates/zbus/5.19.1) is MIT-licensed and provides Linux session D-Bus notification delivery.
- [ashpd 0.13.13](https://crates.io/crates/ashpd/0.13.13) uses the Linux XDG file chooser portal, and [rfd 0.18.0](https://crates.io/crates/rfd/0.18.0) uses the Windows file dialog. Both are MIT-licensed. [pollster 1.0.3](https://crates.io/crates/pollster/1.0.3) runs the Linux portal request on the chooser worker and is dual-licensed under MIT and Apache-2.0.
- [qrcode 0.15.0](https://crates.io/crates/qrcode/0.15.0) generates login QR codes locally. It is dual-licensed under MIT and Apache-2.0.
- [ring 0.17.14](https://crates.io/crates/ring/0.17.14) provides HKDF and authenticated encryption for the saved-profile draft journal. The locked crate is licensed under Apache-2.0 AND ISC and includes its upstream component notices.
- [windows 0.62.2](https://crates.io/crates/windows/0.62.2) provides the WinRT and app identity bindings used by the Windows toast backend. It is dual-licensed under MIT and Apache-2.0.
- Cargo resolves third-party dependencies and versions in `Cargo.lock`. Audit that graph and bundle applicable notices when packaging binaries, including fonts and native libraries.

The Linux and Windows audio player optionally loads [libsndfile](https://libsndfile.github.io/libsndfile/) (LGPL-2.1-or-later) and [SDL2](https://www.libsdl.org/) (zlib license). Linux uses the system runtimes. Windows portable setup can supply app-local copies. The supplied Syntragram packages omit these libraries. Codec support depends on the installed libsndfile build.
