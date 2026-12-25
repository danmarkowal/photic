//! Opens the real editor window in an invisible stand-in for a host's plugin window, and checks
//! that the whole picture shows, that the title bar goes, and that the window can still be moved
//! and closed. AppKit needs the main thread, hence no test harness.
#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::run()
}

#[cfg(target_os = "macos")]
mod mac {
    use nih_plug::editor::ParentWindowHandle;
    use objc::declare::ClassDecl;
    use objc::runtime::{Class, Object, Sel, BOOL, NO, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use photic::window::{self, Place, Screen};
    use photic_ui::canvas::{H, W};
    use photic_ui::Input;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use std::sync::{Arc, Mutex};

    #[repr(C)]
    #[derive(Clone, Copy, Debug)]
    struct Rect(f64, f64, f64, f64);
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Pair(f64, f64);

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Host {
        /// Resizes the window's content, as asked.
        Grows,
        /// Says yes and does nothing.
        Refuses,
        /// Works out the window's height itself, title bar included.
        Counts,
        /// Has controls of its own beside the plugin.
        Shares,
        /// Has no title bar to begin with.
        Plain,
    }

    static DRAGS: AtomicUsize = AtomicUsize::new(0);
    static CLOSES: AtomicUsize = AtomicUsize::new(0);

    /// A panel that notes drags and closing instead of carrying them out.
    fn panel() -> &'static Class {
        extern "C" fn drag(_: &Object, _: Sel, _: *mut Object) {
            DRAGS.fetch_add(1, SeqCst);
        }
        extern "C" fn should_close(_: &Object, _: Sel, _: *mut Object) -> BOOL {
            CLOSES.fetch_add(1, SeqCst);
            NO
        }
        let mut c = ClassDecl::new("PhoticTestPanel", class!(NSPanel)).unwrap();
        unsafe {
            c.add_method(sel!(performWindowDragWithEvent:), drag as extern "C" fn(&Object, Sel, *mut Object));
            c.add_method(sel!(windowShouldClose:), should_close as extern "C" fn(&Object, Sel, *mut Object) -> BOOL);
        }
        c.register()
    }

    #[derive(Default)]
    struct State {
        zoom: u32,
        place: Option<Place>,
        refused: bool,
        bare: bool,
        close: bool,
        frames: usize,
        presses: usize,
        pointer: (f32, f32),
        steps: Vec<bool>,
        idle: bool,
    }
    struct Fake {
        px: Vec<u8>,
        state: Arc<Mutex<State>>,
        window: usize,
        parent: usize,
        title: f64,
        host: Host,
    }
    impl Screen for Fake {
        fn frame(&mut self, i: Input) -> &[u8] {
            let mut s = self.state.lock().unwrap();
            s.frames += 1;
            s.presses += i.pressed as usize;
            s.pointer = (i.x, i.y);
            &self.px
        }
        fn typing(&self) -> bool {
            false
        }
        fn step(&mut self, back: bool) -> bool {
            let mut s = self.state.lock().unwrap();
            if !s.idle {
                s.steps.push(back);
            }
            !s.idle
        }
        fn size(&self) -> (u32, u32) {
            let z = self.state.lock().unwrap().zoom;
            (W as u32 * z / 10, H as u32 * z / 10)
        }
        fn ask_resize(&mut self) -> bool {
            let (w, h) = self.size();
            let (w, h) = (w as f64, h as f64);
            let (window, parent) = (self.window as *mut Object, self.parent as *mut Object);
            unsafe {
                match self.host {
                    Host::Grows | Host::Shares | Host::Plain => {
                        let _: () = msg_send![window, setContentSize: Pair(w, h + if self.host == Host::Shares { 60.0 } else { 0.0 })];
                        let _: () = msg_send![parent, setFrameSize: Pair(w, h)];
                    }
                    Host::Counts => {
                        let f: Rect = msg_send![window, frame];
                        let _: () = msg_send![window, setFrame: Rect(f.0, f.1, w, h + self.title) display: YES];
                        let _: () = msg_send![parent, setFrameSize: Pair(w, h)];
                    }
                    Host::Refuses => {}
                }
            }
            // Like NIH-plug's VST3 wrapper, which says yes whatever the host does.
            true
        }
        fn refused(&mut self) {
            self.state.lock().unwrap().refused = true;
        }
        fn placed(&mut self, p: Place) {
            self.state.lock().unwrap().place = Some(p);
        }
        fn bare(&mut self, b: bool) {
            self.state.lock().unwrap().bare = b;
        }
        fn grab(&self, x: f32, y: f32) -> bool {
            y < 31.0 && x < 84.0
        }
        fn closing(&mut self) -> bool {
            std::mem::take(&mut self.state.lock().unwrap().close)
        }
    }

    unsafe fn wait(seconds: f64) {
        let run: *mut Object = msg_send![class!(NSRunLoop), currentRunLoop];
        let until: *mut Object = msg_send![class!(NSDate), dateWithTimeIntervalSinceNow: seconds];
        let _: () = msg_send![run, runUntilDate: until];
    }

    /// Sends a mouse event through the application and the window, as macOS would. `x` and `y`
    /// are canvas pixels.
    unsafe fn mouse(window: *mut Object, kind: usize, x: f64, y: f64, k: f64) {
        let number: isize = msg_send![window, windowNumber];
        let at = Pair(x * k, H as f64 * k - y * k);
        let none = std::ptr::null_mut::<Object>();
        let e: *mut Object = msg_send![class!(NSEvent), mouseEventWithType: kind location: at modifierFlags: 0usize timestamp: 0.0f64 windowNumber: number context: none eventNumber: 0isize clickCount: 1isize pressure: 1.0f32];
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, postEvent: e atStart: YES];
        let mode: *mut Object = msg_send![class!(NSString), stringWithUTF8String: c"kCFRunLoopDefaultMode".as_ptr()];
        let e: *mut Object = msg_send![app, nextEventMatchingMask: 1usize << kind untilDate: none inMode: mode dequeue: YES];
        assert!(!e.is_null());
        let _: () = msg_send![app, sendEvent: e];
    }

    /// Offers a shortcut to the window the way macOS does before it looks at the menu.
    unsafe fn shortcut(window: *mut Object, letter: &std::ffi::CStr, code: u16, flags: usize) -> bool {
        let number: isize = msg_send![window, windowNumber];
        let s: *mut Object = msg_send![class!(NSString), stringWithUTF8String: letter.as_ptr()];
        let none = std::ptr::null_mut::<Object>();
        let e: *mut Object = msg_send![class!(NSEvent), keyEventWithType: 10usize location: Pair(0.0, 0.0) modifierFlags: flags timestamp: 0.0f64 windowNumber: number context: none characters: s charactersIgnoringModifiers: s isARepeat: NO keyCode: code];
        assert!(!e.is_null());
        let used: BOOL = msg_send![window, performKeyEquivalent: e];
        used == YES
    }

    pub fn run() {
        let panel = panel();
        for host in [Host::Grows, Host::Refuses, Host::Counts, Host::Shares, Host::Plain] {
            unsafe { with(host, panel) };
        }
        println!("window ok");
    }

    unsafe fn with(host: Host, panel: &Class) {
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, setActivationPolicy: 2isize];
        let none = std::ptr::null_mut::<Object>();
        let more = if host == Host::Shares { 60.0 } else { 0.0 };
        let mask = if host == Host::Plain { 0usize } else { 19 };
        let w: *mut Object = msg_send![panel, alloc];
        let w: *mut Object = msg_send![w, initWithContentRect: Rect(100.0, 100.0, 864.0, 540.0 + more) styleMask: mask backing: 2usize defer: NO];
        let _: () = msg_send![w, setReleasedWhenClosed: NO];
        // Never seen: fully clear, and behind everything.
        let _: () = msg_send![w, setAlphaValue: 0.0f64];
        let _: () = msg_send![w, setIgnoresMouseEvents: YES];
        let _: () = msg_send![w, orderBack: none];
        let content: *mut Object = msg_send![w, contentView];
        let parent: *mut Object = msg_send![class!(NSView), alloc];
        let parent: *mut Object = msg_send![parent, initWithFrame: Rect(0.0, 0.0, 864.0, 540.0)];
        let _: () = msg_send![content, addSubview: parent];
        let before: Rect = msg_send![w, frame];
        let title = before.3 - 540.0 - more;
        let frame = || -> Rect { msg_send![w, frame] };

        let state = Arc::new(Mutex::new(State { zoom: 15, ..Default::default() }));
        let fake = Fake { px: vec![90; (W * H * 4) as usize], state: state.clone(), window: w as usize, parent: parent as usize, title, host };
        let handle = window::open(ParentWindowHandle::AppKitNsView(parent as *mut _), fake, None);
        let look = |zoom: f64, what: &str| {
            let p = state.lock().unwrap().place.unwrap_or(Place { x: 0.0, y: 0.0, scale: 1.5 });
            println!("{host:?}, {what}: {p:?}, window {:?}, title {title}", frame());
            assert!((p.scale - zoom).abs() < 0.01, "{what}: wrong size");
            assert!(p.y.abs() < 0.5 || host == Host::Refuses && zoom < 3.0, "{what}: the picture is not at the top");
        };
        wait(0.4);
        assert!(state.lock().unwrap().frames > 3, "no frames were drawn");
        look(1.5, "opened");
        let ours = !matches!(host, Host::Shares | Host::Plain);
        assert_eq!(state.lock().unwrap().bare, ours);
        let f = frame();
        assert_eq!(f.3, 540.0 + if ours { 0.0 } else { more + title }, "height without the bar");
        assert_eq!((f.0, f.1), (before.0, before.1), "the picture moved on the screen");

        state.lock().unwrap().zoom = 30;
        wait(1.2);
        let k = if host == Host::Refuses { 1.5 } else { 3.0 };
        look(k, "larger");
        assert_eq!(state.lock().unwrap().refused, host == Host::Refuses);
        assert_eq!(state.lock().unwrap().bare, ours);
        if ours {
            assert_eq!(frame().3, H as f64 * k, "a gap where the bar was");
        }

        // At both sizes, the very top of the window belongs to the picture.
        for (zoom, k) in [(30, k), (15, 1.5)] {
            state.lock().unwrap().zoom = zoom;
            wait(0.4);
            look(k, "checked");
            if !ours {
                continue;
            }
            for (x, y, grab) in [(40.0, 3.0, true), (558.0, 6.0, false)] {
                let (drags, presses) = (DRAGS.load(SeqCst), state.lock().unwrap().presses);
                let kids: *mut Object = msg_send![parent, subviews];
                let view: *mut Object = msg_send![kids, objectAtIndex: 0usize];
                let number: isize = msg_send![w, windowNumber];
                let e: *mut Object = msg_send![class!(NSEvent), mouseEventWithType: 5usize location: Pair(x * k, H as f64 * k - y * k) modifierFlags: 0usize timestamp: 0.0f64 windowNumber: number context: none eventNumber: 0isize clickCount: 0isize pressure: 0.0f32];
                let _: () = msg_send![view, mouseMoved: e];
                wait(0.05);
                let (px, py) = state.lock().unwrap().pointer;
                assert!((px as f64 - x).abs() < 1.0 && (py as f64 - y).abs() < 1.0, "pointer at {px} {py}");
                mouse(w, 1, x, y, k);
                mouse(w, 2, x, y, k);
                wait(0.1);
                let (drags, presses) = (DRAGS.load(SeqCst) - drags, state.lock().unwrap().presses - presses);
                assert_eq!((drags, presses), (grab as usize, !grab as usize), "{host:?} at {x} {y}, scale {k}");
            }
        }

        // Undo and redo are ours, every other shortcut is the host's.
        let (cmd, shift, ctrl, alt) = (1usize << 20, 1usize << 17, 1usize << 18, 1usize << 19);
        assert!(shortcut(w, c"z", 6, cmd), "{host:?}: command Z went to the host");
        assert!(shortcut(w, c"z", 6, cmd | shift) && shortcut(w, c"Z", 6, cmd | shift) && shortcut(w, c"y", 16, cmd));
        assert!(shortcut(w, c"я", 6, cmd), "a keyboard without a Z");
        assert_eq!(std::mem::take(&mut state.lock().unwrap().steps), [true, false, false, false, true]);
        for (s, code, flags) in [(c"s", 1, cmd), (c"w", 13, cmd), (c"z", 6, 0), (c"z", 6, cmd | alt), (c"z", 6, cmd | ctrl), (c" ", 49, 0)] {
            assert!(!shortcut(w, s, code, flags), "{s:?} was taken from the host");
        }
        state.lock().unwrap().idle = true;
        assert!(!shortcut(w, c"z", 6, cmd), "nothing to undo, so it is the host's");
        state.lock().unwrap().idle = false;
        // A text field of the host that is being typed in keeps its own undo.
        let field: *mut Object = msg_send![class!(NSTextView), alloc];
        let field: *mut Object = msg_send![field, initWithFrame: Rect(0.0, 0.0, 50.0, 20.0)];
        let _: () = msg_send![content, addSubview: field];
        let was: *mut Object = msg_send![w, firstResponder];
        let _: BOOL = msg_send![w, makeFirstResponder: field];
        shortcut(w, c"z", 6, cmd);
        assert!(state.lock().unwrap().steps.is_empty(), "{host:?}: took undo from a text field");
        let _: BOOL = msg_send![w, makeFirstResponder: was];
        let _: () = msg_send![field, removeFromSuperview];

        let closes = CLOSES.load(SeqCst);
        state.lock().unwrap().close = true;
        wait(0.3);
        println!("{host:?}: close asked {}", CLOSES.load(SeqCst) - closes);
        if ours {
            assert_eq!(CLOSES.load(SeqCst) - closes, 1, "the host was not asked to close");
        }
        // The plugin goes but the window stays: its bar comes back.
        drop(handle);
        wait(0.2);
        if ours {
            let f = frame();
            let m: usize = msg_send![w, styleMask];
            assert_eq!((f.3, m), (540.0 + title, mask), "the window was not put back");
        }
        let _: () = msg_send![w, close];
        wait(0.1);
    }
}
