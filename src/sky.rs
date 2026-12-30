//! The Aurora sky behind every screen: slow ribbons of teal, green and violet light, a nebula that
//! drifts after the mouse, and a field of twinkling stars that shy away from the mouse and swirl
//! around it, then settle back where they were.

use std::cell::{Cell, RefCell};
use std::f64::consts::TAU;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use leptos::html;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

/// A tiny fixed-seed random generator, so the stars are in the same places every launch.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 33) as f64) / ((1u64 << 31) as f64)
    }
}

/// The nebula's clouds: how quickly each one catches up with the mouse, and the slow loop it
/// drifts around the pointer (radius in pixels, speed, starting angle). The quick, small clouds
/// lead and the big, slow ones trail behind like gas.
const CLOUDS: [(f64, f64, f64, f64); 4] = [
    (0.090, 40.0, 0.35, 0.0),
    (0.055, 90.0, -0.22, 2.1),
    (0.032, 140.0, 0.16, 4.0),
    (0.018, 190.0, -0.11, 1.0),
];

const STAR_COUNT: usize = 420;
/// How far from the mouse the stars feel it, in pixels.
const REACH: f64 = 170.0;
/// Star tints: mostly white, some teal, violet and pink.
const TINTS: [&str; 4] = ["#ffffff", "#9ff5e6", "#c9b5ff", "#f3c2ff"];

struct Star {
    /// Home position, as a share of the window.
    hx: f64,
    hy: f64,
    /// How far it has been pushed from home, in pixels.
    dx: f64,
    dy: f64,
    radius: f64,
    glow: f64,
    twinkle_speed: f64,
    twinkle_phase: f64,
    /// Far stars move less with the mouse than near ones.
    depth: f64,
    tint: usize,
}

fn make_stars() -> Vec<Star> {
    let mut rng = Lcg(0xA2C_31A);
    (0..STAR_COUNT)
        .map(|_| {
            let r = rng.next();
            // Mostly tiny stars, a few bright ones.
            let radius = 0.6 + r * r * r * 1.8;
            let tint_roll = rng.next();
            Star {
                hx: rng.next(),
                hy: rng.next(),
                dx: 0.0,
                dy: 0.0,
                radius,
                glow: 0.4 + rng.next() * 0.6,
                twinkle_speed: 0.6 + rng.next() * 1.6,
                twinkle_phase: rng.next() * TAU,
                depth: 0.35 + rng.next() * 0.65,
                tint: if tint_roll < 0.72 { 0 } else if tint_roll < 0.84 { 1 } else if tint_roll < 0.94 { 2 } else { 3 },
            }
        })
        .collect()
}

#[component]
pub fn Sky() -> impl IntoView {
    let sky_ref = NodeRef::<html::Div>::new();
    let canvas_ref = NodeRef::<html::Canvas>::new();
    let cloud_refs: [NodeRef<html::Div>; 4] = std::array::from_fn(|_| NodeRef::new());
    let started = StoredValue::new(false);
    // Set when the sky leaves the screen (the still background took its place), so its loop ends.
    let gone = Arc::new(AtomicBool::new(false));
    {
        let gone = gone.clone();
        on_cleanup(move || gone.store(true, Ordering::Relaxed));
    }

    Effect::new(move |_| {
        let (Some(sky), Some(canvas)) = (sky_ref.get(), canvas_ref.get()) else { return };
        let clouds: Vec<_> = cloud_refs.iter().filter_map(|r| r.get()).collect();
        if clouds.len() == CLOUDS.len() && !started.get_value() {
            started.set_value(true);
            animate(sky, canvas, clouds, gone.clone());
        }
    });

    view! {
        <div class="sky" aria-hidden="true" node_ref=sky_ref>
            <div class="aurora-layer">
                <div class="aurora a1"></div>
                <div class="aurora a2"></div>
                <div class="aurora a3"></div>
                <div class="aurora a4"></div>
            </div>
            <div class="nebula">
                {cloud_refs
                    .into_iter()
                    .enumerate()
                    .map(|(i, r)| view! { <div class=format!("cloud c{}", i + 1) node_ref=r><i></i><b></b></div> })
                    .collect_view()}
            </div>
            <canvas class="stars" node_ref=canvas_ref></canvas>
            <div class="vignette"></div>
        </div>
    }
}

fn window_size() -> (f64, f64) {
    let w = web_sys::window().unwrap();
    let get = |v: Result<JsValue, JsValue>, fallback| v.ok().and_then(|v| v.as_f64()).unwrap_or(fallback);
    (get(w.inner_width(), 1440.0), get(w.inner_height(), 900.0))
}

/// Every frame: ease each nebula cloud toward the mouse, stir it brighter while the mouse moves,
/// shift the aurora a little the other way for depth, and draw the stars.
fn animate(sky: web_sys::HtmlDivElement, canvas: web_sys::HtmlCanvasElement, clouds: Vec<web_sys::HtmlDivElement>, gone: Arc<AtomicBool>) {
    let Some(win) = web_sys::window() else { return };
    let Some(ctx) = canvas
        .get_context("2d")
        .ok()
        .flatten()
        .and_then(|c| c.dyn_into::<web_sys::CanvasRenderingContext2d>().ok())
    else {
        return;
    };
    let (w, h) = window_size();
    // Where the mouse is, or None while it is outside the window.
    let mouse = Rc::new(Cell::new(None::<(f64, f64)>));
    let resting = (w * 0.5, h * 0.45);

    let reduced = win
        .match_media("(prefers-reduced-motion: reduce)")
        .ok()
        .flatten()
        .is_some_and(|m| m.matches());

    {
        let mouse = mouse.clone();
        let on_move = Closure::<dyn FnMut(web_sys::MouseEvent)>::new(move |e: web_sys::MouseEvent| {
            mouse.set(Some((e.client_x() as f64, e.client_y() as f64)));
        });
        let _ = win.add_event_listener_with_callback("mousemove", on_move.as_ref().unchecked_ref());
        on_move.forget();
    }
    {
        let mouse = mouse.clone();
        let on_leave = Closure::<dyn FnMut(web_sys::MouseEvent)>::new(move |e: web_sys::MouseEvent| {
            if e.related_target().is_none() {
                mouse.set(None);
            }
        });
        let _ = win.add_event_listener_with_callback("mouseout", on_leave.as_ref().unchecked_ref());
        on_leave.forget();
    }

    let mut stars = make_stars();
    let mut pos: Vec<(f64, f64)> = vec![resting; clouds.len()];
    let mut target = resting;
    let mut energy = 0.0_f64;
    let mut canvas_size = (0u32, 0u32);

    let frame: Rc<RefCell<Option<Closure<dyn FnMut(f64)>>>> = Rc::new(RefCell::new(None));
    let next = frame.clone();
    let mut drawn = 0.0_f64;
    *frame.borrow_mut() = Some(Closure::new(move |time: f64| {
        if gone.load(Ordering::Relaxed) {
            // The sky closed: let the loop, the stars and the canvas go.
            next.borrow_mut().take();
            return;
        }
        if !crate::pace::due(&mut drawn, time) {
            if let Some(cb) = next.borrow().as_ref() {
                let _ = web_sys::window().unwrap().request_animation_frame(cb.as_ref().unchecked_ref());
            }
            return;
        }
        let (w, h) = window_size();
        let t = time / 1000.0;
        let pointer = mouse.get();
        if let Some(p) = pointer {
            target = p;
        }

        // The nebula.
        let before = pos[0];
        for (i, cloud) in clouds.iter().enumerate() {
            let (ease, radius, speed, phase) = CLOUDS[i];
            let (ease, radius) = if reduced { (1.0, 0.0) } else { (ease, radius) };
            let angle = t * speed + phase;
            let gx = target.0 + angle.cos() * radius;
            let gy = target.1 + angle.sin() * radius * 0.7;
            pos[i].0 += (gx - pos[i].0) * ease;
            pos[i].1 += (gy - pos[i].1) * ease;
            let _ = web_sys::HtmlElement::style(cloud)
                .set_property("transform", &format!("translate3d({:.1}px,{:.1}px,0)", pos[i].0, pos[i].1));
        }
        let moved = ((pos[0].0 - before.0).powi(2) + (pos[0].1 - before.1).powi(2)).sqrt();
        energy = energy * 0.95 + moved * 0.05;
        let px = pos[3].0 / w - 0.5;
        let py = pos[3].1 / h - 0.5;
        let style = web_sys::HtmlElement::style(&sky);
        let _ = style.set_property("--energy", &format!("{:.3}", (energy / 12.0).min(1.0)));
        let _ = style.set_property("--px", &format!("{px:.4}"));
        let _ = style.set_property("--py", &format!("{py:.4}"));

        // The stars: sharp on high-density screens.
        let dpr = web_sys::window().map(|w| w.device_pixel_ratio()).unwrap_or(1.0).max(1.0);
        let size = ((w * dpr) as u32, (h * dpr) as u32);
        if size != canvas_size {
            canvas.set_width(size.0);
            canvas.set_height(size.1);
            canvas_size = size;
        }
        let _ = ctx.set_transform(dpr, 0.0, 0.0, dpr, 0.0, 0.0);
        ctx.clear_rect(0.0, 0.0, w, h);

        for tint in 0..TINTS.len() {
            ctx.set_fill_style_str(TINTS[tint]);
            for s in stars.iter_mut().filter(|s| s.tint == tint) {
                // Far stars drift less with the mouse, for depth.
                let home_x = s.hx * w - px * 18.0 * s.depth;
                let home_y = s.hy * h - py * 12.0 * s.depth;

                // Push away from the mouse, with a little swirl around it; ease back home otherwise.
                let (mut want_x, mut want_y) = (0.0, 0.0);
                if let (Some((mx, my)), false) = (pointer, reduced) {
                    let (ax, ay) = (home_x - mx, home_y - my);
                    let dist = (ax * ax + ay * ay).sqrt().max(0.001);
                    if dist < REACH {
                        let push = (1.0 - dist / REACH).powi(2) * 70.0 * (0.6 + s.depth * 0.6);
                        let (nx, ny) = (ax / dist, ay / dist);
                        want_x = nx * push - ny * push * 0.45;
                        want_y = ny * push + nx * push * 0.45;
                    }
                }
                s.dx += (want_x - s.dx) * 0.09;
                s.dy += (want_y - s.dy) * 0.09;

                let x = home_x + s.dx;
                let y = home_y + s.dy;
                let twinkle = if reduced { 1.0 } else { 0.55 + 0.45 * (t * s.twinkle_speed + s.twinkle_phase).sin() };
                // Stars that were pushed glow a little brighter.
                let stirred = ((s.dx * s.dx + s.dy * s.dy).sqrt() / 60.0).min(1.0);
                let alpha = (s.glow * twinkle + stirred * 0.35).min(1.0);

                if s.radius > 1.1 {
                    ctx.set_global_alpha(alpha * 0.14);
                    ctx.begin_path();
                    let _ = ctx.arc(x, y, s.radius * 3.4, 0.0, TAU);
                    ctx.fill();
                }
                ctx.set_global_alpha(alpha);
                ctx.begin_path();
                let _ = ctx.arc(x, y, s.radius, 0.0, TAU);
                ctx.fill();
            }
        }
        ctx.set_global_alpha(1.0);

        if let Some(cb) = next.borrow().as_ref() {
            let _ = web_sys::window().unwrap().request_animation_frame(cb.as_ref().unchecked_ref());
        }
    }));
    let first = frame.borrow().as_ref().map(|cb| win.request_animation_frame(cb.as_ref().unchecked_ref()));
    drop(first);
}
