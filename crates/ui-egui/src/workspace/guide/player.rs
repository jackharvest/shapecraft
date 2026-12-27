//! Plays topics on a thread of its own, into a texture that the card shows.

use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use egui::mutex::{Mutex, RwLock};
use egui_wgpu::{RenderState, ScreenDescriptor};
use shapecraft_kernel::Kernel;

use super::stage::{Audience, FRAME, Halt, SEEN, Stage};
use super::topics::{TOPICS, Topic};
use crate::settings::Settings;
use crate::theme;
use crate::workspace::viewport::ViewportGpu;

/// A topic nobody touched for this long rests when its next round begins: the card offers to play it again.
const REST_S: u64 = 100;
/// The card wasn't drawn for this long though there was something new (the window is hidden): the play waits.
const UNSEEN_MS: u64 = 700;

struct Shared {
    born: Instant,
    stop: AtomicBool,
    resting: AtomicBool,
    /// When the card was drawn last, and since when something new waits for it, in ms since `born`.
    seen: AtomicU64,
    asked: AtomicU64,
    #[cfg(test)]
    painted: AtomicU64,
    /// The picture's size in pixels: the width in the upper half.
    size: AtomicU64,
    wanted: Mutex<Wanted>,
    shown: Mutex<Shown>,
}

/// What the card asks for.
struct Wanted {
    /// The topic's place among them. None: the card shows its list.
    topic: Option<usize>,
    /// How often it turned to a topic, and when it did last.
    turn: u64,
    since: Instant,
    settings: Settings,
}

/// What there is to see.
struct Shown {
    /// The turn it belongs to.
    turn: u64,
    /// The step being done, from 1 (0: none).
    step: usize,
    /// The picture, and a number that goes up with each new texture. None until its first frame is painted.
    picture: Option<(wgpu::TextureView, u64)>,
}

impl Shared {
    fn ms(&self) -> u64 {
        self.born.elapsed().as_millis() as u64
    }

    fn px(&self) -> [u32; 2] {
        let s = self.size.load(Relaxed);
        [(s >> 32) as u32, s as u32]
    }

    /// The topic to play and its turn, once there is one. None: it's over.
    fn next(&self) -> Option<(&'static Topic, u64)> {
        while !self.stop.load(Relaxed) {
            let w = self.wanted.lock();
            if let Some(t) = w.topic.and_then(|k| TOPICS.get(k)) {
                return Some((t, w.turn));
            }
            drop(w);
            std::thread::park();
        }
        None
    }
}

/// It goes from topic to topic with what it once made: the 3D view's renderer takes some graphics drivers two seconds.
pub(super) struct Player {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Player {
    /// Gets ready to play.
    pub fn start(rs: &RenderState, kernel: Arc<dyn Kernel>, settings: &Settings, ctx: &egui::Context) -> Self {
        let shared = Arc::new(Shared {
            born: Instant::now(),
            stop: AtomicBool::new(false),
            resting: AtomicBool::new(false),
            seen: AtomicU64::new(0),
            asked: AtomicU64::new(0),
            #[cfg(test)]
            painted: AtomicU64::new(0),
            size: AtomicU64::new(0),
            wanted: Mutex::new(Wanted { topic: None, turn: 0, since: Instant::now(), settings: settings.clone() }),
            shown: Mutex::new(Shown { turn: 0, step: 0, picture: None }),
        });
        let (sh, rs, ctx, on_tablet) = (shared.clone(), rs.clone(), ctx.clone(), crate::tablet::on_tablet());
        // (A workspace needs more room than a thread usually gets, as on the app's own.)
        let thread = std::thread::Builder::new().name("guide".into()).stack_size(8 << 20).spawn(move || {
            let run = std::panic::AssertUnwindSafe(|| run(&sh, &rs, kernel, ctx.clone(), on_tablet));
            // A failure here ends the picture, not the app.
            if std::panic::catch_unwind(run).is_err() {
                log::warn!("guide: the picture stopped");
            }
            sh.resting.store(true, Relaxed);
            ctx.request_repaint();
        });
        Self { shared, thread: thread.map_err(|e| log::warn!("guide: {e}")).ok() }
    }

    /// The card shows this topic now, its picture this many pixels big (with the title bar, which isn't shown).
    pub fn watch(&self, topic: usize, px: [u32; 2], settings: &Settings) {
        let sh = &self.shared;
        sh.size.store(u64::from(px[0].clamp(16, 8192)) << 32 | u64::from(px[1].clamp(16, 8192)), Relaxed);
        sh.seen.store(sh.ms(), Relaxed);
        let mut w = sh.wanted.lock();
        if w.topic != Some(topic) {
            *w = Wanted { topic: Some(topic), turn: w.turn + 1, since: Instant::now(), settings: settings.clone() };
            sh.resting.store(false, Relaxed);
        }
        drop(w);
        self.wake();
    }

    /// The card shows its list: whatever topic comes next starts from its beginning.
    pub fn leave(&self) {
        self.shared.wanted.lock().topic = None;
    }

    fn wake(&self) {
        if let Some(t) = &self.thread {
            t.thread().unpark();
        }
    }

    /// Of the topic that's watched: the step being done, from 1 (0: none), the picture, and a number that goes up with
    /// each new texture. None until it's there.
    pub fn shown(&self) -> Option<(usize, wgpu::TextureView, u64)> {
        let turn = self.shared.wanted.lock().turn;
        let s = self.shared.shown.lock();
        let (view, n) = s.picture.as_ref().filter(|_| s.turn == turn)?;
        Some((s.step, view.clone(), *n))
    }

    /// How long the card has been on its topic.
    pub fn watched(&self) -> Duration {
        self.shared.wanted.lock().since.elapsed()
    }

    pub fn resting(&self) -> bool {
        self.shared.resting.load(Relaxed)
    }

    /// How many frames it has painted.
    #[cfg(test)]
    pub fn painted(&self) -> u64 {
        self.shared.painted.load(Relaxed)
    }

    /// It ended for good (it was told to, it failed, or it couldn't start).
    pub fn ended(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Plays on, or rests at once.
    pub fn set_resting(&self, on: bool) {
        self.shared.resting.store(on, Relaxed);
        self.wake();
    }

    /// It ends with the frame it's in, or once it's ready to play.
    pub fn end(&self) {
        self.shared.stop.store(true, Relaxed);
        self.wake();
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.end();
    }
}

fn run(shared: &Arc<Shared>, rs: &RenderState, kernel: Arc<dyn Kernel>, card: egui::Context, on_tablet: bool) {
    crate::tablet::draw_as(on_tablet);
    let ctx = egui::Context::default();
    theme::install_fonts(&ctx);
    theme::apply_style(&ctx);
    let light = theme::is_light();
    // The app's own graphics device, so the card can show the texture as it is, with a painter of its own.
    let own = egui_wgpu::Renderer::new(&rs.device, rs.target_format, egui_wgpu::RendererOptions::default());
    let rs = RenderState { renderer: Arc::new(RwLock::new(own)), ..rs.clone() };
    let mut gpu = ViewportGpu::default();
    gpu.prepare(&rs);

    let settings = || shared.wanted.lock().settings.clone();
    let Some((topic, turn)) = shared.next() else { return };
    let mut screen = Screen {
        shared: shared.clone(),
        canvas: Canvas::new(rs.clone()),
        card,
        turn,
        next: Instant::now(),
        light,
        going: Screen::starts(),
    };
    let mut stage = match Stage::new(topic, ctx, Some(rs), kernel, &settings(), &mut screen) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("guide: {}: {e}", topic.id);
            return;
        }
    };
    stage.ws.gpu = gpu;
    loop {
        let mut end = stage.round();
        // Something is in its way: a while later it tries again.
        if let Err(Halt::Lost(what)) = &end {
            log::warn!("guide: {}: {what}", stage.topic.id);
            end = stage.wait(1.0);
        }
        if end.is_err() {
            let Some((next, _)) = shared.next() else { return };
            if let Err(e) = stage.turn_to(next, &settings()) {
                log::warn!("guide: {}: {e}", next.id);
                return;
            }
        }
    }
}

/// The card's picture as a stage's audience.
struct Screen {
    shared: Arc<Shared>,
    canvas: Canvas,
    card: egui::Context,
    /// The turn that's played.
    turn: u64,
    /// When the next frame is due.
    next: Instant,
    /// The theme the texts were last made for.
    light: bool,
    /// Since when it plays without anyone having asked again. None: it hasn't been asked at all (nothing is to move).
    going: Option<Instant>,
}

impl Screen {
    /// When a topic comes up: does it play right away?
    fn starts() -> Option<Instant> {
        crate::motion::enabled().then(Instant::now)
    }
}

impl Audience for Screen {
    fn scale(&self) -> f32 {
        self.shared.px()[0] as f32 / SEEN.right()
    }

    fn begins(&mut self) {
        if self.going.is_none_or(|since| since.elapsed().as_secs() >= REST_S) {
            // (Unless the card just turned to another topic.)
            let w = self.shared.wanted.lock();
            if w.turn == self.turn {
                self.shared.resting.store(true, Relaxed);
            }
            drop(w);
            self.card.request_repaint();
        }
    }

    fn show(&mut self, ctx: &egui::Context, new: Option<egui::FullOutput>, step: usize) -> bool {
        let sh = self.shared.clone();
        let (mut fresh, mut made) = (new.is_some(), None);
        if let Some(mut out) = new {
            let ppp = out.pixels_per_point;
            let prims = ctx.tessellate(std::mem::take(&mut out.shapes), ppp);
            made = self.canvas.paint(&prims, &out.textures_delta, sh.px(), ppp);
            // (The painter has them; egui checks that none was dropped unseen.)
            out.textures_delta.clear();
            #[cfg(test)]
            sh.painted.fetch_add(1, Relaxed);
        }
        let mut s = sh.shown.lock();
        fresh |= (s.turn, s.step) != (self.turn, step);
        (s.turn, s.step) = (self.turn, step);
        if let Some(view) = made {
            let n = s.picture.as_ref().map_or(0, |(_, n)| *n);
            s.picture = Some((view, n + 1));
        }
        drop(s);
        if fresh {
            if sh.asked.load(Relaxed) <= sh.seen.load(Relaxed) {
                sh.asked.store(sh.ms(), Relaxed);
            }
            self.card.request_repaint();
        }
        // On time, or right away when late. (A light and a dark theme differ in the texts' own style as well.)
        self.next = (self.next + Duration::from_secs_f64(FRAME)).max(Instant::now());
        std::thread::sleep(self.next.saturating_duration_since(Instant::now()));
        if std::mem::replace(&mut self.light, theme::is_light()) != theme::is_light() {
            theme::apply_style(ctx);
            ctx.request_repaint();
        }
        loop {
            // (While the card shows its list, this waits for the topic that comes after it.)
            let Some((_, turn)) = sh.next() else { return false };
            if std::mem::replace(&mut self.turn, turn) != turn {
                self.going = Self::starts();
                return false;
            }
            let (seen, asked) = (sh.seen.load(Relaxed), sh.asked.load(Relaxed));
            let resting = sh.resting.load(Relaxed);
            if !resting && (asked <= seen || sh.ms().saturating_sub(asked) <= UNSEEN_MS) {
                return true;
            }
            // Nobody looks, or it rests: nothing moves.
            if resting {
                self.going = Some(Instant::now());
            }
            self.next = Instant::now();
            std::thread::park();
        }
    }
}

/// A texture egui's shapes are painted into.
pub(super) struct Canvas {
    rs: RenderState,
    target: Option<(wgpu::Texture, wgpu::TextureView, [u32; 2])>,
}

impl Canvas {
    pub fn new(rs: RenderState) -> Self {
        Self { rs, target: None }
    }

    /// Paints a frame. A new texture (the first, or another size) is given back, for who shows it.
    pub fn paint(
        &mut self,
        prims: &[egui::ClippedPrimitive],
        delta: &egui::TexturesDelta,
        size: [u32; 2],
        ppp: f32,
    ) -> Option<wgpu::TextureView> {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let mut made = None;
        if self.target.as_ref().is_none_or(|t| t.2 != size) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("guide"),
                size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.rs.target_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            made = Some(view.clone());
            self.target = Some((texture, view, size));
        }
        let (_, view, _) = self.target.as_ref()?;
        let screen = ScreenDescriptor { size_in_pixels: size, pixels_per_point: ppp };
        let mut renderer = self.rs.renderer.write();
        for (id, deltas) in &delta.set {
            for d in deltas {
                renderer.update_texture(device, queue, *id, d);
            }
        }
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("guide") });
        let extra = renderer.update_buffers(device, queue, &mut enc, prims, &screen);
        {
            let mut pass = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("guide"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store },
                        depth_slice: None,
                    })],
                    ..Default::default()
                })
                .forget_lifetime();
            renderer.render(&mut pass, prims, &screen);
        }
        queue.submit(extra.into_iter().chain(std::iter::once(enc.finish())));
        for id in &delta.free {
            renderer.free_texture(id);
        }
        made
    }

    /// What it holds, as RGBA.
    #[cfg(test)]
    pub fn read(&self) -> Option<([u32; 2], Vec<u8>)> {
        let (device, queue) = (&self.rs.device, &self.rs.queue);
        let (texture, _, size) = self.target.as_ref()?;
        let row = (size[0] * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * size[1]),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        );
        let index = queue.submit(std::iter::once(enc.finish()));
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::Wait { submission_index: Some(index), timeout: Some(Duration::from_secs(5)) }).ok()?;
        let mut px = Vec::new();
        {
            let data = slice.get_mapped_range().ok()?;
            for y in 0..size[1] as usize {
                px.extend_from_slice(data.get(y * row as usize..y * row as usize + size[0] as usize * 4)?);
            }
        }
        if self.rs.target_format == wgpu::TextureFormat::Bgra8Unorm {
            for p in px.as_chunks_mut::<4>().0 {
                p.swap(0, 2);
            }
        }
        Some((*size, px))
    }
}
