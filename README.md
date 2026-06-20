# hdr-black-test

A tiny Wayland client that fills its window with absolute opaque black (`0xFF000000`)
and, by default, tags its surface as sRGB via `wp-color-management-v1`. It exists to
answer one question empirically:

**In HDR mode, does color-managing an SDR surface as sRGB make the compositor render
its black as true black (0 nits), or is the black still lifted to grey?**

## Why

On an OLED in HDR mode, some compositors composite SDR black `(0,0,0)` as a visibly
non-black grey instead of mapping 0 nits to 0 nits. The common advice is "color manage
your surface / tag your colors". This tests whether a correct sRGB tag is actually
enough.

## What it does

Two modes, same opaque-black window:

```sh
cargo run            # black window, surface tagged sRGB (primaries=sRGB, transfer=sRGB)
cargo run -- --no-tag  # black window, NOT tagged
```

The sRGB tag is built parametrically: `create_parametric_creator` ->
`set_primaries_named(Srgb)` + `set_tf_named(Srgb)` -> `create`, then on the
`Ready` event `get_surface(surface).set_image_description(desc, Perceptual)`.

Run both, drag each window onto the OLED with the output in HDR mode, and compare the
window's black against true desktop black.

## Result observed

On Hyprland 0.55.4 (NVIDIA RTX 4090, ASUS PG42UQ OLED, `cm = hdr`):

| surface | black on OLED in HDR |
|---|---|
| untagged | lifted grey |
| tagged sRGB | identical lifted grey |

So an sRGB tag does not help. The lift is in the sRGB to HDR conversion, not in tag
ambiguity. Only a full scRGB / windows-scRGB native surface (extended linear, where
0 maps to 0 nits and the SDR to HDR mapping is skipped entirely) reaches true black on
the same setup; that path is demonstrated by a separate project,
[vantapaper](https://github.com/Waltherion/vantapaper).

For reference, KDE Plasma (KWin) on the same hardware renders an SDR black wallpaper as
true black in HDR mode, so mapping SDR 0 nits to 0 nits is achievable.

## Build

```sh
cargo build
./target/debug/hdr-black-test            # or: --no-tag
```

Requires a compositor that advertises `wp_color_management_v1` (on Hyprland,
`render:cm_enabled = true`). If the protocol is missing, the program prints a hint and
you can still run it with `--no-tag`.

## License

Public domain / CC0. It is a throwaway diagnostic.
