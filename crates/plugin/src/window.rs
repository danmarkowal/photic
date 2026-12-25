//! A bare OpenGL child window that shows the pixel canvas.
//!
//! Key presses are passed on to the host unless a name is being typed, so the space bar keeps
//! starting and stopping the song while the plugin has focus. Undo and redo are the exception.
use baseview::gl::GlConfig;
use baseview::{Event, EventStatus, MouseButton, MouseEvent, ScrollDelta, Size, Window, WindowEvent, WindowHandler, WindowOpenOptions, WindowScalePolicy};
use glow::HasContext;
use keyboard_types::{Code, Key, KeyState, KeyboardEvent, Modifiers};
use nih_plug::editor::ParentWindowHandle;
use photic_ui::canvas::{H, W};
use photic_ui::Input;
use raw_window_handle::{HasRawWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Instant;

#[cfg(target_os = "macos")]
use crate::mac;
#[cfg(target_os = "macos")]
use objc::runtime::Object;

/// The smallest and largest window sizes, in tenths of the canvas.
pub const ZOOMS: (u32, u32) = (15, 40);
/// The largest zoom that fits a screen with room for the host's title bar.
fn zoom_for((w, h): (f64, f64)) -> u32 {
    let z = ((w - 8.0) / W as f64).min((h - 44.0) / H as f64) * 10.0;
    (z as u32).clamp(ZOOMS.0, ZOOMS.1)
}
/// The same for the largest screen there is, before the window exists.
pub fn largest_zoom() -> u32 {
    #[cfg(target_os = "macos")]
    if let Some(s) = mac::largest_screen() {
        return zoom_for(s);
    }
    ZOOMS.1
}

/// Where the picture sits in the window: top left corner and size of a canvas pixel, in points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}
/// Fits the whole picture into the visible part of the window, so that a host that refuses to
/// make room can never cut off the controls.
fn place(x: f64, y: f64, w: f64, h: f64) -> Place {
    let scale = (w / W as f64).min(h / H as f64);
    Place { x: x + (w - W as f64 * scale) / 2.0, y: y + (h - H as f64 * scale) / 2.0, scale }
}

/// What the window shows and reports to.
pub trait Screen: Send + 'static {
    /// Draws a frame of `W` x `H` RGBA pixels.
    fn frame(&mut self, input: Input) -> &[u8];
    fn typing(&self) -> bool;
    /// Undo or redo was pressed. False leaves the key to the host.
    fn step(&mut self, _back: bool) -> bool {
        false
    }
    /// Window size in logical pixels.
    fn size(&self) -> (u32, u32);
    /// Asks the host to make room for the current [`Self::size`].
    fn ask_resize(&mut self) -> bool;
    /// The largest zoom that fits the screen the window is on. `first` when it has just opened.
    fn fits(&mut self, _zoom: u32, _first: bool) {}
    /// The host did not make room for the size that was asked for.
    fn refused(&mut self) {}
    fn placed(&mut self, _: Place) {}
    /// Whether the window has lost its title bar, so that the picture has to stand in for it.
    fn bare(&mut self, _: bool) {}
    /// Whether a press here, in canvas pixels, moves the window. Asked only without a title bar.
    fn grab(&self, _x: f32, _y: f32) -> bool {
        false
    }
    /// True once after the person asked to close the window.
    fn closing(&mut self) -> bool {
        false
    }
}

/// Whether a key press means undo (true) or redo (false).
fn undo_key(k: &KeyboardEvent) -> Option<bool> {
    let main = if cfg!(target_os = "macos") { Modifiers::META } else { Modifiers::CONTROL };
    let held = k.modifiers & (Modifiers::META | Modifiers::CONTROL | Modifiers::ALT);
    if k.state != KeyState::Down || held != main {
        return None;
    }
    let letter = match &k.key {
        Key::Character(s) if s.len() == 1 && s.as_bytes()[0].is_ascii_alphabetic() => s.to_ascii_lowercase(),
        // Alphabets without a Z: go by where the key is.
        _ => match k.code {
            Code::KeyZ => "z".into(),
            Code::KeyY => "y".into(),
            _ => return None,
        },
    };
    match letter.as_str() {
        "z" => Some(!k.modifiers.contains(Modifiers::SHIFT)),
        "y" => Some(false),
        _ => None,
    }
}

struct Parent(ParentWindowHandle);
// SAFETY: hands on the handle the host gave us, which outlives the editor.
unsafe impl HasRawWindowHandle for Parent {
    fn raw_window_handle(&self) -> RawWindowHandle {
        match self.0 {
            ParentWindowHandle::X11Window(w) => {
                let mut h = raw_window_handle::XcbWindowHandle::empty();
                h.window = w;
                RawWindowHandle::Xcb(h)
            }
            ParentWindowHandle::AppKitNsView(v) => {
                let mut h = raw_window_handle::AppKitWindowHandle::empty();
                h.ns_view = v;
                RawWindowHandle::AppKit(h)
            }
            ParentWindowHandle::Win32Hwnd(w) => {
                let mut h = raw_window_handle::Win32WindowHandle::empty();
                h.hwnd = w;
                RawWindowHandle::Win32(h)
            }
        }
    }
}

struct Blit {
    gl: glow::Context,
    program: glow::Program,
    array: glow::VertexArray,
    texture: glow::Texture,
}

impl Blit {
    /// # Safety
    /// The context behind `gl` must be current.
    unsafe fn new(gl: glow::Context) -> Result<Self, String> {
        let program = gl.create_program()?;
        // One triangle that covers the window; no buffers needed.
        let vs = "#version 150\nout vec2 uv;\nvoid main(){vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);uv=vec2(p.x,1.0-p.y);gl_Position=vec4(p*2.0-1.0,0.0,1.0);}";
        let fs = "#version 150\nin vec2 uv;\nout vec4 c;\nuniform sampler2D t;\nvoid main(){c=vec4(texture(t,uv).rgb,1.0);}";
        for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
            let s = gl.create_shader(kind)?;
            gl.shader_source(s, src);
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                return Err(gl.get_shader_info_log(s));
            }
            gl.attach_shader(program, s);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        let array = gl.create_vertex_array()?;
        let texture = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        for (k, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
            (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
        }
        Ok(Blit { gl, program, array, texture })
    }
    /// # Safety
    /// The context must be current.
    unsafe fn draw(&self, px: &[u8], at: [i32; 4]) {
        let gl = &self.gl;
        gl.clear_color(0.0, 0.0, 0.0, 1.0);
        gl.clear(glow::COLOR_BUFFER_BIT);
        gl.viewport(at[0], at[1], at[2], at[3]);
        gl.disable(glow::FRAMEBUFFER_SRGB);
        gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
        gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, W, H, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(px)));
        gl.use_program(Some(self.program));
        gl.bind_vertex_array(Some(self.array));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
    }
}

struct Handler<S: Screen> {
    screen: S,
    blit: Option<Blit>,
    input: Input,
    last: Instant,
    click: Option<(Instant, f32, f32)>,
    size: (u32, u32),
    scale: f64,
    place: Place,
    frames: u32,
    /// When a new size was asked for, until the answer is clear.
    asked: Option<Instant>,
    bare: bool,
    /// Height of the title bar we removed, shared with [`Handle`]. Zero while it is still there.
    title: Arc<AtomicU32>,
    /// How often we removed it: a host that insists on one gets its way.
    tries: u32,
}

#[cfg(target_os = "macos")]
fn ns_view(w: &impl HasRawWindowHandle) -> Option<*mut Object> {
    match w.raw_window_handle() {
        RawWindowHandle::AppKit(a) if !a.ns_view.is_null() => Some(a.ns_view as *mut Object),
        _ => None,
    }
}

impl<S: Screen> Handler<S> {
    /// Takes the title bar off a window that holds nothing but us.
    /// # Safety
    /// `view` must be our live view, and this the main thread.
    #[cfg(target_os = "macos")]
    unsafe fn tend_bar(&mut self, view: *mut Object, size: (f64, f64)) {
        let title = f32::from_bits(self.title.load(Relaxed)) as f64;
        let bar = mac::bar(view, size, title);
        match bar {
            mac::Bar::Shown(h) if self.tries < 6 => {
                self.tries += 1;
                self.title.store((h as f32).to_bits(), Relaxed);
                mac::strip(view, size.1);
            }
            mac::Bar::Uneven => mac::fit(view, size.1),
            _ => {}
        }
        let bare = matches!(bar, mac::Bar::Gone | mac::Bar::Uneven);
        if bare != self.bare {
            self.bare = bare;
            self.screen.bare(bare);
        }
    }

    fn look_around(&mut self, _window: &Window) {
        let (w, h) = (self.size.0 as f64, self.size.1 as f64);
        #[allow(unused_mut)]
        let mut now = place(0.0, 0.0, w, h);
        #[cfg(target_os = "macos")]
        if let Some(view) = ns_view(_window) {
            // SAFETY: our own view, on the main thread, where the frame timer runs.
            unsafe {
                if let Some(r) = mac::visible(view) {
                    now = place(r.x, r.y, r.w, r.h);
                }
                if self.frames < 60 || self.frames % 10 == 0 {
                    self.tend_bar(view, (w, h));
                }
                if self.frames % 60 == 2 {
                    if let Some(s) = mac::screen_of(view) {
                        self.screen.fits(zoom_for(s), self.frames == 2);
                    }
                }
            }
        }
        self.frames = self.frames.wrapping_add(1).max(3 * (self.frames > 2) as u32);
        let full = place(0.0, 0.0, w, h).scale;
        if let Some(t) = self.asked {
            if now.scale > full * 0.97 {
                self.asked = None;
            } else if t.elapsed().as_millis() > 700 {
                self.asked = None;
                self.screen.refused();
            }
        }
        if now != self.place {
            self.place = now;
            self.screen.placed(now);
        }
    }
}

impl<S: Screen> WindowHandler for Handler<S> {
    fn on_frame(&mut self, window: &mut Window) {
        let want = self.screen.size();
        if want != self.size {
            // Only once per change, whatever the host answers.
            self.size = want;
            self.asked = Some(Instant::now());
            if self.screen.ask_resize() {
                window.resize(Size::new(want.0 as f64, want.1 as f64));
            }
        }
        self.look_around(window);
        let now = Instant::now();
        let mut i = self.input.clone();
        i.dt = (now - self.last).as_secs_f32();
        self.last = now;
        let k = &mut self.input;
        (k.pressed, k.released, k.right, k.double, k.back, k.enter, k.escape) = Default::default();
        k.scroll = 0.0;
        k.text.clear();
        if self.screen.closing() {
            #[cfg(target_os = "macos")]
            if let Some(view) = ns_view(window) {
                // SAFETY: our own view, on the main thread.
                unsafe { mac::close(view) };
            }
        }
        let px = self.screen.frame(i);
        let Some(ctx) = window.gl_context() else { return };
        // SAFETY: the context belongs to this window and is current between these calls.
        unsafe {
            ctx.make_current();
            if self.blit.is_none() {
                let gl = glow::Context::from_loader_function(|s| ctx.get_proc_address(s));
                match Blit::new(gl) {
                    Ok(b) => self.blit = Some(b),
                    Err(e) => nih_plug::nih_error!("OpenGL: {e}"),
                }
            }
            if let Some(b) = &self.blit {
                let (p, k) = (self.place, self.scale);
                let (w, h) = (W as f64 * p.scale, H as f64 * p.scale);
                // OpenGL counts from the bottom.
                let at = [p.x * k, (self.size.1 as f64 - p.y - h) * k, w * k, h * k];
                b.draw(px, at.map(|v| v.round() as i32));
            }
            ctx.swap_buffers();
            ctx.make_not_current();
        }
    }

    fn on_event(&mut self, _window: &mut Window, event: Event) -> EventStatus {
        if let Event::Keyboard(k) = &event {
            // Not in the middle of a drag, which would go on from the old value.
            let used = undo_key(k).is_some_and(|back| self.input.down || self.screen.step(back));
            #[cfg(target_os = "macos")]
            if mac::answer(used) {
                return EventStatus::Captured;
            }
            if used {
                return EventStatus::Captured;
            }
        }
        let i = &mut self.input;
        match event {
            Event::Mouse(m) => {
                match m {
                    MouseEvent::CursorMoved { position, modifiers } => {
                        let p = self.place;
                        i.x = ((position.x - p.x) / p.scale) as f32;
                        i.y = ((position.y - p.y) / p.scale) as f32;
                        i.shift = modifiers.contains(Modifiers::SHIFT);
                    }
                    MouseEvent::ButtonPressed { button: MouseButton::Left, modifiers } => {
                        // Control click is a right click on a Mac.
                        if modifiers.contains(Modifiers::CONTROL) {
                            i.right = true;
                            return EventStatus::Captured;
                        }
                        #[cfg(target_os = "macos")]
                        if self.bare && self.screen.grab(i.x, i.y) {
                            if let Some(view) = ns_view(_window) {
                                // SAFETY: our own view, on the main thread. macOS keeps the rest of
                                // this drag to itself, so the picture never hears of the press.
                                unsafe { mac::drag(view) };
                                return EventStatus::Captured;
                            }
                        }
                        i.down = true;
                        i.pressed = true;
                        i.command = modifiers.contains(Modifiers::META);
                        let now = Instant::now();
                        if self.click.is_some_and(|(t, x, y)| (now - t).as_millis() < 320 && (x - i.x).abs() + (y - i.y).abs() < 3.0) {
                            i.double = true;
                            self.click = None;
                        } else {
                            self.click = Some((now, i.x, i.y));
                        }
                    }
                    MouseEvent::ButtonReleased { button: MouseButton::Left, .. } => {
                        i.down = false;
                        i.released = true;
                    }
                    MouseEvent::ButtonPressed { button: MouseButton::Right, .. } => i.right = true,
                    MouseEvent::WheelScrolled { delta, .. } => {
                        i.scroll += match delta {
                            ScrollDelta::Lines { y, .. } => y * 8.0,
                            ScrollDelta::Pixels { y, .. } => y,
                        }
                    }
                    MouseEvent::CursorLeft if !i.down => (i.x, i.y) = (-99.0, -99.0),
                    _ => {}
                }
                EventStatus::Captured
            }
            Event::Keyboard(k) if self.screen.typing() => {
                if k.state == KeyState::Down {
                    match k.key {
                        Key::Backspace => i.back = true,
                        Key::Enter => i.enter = true,
                        Key::Escape => i.escape = true,
                        Key::Character(s) => i.text.push_str(&s),
                        _ => {}
                    }
                }
                EventStatus::Captured
            }
            Event::Window(WindowEvent::Resized(info)) => {
                self.scale = info.scale();
                EventStatus::Captured
            }
            _ => EventStatus::Ignored,
        }
    }
}

pub struct Handle {
    window: baseview::WindowHandle,
    title: Arc<AtomicU32>,
}
// SAFETY: the host opens and drops editors on its main thread, as nih_plug's own editors assume.
unsafe impl Send for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        // A host that keeps the window for something else gets its title bar back.
        #[cfg(target_os = "macos")]
        if let (Some(view), h) = (ns_view(&self.window), f32::from_bits(self.title.load(Relaxed))) {
            if h > 0.0 && self.window.is_open() {
                // SAFETY: the view lives until it is closed below, and hosts do this on the main thread.
                unsafe { mac::restore(view, h as f64) };
            }
        }
        self.window.close();
    }
}

pub fn open(parent: ParentWindowHandle, screen: impl Screen, scale: Option<f32>) -> Handle {
    let size = screen.size();
    let options = WindowOpenOptions {
        title: "PHOTIC".into(),
        size: Size::new(size.0 as f64, size.1 as f64),
        scale: scale.map_or(WindowScalePolicy::SystemScaleFactor, |s| WindowScalePolicy::ScaleFactor(s as f64)),
        gl_config: Some(GlConfig { version: (3, 2), samples: None, srgb: false, double_buffer: true, vsync: false, ..Default::default() }),
    };
    let title = Arc::new(AtomicU32::new(0));
    let mine = title.clone();
    let window = Window::open_parented(&Parent(parent), options, move |_| Handler {
        screen,
        blit: None,
        input: Input { x: -99.0, y: -99.0, ..Default::default() },
        last: Instant::now(),
        click: None,
        size,
        scale: scale.unwrap_or(1.0) as f64,
        place: place(0.0, 0.0, size.0 as f64, size.1 as f64),
        frames: 0,
        asked: None,
        bare: false,
        title: mine,
        tries: 0,
    });
    #[cfg(target_os = "macos")]
    if let Some(view) = ns_view(&window) {
        // SAFETY: the view was made just now, on the thread the host opens editors on.
        unsafe {
            mac::take_presses(view);
            mac::take_undo(view);
        }
    }
    Handle { window, title }
}
