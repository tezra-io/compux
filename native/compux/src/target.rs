//! One bound window: what it is, whether it is still there, and what may be done
//! inside it.
//!
//! A target is a promise with four halves, and each of them is a rule that costs
//! the person something if it is wrong:
//!
//!   * **it is still the same window.** The binding is the pid, that process's
//!     START time and the `CGWindowID` together, so a reused pid or a reused window
//!     number can never revive a target that is gone;
//!   * **it is where the caller last saw it.** The window's bounds, display and
//!     scale are part of every target observation, and a difference at action time
//!     is `stale_observation` — a window that moved since the screenshot is never
//!     clicked where it used to be;
//!   * **a pixel really reaches it.** A pointer action needs the target to be
//!     topmost at that exact point, or it is `target_obstructed`. Nothing raises
//!     the window and nothing activates it: the whole point of a bound target is
//!     that the person keeps working where they were;
//!   * **the person can see it happening.** No ready indicator, no target mutation.
//!
//! A binding is made in one of two modes and keeps it (protocol 13). A **visual**
//! one is all four, with a stream of the window's frames. A **semantic** one has no
//! picture of its window — no stream is started for it, ever — so the first and the
//! last are its whole promise, and it proves the first without a frame: its process
//! by start time, its window listed for that process and on screen, and the
//! accessibility window it was bound to still answering. Where a platform proves a
//! window is the one bound only through its frames (X11), no semantic binding is
//! made at all.
//!
//! Everything above the two platform seams — the window server and the frames — is
//! a pure function or a test against a recording implementation, so every rule here
//! is proved on a machine with no display session.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::{json, Value};

use crate::app_identity::{self, AppIdentity};
use crate::gate::{Clock, Gate, Phase};
use crate::geometry::{Geometry, MonitorFacts};
use crate::indicator;
use crate::observation::Observation;
use crate::window_frames::{Fence, FrameError, StreamWindow, WindowFrame, WindowFrames};
use crate::window_server::{self, Bounds, WindowFacts, Windows};
use crate::wire::{self, Failure};
use crate::Frames;

/// How closely an accessibility frame must match a window-server window for the two
/// to be tied by their frames, which only X11 does: AT-SPI names no X11 window, and
/// both are whole root pixels read off the same server, so the match is exact — at
/// the window's bounds with the window manager's frame, or at its own area without
/// it, whichever the toolkit reports. macOS ties the two by the window id the
/// accessibility window names, and compares no frame.
const AX_MATCH_TOLERANCE: f64 = 0.0;

/// How far a window may move before the image a caller acted in is stale. Half a
/// point: below that is the rounding two readings of one number disagree by, above
/// it is a window that moved.
const GEOMETRY_TOLERANCE: f32 = 0.5;

/// How long `select_target` waits for the stream's first frame. A stream that is
/// going to deliver does so in a frame interval or two; one that has not in this
/// long is one the caller must be told about rather than left waiting on.
const FIRST_FRAME_MS: u64 = 3_000;

/// How long a look waits for a frame that passes the fence. Frames arrive ten times
/// a second at most, so this is several of them — and it is bounded because a settle
/// looks many times and each look must return.
const FENCE_WAIT_MS: u64 = 400;

/// The interval between two looks at the slot while waiting for one of those.
const SLOT_POLL_MS: u64 = 10;

/// How the accessibility half of a target came out.
///
/// Three answers rather than a boolean, because the caller does something different
/// with each: `bound` offers `press` and `set_value` and an element walk rooted at
/// the window; `ambiguous` says more than one of the application's windows matches
/// this one, so naming a control inside it would be a guess; `unavailable`
/// says the tree could not be read at all.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxBinding {
    Bound,
    Ambiguous,
    Unavailable,
}

impl AxBinding {
    fn as_str(self) -> &'static str {
        match self {
            AxBinding::Bound => "bound",
            AxBinding::Ambiguous => "ambiguous",
            AxBinding::Unavailable => "unavailable",
        }
    }
}

/// The window this helper is bound to.
///
/// Owned by the action worker, like the observation table, so nothing here is
/// locked — and the one `Drop` that ends it (a release, a replacement, the process
/// exiting) stops the stream and the indicator with it, because both are owned
/// fields rather than things somebody has to remember to stop.
pub struct Target {
    pub id: String,
    /// Bumped on every reselect, so a reply can say WHICH binding it is about even
    /// though there is only ever one at a time.
    pub generation: u64,
    pub window_id: u32,
    pub pid: i32,
    /// The owning process's start time. A pid is not an identity — pids are reused —
    /// so a target is only itself while this still answers what it answered at
    /// selection.
    pub started_at: u64,
    pub app: String,
    pub title: String,
    /// What the bound process's code signature proves (protocol 13), read once
    /// the binding held the window; `None` where it proved nothing.
    pub identity: Option<AppIdentity>,
    pub ax_binding: AxBinding,
    /// The bound `AXWindow`, when exactly one of the application's matched. The
    /// root an `elements` walk starts from, and the reason `ax` is offered.
    pub ax_window: Option<crate::ax::Retained>,
    /// The application's on-screen windows at the moment of selection. Anything of
    /// its own that appears later is a child, and is reported.
    pub siblings: Vec<u32>,
    /// What the window is worked in through, chosen at selection and fixed.
    pub sight: Sight,
    /// The badge. `None` only between a child exiting and the one restart.
    pub indicator: Option<indicator::Supervisor>,
    /// How many times the badge has been restarted for THIS target. One, then the
    /// refusal stands until the target is reselected.
    pub restarts: u32,
}

impl Target {
    /// Is the badge up and able to take a press?
    fn indicator_ready(&self) -> bool {
        self.indicator
            .as_ref()
            .map(indicator::Supervisor::ready)
            .unwrap_or(false)
    }
}

/// What a binding works in its window through (protocol 13).
pub enum Sight {
    /// Its controls alone. No stream was started for it, and nothing it serves
    /// ever starts one.
    Semantic,
    /// Its pixels too.
    Visual(Picture),
}

impl Sight {
    pub fn mode(&self) -> wire::Mode {
        match self {
            Sight::Semantic => wire::Mode::Semantic,
            Sight::Visual(_) => wire::Mode::Visual,
        }
    }
}

/// What a visual binding sees its window through.
pub struct Picture {
    /// The display the window was on when it was bound, and what the OS said about
    /// it — recorded so a target observation carries the same display facts every
    /// other observation does.
    pub display_id: u32,
    pub facts: MonitorFacts,
    /// The frames, and the fence an after-action look is held to.
    pub frames: Rc<TargetFrames>,
}

/// The bound window as ONE request sees it: proved still the window that was bound
/// and, for a visual binding, the picture the request is held to.
#[derive(Debug)]
pub enum Live {
    /// A semantic binding, proved, with nothing to look at.
    Semantic,
    Visual(Seen),
}

impl Live {
    /// The picture this request is held to. A semantic binding has none, and what
    /// needs one was refused by name before it ran ([`visual_required`]).
    pub fn seen(&self) -> Result<&Seen, Failure> {
        match self {
            Live::Visual(seen) => Ok(seen),
            Live::Semantic => Err(unserved("a picture of the window")),
        }
    }
}

/// A visual binding's window as one request sees it: its transform built from the
/// newest frame, and the facts an observation of it records.
///
/// Built once per request and used throughout, so every part of one action — where
/// it aims, what its check covers, what its observation records — agrees about where
/// the window was.
#[derive(Debug)]
pub struct Seen {
    pub window_id: u32,
    pub geometry: Geometry,
    pub display_id: u32,
    pub facts: MonitorFacts,
    pub frames: Rc<TargetFrames>,
    /// The frame the transform was built from, and the sequence a later fence is
    /// measured against.
    pub seq: u64,
}

// --- the transform ------------------------------------------------------------

/// How far the two axes' measured scales may disagree, over the WHOLE window. One
/// pixel: below that is two divisions of one ratio rounding differently, above it
/// is a surface that is not a picture of this window.
const SCALE_AGREEMENT_PIXELS: f64 = 1.0;

/// How much of the surface the content may fail to cover before the mapping is
/// refused rather than guessed at.
///
/// Two pixels, and it is a compromise between two real failures. A materially
/// letterboxed surface — the window drawn inside a border of empty pixels — maps
/// every coordinate wrong by the size of that border, so it must be refused. A
/// surface that is a pixel short because the window server rounded a point size is
/// the same picture and refusing it would break a working target for nothing.
const LETTERBOX_TOLERANCE_PIXELS: f64 = 2.0;

/// The transform for one window: image pixels to the global logical points the
/// input path takes.
///
/// **Neither of the frame's two placement attachments is the quantity it looks
/// like**, which is the whole reason this function takes the window's bounds:
///
///   * `SCStreamFrameInfoContentRect` is the content's place IN THE SURFACE
///     (`SCStream.h`), not on the desktop. Reading it as an origin puts every
///     mapped coordinate at the window's own offset from the screen's corner, and
///     leaves a comparison of "did it move" reading a number that never changes.
///     It is used here for ONE thing: noticing a surface the content does not
///     fill, which would map every coordinate wrong by the size of the border.
///   * `SCStreamFrameInfoScaleFactor` is the DISPLAY's pixels-per-point, and the
///     surface is requested at a size in pixels that may or may not have been
///     honoured. On a Retina panel the two disagree by a factor of two whenever
///     the request and the panel do.
///
/// So the window's place and size come from `kCGWindowBounds`, which is the one
/// authority on where a window is, and the scale is **measured**: the frame's
/// pixels divided by the window's points, on both axes, which must agree. The
/// frame is still the truth about its own size, exactly as slice 3 decided for the
/// display — the physical size IS the frame's size, so a crop can never clamp a
/// row away — and a surface whose shape does not describe the window is refused
/// with the numbers rather than mapped.
pub fn transform(frame: &WindowFrame, bounds: &Bounds) -> Result<Geometry, Failure> {
    let (width, height) = (f64::from(frame.width), f64::from(frame.height));

    if bounds.w <= 0.0 || bounds.h <= 0.0 || width <= 0.0 || height <= 0.0 {
        return Err(mismatch(format!(
            "the window is {}x{} points and its frame is {width}x{height} pixels, and neither a \
             window nor a picture of one can have a side of nothing",
            bounds.w, bounds.h
        )));
    }

    let across = width / bounds.w;
    let down = height / bounds.h;

    // Agreement is checked over the whole window rather than per point: two ratios
    // that differ in the fourth decimal are one rounding, and two that differ by a
    // pixel over eight hundred are a surface of something else.
    if (bounds.h * across - height).abs() > SCALE_AGREEMENT_PIXELS {
        return Err(mismatch(format!(
            "the frame is {width}x{height} pixels for a window {}x{} points, which is {across:.4} \
             pixels a point across and {down:.4} down; a picture of this window cannot have two \
             scales{}",
            bounds.w,
            bounds.h,
            reported(frame)
        )));
    }

    if let Some(content) = frame.content_rect {
        let inset_x = content.x.abs() * across;
        let inset_y = content.y.abs() * down;
        let short_x = (width - content.w * across).abs();
        let short_y = (height - content.h * down).abs();
        let filled = inset_x.max(inset_y).max(short_x).max(short_y);

        if filled > LETTERBOX_TOLERANCE_PIXELS {
            return Err(mismatch(format!(
                "the window's content covers {:.1}x{:.1} points at ({:.1}, {:.1}) of a \
                 {width}x{height} pixel surface, so the picture is inset inside it and every \
                 coordinate read in it would be off by that border",
                content.w, content.h, content.x, content.y
            )));
        }
    }

    Ok(Geometry {
        phys_w: frame.width,
        phys_h: frame.height,
        logical_w: bounds.w as f32,
        logical_h: bounds.h as f32,
        origin_x: bounds.x as f32,
        origin_y: bounds.y as f32,
        scale_factor: across as f32,
    })
}

/// What the frame CLAIMED its scale was, for a mismatch the person has to diagnose.
/// Reported, never trusted: it is the display's factor, not the surface's.
fn reported(frame: &WindowFrame) -> String {
    match frame.reported_scale {
        Some(scale) => format!(" (the display reports {scale} pixels a point)"),
        None => String::new(),
    }
}

fn mismatch(detail: String) -> Failure {
    Failure::new("capture_geometry_mismatch", detail)
}

/// Is this observation still describing the window as it is now?
///
/// The whole geometry generation, in one comparison: where the window is, how big
/// it is, and what scale it was rendered at. Because [`transform`] puts the window
/// server's own `kCGWindowBounds` into the geometry's origin and logical size, this
/// IS "the bounds then against the bounds now" — a window that moved a point is
/// caught, and so is one that moved to a display of another backing scale. A
/// difference in any of them means a coordinate read in that image maps somewhere
/// nobody chose, so the action is refused before anything is dispatched.
pub fn unmoved(observation: &Observation, seen: &Seen) -> Result<(), Failure> {
    let (was, now) = (&observation.geometry, &seen.geometry);

    let same = near(was.origin_x, now.origin_x)
        && near(was.origin_y, now.origin_y)
        && near(was.logical_w, now.logical_w)
        && near(was.logical_h, now.logical_h)
        && near(was.scale_factor, now.scale_factor)
        && observation.display_id == seen.display_id;

    if same {
        Ok(())
    } else {
        Err(Failure::new(
            "stale_observation",
            "geometry_changed".to_string(),
        ))
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() <= GEOMETRY_TOLERANCE
}

// --- the frames seam ----------------------------------------------------------

/// A bound window's frames, as the rest of this process reads any frames.
///
/// This is what makes the settle, the quiet window, `view_hash`, `changed` and the
/// check work on a target with no second code path: slice 6 samples through
/// [`crate::Frames`], and a target is simply another implementation of it.
///
/// The fence rides here rather than on the trait because a check samples MANY times
/// and every one of those samples has to be held to it. It is armed the instant the
/// input is complete and disarmed when the action ends.
pub struct TargetFrames {
    stream: Rc<dyn WindowFrames>,
    clock: Arc<dyn Clock>,
    fence: std::cell::Cell<Option<Fence>>,
}

impl std::fmt::Debug for TargetFrames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TargetFrames({:?})", self.fence.get())
    }
}

impl TargetFrames {
    pub fn new(stream: Rc<dyn WindowFrames>, clock: Arc<dyn Clock>) -> TargetFrames {
        TargetFrames {
            stream,
            clock,
            fence: std::cell::Cell::new(None),
        }
    }

    /// From here on, only a frame the window server DISPLAYED after `at_mach` and
    /// whose sequence is beyond `seq`.
    ///
    /// `at_mach` is read on the mach absolute time base, which is the base a
    /// frame's display time arrives on. The two are never converted into one
    /// another; they are the same clock read at two moments.
    pub fn arm(&self, at_mach: u64, seq: u64) {
        self.fence.set(Some(Fence {
            after_mach: at_mach,
            beyond_seq: seq,
        }));
    }

    pub fn disarm(&self) {
        self.fence.set(None);
    }

    /// The newest frame, waited on for as long as the fence needs and no longer.
    ///
    /// The wait is what lets the settle read this exactly as it reads a display
    /// capture: a display capture takes a couple of hundred milliseconds too, and
    /// the settle's own cap is what turns "still nothing" into an answer.
    pub fn newest(&self) -> Result<WindowFrame, FrameError> {
        let fence = self.fence.get();
        let deadline = self.clock.now_ms() + FENCE_WAIT_MS;

        loop {
            // A window being proved again has its frame a frame or two away.
            match self.stream.latest(fence) {
                Err(FrameError::NotYet | FrameError::Reproving(_))
                    if self.clock.now_ms() < deadline =>
                {
                    self.clock.sleep(SLOT_POLL_MS)
                }
                answer => return answer,
            }
        }
    }
}

impl Frames for TargetFrames {
    /// The display id is the display path's addressing and means nothing here: a
    /// stream is bound to a window, and the window is on whichever display it is
    /// on. Ignored rather than checked, because checking it would invent a
    /// disagreement between two facts that are not about the same thing.
    fn capture(&self, _display_id: u32) -> Result<image::RgbaImage, Failure> {
        let frame = self.newest().map_err(as_failure)?;
        frame.to_rgba().map_err(as_failure)
    }
}

/// A frame error as the wire reports it.
pub fn as_failure(error: FrameError) -> Failure {
    Failure::new(error.code(), error.detail())
}

/// A semantic binding's frames: it has none. A look through one is never served
/// from the display, so nothing reached through a semantic binding ever captures,
/// whatever asked.
pub struct Pictureless;

impl Frames for Pictureless {
    fn capture(&self, _display_id: u32) -> Result<image::RgbaImage, Failure> {
        Err(unserved("a picture of the window"))
    }
}

/// What a semantic binding answers where something it does not serve (`what`: its
/// picture, or keys to the focus) is reached, and never has to: `before_dispatch`
/// refuses by name, first, every request a semantic binding does not serve
/// ([`visual_required`]). A debug build stops here, so a test finds the path that
/// went around that rule; a release build says so in the helper's log and refuses
/// under the rule's code rather than capture or send.
pub fn unserved(what: &str) -> Failure {
    if cfg!(debug_assertions) {
        panic!("a request reached {what} on a semantic binding past before_dispatch");
    }
    eprintln!("compux: a request reached {what} on a semantic binding past before_dispatch");
    Failure::new(
        "visual_binding_required",
        format!("the window is bound semantic, so {what} is not served"),
    )
}

/// A window as a sentence names it: "App — Title", or, where either is empty, a
/// phrase without it. A title is the window server's, which macOS leaves empty for
/// another process's window without Screen Recording, so a sentence never counts
/// on one.
pub fn window_name(app: &str, title: &str) -> String {
    match (app.is_empty(), title.is_empty()) {
        (false, false) => format!("{app} — {title}"),
        (false, true) => format!("the {app} window"),
        (true, false) => format!("the window titled {title}"),
        (true, true) => "the window".to_string(),
    }
}

/// A request that names a semantic binding and needs what it does not serve: a
/// picture of the window, a point in one, or the person's own pointer and keys.
/// The one refusal of it, made in `before_dispatch`.
pub fn visual_required(target: &Target, need: &str) -> Failure {
    Failure::new(
        "visual_binding_required",
        format!(
            "{need} needs a picture of the window or the person's pointer and keys, and {} is \
             bound semantic: work by control (`elements` and the verbs on a reference), or \
             select it again with mode visual",
            window_name(&target.app, &target.title)
        ),
    )
}

// --- selection ----------------------------------------------------------------

/// Everything `select_target` needs that this module does not own.
pub struct Selecting<'a> {
    pub windows: &'a Arc<dyn Windows>,
    pub ax: &'a Rc<dyn crate::ax::Ax>,
    pub identities: &'a app_identity::Reader,
    /// When the request must have answered, on the gate's clock, where it named a
    /// `deadline_ms`: the match of the window's accessibility window and the wait for
    /// the bound process's identity both end there.
    pub cutoff_ms: Option<u64>,
    pub launcher: &'a Arc<dyn indicator::Launcher>,
    pub emitter: &'a crate::capture::Emitter,
}

/// What a visual selection captures its window with: a fresh stream, and the
/// display the window is on. Given rather than made here so a test can bind a
/// window with no window server and no ScreenCaptureKit.
pub struct Capturing {
    pub stream: Rc<dyn WindowFrames>,
    pub display_id: u32,
    pub facts: MonitorFacts,
}

/// What a visual selection produced: the binding, the first picture of it, and the
/// mapping that picture's coordinates are read through.
///
/// The three travel together because they are one fact — the geometry is measured
/// against THAT frame and THOSE bounds, and handing the caller a frame to build its
/// own mapping from is how the two come to disagree.
pub struct Selected {
    pub target: Target,
    pub first: WindowFrame,
    pub geometry: Geometry,
}

/// Bind one window to work in through its pixels, and answer what was bound.
///
/// Order matters, and it is the order in which a failure costs least: the window
/// first (a window that is not there binds nothing), then the stream (a capture
/// that will not start is a target that can never be looked at), then the identity
/// of the process the binding holds (one that quit meanwhile binds nothing), then
/// the badge (no badge, no working in somebody's window), and the accessibility
/// window last, because it is the one part a target is still useful without.
pub fn select_visual(
    window_id: u32,
    generation: u64,
    id: String,
    gate: &Gate,
    selecting: Selecting<'_>,
    capturing: Capturing,
) -> Result<Selected, Failure> {
    let found = found(window_id, selecting.windows, selecting.ax)?;
    let window = &found.window;

    // The surface is asked for in PIXELS — the window's points at the backing scale
    // of the display it is on — because that is the unit `SCStreamConfiguration`
    // documents and the window's own frame is in points. It is a request and
    // nothing downstream trusts it: `transform` measures what really arrived.
    capturing
        .stream
        .start(StreamWindow {
            id: window_id,
            width: surface_pixels(window.bounds.w, capturing.facts.scale_factor),
            height: surface_pixels(window.bounds.h, capturing.facts.scale_factor),
            pid: window.pid,
        })
        .map_err(as_failure)?;

    let frames = Rc::new(TargetFrames::new(capturing.stream, gate.clock()));
    let first = first_frame(&frames, gate)?;
    let geometry = transform(&first, &window.bounds)?;

    let identity = identity_of(&found, gate, &selecting)?;
    let (ax_binding, ax_window) =
        bind_accessibility(selecting.ax, window, gate, selecting.cutoff_ms);
    let held = Held {
        identity,
        ax_binding,
        ax_window,
    };
    let picture = Picture {
        display_id: capturing.display_id,
        facts: capturing.facts,
        frames,
    };
    let target = bind(
        found,
        held,
        Sight::Visual(picture),
        (generation, id),
        gate,
        &selecting,
    )?;

    Ok(Selected {
        target,
        first,
        geometry,
    })
}

/// Bind one window to work in by its controls alone, and answer what was bound.
///
/// Every proof a visual binding makes of whose window it is, and none of its
/// pictures: nothing is captured, no stream is started, and nothing is measured,
/// so what is bound has no coordinates at all. Its accessibility window is the
/// whole of it here rather than the part it can do without, so it is matched
/// first, while the request's deadline is still ahead, and a window none of the
/// application's accessibility windows is proved to be is refused before the
/// identity is waited for or the badge goes up.
pub fn select_semantic(
    window_id: u32,
    generation: u64,
    id: String,
    gate: &Gate,
    selecting: Selecting<'_>,
) -> Result<Target, Failure> {
    let found = found(window_id, selecting.windows, selecting.ax)?;
    let ax_window = accessible(selecting.ax, &found.window, gate, selecting.cutoff_ms)?;
    let identity = identity_of(&found, gate, &selecting)?;
    let held = Held {
        identity,
        ax_binding: AxBinding::Bound,
        ax_window: Some(ax_window),
    };

    bind(
        found,
        held,
        Sight::Semantic,
        (generation, id),
        gate,
        &selecting,
    )
}

/// What a binding holds of its process and its window, whatever it sees the window
/// through: the identity the process proved, and the accessibility window.
struct Held {
    identity: Option<AppIdentity>,
    ax_binding: AxBinding,
    ax_window: Option<crate::ax::Retained>,
}

/// Where both modes end: the badge over the window, then the binding. `named` is
/// the binding's generation and the id it is answered under.
fn bind(
    found: Found,
    held: Held,
    sight: Sight,
    named: (u64, String),
    gate: &Gate,
    selecting: &Selecting<'_>,
) -> Result<Target, Failure> {
    let indicator = badge(&found.window, gate, selecting)?;
    let (generation, id) = named;
    let window = found.window;

    Ok(Target {
        id,
        generation,
        window_id: window.id,
        pid: window.pid,
        started_at: found.started_at,
        siblings: window_server::ids_of(&found.listed, window.pid),
        app: window.app,
        title: window.title,
        identity: held.identity,
        ax_binding: held.ax_binding,
        ax_window: held.ax_window,
        sight,
        indicator: Some(indicator),
        restarts: 0,
    })
}

/// The window a selection names, proved before anything is started for it: listed,
/// on screen, and owned by a process that says when it started. What every binding
/// stands on, whatever it later sees the window through.
struct Found {
    listed: Vec<WindowFacts>,
    window: WindowFacts,
    started_at: u64,
}

fn found(
    window_id: u32,
    windows: &Arc<dyn Windows>,
    ax: &Rc<dyn crate::ax::Ax>,
) -> Result<Found, Failure> {
    let listed = windows.list().map_err(unavailable)?;
    let window = window_server::find(&listed, window_id)
        .ok_or_else(|| {
            Failure::new(
                "target_unavailable",
                format!("window {window_id} is not one this machine has; take `windows` again"),
            )
        })?
        .clone();

    if !window.on_screen {
        return Err(Failure::new(
            "target_minimized",
            format!(
                "{} is minimized or on another desktop, so there is nothing to see or act in; \
                 ask the user to bring it back",
                window_name(&window.app, &window.title)
            ),
        ));
    }

    owned(&window)?;

    let started_at = ax.process_started_at(window.pid).ok_or_else(|| {
        Failure::new(
            "target_unavailable",
            "the application that owns that window would not say when it started, so a binding \
             to it could not be told apart from a later process that reuses its id"
                .to_string(),
        )
    })?;

    Ok(Found {
        listed,
        window,
        started_at,
    })
}

/// What the bound process's code signature proves (protocol 13). The binding holds
/// the window now, and its process by its start time: the identity is read from
/// that process here, never taken from the listing. A Stop ends the wait, and the
/// request's deadline cuts it short.
fn identity_of(
    found: &Found,
    gate: &Gate,
    selecting: &Selecting<'_>,
) -> Result<Option<AppIdentity>, Failure> {
    let identity = selecting
        .identities
        .one(found.window.pid, gate, selecting.cutoff_ms)
        .map_err(crate::barred)?;
    same_process(
        found.started_at,
        selecting.ax.process_started_at(found.window.pid),
        &found.window,
    )?;
    Ok(identity)
}

/// The badge over the bound window: no badge, no working in somebody's window.
fn badge(
    window: &WindowFacts,
    gate: &Gate,
    selecting: &Selecting<'_>,
) -> Result<indicator::Supervisor, Failure> {
    indicator::Supervisor::start(
        selecting.launcher,
        selecting.windows.clone(),
        gate,
        selecting.emitter,
        gate.clock(),
        indicator::Watching {
            window_id: window.id,
            app: window.app.clone(),
            title: window.title.clone(),
        },
    )
    .map_err(|reason| Failure::new("control_surface_unavailable", reason))
}

/// On X11 a window names its process only through `_NET_WM_PID`, which some
/// windows never set (a Qt popup). A window that names none cannot be bound: its
/// process's start time is the half of the binding a reused id is caught by.
#[cfg(target_os = "linux")]
fn owned(window: &WindowFacts) -> Result<(), Failure> {
    if window.pid > 0 {
        return Ok(());
    }
    Err(Failure::new(
        "target_binding_unavailable",
        format!(
            "{} does not say which process owns it (it sets no _NET_WM_PID), so a binding to it \
             could not be told apart from a later window that reuses its id; work at the \
             display, or by control",
            window_name(&window.app, &window.title)
        ),
    ))
}

/// The window server names every window's process here.
#[cfg(not(target_os = "linux"))]
fn owned(_window: &WindowFacts) -> Result<(), Failure> {
    Ok(())
}

/// Whether the process that answered for the window's pid is still the one the
/// binding holds: `now` is its start time read after the identity, `started_at`
/// the one read before. A pid another process took between the two would have
/// had that process's signature read, so it binds nothing.
fn same_process(started_at: u64, now: Option<u64>, window: &WindowFacts) -> Result<(), Failure> {
    if now == Some(started_at) {
        return Ok(());
    }
    Err(Failure::new(
        "target_unavailable",
        format!(
            "the application that owned {} quit while the window was being bound; take \
             `windows` again and select a window of the one that is running",
            window_name(&window.app, &window.title)
        ),
    ))
}

/// A window's side in points, as a surface side in real pixels. Rounded up, so a
/// window at a fractional size is never asked for at a pixel less than it covers.
fn surface_pixels(points: f64, scale: f32) -> u32 {
    let scale = if scale.is_finite() && scale > 0.0 {
        f64::from(scale)
    } else {
        1.0
    };

    (points * scale).ceil().max(1.0) as u32
}

/// Wait for the stream's first frame, bounded and through the gate, so a pause
/// during a selection returns at once rather than running the budget out.
fn first_frame(frames: &Rc<TargetFrames>, gate: &Gate) -> Result<WindowFrame, Failure> {
    let deadline = gate.now_ms() + FIRST_FRAME_MS;

    loop {
        let started = gate.now_ms();
        let answer = frames.stream.latest(None);
        gate.record(Phase::Capture, gate.now_ms().saturating_sub(started));

        // A window resized or shown again just as it was bound is proved again
        // within a frame or two: that frame is waited for as one not yet sent.
        match answer {
            Ok(frame) => return Ok(frame),
            Err(FrameError::NotYet | FrameError::Reproving(_)) if gate.now_ms() < deadline => {
                gate.sleep(SLOT_POLL_MS).map_err(crate::barred)?;
            }
            Err(FrameError::NotYet) => {
                return Err(Failure::new(
                    "capture_unavailable",
                    "the window capture started and sent no frame; the window may be on another \
                     desktop, or Screen Recording may not be granted"
                        .to_string(),
                ))
            }
            Err(other) => return Err(as_failure(other)),
        }
    }
}

/// What the application's accessibility windows came to, matched against one
/// window-server window.
enum Matched {
    /// Exactly one is it.
    One(crate::ax::Retained),
    /// More than one is.
    Several,
    /// None was proved to be it, for this reason.
    None(Unproved),
}

/// Why no accessibility window was proved to be the window named.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unproved {
    /// This macOS has no `_AXUIElementGetWindow`, so no window is tied to one.
    NoWindowIds,
    /// The application listed no accessibility windows: the grant is missing, or
    /// the application is still starting or not answering.
    NoWindows,
    /// Every one answered, and none is it.
    NoneIsIt,
    /// One answered nothing, or named no window, for this reason, and none of the
    /// others is it.
    Unread(crate::ax::Unread),
    /// The request's deadline came before every one was read.
    Deadline,
}

/// The application's accessibility windows matched against this window
/// ([`matches_window`]), one read each, and no read started once the request's
/// cutoff (on the gate's clock) has passed, the list of them included: what is
/// left unread proves nothing.
fn match_accessibility(
    ax: &Rc<dyn crate::ax::Ax>,
    window: &WindowFacts,
    gate: &Gate,
    cutoff_ms: Option<u64>,
) -> Matched {
    let due = || cutoff_ms.is_some_and(|cutoff| gate.now_ms() >= cutoff);
    if !ties_windows(ax.as_ref()) {
        return Matched::None(Unproved::NoWindowIds);
    }
    if due() {
        return Matched::None(Unproved::Deadline);
    }
    let windows = crate::ax::application_windows(ax, window.pid);
    if windows.is_empty() {
        return Matched::None(Unproved::NoWindows);
    }

    let mut matching = Vec::new();
    let mut unproved = Unproved::NoneIsIt;
    for candidate in windows {
        if due() {
            return Matched::None(Unproved::Deadline);
        }
        match matches_window(ax, candidate.handle(), window) {
            Ok(true) => matching.push(candidate),
            Ok(false) => {}
            Err(why) if unproved == Unproved::NoneIsIt => unproved = Unproved::Unread(why),
            Err(_later) => {}
        }
    }

    match (matching.pop(), matching.is_empty()) {
        (Some(one), true) => Matched::One(one),
        (Some(_one), false) => Matched::Several,
        (None, _) => Matched::None(unproved),
    }
}

/// The application's accessibility window that IS this window, when exactly one of
/// them is, for a visual binding, which is still made without one.
///
/// Only an exact count of one. Two that both match is `ambiguous`, and an ambiguous
/// binding offers no `ax`: pressing a control by name in the wrong one of two
/// windows that both claim to be this one is the kind of wrong that looks right.
fn bind_accessibility(
    ax: &Rc<dyn crate::ax::Ax>,
    window: &WindowFacts,
    gate: &Gate,
    cutoff_ms: Option<u64>,
) -> (AxBinding, Option<crate::ax::Retained>) {
    match match_accessibility(ax, window, gate, cutoff_ms) {
        Matched::One(bound) => (AxBinding::Bound, Some(bound)),
        Matched::Several => (AxBinding::Ambiguous, None),
        Matched::None(_why) => (AxBinding::Unavailable, None),
    }
}

/// The accessibility window a semantic binding is made through: exactly one of the
/// application's, as above, or no binding. A semantic binding is nothing but its
/// controls, so anything else is refused, and says why: only a window no
/// accessibility window was proved to be, where every one answered or one names no
/// window at all, is sent to the mode that captures.
fn accessible(
    ax: &Rc<dyn crate::ax::Ax>,
    window: &WindowFacts,
    gate: &Gate,
    cutoff_ms: Option<u64>,
) -> Result<crate::ax::Retained, Failure> {
    let why = match match_accessibility(ax, window, gate, cutoff_ms) {
        Matched::One(bound) => return Ok(bound),
        Matched::Several => {
            "more than one of the application's accessibility windows names it (ambiguous), so \
             a control named in it would be a guess; select it with mode visual"
        }
        Matched::None(why) => unproved_detail(why),
    };
    Err(Failure::new(
        "ax_binding_unavailable",
        format!("{}: {why}", window_name(&window.app, &window.title)),
    ))
}

/// Why a semantic selection proved no accessibility window, and what to do.
fn unproved_detail(why: Unproved) -> &'static str {
    match why {
        Unproved::NoWindowIds => {
            "this macOS has no _AXUIElementGetWindow, which names the window an accessibility \
             window is (unavailable); select it with mode visual"
        }
        Unproved::NoWindows => {
            "the application listed no accessibility windows (unavailable): the Accessibility \
             grant may be missing, or the application is still starting or not answering; \
             select it again once it answers"
        }
        Unproved::NoneIsIt => {
            "none of the application's accessibility windows names it (unavailable), so it \
             cannot be worked in by its controls; select it with mode visual"
        }
        Unproved::Unread(crate::ax::Unread::NoAnswer) => {
            "one of the application's accessibility windows did not answer in time \
             (unavailable): the application is busy or not responding; select it again once it \
             answers"
        }
        Unproved::Unread(crate::ax::Unread::Refused) => {
            "one of the application's accessibility windows names no window (unavailable): the \
             application does not tie its accessibility windows to its windows, or the \
             Accessibility grant was withdrawn; select it with mode visual"
        }
        Unproved::Unread(crate::ax::Unread::Gone) => {
            "one of the application's accessibility windows closed while it was read \
             (unavailable); take `windows` and select again"
        }
        Unproved::Deadline => {
            "the request's deadline came before the application's accessibility windows were \
             all read (unavailable); select it again with more time"
        }
    }
}

/// Whether this platform ties an accessibility window to a window-server window
/// at all: macOS only through `_AXUIElementGetWindow`, which a macOS update can
/// remove, and then the application's windows are not even listed.
#[cfg(not(target_os = "linux"))]
fn ties_windows(ax: &dyn crate::ax::Ax) -> bool {
    ax.reads_window_ids()
}

/// X11 ties them by title and frame, which need no private function.
#[cfg(target_os = "linux")]
fn ties_windows(_ax: &dyn crate::ax::Ax) -> bool {
    true
}

/// Whether one of the application's accessibility windows is this window: on
/// macOS, exactly when the window-server id it names (`_AXUIElementGetWindow`) is
/// this window's. Two windows of one application at one frame and with no title
/// are told apart by that alone, and no title is read, so a binding needs no
/// Screen Recording. An error is why its id is unread: it is then not the one.
#[cfg(not(target_os = "linux"))]
fn matches_window(
    ax: &Rc<dyn crate::ax::Ax>,
    handle: crate::ax::Handle,
    window: &WindowFacts,
) -> Result<bool, crate::ax::Unread> {
    ax.window_id(handle).map(|id| id == window.id)
}

/// On X11 by its title and its frame, exactly ([`AX_MATCH_TOLERANCE`]): AT-SPI
/// names no X11 window, so nothing else ties the two.
#[cfg(target_os = "linux")]
fn matches_window(
    ax: &Rc<dyn crate::ax::Ax>,
    handle: crate::ax::Handle,
    window: &WindowFacts,
) -> Result<bool, crate::ax::Unread> {
    let facts = ax.facts(handle)?;
    let titled = facts.label.unwrap_or_default() == window.title;
    let placed = facts.frame.is_some_and(|frame| placed(frame, window));

    Ok(titled && placed)
}

/// Whether an accessibility frame is this window's rectangle: its bounds, or its
/// own area without the window manager's frame where the window server tells the
/// two apart, within [`AX_MATCH_TOLERANCE`].
fn placed(frame: crate::ax::Frame, window: &WindowFacts) -> bool {
    let frame = Bounds {
        x: frame.x,
        y: frame.y,
        w: frame.w,
        h: frame.h,
    };
    [Some(window.bounds), window.content]
        .into_iter()
        .flatten()
        .any(|bounds| frame.matches(&bounds, AX_MATCH_TOLERANCE))
}

/// Whether a surface in a top-level accessibility window of its own, at `frame`,
/// is the bound window's: exactly one of the application's windows (`family`) is
/// placed there, as X11 matches a bound window, and it is one of the `owned`. The
/// title is not compared: toolkits name a dialog's or a menu's window differently
/// on the two sides. Two windows at one rectangle could be either, and neither is
/// claimed. Only X11 lists a family (`Windows::family`): no macOS window says it
/// belongs to another, so nothing is tied this way there.
pub fn tied(frame: crate::ax::Frame, family: &[WindowFacts], owned: &[u32]) -> bool {
    let mut there = family.iter().filter(|window| placed(frame, window));
    match (there.next(), there.next()) {
        (Some(window), None) => owned.contains(&window.id),
        _ => false,
    }
}

/// The methods this binding really offers. `ax` only where an accessibility window
/// was bound: a caller that reads `ax` here and gets a refusal has been lied to.
/// `foreground_hid` only on a visual binding: a semantic one never moves the
/// person's pointer or keys.
pub fn methods(mode: wire::Mode, binding: AxBinding) -> Vec<&'static str> {
    match (mode, binding) {
        (wire::Mode::Semantic, _bound) => vec!["ax"],
        (wire::Mode::Visual, AxBinding::Bound) => vec!["foreground_hid", "ax"],
        (wire::Mode::Visual, _other) => vec!["foreground_hid"],
    }
}

/// The reply `select_target` answers with, less the observation a visual binding's
/// next coordinates are in — which the caller mints, because minting is the
/// observation table's business.
pub fn selected_payload(target: &Target) -> Value {
    let mode = target.sight.mode();
    json!({
        "ok": true,
        "target_id": target.id,
        "target_generation": target.generation,
        "window_id": target.window_id,
        "app": target.app,
        "title": target.title,
        "identity": app_identity::wire(target.identity.as_ref()),
        "target_mode": mode.as_str(),
        "methods": methods(mode, target.ax_binding),
        "ax_binding": target.ax_binding.as_str(),
    })
}

// --- using one ----------------------------------------------------------------

/// The bound window a request names, checked and ready to act in.
///
/// Every check a target has, in the order a failure costs least: is it this
/// helper's target at all, is the application still the one that was bound, is the
/// window still listed and on screen, and only then what proves it is the exact
/// window bound: a visual binding's newest frame, which the transform is built
/// from, or a semantic binding's accessibility window.
pub fn live(
    target: Option<&Target>,
    named: &str,
    windows: &Arc<dyn Windows>,
    ax: &Rc<dyn crate::ax::Ax>,
) -> Result<Live, Failure> {
    let target = named_target(target, named)?;
    let window = still_there(target, windows, ax)?;

    let Sight::Visual(picture) = &target.sight else {
        return still_accessible(target, &window, ax).map(|()| Live::Semantic);
    };
    let frame = picture.frames.newest().map_err(as_failure)?;

    Ok(Live::Visual(Seen {
        window_id: target.window_id,
        // The window server's bounds as of THIS request, which is what makes
        // `unmoved` a comparison of where the window was against where it is.
        geometry: transform(&frame, &window.bounds)?,
        display_id: picture.display_id,
        facts: picture.facts,
        frames: picture.frames.clone(),
        seq: frame.seq,
    }))
}

/// What proves a semantic binding's window is the exact one bound, where a visual
/// binding's stream ends with its window: the window listed under its id is still
/// the bound process's, and the accessibility window the binding holds still
/// answers. A closed window's accessibility element names nothing, whatever window
/// has its id now.
fn still_accessible(
    target: &Target,
    window: &WindowFacts,
    ax: &Rc<dyn crate::ax::Ax>,
) -> Result<(), Failure> {
    let gone = |how: &str| {
        Failure::new(
            "target_unavailable",
            format!(
                "{} {how}; take `windows` and select another",
                window_name(&target.app, &target.title)
            ),
        )
    };
    if window.pid != target.pid {
        return Err(gone(
            "is gone: its id names another application's window now",
        ));
    }

    let unanswered = match ax.facts_without_actions(ax_root(target)?) {
        Ok(_facts) => return Ok(()),
        Err(crate::ax::Unread::Gone) => return Err(gone("was closed")),
        Err(crate::ax::Unread::NoAnswer) => "did not answer in time",
        Err(crate::ax::Unread::Refused) => "refused to answer",
    };
    Err(Failure::new(
        "ax_binding_unavailable",
        format!(
            "the accessibility window that {} was bound through {unanswered}, so its controls \
             cannot be reached: the Accessibility grant may have been withdrawn, or the \
             application is not responding",
            window_name(&target.app, &target.title)
        ),
    ))
}

/// The target a request names: this helper's one binding, under that id.
pub fn named_target<'a>(target: Option<&'a Target>, named: &str) -> Result<&'a Target, Failure> {
    let target = target.ok_or_else(|| {
        Failure::new(
            "target_unavailable",
            format!(
                "{named} is not a window this helper is bound to; `select_target` binds one and \
                 answers the id to use"
            ),
        )
    })?;

    if target.id != named {
        return Err(Failure::new(
            "target_unavailable",
            format!(
                "{named} is not the window this helper is bound to; it is bound to {}, so take \
                 `windows` and select again if you meant another one",
                target.id
            ),
        ));
    }
    Ok(target)
}

/// Whether a target is still the window that was bound, as far as anything but a
/// picture of it can say: its process is the one bound, by its start time, and its
/// window is still listed and on screen. Answers the window as listed now, whose
/// bounds are where it is.
fn still_there(
    target: &Target,
    windows: &Arc<dyn Windows>,
    ax: &Rc<dyn crate::ax::Ax>,
) -> Result<WindowFacts, Failure> {
    // A reused pid never revives a target: the start time is what says this is the
    // same process rather than a later one that happens to have its number.
    if ax.process_started_at(target.pid) != Some(target.started_at) {
        return Err(Failure::new(
            "target_unavailable",
            format!(
                "the application that owned {} is no longer running; select a window of the one \
                 that is",
                window_name(&target.app, &target.title)
            ),
        ));
    }

    let listed = windows.list().map_err(unavailable)?;
    let window = window_server::find(&listed, target.window_id).ok_or_else(|| {
        Failure::new(
            "target_unavailable",
            format!(
                "{} is gone; take `windows` and select another",
                window_name(&target.app, &target.title)
            ),
        )
    })?;

    if !window.on_screen {
        return Err(Failure::new(
            "target_minimized",
            format!(
                "{} is minimized or on another desktop, so nothing can be seen or done in it; ask \
                 the user to bring it back",
                window_name(&target.app, &target.title)
            ),
        ));
    }

    Ok(window.clone())
}

/// The badge is up, or this mutating request is refused.
///
/// One restart, and only for a child that has EXITED: a badge that never said
/// `ready` is one that is starting or broken, and restarting a starting one twice
/// would be this helper racing itself.
pub fn control_surface(target: &mut Target, restarting: Restarting<'_>) -> Result<(), Failure> {
    if target.indicator_ready() {
        return Ok(());
    }

    // Only a child that has EXITED is restarted. One that has not said `ready` yet
    // is starting or broken, and restarting a starting one would be this helper
    // racing itself.
    let gone = target
        .indicator
        .as_ref()
        .map(indicator::Supervisor::gone)
        .unwrap_or(true);

    let mut why = None;
    if gone && target.restarts == 0 {
        target.restarts += 1;
        // Dropped BEFORE the new one starts, so two badges can never be on screen
        // at once — and the drop is what stops the old child, its reader and its
        // watch.
        target.indicator = None;

        match indicator::Supervisor::start(
            restarting.launcher,
            restarting.windows.clone(),
            restarting.gate,
            restarting.emitter,
            restarting.gate.clock(),
            indicator::Watching {
                window_id: target.window_id,
                app: target.app.clone(),
                title: target.title.clone(),
            },
        ) {
            Ok(started) => target.indicator = Some(started),
            // The reason the badge would not come back is the only thing that tells
            // anyone what to do about it — a missing binary and a refused spawn are
            // different problems with different remedies, and swallowing it leaves
            // one sentence for both.
            Err(reason) => why = Some(reason),
        }
    }

    Err(Failure::new(
        "control_surface_unavailable",
        format!(
            "the indicator that shows the user their window is being worked in is not up, so \
             nothing may be done inside {}{}. Tell the user computer use needs restarting, or \
             work at the display level instead",
            window_name(&target.app, &target.title),
            match why {
                Some(reason) => format!(" ({reason})"),
                None => String::new(),
            }
        ),
    ))
}

/// A pixel action needs the target to be topmost where it is aiming.
///
/// Nothing raises the window and nothing activates it: a bound target is the helper
/// working where the person is working, and bringing it to the front would be
/// taking the screen back from them to do it. The refusal names what is in front,
/// because "something is covering it" sends the caller looking and "Slack —
/// Messages is in front of it" tells it what to do.
/// What a restart needs — the same four things the first start needed, because a
/// restart IS a start.
pub struct Restarting<'a> {
    pub launcher: &'a Arc<dyn indicator::Launcher>,
    pub windows: &'a Arc<dyn Windows>,
    pub gate: &'a Gate,
    pub emitter: &'a crate::capture::Emitter,
}

pub fn unobstructed(
    seen: &Seen,
    windows: &Arc<dyn Windows>,
    lx: i32,
    ly: i32,
) -> Result<(), Failure> {
    let listed = windows.list().map_err(unavailable)?;
    let covering =
        window_server::obstruction_at(&listed, seen.window_id, f64::from(lx), f64::from(ly))
            .map_err(|_gone| {
                Failure::new(
                    "target_unavailable",
                    "the window is no longer one the window server lists, so nothing can be \
                     clicked in it; take `windows` and select another"
                        .to_string(),
                )
            })?;

    if let Some(covering) = covering {
        return Err(Failure::new(
            "target_obstructed",
            format!(
                "{} is in front of the target window at that point, so a click there would reach \
                 it instead. Act on a control by name, aim somewhere the target is not covered, \
                 or ask the user to move it",
                window_name(&covering.app, &covering.title)
            ),
        ));
    }
    // A menu, a tooltip or a shell's own window is in no listing on X11, and
    // takes a click all the same.
    match windows
        .unlisted_cover(seen.window_id, lx, ly)
        .map_err(unavailable)?
    {
        None => Ok(()),
        Some(name) => Err(Failure::new(
            "target_obstructed",
            format!(
                "{name} is in front of the target window at that point (a menu, a popup or \
                 another window no window manager lists), so a click there would reach it \
                 instead. Close it, aim somewhere the target is not covered, or act on a \
                 control by name"
            ),
        )),
    }
}

/// The same application's windows that appeared since this target was bound.
///
/// Reported, never selected for: the helper cannot know that an action "needed" the
/// sheet it just opened, and choosing one would be it deciding what the caller
/// meant.
/// A window server that will not answer is NOT an empty list of children: "the
/// application opened nothing" and "nobody knows what it opened" are opposite
/// facts, and flattening them would tell the caller a sheet it cannot see is not
/// there.
pub fn children(target: &Target, windows: &Arc<dyn Windows>) -> Result<Vec<Value>, Failure> {
    let listed = windows.list().map_err(unavailable)?;

    Ok(
        window_server::children_of(&listed, target.pid, target.window_id, &target.siblings)
            .into_iter()
            .map(|window| {
                json!({
                    "window_id": window.id,
                    "app": window.app,
                    "title": window.title,
                })
            })
            .collect(),
    )
}

/// Is the window the person is working in the TARGET's?
///
/// The difference between a person busy in this application and a person busy
/// somewhere else entirely, which is what decides whether an accessibility action
/// has to wait for them.
///
/// Gated to the builds that can reach it: it is read by `idle_ms`, which needs a
/// macOS idle counter. The rule is pure and its test runs on every target.
#[cfg(any(target_os = "macos", test))]
pub fn front_is_target(target: &Target, windows: &Arc<dyn Windows>) -> Option<bool> {
    let listed = windows.list().ok()?;
    let front = window_server::front_window(&listed)?;

    Some(front.id == target.window_id)
}

/// A window server that would not answer. Everything a target knows comes from it,
/// so this is the target being unusable rather than an empty desktop.
pub fn unavailable(reason: String) -> Failure {
    Failure::new(
        "target_unavailable",
        format!("the window server would not say what windows exist: {reason}"),
    )
}

/// `elements` on a target walks from the bound accessibility window. Without one
/// there is nothing to walk FROM, and walking the whole application instead would
/// answer controls from windows the caller did not name.
pub fn ax_root(target: &Target) -> Result<crate::ax::Handle, Failure> {
    match target.ax_window.as_ref() {
        Some(window) => Ok(window.handle()),
        None => Err(Failure::new(
            "ax_binding_unavailable",
            format!(
                "no accessibility window of {} could be matched to this one ({}), so its \
                 controls cannot be listed by name; work in the image instead",
                target.app,
                target.ax_binding.as_str()
            ),
        )),
    }
}

/// Does this action have to be refused when the badge is not up?
///
/// Mutating ones only. A look inside a bound window changes nothing, and refusing
/// one would leave a caller unable to see why it was refused.
pub fn needs_control_surface(action: &str) -> bool {
    wire::touches_input(action)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_frames::{Health, Recorder as FrameRecorder};
    use crate::window_server::{window, Recorder as WindowRecorder};

    fn at(x: f64, y: f64, w: f64, h: f64) -> Bounds {
        Bounds { x, y, w, h }
    }

    fn facts() -> MonitorFacts {
        MonitorFacts {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            scale_factor: 2.0,
        }
    }

    /// A frame of a window `w` x `h` points, captured at `scale` pixels a point.
    ///
    /// Its content rect is what SCK really attaches: the content's place INSIDE the
    /// surface, which for a surface the window fills is the surface itself at the
    /// origin — never the window's place on the desktop.
    fn frame(w: f64, h: f64, scale: f32, seq: u64) -> WindowFrame {
        WindowFrame {
            pixels: Arc::new(Vec::new()),
            width: (w * f64::from(scale)) as u32,
            height: (h * f64::from(scale)) as u32,
            stride: (w * f64::from(scale)) as usize * 4,
            captured_at_ns: 0,
            display_time_mach: Some(0),
            seq,
            content_rect: Some(at(0.0, 0.0, w, h)),
            reported_scale: Some(scale),
            status: Health::Live,
        }
    }

    fn windows_at(bounds: Bounds) -> Arc<WindowRecorder> {
        WindowRecorder::new(vec![
            window(10, 100, at(1_500.0, 800.0, 200.0, 100.0)),
            window(20, 200, bounds),
        ])
    }

    fn live_at(bounds: Bounds, scale: f32) -> Seen {
        let frames = FrameRecorder::new();
        frames.start(stream_window()).unwrap();

        Seen {
            window_id: 20,
            geometry: transform(&frame(bounds.w, bounds.h, scale, 1), &bounds)
                .expect("a frame of that window"),
            display_id: 7,
            facts: facts(),
            frames: Rc::new(TargetFrames::new(
                frames,
                Arc::new(crate::gate::SystemClock::new()),
            )),
            seq: 1,
        }
    }

    /// A stream whose window is being proved again for its first `looks`
    /// looks, and that then has a frame.
    struct ProvingFirst {
        looks: std::cell::Cell<u32>,
    }

    impl WindowFrames for ProvingFirst {
        fn start(&self, _window: StreamWindow) -> Result<(), FrameError> {
            Ok(())
        }

        fn latest(&self, _after: Option<Fence>) -> Result<WindowFrame, FrameError> {
            let left = self.looks.get();
            if left == 0 {
                return Ok(frame(800.0, 600.0, 1.0, 1));
            }
            self.looks.set(left - 1);
            Err(FrameError::Reproving("being proved again".to_string()))
        }

        fn stop(&self) {}
    }

    // A window resized or shown again just as it is bound, or just after an
    // action, is proved again within a frame or two: the look waits for that
    // frame inside its own deadline, as for one that has not arrived yet.
    #[test]
    fn a_look_waits_out_a_window_being_proved_again() {
        let clock = Arc::new(crate::gate::SystemClock::new());
        let gate = Gate::new("boot-1".to_string(), clock.clone());
        let stream = Rc::new(ProvingFirst {
            looks: std::cell::Cell::new(2),
        });
        let frames = Rc::new(TargetFrames::new(stream.clone(), clock));
        assert!(first_frame(&frames, &gate).is_ok());
        stream.looks.set(2);
        assert!(frames.newest().is_ok());
    }

    fn stream_window() -> StreamWindow {
        StreamWindow {
            id: 20,
            width: 1600,
            height: 1200,
            pid: 200,
        }
    }

    // The transform's whole job: a pixel of the window's image is a point on the
    // screen — and the point it is over comes from the WINDOW SERVER's bounds, not
    // from the frame's content rect, which is surface-relative and says (0, 0) for
    // every window wherever it sits.
    #[test]
    fn a_pixel_of_the_window_maps_to_the_point_it_is_over() {
        let bounds = at(400.0, 300.0, 800.0, 600.0);
        let geometry = transform(&frame(800.0, 600.0, 2.0, 1), &bounds).expect("one window");
        let region = crate::geometry::Region::full(&geometry);

        // The image's top left is the window's own top left, and its centre is the
        // window's centre — never the display's and never the surface's corner.
        assert_eq!(
            crate::geometry::to_logical(&geometry, &region, 0.0, 0.0),
            (400, 300)
        );

        let (w, h) = crate::geometry::crop_rect(&geometry, &region).sent_dims();
        let (cx, cy) =
            crate::geometry::to_logical(&geometry, &region, f64::from(w) / 2.0, f64::from(h) / 2.0);
        assert!((cx - 800).abs() <= 1, "{cx}");
        assert!((cy - 600).abs() <= 1, "{cy}");
    }

    // The scale is MEASURED against the frame that arrived, never read off the
    // attachment that reports the DISPLAY's factor: on a Retina panel a surface
    // requested in points comes back at one pixel per point while the attachment
    // still says two.
    #[test]
    fn the_scale_is_measured_from_the_frame_and_not_read_off_the_attachment() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);

        for scale in [1.0_f32, 2.0] {
            let mut frame = frame(800.0, 600.0, scale, 1);
            // Whatever the display claims, the surface is what it is.
            frame.reported_scale = Some(2.0);

            let geometry = transform(&frame, &bounds).expect("one window");
            assert_eq!(geometry.scale_factor, scale, "at {scale}x");
            assert_eq!(geometry.phys_w, (800.0 * f64::from(scale)) as u32);
            assert_eq!(geometry.logical_w, 800.0);
        }
    }

    // A window is where the window server says it is, including at a negative
    // origin on a display to the left of the main one.
    #[test]
    fn a_window_on_a_second_display_maps_through_its_own_negative_origin() {
        let bounds = at(-1_920.0, -200.0, 600.0, 400.0);
        let geometry = transform(&frame(600.0, 400.0, 2.0, 1), &bounds).expect("one window");
        let region = crate::geometry::Region::full(&geometry);

        assert_eq!(geometry.origin_x, -1_920.0);
        assert_eq!(
            crate::geometry::to_logical(&geometry, &region, 0.0, 0.0),
            (-1_920, -200)
        );
    }

    // A surface whose shape is not this window's is refused with the numbers, never
    // mapped: every coordinate read in it would be wrong by a factor nobody chose.
    #[test]
    fn a_surface_that_does_not_describe_the_window_is_refused_with_its_numbers() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let mut squashed = frame(800.0, 600.0, 2.0, 1);
        squashed.height = 900; // 2x across, 1.5x down

        let refusal = transform(&squashed, &bounds).expect_err("two scales");
        assert_eq!(refusal.code, "capture_geometry_mismatch");
        let detail = refusal.detail.unwrap_or_default();
        assert!(detail.contains("1600"), "{detail}");
        assert!(detail.contains("900"), "{detail}");
    }

    // A letterboxed surface maps every coordinate wrong by the size of its border.
    #[test]
    fn a_surface_the_content_does_not_fill_is_refused() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let mut inset = frame(800.0, 600.0, 2.0, 1);
        inset.content_rect = Some(at(20.0, 0.0, 760.0, 600.0));

        let refusal = transform(&inset, &bounds).expect_err("inset inside the surface");
        assert_eq!(refusal.code, "capture_geometry_mismatch");

        // A point of rounding is the same picture and is not refused.
        let mut rounded = frame(800.0, 600.0, 2.0, 1);
        rounded.content_rect = Some(at(0.0, 0.0, 799.5, 600.0));
        assert!(transform(&rounded, &bounds).is_ok());
    }

    // The frame is the truth about its own size, so the physical size IS the
    // frame's and a crop can never clamp a row away.
    #[test]
    fn the_transform_takes_its_physical_size_from_the_frame_itself() {
        let geometry = transform(&frame(801.0, 601.0, 2.0, 1), &at(0.0, 0.0, 801.0, 601.0))
            .expect("one window");

        assert_eq!(geometry.phys_w, 1602);
        assert_eq!(geometry.phys_h, 1202);
        assert_eq!(geometry.scale_factor, 2.0);
    }

    // A window that moved between the screenshot and the click is never clicked
    // where it used to be.
    //
    // This is the case a surface-relative origin could never catch: the content
    // rect says (0, 0) whether the window is at the screen's corner or halfway
    // across it, so a comparison built on it compares a number that never changes.
    #[test]
    fn a_window_that_moved_makes_the_image_it_was_read_in_stale() {
        let live = live_at(at(400.0, 300.0, 800.0, 600.0), 2.0);
        let observation = observation_of(&live);

        assert!(unmoved(&observation, &live).is_ok());

        let moved = live_at(at(420.0, 300.0, 800.0, 600.0), 2.0);
        let refusal = unmoved(&observation, &moved).expect_err("it moved");
        assert_eq!(refusal.code, "stale_observation");
        assert_eq!(refusal.detail.as_deref(), Some("geometry_changed"));
    }

    // End to end through `live`, which is the path a real click takes: the window
    // moves on the desktop, the frame it is captured in does not change shape, and
    // the observation the caller read its coordinates in goes stale.
    #[test]
    fn a_moved_window_makes_a_real_request_stale_through_live() {
        let recorder = crate::ax::Recorder::new(200, Vec::new());
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let listed = windows_at(at(0.0, 0.0, 800.0, 600.0));
        let windows: Arc<dyn Windows> = listed.clone();
        let target = bound_target(recorder.started_at());

        let was = seen(live(Some(&target), "t1", &windows, &ax).expect("bound and live"));
        let observation = observation_of(&was);

        listed.change(20, |window| {
            window.bounds.x = 300.0;
            window.bounds.y = 120.0;
        });

        let now = seen(live(Some(&target), "t1", &windows, &ax).expect("still bound"));
        assert_eq!(now.geometry.origin_x, 300.0);
        assert_eq!(
            unmoved(&observation, &now).expect_err("it moved").code,
            "stale_observation"
        );
    }

    #[test]
    fn a_window_that_resized_or_changed_scale_is_stale_too() {
        let live = live_at(at(400.0, 300.0, 800.0, 600.0), 2.0);
        let observation = observation_of(&live);

        for changed in [
            live_at(at(400.0, 300.0, 900.0, 600.0), 2.0),
            live_at(at(400.0, 300.0, 800.0, 600.0), 1.0),
        ] {
            assert!(unmoved(&observation, &changed).is_err());
        }

        // A tenth of a point is two readings of one number, not a window that moved.
        let jittered = live_at(at(400.1, 300.0, 800.0, 600.0), 2.0);
        assert!(unmoved(&observation, &jittered).is_ok());
    }

    fn observation_of(seen: &Seen) -> Observation {
        Observation {
            id: "7c1e-1".to_string(),
            kind: crate::observation::Kind::Image,
            display_id: seen.display_id,
            facts: seen.facts,
            geometry: seen.geometry,
            region: crate::geometry::Region::full(&seen.geometry),
            sent_w: 100,
            sent_h: 50,
            captured_at_monotonic_ns: 0,
            frame_seq: Some(1),
            view_hash: None,
            elements: None,
            semantic_target_id: None,
        }
    }

    // The rule that keeps a click off somebody else's window. Nothing raises and
    // nothing activates: the refusal names what is there.
    #[test]
    fn a_covered_point_is_refused_and_says_what_is_in_front() {
        let live = live_at(at(0.0, 0.0, 800.0, 600.0), 2.0);
        let windows: Arc<dyn Windows> = windows_at(at(0.0, 0.0, 800.0, 600.0));

        assert!(unobstructed(&live, &windows, 400.0 as i32, 400).is_ok());

        let covering: Arc<dyn Windows> = WindowRecorder::new(vec![
            window(10, 100, at(300.0, 300.0, 200.0, 100.0)),
            window(20, 200, at(0.0, 0.0, 800.0, 600.0)),
        ]);
        let refusal = unobstructed(&live, &covering, 350, 350).expect_err("covered");
        assert_eq!(refusal.code, "target_obstructed");
        assert!(
            refusal.detail.unwrap().contains("Window 10"),
            "the refusal must name what is in front"
        );
    }

    // On X11 a menu, a tooltip or a shell's notification is in no window
    // manager's list, and a click where it takes input reaches it all the same.
    #[test]
    fn a_window_the_listing_does_not_hold_refuses_the_click_too() {
        let live = live_at(at(0.0, 0.0, 800.0, 600.0), 2.0);
        let recorder = windows_at(at(0.0, 0.0, 800.0, 600.0));
        recorder.unlisted(Ok(Some("Compux Popup".to_string())));
        let windows: Arc<dyn Windows> = recorder.clone();
        let refusal = unobstructed(&live, &windows, 400, 400).expect_err("a popup is over it");
        assert_eq!(refusal.code, "target_obstructed");
        assert!(
            refusal.detail.unwrap().contains("Compux Popup"),
            "the refusal must name the popup"
        );

        recorder.unlisted(Err("the X server went away".to_string()));
        let refusal = unobstructed(&live, &windows, 400, 400).expect_err("nothing is known");
        assert_eq!(refusal.code, "target_unavailable");
    }

    // A window server that will not answer is the target being unusable, never an
    // empty desktop that looks like nothing is in the way.
    #[test]
    fn a_window_server_that_refuses_never_reads_as_nothing_in_the_way() {
        let live = live_at(at(0.0, 0.0, 800.0, 600.0), 2.0);
        let recorder = windows_at(at(0.0, 0.0, 800.0, 600.0));
        recorder.refuses("the window server refused");
        let windows: Arc<dyn Windows> = recorder;

        let refusal = unobstructed(&live, &windows, 400, 400).expect_err("nothing is known");
        assert_eq!(refusal.code, "target_unavailable");
    }

    // A reference into a process that has quit — or whose pid another process now
    // has — names nothing, and a target bound to it is gone with it.
    #[test]
    fn a_reused_pid_never_revives_a_target() {
        let recorder = crate::ax::Recorder::new(200, Vec::new());
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let windows: Arc<dyn Windows> = windows_at(at(0.0, 0.0, 800.0, 600.0));
        let target = bound_target(recorder.started_at());

        assert!(live(Some(&target), "t1", &windows, &ax).is_ok());

        recorder.set_started_at(Some(999_999));
        let refusal = live(Some(&target), "t1", &windows, &ax).expect_err("another process");
        assert_eq!(refusal.code, "target_unavailable");

        recorder.set_started_at(None);
        assert_eq!(
            live(Some(&target), "t1", &windows, &ax)
                .expect_err("the process is gone")
                .code,
            "target_unavailable"
        );
    }

    /// Select window 20, of process 200, whose first frame is already delivered.
    fn select_window_20(
        gate: &Gate,
        ax: Rc<dyn crate::ax::Ax>,
        identities: &app_identity::Reader,
    ) -> Result<Selected, Failure> {
        let windows: Arc<dyn Windows> =
            WindowRecorder::new(vec![window(20, 200, at(0.0, 0.0, 800.0, 600.0))]);
        let launcher: Arc<dyn indicator::Launcher> = crate::indicator::Scripted::new();
        let stream = FrameRecorder::new();
        stream.deliver_sized(1_000, Health::Live, 1600, 1200, 1600 * 4);

        select_visual(
            20,
            1,
            "t1".to_string(),
            gate,
            Selecting {
                windows: &windows,
                ax: &ax,
                identities,
                cutoff_ms: None,
                launcher: &launcher,
                emitter: &crate::capture::Emitter::capturing(),
            },
            Capturing {
                stream,
                display_id: 7,
                facts: facts(),
            },
        )
    }

    fn system_gate() -> Gate {
        Gate::new(
            "boot-test".to_string(),
            Arc::new(crate::gate::SystemClock::new()),
        )
    }

    fn notes_signed_by(pid: i32) -> app_identity::Reader {
        let signatures =
            app_identity::Scripted::new(vec![(pid, app_identity::signed("com.example.notes"))]);
        app_identity::Reader::within(signatures, std::time::Duration::from_secs(10))
    }

    // Protocol 13: a selection answers the identity of the process it bound, read
    // from that process once the binding holds the window, never the listing's.
    #[test]
    fn a_selection_answers_the_identity_its_bound_process_proves() {
        let signatures =
            app_identity::Scripted::new(vec![(200, app_identity::signed("com.example.notes"))]);
        let identities =
            app_identity::Reader::within(signatures.clone(), std::time::Duration::from_secs(10));

        let selected = select_window_20(
            &system_gate(),
            crate::ax::Recorder::new(200, Vec::new()),
            &identities,
        )
        .unwrap_or_else(|refused| panic!("the window binds: {refused:?}"));

        assert_eq!(
            selected_payload(&selected.target)["identity"],
            json!({ "bundle_id": "com.example.notes", "team_id": "A1B2C3D4E5", "apple": false })
        );
        assert_eq!(signatures.asked(), vec![200]);
    }

    // A Stop while the selection waits for the bound process's identity ends the
    // selection: nothing is bound.
    #[test]
    fn a_stop_while_the_identity_is_read_binds_nothing() {
        let gate = system_gate();
        gate.control(crate::wire::ControlAction::Pause, None);

        let Err(refused) = select_window_20(
            &gate,
            crate::ax::Recorder::new(200, Vec::new()),
            &notes_signed_by(200),
        ) else {
            panic!("the window was bound");
        };
        assert_eq!(refused.code, "cancelled");
    }

    // The identity is read after the binding took the process's start time. A
    // process that is not that one once its identity has been read (it quit, or
    // another took its pid) had another's signature read: nothing is bound.
    #[test]
    fn a_process_replaced_while_its_identity_was_read_binds_nothing() {
        for replaced in [Some(9_999), None] {
            let ax = crate::ax::Recorder::new(200, Vec::new());
            ax.replaced_after_next_read(replaced);

            let Err(refused) = select_window_20(&system_gate(), ax, &notes_signed_by(200)) else {
                panic!("{replaced:?}: the window was bound");
            };
            assert_eq!(refused.code, "target_unavailable", "{replaced:?}");
        }
    }

    // A window destroyed under the watch that bound it is gone for good: the
    // window listed under its id now is another one, whatever process it names.
    #[test]
    fn a_window_destroyed_under_its_watch_never_revives_the_target() {
        let recorder = crate::ax::Recorder::new(200, Vec::new());
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let windows: Arc<dyn Windows> = windows_at(at(0.0, 0.0, 800.0, 600.0));
        let stream = FrameRecorder::new();
        let target = bound_on(stream.clone(), recorder.started_at());
        assert!(live(Some(&target), "t1", &windows, &ax).is_ok());

        stream.faults(FrameError::Gone(
            "the window was closed after it was bound".to_string(),
        ));
        stream.deliver_sized(2_000, Health::Live, 1600, 1200, 1600 * 4);

        let refusal = live(Some(&target), "t1", &windows, &ax).expect_err("another window");
        assert_eq!(refusal.code, "target_unavailable");
        assert!(
            refusal
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("closed")),
            "{refusal:?}"
        );
    }

    #[test]
    fn a_minimized_target_says_so_rather_than_answering_an_old_frame() {
        let recorder = crate::ax::Recorder::new(200, Vec::new());
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let listed = windows_at(at(0.0, 0.0, 800.0, 600.0));
        listed.change(20, |window| window.on_screen = false);
        let windows: Arc<dyn Windows> = listed;

        let refusal = live(
            Some(&bound_target(recorder.started_at())),
            "t1",
            &windows,
            &ax,
        )
        .expect_err("minimized");
        assert_eq!(refusal.code, "target_minimized");
    }

    #[test]
    fn a_target_id_nobody_bound_is_refused_by_name() {
        let recorder = crate::ax::Recorder::new(200, Vec::new());
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let windows: Arc<dyn Windows> = windows_at(at(0.0, 0.0, 800.0, 600.0));

        assert_eq!(
            live(None, "t1", &windows, &ax)
                .expect_err("nothing bound")
                .code,
            "target_unavailable"
        );
        assert_eq!(
            live(
                Some(&bound_target(recorder.started_at())),
                "t9",
                &windows,
                &ax
            )
            .expect_err("a different binding")
            .code,
            "target_unavailable"
        );
    }

    /// A target bound to window 20 of pid 200, with a stream that has delivered one
    /// frame — enough for every liveness rule above.
    fn bound_target(started_at: u64) -> Target {
        bound_on(FrameRecorder::new(), started_at)
    }

    /// The same, on a stream the test keeps.
    fn bound_on(stream: Rc<FrameRecorder>, started_at: u64) -> Target {
        stream.start(stream_window()).unwrap();
        stream.deliver_sized(1_000, Health::Live, 1600, 1200, 1600 * 4);

        Target {
            id: "t1".to_string(),
            generation: 1,
            window_id: 20,
            pid: 200,
            started_at,
            app: "App200".to_string(),
            title: "Window 20".to_string(),
            identity: None,
            ax_binding: AxBinding::Unavailable,
            ax_window: None,
            siblings: vec![20],
            sight: Sight::Visual(Picture {
                display_id: 7,
                facts: facts(),
                frames: Rc::new(TargetFrames::new(
                    stream,
                    Arc::new(crate::gate::SystemClock::new()),
                )),
            }),
            indicator: None,
            restarts: 0,
        }
    }

    /// A visual binding's window, as a request that took its picture sees it.
    fn seen(live: Live) -> Seen {
        match live {
            Live::Visual(seen) => seen,
            Live::Semantic => panic!("a visual binding answered no picture"),
        }
    }

    // A window is named whole where it has an application and a title, and
    // without the missing half where it has not: the title macOS leaves empty
    // without Screen Recording leaves no dangling dash or double space in a
    // sentence about the window.
    #[test]
    fn a_window_with_no_title_is_named_without_a_dangling_dash() {
        assert_eq!(window_name("Notes", "Groceries"), "Notes — Groceries");
        assert_eq!(window_name("Notes", ""), "the Notes window");
        assert_eq!(window_name("", "Groceries"), "the window titled Groceries");
        assert_eq!(window_name("", ""), "the window");

        let mut target = bound_target(1);
        target.title = String::new();
        let detail = visual_required(&target, "a click")
            .detail
            .unwrap_or_default();
        assert!(
            detail.contains("and the App200 window is bound semantic"),
            "{detail}"
        );
        assert!(!detail.contains('—') && !detail.contains("  "), "{detail}");
    }

    // Reported, never guessed at: a window of the same application that was not
    // there at selection.
    #[test]
    fn a_sheet_the_application_opened_since_selection_is_reported_as_a_child() {
        let target = bound_target(1);
        let listed = WindowRecorder::new(vec![
            window(21, 200, at(100.0, 100.0, 300.0, 200.0)),
            window(20, 200, at(0.0, 0.0, 800.0, 600.0)),
            window(10, 100, at(0.0, 0.0, 200.0, 100.0)),
        ]);
        let windows: Arc<dyn Windows> = listed;

        let children = children(&target, &windows).expect("the window server answered");
        assert_eq!(children.len(), 1);
        assert_eq!(children[0]["window_id"], json!(21));
    }

    // "The application opened nothing" and "nobody knows what it opened" are
    // opposite facts, and answering the first for the second tells the caller a
    // sheet it cannot see is not there.
    #[test]
    fn a_window_server_that_refuses_is_never_reported_as_no_children() {
        let target = bound_target(1);
        let recorder = windows_at(at(0.0, 0.0, 800.0, 600.0));
        recorder.refuses("the window server refused");
        let windows: Arc<dyn Windows> = recorder;

        let refusal = children(&target, &windows).expect_err("nothing is known");
        assert_eq!(refusal.code, "target_unavailable");
    }

    #[test]
    fn methods_offer_accessibility_only_where_a_window_was_bound() {
        let visual = wire::Mode::Visual;
        assert_eq!(
            methods(visual, AxBinding::Bound),
            vec!["foreground_hid", "ax"]
        );
        assert_eq!(
            methods(visual, AxBinding::Ambiguous),
            vec!["foreground_hid"]
        );
        assert_eq!(
            methods(visual, AxBinding::Unavailable),
            vec!["foreground_hid"]
        );
    }

    // Without a bound accessibility window there is nothing to walk from, and
    // walking the whole application would answer controls of windows the caller
    // never named.
    #[test]
    fn elements_on_an_unbound_target_refuses_rather_than_walking_the_application() {
        let refusal = ax_root(&bound_target(1)).expect_err("nothing to walk from");
        assert_eq!(refusal.code, "ax_binding_unavailable");
    }

    #[test]
    fn front_is_target_tells_this_application_from_another() {
        let target = bound_target(1);
        let windows: Arc<dyn Windows> = WindowRecorder::new(vec![
            window(20, 200, at(0.0, 0.0, 800.0, 600.0)),
            window(10, 100, at(0.0, 0.0, 200.0, 100.0)),
        ]);
        assert_eq!(front_is_target(&target, &windows), Some(true));

        let elsewhere: Arc<dyn Windows> = WindowRecorder::new(vec![
            window(10, 100, at(0.0, 0.0, 200.0, 100.0)),
            window(20, 200, at(0.0, 0.0, 800.0, 600.0)),
        ]);
        assert_eq!(front_is_target(&target, &elsewhere), Some(false));
    }

    /// The match a selection with no deadline makes.
    fn matched(
        ax: &Rc<dyn crate::ax::Ax>,
        window: &WindowFacts,
    ) -> (AxBinding, Option<crate::ax::Retained>) {
        let gate = Gate::new(
            "boot-test".to_string(),
            Arc::new(crate::gate::SystemClock::new()),
        );
        bind_accessibility(ax, window, &gate, None)
    }

    /// A clock a test moves: a scripted read moves it by what the read costs.
    struct StepClock {
        ms: std::sync::atomic::AtomicU64,
    }

    impl crate::gate::Clock for StepClock {
        fn now_ms(&self) -> u64 {
            self.ms.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn now_ns(&self) -> u128 {
            u128::from(self.now_ms()) * 1_000_000
        }

        fn now_mach(&self) -> u64 {
            self.now_ms() * 1_000_000
        }

        fn sleep(&self, ms: u64) {
            self.ms.fetch_add(ms, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// A scripted application whose windows are the controls at these indices.
    fn scripted_app(labels: &[(&str, crate::ax::Frame)]) -> Rc<crate::ax::Recorder> {
        let elements = labels
            .iter()
            .map(|(label, frame)| crate::ax::Scripted::button(label, *frame))
            .collect();
        let recorder = crate::ax::Recorder::new(200, elements);
        recorder.windows_are(&(0..labels.len()).collect::<Vec<_>>());
        recorder
    }

    fn ax_frame(bounds: Bounds) -> crate::ax::Frame {
        crate::ax::Frame {
            x: bounds.x,
            y: bounds.y,
            w: bounds.w,
            h: bounds.h,
        }
    }

    // Exactly one of the application's windows matching — by the window-server id
    // it names on macOS, by its title and frame on X11 — is what earns an
    // accessibility binding, and the reference is retained, so the walk that
    // follows has a root that outlives the reply that made it.
    #[test]
    fn one_matching_accessibility_window_is_bound_and_offers_ax() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let recorder = scripted_app(&[
            ("Window 20", ax_frame(bounds)),
            ("Other", ax_frame(at(900.0, 0.0, 400.0, 300.0))),
        ]);
        recorder.window_ids_are(&[(0, 20), (1, 30)]);
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();

        let (binding, bound) = matched(&ax, &window(20, 200, bounds));

        assert_eq!(binding, AxBinding::Bound);
        assert!(bound.is_some());
        assert_eq!(
            methods(wire::Mode::Visual, binding),
            vec!["foreground_hid", "ax"]
        );
        assert_eq!(recorder.counts().2, 1, "only the matched one is still held");

        drop(bound);
        assert_eq!(recorder.counts().2, 0, "and it goes back with the target");
    }

    // Two of the application's windows that both match — one id named twice on
    // macOS, one title and frame on X11: naming a control inside "the" window
    // would be a guess, so no `ax` is offered at all.
    #[test]
    fn two_identical_windows_are_ambiguous_and_offer_no_ax() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let recorder = scripted_app(&[
            ("Window 20", ax_frame(bounds)),
            ("Window 20", ax_frame(bounds)),
        ]);
        recorder.window_ids_are(&[(0, 20), (1, 20)]);
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();

        let (binding, bound) = matched(&ax, &window(20, 200, bounds));

        assert_eq!(binding, AxBinding::Ambiguous);
        assert!(bound.is_none());
        assert_eq!(methods(wire::Mode::Visual, binding), vec!["foreground_hid"]);
        assert_eq!(recorder.counts().2, 0, "nothing ambiguous is held on to");
    }

    // On X11 a frame anywhere else is a different window, however it is titled.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_window_that_matches_by_title_alone_is_not_bound() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let recorder = scripted_app(&[("Window 20", ax_frame(at(40.0, 0.0, 800.0, 600.0)))]);
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();

        let (binding, bound) = matched(&ax, &window(20, 200, bounds));

        assert_eq!(binding, AxBinding::Unavailable);
        assert!(bound.is_none());
    }

    // Two windows of one application at one frame, neither titled — what a person
    // without Screen Recording sees of two Finder windows moved to one place — are
    // told apart by the window-server id each names, and the right one is bound.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn two_untitled_windows_at_one_frame_bind_the_one_that_names_the_windows_id() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let untitled = || crate::ax::Scripted {
            frame: Some(ax_frame(bounds)),
            ..crate::ax::Scripted::of("AXWindow")
        };
        let recorder = crate::ax::Recorder::new(200, vec![untitled(), untitled()]);
        recorder.windows_are(&[0, 1]);
        recorder.window_ids_are(&[(0, 21), (1, 20)]);
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let listed = WindowFacts {
            title: String::new(),
            ..window(20, 200, bounds)
        };

        let (binding, bound) = matched(&ax, &listed);

        assert_eq!(binding, AxBinding::Bound);
        let bound = bound.expect("one window is bound");
        assert_eq!(
            ax.window_id(bound.handle()),
            Ok(20),
            "the second, not the first"
        );
        assert_eq!(recorder.counts().2, 1, "only the bound one is still held");
    }

    // On macOS a title and a frame tie nothing: a window that has both and names
    // another window's id is not bound, and neither is one whose id is unread, for
    // whatever reason it is.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_title_and_a_frame_bind_nothing_without_the_windows_id() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let another = scripted_app(&[("Window 20", ax_frame(bounds))]);
        another.window_ids_are(&[(0, 21)]);
        let another_ax: Rc<dyn crate::ax::Ax> = another.clone();
        assert_eq!(
            matched(&another_ax, &window(20, 200, bounds)).0,
            AxBinding::Unavailable,
            "another window's id"
        );

        for why in [
            crate::ax::Unread::NoAnswer,
            crate::ax::Unread::Gone,
            crate::ax::Unread::Refused,
        ] {
            let unread = scripted_app(&[("Window 20", ax_frame(bounds))]);
            unread.fails_window_id_for(0, why);
            let unread_ax: Rc<dyn crate::ax::Ax> = unread.clone();
            let (binding, bound) = matched(&unread_ax, &window(20, 200, bounds));
            assert_eq!(binding, AxBinding::Unavailable, "{why:?}");
            assert!(bound.is_none());
            assert_eq!(unread.counts().2, 0, "{why:?}: nothing held");
        }
    }

    // A macOS without the private function binds no accessibility window at all,
    // and asks nothing of the application's windows for an id.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn without_the_window_id_function_no_accessibility_window_is_bound() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let recorder = scripted_app(&[("Window 20", ax_frame(bounds))]);
        recorder.window_ids_are(&[(0, 20)]);
        recorder.reads_no_window_ids();
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();

        let before = ax.messages();
        let (binding, bound) = matched(&ax, &window(20, 200, bounds));

        assert_eq!(binding, AxBinding::Unavailable);
        assert!(bound.is_none());
        assert_eq!(methods(wire::Mode::Visual, binding), vec!["foreground_hid"]);
        assert_eq!(
            ax.messages() - before,
            0,
            "not even the window list is asked for"
        );
    }

    // A selection reads the application's windows only until the request's cutoff:
    // none is asked once it has passed, and what was left unread proves nothing, so
    // nothing is bound, and a semantic selection says the deadline came first. Each
    // read here costs 100 ms, and the cutoff falls in the second.
    #[test]
    fn the_windows_are_read_only_until_the_requests_cutoff() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let clock = Arc::new(StepClock {
            ms: std::sync::atomic::AtomicU64::new(0),
        });
        let gate = Gate::new("boot-test".to_string(), clock.clone());
        let recorder = scripted_app(&[
            ("Other", ax_frame(at(900.0, 0.0, 400.0, 300.0))),
            ("Other", ax_frame(at(900.0, 400.0, 400.0, 300.0))),
            ("Window 20", ax_frame(bounds)),
        ]);
        recorder.window_ids_are(&[(0, 30), (1, 31), (2, 20)]);
        recorder.costs_per_node(100, clock);
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let listed = window(20, 200, bounds);

        let before = ax.messages();
        let (binding, bound) = bind_accessibility(&ax, &listed, &gate, Some(gate.now_ms() + 150));
        assert_eq!(binding, AxBinding::Unavailable);
        assert!(bound.is_none());
        assert_eq!(
            ax.messages() - before,
            3,
            "the list, then two windows: the third is never asked"
        );

        let refused = accessible(&ax, &listed, &gate, Some(gate.now_ms() + 150))
            .expect_err("the deadline came first");
        assert_eq!(refused.code, "ax_binding_unavailable");
        let detail = refused.detail.unwrap_or_default();
        assert!(detail.contains("deadline"), "{detail}");
        assert!(!detail.contains("mode visual"), "{detail}");

        let (binding, _bound) = bind_accessibility(&ax, &listed, &gate, None);
        assert_eq!(
            binding,
            AxBinding::Bound,
            "with no deadline the third is read"
        );
    }

    // A window matched before the cutoff proves nothing while the others are
    // unread: one of them could be this window too, so the selection that found
    // its match and then ran out of time binds nothing, and says the deadline
    // came first. The match is the first window read here; the cutoff falls in
    // that read, before the second.
    #[test]
    fn a_match_found_before_the_cutoff_binds_nothing_while_the_rest_are_unread() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let clock = Arc::new(StepClock {
            ms: std::sync::atomic::AtomicU64::new(0),
        });
        let gate = Gate::new("boot-test".to_string(), clock.clone());
        let recorder = scripted_app(&[
            ("Window 20", ax_frame(bounds)),
            ("Other", ax_frame(at(900.0, 0.0, 400.0, 300.0))),
        ]);
        recorder.window_ids_are(&[(0, 20), (1, 31)]);
        recorder.costs_per_node(100, clock);
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let listed = window(20, 200, bounds);

        let before = ax.messages();
        let (binding, bound) = bind_accessibility(&ax, &listed, &gate, Some(gate.now_ms() + 50));
        assert_eq!(binding, AxBinding::Unavailable);
        assert!(bound.is_none());
        assert_eq!(
            ax.messages() - before,
            2,
            "the list, then the matching window: the second is never asked"
        );

        let refused = accessible(&ax, &listed, &gate, Some(gate.now_ms() + 50))
            .expect_err("the deadline came before the second window");
        let detail = refused.detail.unwrap_or_default();
        assert!(detail.contains("deadline"), "{detail}");
    }

    // A request already due when its selection starts sends nothing to the
    // application at all, not even the read of its window list, which can wait
    // up to the accessibility timeout on an application that does not answer.
    #[test]
    fn a_request_already_due_asks_the_application_for_nothing() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let gate = Gate::new(
            "boot-test".to_string(),
            Arc::new(StepClock {
                ms: std::sync::atomic::AtomicU64::new(1_000),
            }),
        );
        let recorder = scripted_app(&[("Window 20", ax_frame(bounds))]);
        recorder.window_ids_are(&[(0, 20)]);
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let listed = window(20, 200, bounds);

        let before = ax.messages();
        let refused =
            accessible(&ax, &listed, &gate, Some(gate.now_ms())).expect_err("already due");
        assert_eq!(ax.messages() - before, 0, "not even the window list");
        assert_eq!(refused.code, "ax_binding_unavailable");
        let detail = refused.detail.unwrap_or_default();
        assert!(detail.contains("deadline"), "{detail}");

        let (binding, _bound) = bind_accessibility(&ax, &listed, &gate, Some(gate.now_ms()));
        assert_eq!(binding, AxBinding::Unavailable);
        assert_eq!(ax.messages() - before, 0, "nor for a visual binding");
    }

    // A semantic selection that proves no accessibility window says why: an
    // application still starting or without the grant, one that is busy, one whose
    // window closed meanwhile, one whose accessibility window names no window.
    // Only that last is told to bind the mode that captures, which works there;
    // the others are told what to wait for.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_semantic_selection_says_why_no_accessibility_window_was_proved() {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let windows: Arc<dyn Windows> = WindowRecorder::new(vec![window(20, 200, bounds)]);
        let unread = |why| {
            let app = scripted_app(&[("Window 20", ax_frame(bounds))]);
            app.fails_window_id_for(0, why);
            app
        };

        for (app, said, to_visual) in [
            (
                scripted_app(&[]),
                "Accessibility grant may be missing",
                false,
            ),
            (
                unread(crate::ax::Unread::NoAnswer),
                "did not answer in time",
                false,
            ),
            (unread(crate::ax::Unread::Gone), "closed", false),
            (unread(crate::ax::Unread::Refused), "names no window", true),
        ] {
            let ax: Rc<dyn crate::ax::Ax> = app;
            let launcher = crate::indicator::Scripted::new();
            let refused = select_semantic_in(20, &windows, &ax, &launcher)
                .err()
                .expect(said);
            assert_eq!(refused.code, "ax_binding_unavailable", "{said}");
            let detail = refused.detail.unwrap_or_default();
            assert!(detail.contains(said), "{detail}");
            assert_eq!(
                detail.contains("mode visual"),
                to_visual,
                "{said}: {detail}"
            );
            assert_eq!(launcher.spawns(), 0, "{said}: no badge");
        }
    }

    // On X11 a toolkit reports its window's frame at one of two rectangles: with
    // the window manager's frame around it (GTK 3) or without it (Qt). Either one,
    // exactly, binds; a pixel off is another window.
    #[cfg(target_os = "linux")]
    #[test]
    fn on_x11_a_frame_binds_exactly_at_either_side_of_the_window_managers_frame() {
        let outer = at(0.0, 229.0, 982.0, 795.0);
        let inner = at(1.0, 249.0, 980.0, 770.0);
        let listed = WindowFacts {
            content: Some(inner),
            ..window(20, 200, outer)
        };
        for frame in [outer, inner] {
            let recorder = scripted_app(&[("Window 20", ax_frame(frame))]);
            let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
            assert_eq!(matched(&ax, &listed).0, AxBinding::Bound, "{frame:?}");
        }

        let off = scripted_app(&[("Window 20", ax_frame(at(1.0, 250.0, 980.0, 770.0)))]);
        let off_ax: Rc<dyn crate::ax::Ax> = off.clone();
        assert_eq!(matched(&off_ax, &listed).0, AxBinding::Unavailable);
    }

    // A surface in a window of its own is the bound window's when exactly one of
    // the application's windows sits at its frame, at either side of the window
    // manager's frame, and the window server says that window belongs to the
    // bound one. The title is not compared: a GTK 3 message dialog is named by its
    // message type where its window has its title, and a menu's window is named
    // nothing on one side and the program on the other.
    #[test]
    fn a_surface_is_tied_to_the_one_window_at_its_frame_and_owned_through_it() {
        let dialog = at(115.0, 189.0, 214.0, 102.0);
        let client = at(116.0, 209.0, 212.0, 81.0);
        let family = vec![
            window(10, 200, at(0.0, 0.0, 400.0, 300.0)),
            WindowFacts {
                content: Some(client),
                transient_for: Some(10),
                ..window(12, 200, dialog)
            },
        ];
        let owned = [12];

        assert!(tied(ax_frame(dialog), &family, &owned));
        assert!(tied(ax_frame(client), &family, &owned));
        assert!(
            !tied(ax_frame(dialog), &family, &[]),
            "at its frame, and nobody's"
        );
        assert!(
            !tied(ax_frame(at(155.0, 189.0, 214.0, 102.0)), &family, &owned),
            "somewhere else"
        );

        let twins = vec![family[1].clone(), window(13, 200, dialog)];
        assert!(
            !tied(ax_frame(dialog), &twins, &owned),
            "two windows there: either could be it"
        );
    }

    // A window that names no process is not claimed: nothing is captured and no
    // badge is shown for it.
    #[cfg(target_os = "linux")]
    #[test]
    fn on_x11_a_window_that_names_no_process_is_not_claimed() {
        let gate = Gate::new(
            "boot-test".to_string(),
            Arc::new(crate::gate::SystemClock::new()),
        );
        let unowned: Arc<dyn Windows> =
            WindowRecorder::new(vec![window(20, 0, at(0.0, 0.0, 800.0, 600.0))]);
        let ax: Rc<dyn crate::ax::Ax> = crate::ax::Recorder::new(200, Vec::new());
        let launcher = crate::indicator::Scripted::new();
        let launching: Arc<dyn crate::indicator::Launcher> = launcher.clone();
        let stream = FrameRecorder::new();

        let selected = select_visual(
            20,
            1,
            "t1".to_string(),
            &gate,
            Selecting {
                windows: &unowned,
                ax: &ax,
                identities: &crate::app_identity::Reader::new(crate::app_identity::Scripted::new(
                    Vec::new(),
                )),
                cutoff_ms: None,
                launcher: &launching,
                emitter: &crate::capture::Emitter::capturing(),
            },
            Capturing {
                stream: stream.clone(),
                display_id: 7,
                facts: facts(),
            },
        );

        let Err(refused) = selected else {
            panic!("a window that names no process was claimed");
        };
        assert_eq!(refused.code, "target_binding_unavailable");
        assert!(stream.started().is_empty());
        assert_eq!(launcher.spawns(), 0);
    }

    /// A semantic selection of window `window_id` from these windows and this
    /// application, with a badge the test can count.
    fn select_semantic_in(
        window_id: u32,
        windows: &Arc<dyn Windows>,
        ax: &Rc<dyn crate::ax::Ax>,
        launcher: &Arc<crate::indicator::Scripted>,
    ) -> Result<Target, Failure> {
        let gate = Gate::new(
            "boot-test".to_string(),
            Arc::new(crate::gate::SystemClock::new()),
        );
        let launching: Arc<dyn indicator::Launcher> = launcher.clone();
        select_semantic(
            window_id,
            1,
            "t1".to_string(),
            &gate,
            Selecting {
                windows,
                ax,
                identities: &app_identity::Reader::new(app_identity::Scripted::new(Vec::new())),
                cutoff_ms: None,
                launcher: &launching,
                emitter: &crate::capture::Emitter::capturing(),
            },
        )
    }

    /// Window 20 of pid 200, listed, and the application's one accessibility window
    /// at its frame.
    fn semantic_desktop() -> (Arc<WindowRecorder>, Rc<crate::ax::Recorder>) {
        let bounds = at(0.0, 0.0, 800.0, 600.0);
        let listed = WindowRecorder::new(vec![window(20, 200, bounds)]);
        let app = scripted_app(&[("Window 20", ax_frame(bounds))]);
        app.window_ids_are(&[(0, 20)]);
        (listed, app)
    }

    // Protocol 13: a semantic binding proves the window as a visual one does, its
    // process and its accessibility window, and puts the badge up, with no stream
    // at all; a visual selection of the same window starts exactly one.
    #[test]
    fn a_semantic_selection_proves_the_window_and_starts_no_stream() {
        let (listed, recorder) = semantic_desktop();
        let windows: Arc<dyn Windows> = listed;
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let launcher = crate::indicator::Scripted::new();

        let target = select_semantic_in(20, &windows, &ax, &launcher)
            .unwrap_or_else(|refused| panic!("the window binds: {refused:?}"));

        assert_eq!(target.sight.mode(), wire::Mode::Semantic);
        let payload = selected_payload(&target);
        assert_eq!(payload["target_mode"], json!("semantic"));
        assert!(
            payload.get("mode").is_none(),
            "one name for one fact: {payload}"
        );
        assert_eq!(payload["methods"], json!(["ax"]));
        assert_eq!(payload["ax_binding"], json!("bound"));
        assert_eq!(launcher.spawns(), 1, "the badge is up");
        assert!(matches!(
            live(Some(&target), "t1", &windows, &ax),
            Ok(Live::Semantic)
        ));

        let stream = FrameRecorder::new();
        stream.deliver_sized(1_000, Health::Live, 1600, 1200, 1600 * 4);
        let gate = Gate::new(
            "boot-test".to_string(),
            Arc::new(crate::gate::SystemClock::new()),
        );
        let launching: Arc<dyn indicator::Launcher> = crate::indicator::Scripted::new();
        let visual = select_visual(
            20,
            2,
            "t2".to_string(),
            &gate,
            Selecting {
                windows: &windows,
                ax: &ax,
                identities: &app_identity::Reader::new(app_identity::Scripted::new(Vec::new())),
                cutoff_ms: None,
                launcher: &launching,
                emitter: &crate::capture::Emitter::capturing(),
            },
            Capturing {
                stream: stream.clone(),
                display_id: 7,
                facts: facts(),
            },
        )
        .unwrap_or_else(|refused| panic!("the window binds visual too: {refused:?}"));
        assert_eq!(stream.started().len(), 1, "the counter counts");
        assert_eq!(
            selected_payload(&visual.target)["target_mode"],
            json!("visual")
        );
    }

    // Two windows of one application at one frame and with no title, as a person
    // without Screen Recording lists them: the one that names the bound window's
    // id is the one bound, and the other going away changes nothing. Two that name
    // it, or none, bind nothing, and no badge goes up for a binding never made.
    #[cfg(not(target_os = "linux"))]
    #[test]
    fn a_semantic_selection_binds_the_one_accessibility_window_that_names_its_id_or_nothing() {
        let here = at(0.0, 0.0, 800.0, 600.0);
        let untitled = |id| WindowFacts {
            title: String::new(),
            ..window(id, 200, here)
        };
        let listed = WindowRecorder::new(vec![untitled(20), untitled(21)]);
        let windows: Arc<dyn Windows> = listed;
        let twins = scripted_app(&[("", ax_frame(here)), ("", ax_frame(here))]);
        twins.window_ids_are(&[(0, 21), (1, 20)]);
        let ax: Rc<dyn crate::ax::Ax> = twins.clone();
        let launcher = crate::indicator::Scripted::new();

        let target = select_semantic_in(20, &windows, &ax, &launcher)
            .unwrap_or_else(|refused| panic!("the one naming its id binds: {refused:?}"));
        twins.vanish(0);
        assert!(live(Some(&target), "t1", &windows, &ax).is_ok());
        twins.vanish(1);
        let closed = live(Some(&target), "t1", &windows, &ax).expect_err("its own one closed");
        assert_eq!(closed.code, "target_unavailable");

        for (ids, binding) in [
            (vec![(0, 20), (1, 20)], "ambiguous"),
            (vec![(0, 21), (1, 22)], "unavailable"),
        ] {
            let app = scripted_app(&[("", ax_frame(here)), ("", ax_frame(here))]);
            app.window_ids_are(&ids);
            let app: Rc<dyn crate::ax::Ax> = app;
            let launcher = crate::indicator::Scripted::new();
            let refused = select_semantic_in(20, &windows, &app, &launcher)
                .err()
                .expect(binding);
            assert_eq!(refused.code, "ax_binding_unavailable", "{binding}");
            let detail = refused.detail.unwrap_or_default();
            assert!(detail.contains(binding), "{detail}");
            assert!(detail.contains("mode visual"), "{detail}");
            assert_eq!(launcher.spawns(), 0, "{binding}: no badge");
        }
    }

    // Minimized is said as such, at selection and after it, and binds nothing.
    #[test]
    fn a_minimized_window_is_neither_bound_semantic_nor_worked_in() {
        let (listed, recorder) = semantic_desktop();
        let windows: Arc<dyn Windows> = listed.clone();
        let ax: Rc<dyn crate::ax::Ax> = recorder;
        let launcher = crate::indicator::Scripted::new();
        let target = select_semantic_in(20, &windows, &ax, &launcher).expect("bound");

        listed.change(20, |window| window.on_screen = false);
        let refused = live(Some(&target), "t1", &windows, &ax).expect_err("minimized");
        assert_eq!(refused.code, "target_minimized");

        let launcher = crate::indicator::Scripted::new();
        let refused = select_semantic_in(20, &windows, &ax, &launcher)
            .err()
            .expect("minimized");
        assert_eq!(refused.code, "target_minimized");
        assert_eq!(launcher.spawns(), 0);
    }

    // With no stream to end with it, a closed window is caught by the window server
    // no longer listing it, or by its accessibility window naming nothing while
    // something else is listed under its id; and an id another application's window
    // has now is never the bound window, whatever it is titled.
    #[test]
    fn a_closed_or_reused_window_never_revives_a_semantic_binding() {
        let (listed, recorder) = semantic_desktop();
        let windows: Arc<dyn Windows> = listed.clone();
        let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
        let launcher = crate::indicator::Scripted::new();
        let target = select_semantic_in(20, &windows, &ax, &launcher).expect("bound");

        listed.change(20, |window| window.pid = 300);
        let reused = live(Some(&target), "t1", &windows, &ax).expect_err("another's window");
        assert_eq!(reused.code, "target_unavailable");
        assert!(
            reused
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("another application")),
            "{reused:?}"
        );

        listed.change(20, |window| window.pid = 200);
        recorder.vanish(0);
        let closed = live(Some(&target), "t1", &windows, &ax).expect_err("closed");
        assert_eq!(closed.code, "target_unavailable");
        assert!(
            closed
                .detail
                .as_deref()
                .is_some_and(|detail| detail.contains("closed")),
            "{closed:?}"
        );

        listed.remove(20);
        let unlisted = live(Some(&target), "t1", &windows, &ax).expect_err("gone");
        assert_eq!(unlisted.code, "target_unavailable");
    }

    // Nothing reaches a semantic binding's picture: `before_dispatch` refuses by
    // name, first, whatever needs one, so the look behind it is a backstop that a
    // debug build asserts is never reached rather than a second refusal.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "past before_dispatch")]
    fn a_semantic_binding_has_no_picture_to_reach() {
        let _never = Pictureless.capture(0);
    }

    // An accessibility window that will not answer is a binding whose controls
    // cannot be reached, said as such: the grant withdrawn, or the application
    // hung. Never a window that closed, and never one still worked in.
    #[test]
    fn a_withdrawn_grant_refuses_a_semantic_binding_by_name() {
        for (unread, said) in [
            (crate::ax::Unread::Refused, "refused to answer"),
            (crate::ax::Unread::NoAnswer, "did not answer in time"),
        ] {
            let (listed, recorder) = semantic_desktop();
            let windows: Arc<dyn Windows> = listed;
            let ax: Rc<dyn crate::ax::Ax> = recorder.clone();
            let launcher = crate::indicator::Scripted::new();
            let target = select_semantic_in(20, &windows, &ax, &launcher).expect("bound");

            recorder.fails_facts_for(0, unread);
            let refused = live(Some(&target), "t1", &windows, &ax).expect_err(said);
            assert_eq!(refused.code, "ax_binding_unavailable", "{said}");
            let detail = refused.detail.unwrap_or_default();
            assert!(detail.contains(said), "{detail}");
            assert!(detail.contains("Accessibility grant"), "{detail}");
        }
    }

    // A Stop while a semantic selection reads the bound process's identity ends it
    // as it ends a visual one, in the same wait: nothing is bound, and no badge
    // goes up.
    #[test]
    fn a_stop_while_a_semantic_selection_reads_the_identity_binds_nothing() {
        let (listed, recorder) = semantic_desktop();
        let windows: Arc<dyn Windows> = listed;
        let ax: Rc<dyn crate::ax::Ax> = recorder;
        let launcher = crate::indicator::Scripted::new();
        let launching: Arc<dyn indicator::Launcher> = launcher.clone();
        let gate = system_gate();
        gate.control(crate::wire::ControlAction::Pause, None);

        let refused = select_semantic(
            20,
            1,
            "t1".to_string(),
            &gate,
            Selecting {
                windows: &windows,
                ax: &ax,
                identities: &notes_signed_by(200),
                cutoff_ms: None,
                launcher: &launching,
                emitter: &crate::capture::Emitter::capturing(),
            },
        )
        .err()
        .expect("a Stop ends the selection");

        assert_eq!(refused.code, "cancelled");
        assert_eq!(launcher.spawns(), 0);
    }

    // No badge, no working in somebody's window — and exactly one restart, after
    // which the refusal stands until the target is reselected.
    #[test]
    fn a_badge_that_never_came_up_refuses_every_mutation_and_is_restarted_once() {
        let mut target = bound_target(1);
        let launcher = crate::indicator::Scripted::new();
        let windows: Arc<dyn Windows> =
            WindowRecorder::new(vec![window(20, 200, at(0.0, 0.0, 800.0, 600.0))]);
        let gate = Gate::new(
            "boot-1".to_string(),
            Arc::new(crate::gate::SystemClock::new()),
        );
        let emitter = crate::capture::Emitter::capturing();

        let handle: Arc<dyn indicator::Launcher> = launcher.clone();
        let restarting = || Restarting {
            launcher: &handle,
            windows: &windows,
            gate: &gate,
            emitter: &emitter,
        };

        // No badge at all: refused, and one restart attempted.
        let refusal = control_surface(&mut target, restarting()).expect_err("no badge");
        assert_eq!(refusal.code, "control_surface_unavailable");
        assert_eq!(target.restarts, 1);
        assert_eq!(
            launcher.spawns(),
            1,
            "one restart, and it really started one"
        );

        // Still not ready, and the refusal now stands: no second restart.
        let refusal = control_surface(&mut target, restarting()).expect_err("still no badge");
        assert_eq!(refusal.code, "control_surface_unavailable");
        assert_eq!(target.restarts, 1);
        assert_eq!(launcher.spawns(), 1);

        // Once it says it is up, the same request is admitted.
        launcher.press(crate::indicator::Pressed::Ready);
        assert!(control_surface(&mut target, restarting()).is_ok());
    }

    // Only a mutation needs the badge. Refusing a look would leave a caller unable
    // to see why it was refused.
    #[test]
    fn only_a_mutating_action_needs_the_badge() {
        for action in [
            "left_click",
            "type",
            "press",
            "set_value",
            "scroll",
            "mouse_move",
        ] {
            assert!(needs_control_surface(action), "{action}");
        }
        for action in ["screenshot", "elements", "inspect"] {
            assert!(!needs_control_surface(action), "{action}");
        }
    }
}
