# micy-render

A small CPU rasterizer for egui, used by Micy instead of eframe's OpenGL or
wgpu backends.

It is vendored from the excellent
[`egui_software_backend`](https://github.com/DGriffin91/egui_software_backend)
0.0.3 by DGriffin91 (MIT OR Apache-2.0), through the
[`hdrshot-egui-backend`](https://crates.io/crates/hdrshot-egui-backend) fork
which ported it to egui 0.37. This copy is updated for egui 0.38:

- `ColorImage::pixels` is now accessed through its accessor;
- `Primitive::Clear` is handled (no-op here, the UI paints opaque backgrounds);
- `ImageData::resolution` replaces the deprecated `size`.

The original license files are kept in this directory. The rest of Micy is
GPL-3.0-or-later; this crate remains dual-licensed MIT OR Apache-2.0.
