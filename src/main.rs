// hdr-black-test - a tiny Wayland client that fills its window with ABSOLUTE BLACK and (by default)
// tags its surface via wp-color-management-v1 as sRGB. Purpose: empirically test whether tagging
// alone makes Hyprland composite our black as TRUE black on an OLED in HDR mode (bypassing the
// untagged-SDR->HDR lift), and specifically whether a cheap *sRGB* tag is enough.
//
//   cargo run            -> black window, tagged sRGB (TF=srgb, primaries=srgb)
//   cargo run -- --no-tag-> black window, NOT tagged (should look lifted/grey in HDR, like the bar)
//
// Compare the two windows' black against the desktop black on the OLED in HDR mode.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::os::fd::AsFd;

use wayland_client::{
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_buffer, wl_compositor, wl_registry, wl_shm, wl_shm_pool, wl_surface,
    },
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols::wp::color_management::v1::client::{
    wp_color_management_surface_v1, wp_color_manager_v1, wp_image_description_creator_params_v1,
    wp_image_description_v1,
};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};

const W: i32 = 700;
const H: i32 = 460;

struct State {
    running: bool,
    configured: bool,
    attached: bool,
    tag: bool,
    img_desc_ready: bool,
    img_desc_failed: bool,
    tag_applied: bool,
}

fn main() {
    let tag = !std::env::args().any(|a| a == "--no-tag");

    let conn = Connection::connect_to_env().expect("no Wayland connection");
    let (globals, mut queue) = registry_queue_init::<State>(&conn).expect("registry init");
    let qh = queue.handle();

    let compositor: wl_compositor::WlCompositor =
        globals.bind(&qh, 1..=6, ()).expect("wl_compositor");
    let shm: wl_shm::WlShm = globals.bind(&qh, 1..=1, ()).expect("wl_shm");
    let wm_base: xdg_wm_base::XdgWmBase = globals.bind(&qh, 1..=6, ()).expect("xdg_wm_base");

    let cm: Option<wp_color_manager_v1::WpColorManagerV1> = if tag {
        match globals.bind(&qh, 1..=1, ()) {
            Ok(c) => Some(c),
            Err(e) => {
                eprintln!("!! wp_color_manager_v1 not available: {e}. Run with --no-tag or check cm_enabled.");
                None
            }
        }
    } else {
        None
    };

    // --- surface + xdg toplevel ---
    let surface = compositor.create_surface(&qh, ());
    let xdg_surface = wm_base.get_xdg_surface(&surface, &qh, ());
    let toplevel = xdg_surface.get_toplevel(&qh, ());
    toplevel.set_title(format!("hdr-black-test ({})", if tag { "sRGB-tagged" } else { "UNtagged" }));
    toplevel.set_app_id("hdr-black-test".into());
    surface.commit();

    // --- shm buffer filled with opaque ABSOLUTE black (0xFF000000) ---
    let stride = W * 4;
    let size = (stride * H) as usize;
    let mut file = tempfile();
    {
        // ARGB8888 little-endian: bytes [B,G,R,A]; opaque black = [0,0,0,255]
        let px: [u8; 4] = 0xFF00_0000u32.to_ne_bytes();
        let mut buf = Vec::with_capacity(size);
        for _ in 0..(W * H) {
            buf.extend_from_slice(&px);
        }
        file.write_all(&buf).unwrap();
        file.flush().unwrap();
        file.seek(SeekFrom::Start(0)).unwrap();
    }
    let pool = shm.create_pool(file.as_fd(), size as i32, &qh, ());
    let buffer = pool.create_buffer(0, W, H, stride, wl_shm::Format::Argb8888, &qh, ());

    // --- build the sRGB image description (parametric) if tagging ---
    let mut img_desc: Option<wp_image_description_v1::WpImageDescriptionV1> = None;
    if let Some(cm) = &cm {
        let creator = cm.create_parametric_creator(&qh, ());
        creator.set_primaries_named(wp_color_manager_v1::Primaries::Srgb);
        creator.set_tf_named(wp_color_manager_v1::TransferFunction::Srgb);
        img_desc = Some(creator.create(&qh, ())); // consumes creator, returns image description
    }

    let mut state = State {
        running: true,
        configured: false,
        attached: false,
        tag,
        img_desc_ready: false,
        img_desc_failed: false,
        tag_applied: false,
    };

    println!(
        "hdr-black-test: {} window, {W}x{H}. Drag it onto the OLED in HDR mode and compare its black.",
        if tag { "sRGB-TAGGED" } else { "UNTAGGED" }
    );

    while state.running {
        queue.blocking_dispatch(&mut state).unwrap();

        if state.configured && !state.attached {
            // If tagging, make sure the image description is ready and applied before we present.
            if state.tag && !state.tag_applied {
                if state.img_desc_failed {
                    eprintln!("!! image description creation FAILED - showing untagged.");
                    state.tag = false;
                } else if state.img_desc_ready {
                    let cm = cm.as_ref().unwrap();
                    let id = img_desc.as_ref().unwrap();
                    let cm_surface = cm.get_surface(&surface, &qh, ());
                    cm_surface.set_image_description(
                        id,
                        wp_color_manager_v1::RenderIntent::Perceptual,
                    );
                    state.tag_applied = true;
                    println!("   -> surface tagged: sRGB primaries + sRGB transfer function.");
                } else {
                    continue; // wait for the "ready" event
                }
            }
            surface.attach(Some(&buffer), 0, 0);
            surface.damage_buffer(0, 0, W, H);
            surface.commit();
            state.attached = true;
        }
    }
}

fn tempfile() -> File {
    // a throwaway shm-backed file for the wl_shm pool
    let path = format!("/dev/shm/hdr-black-test-{}", std::process::id());
    let file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(&path)
        .expect("open /dev/shm file");
    let _ = std::fs::remove_file(&path); // unlink; fd stays valid
    file
}

// ---- event handling ----

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        wm: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for State {
    fn event(
        state: &mut Self,
        xdg_surface: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            xdg_surface.ack_configure(serial);
            state.configured = true;
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ()> for State {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Close = event {
            state.running = false;
        }
    }
}

impl Dispatch<wp_image_description_v1::WpImageDescriptionV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &wp_image_description_v1::WpImageDescriptionV1,
        event: wp_image_description_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_image_description_v1::Event::Ready { .. } => state.img_desc_ready = true,
            wp_image_description_v1::Event::Failed { cause, msg } => {
                eprintln!("image description failed: {cause:?} {msg}");
                state.img_desc_failed = true;
            }
            _ => {}
        }
    }
}

// no-event (or ignored-event) interfaces
delegate_noop!(State: ignore wl_compositor::WlCompositor);
delegate_noop!(State: ignore wl_surface::WlSurface);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore wp_color_manager_v1::WpColorManagerV1);
delegate_noop!(State: ignore wp_image_description_creator_params_v1::WpImageDescriptionCreatorParamsV1);
delegate_noop!(State: ignore wp_color_management_surface_v1::WpColorManagementSurfaceV1);
