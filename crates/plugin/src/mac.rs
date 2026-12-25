//! What PHOTIC asks of the host's window on macOS: how much of the view can be seen, and a window
//! without a title bar that can still be moved and closed.
//!
//! Anything that changes the window is put on the main queue. AppKit answers such changes by
//! calling straight back into our view, which must not happen while it is drawing a frame.
use objc::declare::ClassDecl;
use objc::runtime::{class_addMethod, Class, Imp, Object, Sel, BOOL, NO, YES};
use objc::{class, msg_send, sel, sel_impl};
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}
impl Rect {
    fn and(self, o: Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        Rect { x, y, w: (self.x + self.w).min(o.x + o.w) - x, h: (self.y + self.h).min(o.y + o.h) - y }
    }
}

const TITLED: usize = 1;
const FULL_SCREEN: usize = 1 << 14;
/// The content reaches to the top of the window, under the title bar.
const FULL_CONTENT: usize = 1 << 15;

/// The part of a view that shows, from its top left corner. AppKit's own `visibleRect` will not
/// do: views need not clip, so it can reach past the view and under the title bar.
/// # Safety
/// `view` must be a live, flipped `NSView`, and this the main thread. The same goes for every
/// other function here that takes a view.
pub unsafe fn visible(view: *mut Object) -> Option<Rect> {
    let mut r: Rect = msg_send![view, bounds];
    let window: *mut Object = msg_send![view, window];
    if window.is_null() {
        return None;
    }
    let content: *mut Object = msg_send![window, contentView];
    let mut v: *mut Object = msg_send![view, superview];
    while !v.is_null() {
        let b: Rect = msg_send![v, bounds];
        // Some hosts hang the plugin in a holder without a size.
        if b.w > 40.0 && b.h > 40.0 {
            r = r.and(msg_send![v, convertRect: b toView: view]);
        }
        if v == content {
            break;
        }
        v = msg_send![v, superview];
    }
    let bar = title_bar(window);
    if !bar.is_null() {
        let hidden: BOOL = msg_send![bar, isHidden];
        if hidden == NO {
            // A title bar that lies over the content.
            let free: Rect = msg_send![window, contentLayoutRect];
            r = r.and(msg_send![view, convertRect: free fromView: std::ptr::null_mut::<Object>()]);
        }
    }
    (r.w > 40.0 && r.h > 40.0).then_some(r)
}

/// The size of the screen the view is on.
/// # Safety
/// As for [`visible`].
pub unsafe fn screen_of(view: *mut Object) -> Option<(f64, f64)> {
    let window: *mut Object = msg_send![view, window];
    if window.is_null() {
        return None;
    }
    let screen: *mut Object = msg_send![window, screen];
    if screen.is_null() {
        return None;
    }
    let r: Rect = msg_send![screen, visibleFrame];
    Some((r.w, r.h))
}

/// Moves a file to the Trash and says where it is now.
pub fn trash(file: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let path = std::ffi::CString::new(file.to_str().ok_or("odd file name")?).map_err(|e| e.to_string())?;
    // SAFETY: Foundation calls that work on any thread; results are copied before the pool goes.
    unsafe {
        let pool: *mut Object = msg_send![class!(NSAutoreleasePool), new];
        let text: *mut Object = msg_send![class!(NSString), stringWithUTF8String: path.as_ptr()];
        let url: *mut Object = msg_send![class!(NSURL), fileURLWithPath: text];
        let files: *mut Object = msg_send![class!(NSFileManager), defaultManager];
        let (mut now, mut error) = (std::ptr::null_mut::<Object>(), std::ptr::null_mut::<Object>());
        let done: BOOL = msg_send![files, trashItemAtURL: url resultingItemURL: &mut now error: &mut error];
        let read = |s: *mut Object| {
            let c: *const std::ffi::c_char = if s.is_null() { std::ptr::null() } else { msg_send![s, UTF8String] };
            if c.is_null() { String::new() } else { std::ffi::CStr::from_ptr(c).to_string_lossy().into_owned() }
        };
        let answer = if done == YES {
            let p: *mut Object = if now.is_null() { now } else { msg_send![now, path] };
            Ok(read(p).into())
        } else {
            let why: *mut Object = if error.is_null() { error } else { msg_send![error, localizedDescription] };
            Err(read(why))
        };
        let _: () = msg_send![pool, drain];
        answer
    }
}

/// The largest screen, or nothing when asked away from the main thread.
pub fn largest_screen() -> Option<(f64, f64)> {
    // SAFETY: plain property reads, on the thread AppKit wants them on.
    unsafe {
        let main: BOOL = msg_send![class!(NSThread), isMainThread];
        if main == NO {
            return None;
        }
        let all: *mut Object = msg_send![class!(NSScreen), screens];
        let n: usize = msg_send![all, count];
        (0..n)
            .map(|i| {
                let s: *mut Object = msg_send![all, objectAtIndex: i];
                let r: Rect = msg_send![s, visibleFrame];
                (r.w, r.h)
            })
            .max_by(|a, b| (a.0 * a.1).total_cmp(&(b.0 * b.1)))
    }
}

/// The view that holds the title and the three round buttons.
unsafe fn title_bar(window: *mut Object) -> *mut Object {
    let button: *mut Object = msg_send![window, standardWindowButton: 0usize];
    if button.is_null() {
        return button;
    }
    let row: *mut Object = msg_send![button, superview];
    if row.is_null() {
        return row;
    }
    msg_send![row, superview]
}

/// The state of the window's title bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bar {
    /// Not ours to touch: PHOTIC shares the window with other things, or it has no bar.
    Leave,
    /// The window holds nothing but PHOTIC, so the bar can go. Its height.
    Shown(f64),
    Gone,
    /// The bar is gone, but the host sized the window as if it were there.
    Uneven,
}
/// `size` is what our view should measure, `title` the height of the bar if we removed one.
/// # Safety
/// As for [`visible`].
pub unsafe fn bar(view: *mut Object, size: (f64, f64), title: f64) -> Bar {
    let window: *mut Object = msg_send![view, window];
    if window.is_null() {
        return Bar::Leave;
    }
    let mask: usize = msg_send![window, styleMask];
    let holder = title_bar(window);
    if mask & TITLED == 0 || mask & FULL_SCREEN != 0 || holder.is_null() {
        return Bar::Leave;
    }
    let content: *mut Object = msg_send![window, contentView];
    let c: Rect = msg_send![content, frame];
    let hidden: BOOL = msg_send![holder, isHidden];
    let (over, wide) = (c.h - size.1, (c.w - size.0).abs() < 2.0);
    if mask & FULL_CONTENT != 0 && hidden == YES {
        return if wide && title > 0.0 && (over.abs() - title).abs() < 1.5 { Bar::Uneven } else { Bar::Gone };
    }
    let (frame, free): (Rect, Rect) = (msg_send![window, frame], msg_send![window, contentLayoutRect]);
    let height = frame.h - free.h;
    // Content that already lies under the bar is that much taller.
    let extra = if mask & FULL_CONTENT != 0 { height } else { 0.0 };
    if wide && (over.abs() < 2.0 || (over - extra).abs() < 2.0) && height > 0.0 {
        Bar::Shown(height)
    } else {
        Bar::Leave
    }
}

enum Job {
    /// Removes the bar and gives the window this height.
    Strip(f64),
    /// Gives the window this height, from the top.
    Fit(f64),
    /// Puts back a bar of this height if the window is still in use.
    Restore(f64),
    Drag(*mut Object),
    Close,
}

#[link(name = "objc", kind = "dylib")]
extern "C" {
    fn object_setClass(object: *mut Object, class: *const Class) -> *const Class;
}
#[link(name = "System", kind = "dylib")]
extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: extern "C" fn(*mut c_void));
}

/// Runs a job on the window once the current event or frame is over.
unsafe fn later(window: *mut Object, job: Job) {
    if window.is_null() {
        return;
    }
    let _: *mut Object = msg_send![window, retain];
    let context = Box::into_raw(Box::new((window, job)));
    dispatch_async_f(&_dispatch_main_q, context.cast(), run);
}

extern "C" fn run(context: *mut c_void) {
    // SAFETY: `later` made this box and kept its objects alive, and the main queue runs it once.
    unsafe {
        let (window, job) = *Box::from_raw(context as *mut (*mut Object, Job));
        let f: Rect = msg_send![window, frame];
        let mask: usize = msg_send![window, styleMask];
        match job {
            Job::Strip(h) => {
                let _: () = msg_send![window, setStyleMask: mask | FULL_CONTENT];
                let _: () = msg_send![window, setTitlebarAppearsTransparent: YES];
                let bar = title_bar(window);
                if !bar.is_null() {
                    let _: () = msg_send![bar, setHidden: YES];
                }
                // The picture stays where it was on the screen; the bar above it goes.
                let _: () = msg_send![window, setFrame: Rect { h, ..f } display: YES];
            }
            Job::Fit(h) => {
                let _: () = msg_send![window, setFrame: Rect { y: f.y + f.h - h, h, ..f } display: YES];
            }
            Job::Restore(title) => {
                let on: BOOL = msg_send![window, isVisible];
                if on == YES && mask & FULL_CONTENT != 0 {
                    let bar = title_bar(window);
                    if !bar.is_null() {
                        let _: () = msg_send![bar, setHidden: NO];
                    }
                    let _: () = msg_send![window, setTitlebarAppearsTransparent: NO];
                    let _: () = msg_send![window, setStyleMask: mask & !FULL_CONTENT];
                    let _: () = msg_send![window, setFrame: Rect { h: f.h + title, ..f } display: YES];
                }
            }
            Job::Drag(event) => {
                let _: () = msg_send![window, performWindowDragWithEvent: event];
                let _: () = msg_send![event, release];
            }
            // As if the round button had been pressed, so the host does what it always does.
            Job::Close => {
                let _: () = msg_send![window, performClose: std::ptr::null_mut::<Object>()];
            }
        }
        let _: () = msg_send![window, release];
    }
}

/// # Safety
/// As for [`visible`].
pub unsafe fn strip(view: *mut Object, height: f64) {
    later(msg_send![view, window], Job::Strip(height));
}
/// # Safety
/// As for [`visible`].
pub unsafe fn fit(view: *mut Object, height: f64) {
    later(msg_send![view, window], Job::Fit(height));
}
/// # Safety
/// As for [`visible`].
pub unsafe fn restore(view: *mut Object, title: f64) {
    later(msg_send![view, window], Job::Restore(title));
}
/// # Safety
/// As for [`visible`].
pub unsafe fn close(view: *mut Object) {
    later(msg_send![view, window], Job::Close);
}
/// Makes the picture receive every press, also where the title bar was and when the window is not
/// the active one. Otherwise macOS takes such a press for itself and drags the window by a button.
/// # Safety
/// As for [`visible`].
pub unsafe fn take_presses(view: *mut Object) {
    extern "C" fn no(_: &Object, _: Sel) -> BOOL {
        NO
    }
    extern "C" fn yes(_: &Object, _: Sel, _: *mut Object) -> BOOL {
        YES
    }
    let handle = sel!(mouseDownCanMoveWindow);
    // The view's own class was made for this one view, so it can simply learn this.
    let own: *mut Class = msg_send![view, class];
    class_addMethod(own, handle, std::mem::transmute::<extern "C" fn(&Object, Sel) -> BOOL, Imp>(no), c"c@:".as_ptr());
    // The OpenGL view inside it is a stock one: it moves to a subclass that differs in this alone.
    let kids: *mut Object = msg_send![view, subviews];
    let n: usize = msg_send![kids, count];
    for i in 0..n {
        let kid: *mut Object = msg_send![kids, objectAtIndex: i];
        let old: &Class = (*kid).class();
        if old.name().contains("Photic") {
            continue;
        }
        // Another copy of the plugin in this host must not end up with our functions.
        let name = format!("{}_Photic_{:x}_{:x}", old.name(), no as *const () as usize, yes as *const () as usize);
        if let Some(mut c) = ClassDecl::new(&name, old) {
            c.add_method(handle, no as extern "C" fn(&Object, Sel) -> BOOL);
            c.add_method(sel!(acceptsFirstMouse:), yes as extern "C" fn(&Object, Sel, *mut Object) -> BOOL);
            c.register();
        }
        if let Some(c) = Class::get(&name) {
            object_setClass(kid, c);
        }
    }
}
thread_local! {
    /// While a shortcut is offered to the view: whether it was used.
    static OFFER: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}
/// Answers whether an offered key press was used. False if this press was not an offer.
pub fn answer(used: bool) -> bool {
    OFFER.with(|o| o.get().is_some() && o.replace(Some(used)).is_some())
}
/// Lets the view have undo and redo before the host's menu, which would otherwise take them.
/// # Safety
/// As for [`visible`].
pub unsafe fn take_undo(view: *mut Object) {
    extern "C" fn offer(view: &Object, _: Sel, event: *mut Object) -> BOOL {
        // SAFETY: AppKit calls this on the main thread with a live view and event.
        unsafe {
            let kind: usize = msg_send![event, type];
            if kind != 10 {
                return NO;
            }
            // Someone else in this window may be the one being typed at. The host's own holder
            // around the view does not count, as it has nothing to undo.
            let window: *mut Object = msg_send![view, window];
            let first: *mut Object = msg_send![window, firstResponder];
            if first != window && !first.is_null() {
                let is_view: BOOL = msg_send![first, isKindOfClass: class!(NSView)];
                if is_view == NO {
                    return NO;
                }
                let inside: BOOL = msg_send![first, isDescendantOf: view];
                let around: BOOL = msg_send![view, isDescendantOf: first];
                if inside == NO && around == NO {
                    return NO;
                }
            }
            OFFER.with(|o| o.set(Some(false)));
            let _: () = msg_send![view, keyDown: event];
            if OFFER.with(|o| o.take()) == Some(true) { YES } else { NO }
        }
    }
    let own: *mut Class = msg_send![view, class];
    class_addMethod(own, sel!(performKeyEquivalent:), std::mem::transmute::<extern "C" fn(&Object, Sel, *mut Object) -> BOOL, Imp>(offer), c"c@:@".as_ptr());
}
/// Lets the pointer carry the window, from the mouse press being handled right now.
/// # Safety
/// As for [`visible`].
pub unsafe fn drag(view: *mut Object) {
    let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
    let event: *mut Object = msg_send![app, currentEvent];
    if event.is_null() {
        return;
    }
    let kind: usize = msg_send![event, type];
    let window: *mut Object = msg_send![view, window];
    if kind == 1 && !window.is_null() {
        let _: *mut Object = msg_send![event, retain];
        later(window, Job::Drag(event));
    }
}
