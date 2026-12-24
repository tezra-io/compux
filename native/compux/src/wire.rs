//! The protocol-10 frames, as types. Pure: it neither reads nor writes a pipe.
//!
//! Every line of the ACTION wire is one JSON object carrying a `type`. A request
//! carries a `request_id` its response echoes, and — after the handshake — the
//! generations it belongs to. That correlation is the whole point of the version:
//! under protocol 6 a reply was paired with a request by ORDER, so one late frame
//! shifted every answer onto the wrong question for the rest of the session.
//!
//! ## Two rails, one framing, two reply families
//!
//! Computer history is a separate client with its own sidecar process and its own
//! raw Port. Since protocol 7 it sends the SAME tagged `request` frames as the
//! action wire — `{"type":"request","request_id":"o1","action":"observe_start",…}`
//! — but it never sends `hello`, so its two requests carry no generations and no
//! `mutation_seq`, and it reads the `ack` / `event` families, byte for byte as they
//! were at protocol 6 with only the version integer inside the ack moving.
//!
//! So the framing is one mechanism and only the REPLY family differs, by action:
//! `observe_start` and `observe_stop` answer with an `ack`, everything else with a
//! `response`. An `ack` on the action wire poisons the transport by design, which
//! is the right answer — the transport must never send a capture verb.
//!
//! A TYPELESS line is the protocol-6 shape. The handshake is exact-version with no
//! legacy mode, so it is refused, never served: when it names an action we answer
//! an `ack` with `ok:false` and THIS protocol version, because that is the one
//! vocabulary a protocol-6 capturer can read — it lands in that client's
//! version-mismatch branch and names the sidecar's version, instead of leaving it
//! waiting for an acknowledgement that is never coming.

use serde_json::{json, Map, Value};

use crate::semantic::Until;

/// The fields reserved for a later slice. A request carrying one is refused, never
/// silently run without the targeting it asked for. `observation_id` left this list
/// at protocol 8, where it became the way every coordinate names its image;
/// `element_ref` left it at protocol 9, where it became the way an action names a
/// control. `target_id` — a bound window — is slice 5's.
/// Nothing is reserved any more: `observation_id` left this list at protocol 8,
/// `element_ref` at protocol 9, and `target_id` — a bound window — at protocol 11.
/// The array stays because the NEXT reservation belongs here, and a reserved field
/// refused by name is how a build that asks for targeting this one cannot do learns
/// so instead of having its request run without it.
const RESERVED_FIELDS: [&str; 0] = [];

/// A field this wire USED to have, and the sentence that says what replaced it. A
/// request carrying one is refused rather than run without it: `screenshot_after`
/// was how an action asked for the screen back, and a build that still sent it
/// would otherwise get every action with no check at all and nothing said about it.
const RETIRED_FIELDS: [(&str, &str); 1] = [(
    "screenshot_after",
    "screenshot_after was replaced by check at protocol 10: send check with \"image\", \
     \"semantic\" or \"none\"",
)];

/// The actions addressed INTO an observation: their target is read out of a reply
/// the caller was handed, as a pixel of that image or as one of the controls it
/// listed. Each names that observation with `observation_id`; none takes a
/// `region`, because the rectangle belongs to the image, not to the action. Drag
/// names one image for both of its points.
const ADDRESSED_ACTIONS: [&str; 15] = [
    "left_click",
    "right_click",
    "double_click",
    "mouse_move",
    "left_click_drag",
    "scroll",
    "inspect",
    "press",
    "set_value",
    "focus",
    "select",
    "toggle",
    "expand",
    "collapse",
    "scroll_to",
];

/// Addressed by a CONTROL and never by a point. Their whole promise is that they
/// cannot miss, so a coordinate on one of them is a contradiction rather than a
/// hint at what was meant. Protocol 12 adds the verbs on a reference.
const ELEMENT_ACTIONS: [&str; 8] = [
    "press",
    "set_value",
    "focus",
    "select",
    "toggle",
    "expand",
    "collapse",
    "scroll_to",
];

/// Addressed by a point OR by a control. With a reference the helper re-reads the
/// control's bounds at the moment it acts and clicks its centre, so a control that
/// moved since the listing is hit where it is now — and one that is gone is
/// refused rather than clicked at the place it used to be.
const POINT_OR_ELEMENT_ACTIONS: [&str; 5] = [
    "left_click",
    "right_click",
    "double_click",
    "mouse_move",
    "scroll",
];

/// The actions that PRODUCE coordinates. `region` stays theirs, and an
/// `observation_id` beside it says which image the rectangle was read in; with
/// none it is read in a full-display image, which is the space `windows` answers
/// in. Two spaces, both exact — not a recovery path.
/// `wait_for` (protocol 12) lists what it waited for, with references, as
/// `elements` does.
const VIEWING_ACTIONS: [&str; 4] = ["screenshot", "elements", "wait_for_change", "wait_for"];

/// Does this action address a target inside an observation it must name?
pub fn addresses_an_image(action: &str) -> bool {
    ADDRESSED_ACTIONS.contains(&action)
}

/// Does this action address a control, and only a control?
pub fn addresses_an_element(action: &str) -> bool {
    ELEMENT_ACTIONS.contains(&action)
}

/// Does this action take an `observation_id` at all?
pub fn takes_an_observation(action: &str) -> bool {
    addresses_an_image(action) || VIEWING_ACTIONS.contains(&action)
}

/// The actions that may name a bound window. Everything that looks at, or acts
/// inside, ONE window — and nothing else. `windows` enumerates the desktop, which
/// is how a target is found in the first place; `wait`, `wait_for_change` and the
/// two target verbs have no window to name. Mirrors `Compux.Protocol`'s
/// `@targetable` exactly; a test pins the two lists together.
pub const TARGETABLE_ACTIONS: [&str; 21] = [
    "screenshot",
    "elements",
    "inspect",
    "left_click",
    "right_click",
    "double_click",
    "mouse_move",
    "left_click_drag",
    "scroll",
    "type",
    "key",
    "paste",
    "press",
    "set_value",
    "focus",
    "select",
    "toggle",
    "expand",
    "collapse",
    "scroll_to",
    "wait_for",
];

/// May this action act inside a bound window?
pub fn takes_a_target(action: &str) -> bool {
    TARGETABLE_ACTIONS.contains(&action)
}

/// One request line the sidecar will read. The Elixir transport refuses to write
/// a larger one; this is the same bound on the reading side, so a line neither
/// side would accept cannot half-arrive.
pub const MAX_REQUEST_BYTES: usize = 65_536;

const MAX_REQUEST_ID_BYTES: usize = 64;

/// Actions that dispatch input. **Not** the same list as
/// [`carries_mutation_seq`], and the difference is deliberate: `mouse_move` is
/// read-only to the wire (it changes nothing a caller can read back, so it earns
/// no sequence number and no receipt) yet it moves the human's pointer, so a
/// pause must stop it. `request_permissions` is the mirror image — it is a
/// mutation on the wire but it dispatches no input.
///
/// `press` and `set_value` are here too. They post no synthetic event and move no
/// pointer, but they act on the machine in front of the person, and a pause that
/// stopped the clicks and let the accessibility actions through would be a pause
/// in name only.
const INPUT_ACTIONS: [&str; 17] = [
    "mouse_move",
    "left_click",
    "right_click",
    "double_click",
    "left_click_drag",
    "scroll",
    "type",
    "key",
    "paste",
    "press",
    "set_value",
    "focus",
    "select",
    "toggle",
    "expand",
    "collapse",
    "scroll_to",
];

/// Read-only actions, mirroring `Compux.Protocol`'s `@read_only` exactly. The
/// complement carries a `mutation_seq` and earns a receipt. A test pins the two
/// lists together; they may not drift.
const READ_ONLY_ACTIONS: [&str; 14] = [
    "screenshot",
    "mouse_move",
    "wait",
    "inspect",
    "wait_for_change",
    "elements",
    "windows",
    // Protocol 12: it waits on the tree and sends nothing.
    "wait_for",
    // Binding and releasing a window dispatch nothing: no pointer moves, no key
    // goes down, nothing on the screen is touched. A sequence number and a receipt
    // on either would claim input where there was none.
    "select_target",
    "release_target",
    "probe",
    "idle_ms",
    "wait_for_idle",
    "hello",
];

/// Does a pause have to stop this action?
pub fn touches_input(action: &str) -> bool {
    INPUT_ACTIONS.contains(&action)
}

/// Does a paused gate refuse this action?
///
/// Not the same list as [`touches_input`], and the difference is one verb.
/// `select_target` dispatches nothing — no pointer moves and no key goes down — but
/// it opens a capture of somebody's window and puts a badge on their screen, and a
/// pause is the person saying "not now" to exactly that. A paused session that
/// could still bind a window would be a barrier with a door in it.
///
/// `release_target` is NOT here on purpose: giving a window back is always safe,
/// and a pause that trapped a target until it was lifted would be a pause that
/// leaves a badge on somebody's screen with no way to take it off.
pub fn barred_by_a_pause(action: &str) -> bool {
    touches_input(action) || action == "select_target"
}

/// Does this action carry a `mutation_seq` and earn a receipt?
pub fn carries_mutation_seq(action: &str) -> bool {
    !READ_ONLY_ACTIONS.contains(&action)
}

/// Does this action bring evidence back, and therefore take a `check`?
///
/// Derived from the two lists above rather than written a third time: an action
/// has something to show afterwards exactly when it dispatched input AND earns a
/// receipt to report it on. That excludes `mouse_move`, which moves the pointer
/// and changes nothing to look at, and `request_permissions`, which is a mutation
/// on the wire that dispatches nothing.
pub fn takes_a_check(action: &str) -> bool {
    touches_input(action) && carries_mutation_seq(action)
}

/// The generations every frame this process writes is stamped with. One per boot.
#[derive(Clone, Debug)]
pub struct Envelope {
    pub sidecar_generation: String,
    pub session_generation: u64,
}

impl Envelope {
    fn stamp(&self, frame: &mut Map<String, Value>) {
        frame.insert(
            "sidecar_generation".into(),
            json!(self.sidecar_generation.clone()),
        );
        frame.insert("session_generation".into(), json!(self.session_generation));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlAction {
    Pause,
    Resume,
    Release,
}

impl ControlAction {
    pub fn as_str(self) -> &'static str {
        match self {
            ControlAction::Pause => "pause",
            ControlAction::Resume => "resume",
            ControlAction::Release => "release",
        }
    }

    fn parse(name: &str) -> Option<ControlAction> {
        match name {
            "pause" => Some(ControlAction::Pause),
            "resume" => Some(ControlAction::Resume),
            "release" => Some(ControlAction::Release),
            _ => None,
        }
    }
}

/// An action request off the tagged rail. `body` is the WHOLE object, so every
/// existing action function keeps reading its own arguments out of it unchanged;
/// the envelope fields sit beside them and nothing reads them by accident.
#[derive(Clone, Debug)]
pub struct Request {
    pub request_id: String,
    pub action: String,
    pub body: Value,
    pub sidecar_generation: Option<String>,
    pub session_generation: Option<u64>,
    pub authorization_generation: Option<u64>,
    pub mutation_seq: Option<u64>,
    /// The image this request's coordinates were read in. Required of the actions
    /// that address a point, optional on the ones that produce coordinates, refused
    /// on the rest — all decided in `parse`, so no action function can forget it.
    pub observation_id: Option<String>,
    /// The control this request names, inside that observation. Required of
    /// `press` and `set_value`, an alternative to `x`/`y` on a pointer action, and
    /// refused everywhere else — also decided in `parse`.
    pub element_ref: Option<String>,
    /// The evidence this action is to bring back. Offered only to the actions that
    /// dispatch input, and `semantic` only to one addressed at a control — both
    /// decided in `parse`, so no action function can be asked for a check it has
    /// no way to take.
    pub check: Check,
    /// The bound window this request acts inside, when it names one. `None` is the
    /// display-level path, byte for byte what it was at protocol 10. Refused in
    /// `parse` on every action that has no window to name, so no action function
    /// can run against the display while its caller believes it named a window.
    pub target_id: Option<String>,
    /// What the tree is waited on for (protocol 12): `wait_for`'s condition, or the
    /// `until` of an action's semantic check. Checked in `parse`. Boxed: most
    /// requests carry none, and every frame is moved through a channel.
    pub until: Option<Box<Until>>,
    /// The mode a window is bound in, or listed for (protocol 13). Required of
    /// `select_target`, optional on `windows`, and refused everywhere else: a
    /// request on a bound window is held to the mode it was bound in, and naming
    /// one there would read as a switch that does not happen. Decided in `parse`.
    pub mode: Option<Mode>,
}

/// What an action is asked to show for itself afterwards.
///
/// One field, three kinds, and each is a different KIND of evidence rather than a
/// different amount of it. An image is what the view looks like now; a semantic
/// check is what one control reports about itself; `none` is the receipt alone.
/// Nothing here is a verdict on whether the action worked — that is the model's to
/// read, and the receipt's `dispatch` is decided before any of this runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Check {
    /// The view the action was aimed in, settled and drawn on.
    Image,
    /// The control the action named, read again.
    Semantic,
    #[default]
    None,
}

impl Check {
    pub fn as_str(self) -> &'static str {
        match self {
            Check::Image => "image",
            Check::Semantic => "semantic",
            Check::None => "none",
        }
    }
}

/// What a bound window is worked in through (protocol 13), named by the caller at
/// `select_target` and fixed for the binding's life: moving from one to the other
/// is a new binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Its controls alone: no picture of the window, no coordinates in it, and
    /// nothing the person's pointer or keys are moved for.
    Semantic,
    /// Its pixels too, as protocol 11 bound a window.
    Visual,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Semantic => "semantic",
            Mode::Visual => "visual",
        }
    }

    /// The mode a `mode` field names. Any value but the two is refused rather than
    /// read as either.
    pub fn read(named: &Value) -> Result<Mode, String> {
        match named.as_str() {
            Some("semantic") => Ok(Mode::Semantic),
            Some("visual") => Ok(Mode::Visual),
            _ => Err(format!(
                "mode is \"semantic\" or \"visual\"; {named} is neither"
            )),
        }
    }
}

/// Whether the view stopped moving before the check image was taken.
///
/// `Timeout` is an observation state and never a reason to send the input again: a
/// caret, a spinner or a playing video reaches the cap every time, and the frame
/// returned is the last one sampled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settle {
    Stable,
    Timeout,
}

impl Settle {
    fn as_str(self) -> &'static str {
        match self {
            Settle::Stable => "stable",
            Settle::Timeout => "timeout",
        }
    }
}

/// What a semantic check's `until` came to (protocol 12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UntilOutcome {
    /// It did not hold before the input, and held after it within its timeout.
    Met,
    /// It did not hold before, and still did not at the deadline.
    NotMet,
    /// It held before the input, so it shows nothing about the action.
    HeldBefore,
}

impl UntilOutcome {
    fn as_str(self) -> &'static str {
        match self {
            UntilOutcome::Met => "met",
            UntilOutcome::NotMet => "not_met",
            UntilOutcome::HeldBefore => "held_before",
        }
    }
}

/// A wait's outcome, and what it cost to reach it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UntilSeen {
    pub outcome: UntilOutcome,
    pub looks: u64,
    pub waited_ms: u64,
    /// The request's own deadline left less than the condition's timeout, and the
    /// wait ended there without the condition holding.
    pub deadline_cut: bool,
    /// A wait for an absence that ended not met because its last look stopped
    /// before it saw everything: the walk's word for why (PROTOCOL.md §5.1).
    pub truncated: Option<&'static str>,
}

/// The evidence an action really came back with, as the receipt reports it.
///
/// Recorded only once a check has RUN, so its presence on a reply means evidence
/// was obtained and its absence means none was. `settle` and `changed` ride an
/// image check alone, and `changed` only when the observation the action named had
/// a hash to compare against — a listing has no picture, and inventing `false`
/// there would claim the view had not moved on evidence nobody has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Checked {
    pub kind: Check,
    pub settle: Option<Settle>,
    pub changed: Option<bool>,
    /// What the check's `until` came to, on a semantic check that waited.
    pub until: Option<UntilSeen>,
}

impl Checked {
    /// A check that brought something back to look at. `none` did not, and its
    /// receipt says so while still reporting what was dispatched.
    pub fn evidence(&self) -> bool {
        self.kind != Check::None
    }

    fn into_value(self) -> Value {
        let mut check = json!({ "kind": self.kind.as_str() });

        if let Some(object) = check.as_object_mut() {
            if let Some(settle) = self.settle {
                object.insert("settle".to_string(), json!(settle.as_str()));
            }
            if let Some(changed) = self.changed {
                object.insert("changed".to_string(), json!(changed));
            }
            if let Some(until) = self.until {
                object.insert("until".to_string(), json!(until.outcome.as_str()));
                object.insert("looks".to_string(), json!(until.looks));
                object.insert("waited_ms".to_string(), json!(until.waited_ms));
                if until.deadline_cut {
                    object.insert("deadline_cut".to_string(), json!(true));
                }
                if let Some(truncated) = until.truncated {
                    object.insert("truncated".to_string(), json!(truncated));
                }
            }
        }

        check
    }
}

#[derive(Clone, Debug)]
pub struct Control {
    pub request_id: String,
    pub action: ControlAction,
    pub authorization_generation: Option<u64>,
}

/// What one inbound line turned out to be.
#[derive(Clone, Debug)]
pub enum Inbound {
    Request(Request),
    Control(Control),
}

/// How a refused line may be answered. A reply is only ever written against
/// something the caller actually sent — an id it minted, or an action it named —
/// never a guess, or it would answer somebody else's question.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// Answer a `response` frame naming this request id.
    Response(String),
    /// Answer an `ack` frame naming this action: the reply family of the only
    /// client that sends a typeless line, so it reads the refusal rather than
    /// waiting out its handshake.
    CaptureAck(String),
    /// Nothing correlatable. Stderr is the whole report.
    Silence,
}

/// A line we could not turn into a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseFailure {
    pub error: &'static str,
    pub detail: String,
    pub reply: Reply,
    /// The action, when the line named one, so a refused mutation still earns the
    /// receipt that says no input was sent.
    pub action: Option<String>,
}

impl ParseFailure {
    fn silent(error: &'static str, detail: String) -> ParseFailure {
        ParseFailure {
            error,
            detail,
            reply: Reply::Silence,
            action: None,
        }
    }
}

/// The actions a client may send on a raw Port with no handshake behind it:
/// `hello` is how a caller learns what this boot is, and the two capture verbs
/// belong to a client that never sends one. They carry no generations and no
/// sequence number, and they dispatch no input.
pub const UNGATED_ACTIONS: [&str; 3] = ["hello", "observe_start", "observe_stop"];

/// Does this action answer with the computer-history `ack` family rather than a
/// `response`?
pub fn answers_with_ack(action: &str) -> bool {
    action == "observe_start" || action == "observe_stop"
}

/// Parse one line. The line is NOT trimmed of its meaning: an empty line is not a
/// frame and the caller skips it before getting here.
pub fn parse(line: &str) -> Result<Inbound, ParseFailure> {
    if line.len() > MAX_REQUEST_BYTES {
        return Err(ParseFailure::silent(
            "request_too_large",
            format!("{} bytes, the cap is {MAX_REQUEST_BYTES}", line.len()),
        ));
    }

    let value: Value = serde_json::from_str(line)
        .map_err(|e| ParseFailure::silent("malformed_frame", format!("invalid JSON: {e}")))?;

    let Some(object) = value.as_object() else {
        return Err(ParseFailure::silent(
            "malformed_frame",
            "a frame must be a JSON object".to_string(),
        ));
    };

    match object.get("type").and_then(Value::as_str) {
        None => Err(untagged(&value)),
        Some("request") => parse_request(&value),
        Some("control") => parse_control(&value),
        Some(other) => Err(ParseFailure::silent(
            "unknown_frame_type",
            format!("unknown frame type {other}"),
        )),
    }
}

/// A typeless line is the protocol-6 shape and there is no legacy mode, so it is
/// refused. When it names an action we answer in the `ack` family: a protocol-6
/// capturer reads the version integer in that ack and reports the mismatch
/// against this sidecar, rather than waiting out a handshake nothing will answer.
fn untagged(value: &Value) -> ParseFailure {
    let detail = "this wire needs a tagged frame; this line has no type".to_string();

    match value.get("action").and_then(Value::as_str) {
        Some(action) => ParseFailure {
            error: "untagged_frame",
            detail,
            reply: Reply::CaptureAck(action.to_string()),
            action: Some(action.to_string()),
        },
        None => ParseFailure::silent("untagged_frame", detail),
    }
}

fn parse_request(value: &Value) -> Result<Inbound, ParseFailure> {
    let request_id = request_id(value)?;

    let Some(action) = value.get("action").and_then(Value::as_str) else {
        return Err(ParseFailure {
            error: "malformed_frame",
            detail: "a request needs a non-empty action".to_string(),
            reply: Reply::Response(request_id),
            action: None,
        });
    };
    let action = action.to_string();

    // Every refusal from here on is answered under the request's id and action.
    checked_request(value, request_id.clone(), action.clone())
        .map(Inbound::Request)
        .map_err(|(error, detail)| ParseFailure {
            error,
            detail,
            reply: Reply::Response(request_id),
            action: Some(action),
        })
}

/// A request whose id and action were read, checked field by field in the order
/// its refusals are reported: fields it may not carry, its addressing, its bound
/// window, its check and the condition it waits on, then the mode a window is
/// bound in.
fn checked_request(value: &Value, request_id: String, action: String) -> Result<Request, Refused> {
    refused_fields(value)?;
    let (observation_id, element_ref) = addressing(value, &action)?;
    let target_id = binding(value, &action).map_err(|detail| ("unknown_field", detail))?;

    let addressed = (element_ref.is_some(), observation_id.is_some());
    let (check, until) = evidence(value, &action, addressed).and_then(|(check, until)| {
        waited_on(value, &action, observation_id.is_some()).map(|waited| (check, waited.or(until)))
    })?;
    let mode = mode_argument(value, &action)?;

    Ok(Request {
        request_id,
        action,
        observation_id,
        element_ref,
        check,
        target_id,
        until,
        mode,
        sidecar_generation: value
            .get("sidecar_generation")
            .and_then(Value::as_str)
            .map(str::to_string),
        session_generation: value.get("session_generation").and_then(Value::as_u64),
        authorization_generation: value
            .get("authorization_generation")
            .and_then(Value::as_u64),
        mutation_seq: value.get("mutation_seq").and_then(Value::as_u64),
        body: value.clone(),
    })
}

/// Fields no request may carry: reserved for a later slice, or retired.
fn refused_fields(value: &Value) -> Result<(), Refused> {
    if let Some(field) = RESERVED_FIELDS.iter().find(|f| value.get(*f).is_some()) {
        return Err((
            "unknown_field",
            format!("{field} is reserved for a later slice"),
        ));
    }
    if let Some((_, detail)) = RETIRED_FIELDS
        .iter()
        .find(|(field, _)| value.get(*field).is_some())
    {
        return Err(("unknown_field", detail.to_string()));
    }
    Ok(())
}

/// The bound window this request acts inside, decided before the action runs.
///
/// A target changes where an action LOOKS and what its coordinates mean, so an
/// action that has no such notion is refused rather than run against the display
/// while its caller believes it named a window — the same rule, and the same
/// reason, as a `region` on a click.
fn binding(value: &Value, action: &str) -> Result<Option<String>, String> {
    let named = non_empty(value, "target_id").map_err(|field| {
        format!("{field} must be a non-empty string naming a window select_target bound")
    })?;

    match named {
        None => Ok(None),
        Some(_) if !takes_a_target(action) => Err(format!(
            "{action} takes no target_id: it does not act inside one window"
        )),
        Some(id) => Ok(Some(id)),
    }
}

/// The mode a request binds a window in, or lists windows for (protocol 13).
/// `select_target` must name one, because what may be done in somebody's window is
/// decided where it is bound and never by a default; `windows` may, and lists for
/// a visual binding where it does not. The action is matched before the value is
/// read: on any other action a `mode` is a field it does not take, whatever it
/// holds.
fn mode_argument(value: &Value, action: &str) -> Result<Option<Mode>, Refused> {
    match (action, value.get("mode")) {
        ("select_target" | "windows", Some(named)) => Mode::read(named)
            .map(Some)
            .map_err(|detail| ("invalid_argument", detail)),
        ("select_target", None) => Err((
            "invalid_argument",
            "select_target needs mode: \"semantic\" to work in the window by its controls \
             alone, or \"visual\" to work in its pixels too"
                .to_string(),
        )),
        (_, None) => Ok(None),
        (_, Some(_)) => Err((
            "unknown_field",
            format!(
                "{action} takes no mode: a window is bound in one at select_target, and every \
                 request that names it is held to that one"
            ),
        )),
    }
}

/// The check a request asks for, and the condition it waits on when it waits.
type Evidence = (Check, Option<Box<Until>>);

/// A refusal decided in `parse`: its wire code and the sentence beside it.
type Refused = (&'static str, String);

/// The evidence this request asks for, decided before the action runs.
///
/// Two refusals, one code, because the fix for both is the same kind of thing — a
/// build that sends a check this wire cannot give it — and the detail says which:
///
///   * an action that dispatches no input has nothing to show afterwards, so a
///     check on one is a misunderstanding of what it is rather than a request to
///     photograph the screen;
///   * a `semantic` check re-reads the control the action named, so an action that
///     named a POINT has nothing to re-read. Falling back to an image there would
///     be this build choosing the evidence, which is the caller's decision.
///
/// The object form (protocol 12) is a semantic check that also waits on the tree:
/// `{"kind": "semantic", "until": …}`, on any action that takes a check. `addressed`
/// is whether the request names a control, and whether it names a listing.
fn evidence(value: &Value, action: &str, addressed: (bool, bool)) -> Result<Evidence, Refused> {
    let Some(asked) = value.get("check") else {
        return Ok((Check::None, None));
    };
    let unsupported = |detail: String| ("check_unsupported", detail);

    if !takes_a_check(action) {
        return Err(unsupported(format!(
            "{action} takes no check: it dispatches no input, so it has no evidence to bring back"
        )));
    }

    match asked.as_str() {
        Some("image") => Ok((Check::Image, None)),
        Some("none") => Ok((Check::None, None)),
        Some("semantic") if addressed.0 => Ok((Check::Semantic, None)),
        Some("semantic") => Err(unsupported(format!(
            "a semantic check re-reads the control the action named, and this {action} names a \
             point: address it by element_ref, or ask for an image check"
        ))),
        None if asked.is_object() => waiting_check(asked, addressed.1),
        _ => Err(unsupported(format!(
            "check must be one of image, semantic, none, or {{\"kind\": \"semantic\", \"until\": …}}; \
             {asked} is not a kind this build has"
        ))),
    }
}

/// The object form of a check: `kind` semantic and an `until`, nothing else.
fn waiting_check(asked: &Value, listed: bool) -> Result<Evidence, Refused> {
    let shape = "a check object is {\"kind\": \"semantic\", \"until\": …} and nothing else";
    let fields_ok = asked
        .as_object()
        .is_some_and(|object| object.keys().all(|key| key == "kind" || key == "until"));
    let (Some("semantic"), Some(until), true) = (
        asked.get("kind").and_then(Value::as_str),
        asked.get("until"),
        fields_ok,
    ) else {
        return Err(("check_unsupported", format!("{shape}, not {asked}")));
    };

    let until =
        crate::semantic::parse_until(until, listed).map_err(|why| ("invalid_argument", why))?;
    Ok((Check::Semantic, Some(Box::new(until))))
}

/// `wait_for`'s condition, which it needs. Any other action waits by its check,
/// so an `until` beside one is refused rather than ignored.
fn waited_on(value: &Value, action: &str, listed: bool) -> Result<Option<Box<Until>>, Refused> {
    match (action == "wait_for", value.get("until")) {
        (true, None) => Err((
            "invalid_argument",
            "wait_for needs until: the condition to wait for".to_string(),
        )),
        (true, Some(until)) => crate::semantic::parse_until(until, listed)
            .map(|until| Some(Box::new(until)))
            .map_err(|why| ("invalid_argument", why)),
        (false, None) => Ok(None),
        (false, Some(_)) => Err((
            "unknown_field",
            format!(
                "{action} takes no until: a wait after an action rides its check, \
                 {{\"kind\": \"semantic\", \"until\": …}}"
            ),
        )),
    }
}

/// What this request is addressed at, decided before the action runs: the
/// observation its target was read from, and the control it names inside it.
///
/// The whole addressing rule, in order:
///
///   * an action that is ADDRESSED into an observation must name one and may not
///     describe one — a `region` there is the defect protocol 8 replaced, a
///     rectangle copied from a previous reply and applied to a transform that has
///     moved on;
///   * inside that observation it names a point or a control. `press` and
///     `set_value` name a control and nothing else; a pointer action names either
///     but never both, because there is no safe way to choose between them;
///   * an action that PRODUCES coordinates may name an observation, and its
///     `region` is then read in that image;
///   * anything else reads no coordinates and addresses no control, so naming
///     either is a request this build cannot honour and is refused, not ignored.
type Addressed = (Option<String>, Option<String>);

fn addressing(value: &Value, action: &str) -> Result<Addressed, (&'static str, String)> {
    let (named, reference) = addressed_by(value)?;

    if action == "type" {
        return typed_into(value, named, reference);
    }

    if !takes_an_observation(action) {
        return match (named, reference) {
            (None, None) => Ok((None, None)),
            (Some(_), _) => Err((
                "unknown_field",
                format!("{action} reads no coordinates, so it takes no observation_id"),
            )),
            (None, Some(_)) => Err((
                "unknown_field",
                format!("{action} addresses no control, so it takes no element_ref"),
            )),
        };
    }

    if !addresses_an_image(action) {
        return match reference {
            None => Ok((named, None)),
            Some(_) => Err((
                "unknown_field",
                format!("{action} produces references, it does not take an element_ref"),
            )),
        };
    }

    if value.get("region").is_some() {
        return Err((
            "unknown_field",
            format!(
                "region is not accepted on {action}: its coordinates are pixels in the image \
                 named by observation_id, which carries its own rectangle"
            ),
        ));
    }

    let Some(id) = named else {
        return Err((
            "observation_required",
            format!("{action} needs observation_id: the id of the reply its target was read from"),
        ));
    };

    target(value, action, reference).map(|reference| (Some(id), reference))
}

/// The `observation_id` and `element_ref` a request names, each a non-empty
/// string where it is present at all.
fn addressed_by(value: &Value) -> Result<Addressed, (&'static str, String)> {
    let named = non_empty(value, "observation_id").map_err(|field| {
        (
            "observation_required",
            format!(
                "{field} must be a non-empty string naming the reply this request's target was \
                 read from"
            ),
        )
    })?;
    let reference = non_empty(value, "element_ref").map_err(|field| {
        (
            "element_required",
            format!(
                "{field} must be a non-empty string naming a control, as an elements reply \
                 spelled it"
            ),
        )
    })?;
    Ok((named, reference))
}

/// `type` types at the focus, or (protocol 12) into a control by reference beside
/// the listing that named it — never at a point.
fn typed_into(
    value: &Value,
    named: Option<String>,
    reference: Option<String>,
) -> Result<Addressed, (&'static str, String)> {
    match (named, reference) {
        (None, None) => Ok((None, None)),
        (Some(_), None) => Err((
            "unknown_field",
            "type takes observation_id only beside element_ref: at the focus it reads no \
             coordinates"
                .to_string(),
        )),
        (None, Some(_)) => Err((
            "observation_required",
            "type with element_ref needs observation_id: the id of the listing that named the \
             control"
                .to_string(),
        )),
        (Some(_), Some(_))
            if ["x", "y", "region"]
                .iter()
                .any(|field| value.get(*field).is_some()) =>
        {
            Err((
                "addressing_conflict",
                "type into a control is addressed by element_ref alone, never by a point"
                    .to_string(),
            ))
        }
        (Some(id), Some(reference)) => Ok((Some(id), Some(reference))),
    }
}

/// A point, a control, or the refusal that says the request named both or neither.
fn target(
    value: &Value,
    action: &str,
    reference: Option<String>,
) -> Result<Option<String>, (&'static str, String)> {
    let point = ["x", "y", "from", "to"]
        .iter()
        .any(|field| value.get(*field).is_some());

    if reference.is_some() && point {
        return Err((
            "addressing_conflict",
            format!(
                "{action} is addressed either by a point or by element_ref, never by both: send \
                 the coordinates, or the reference, not the two together"
            ),
        ));
    }

    if addresses_an_element(action) {
        return match reference {
            Some(reference) => Ok(Some(reference)),
            None => Err((
                "element_required",
                format!(
                    "{action} needs element_ref: the reference of the control, from the elements \
                     reply that observation_id names"
                ),
            )),
        };
    }

    // A drag names two points and `inspect` reports what is under one, so neither
    // has a meaning for a reference; a pointer action takes either.
    match reference {
        None => Ok(None),
        Some(_) if POINT_OR_ELEMENT_ACTIONS.contains(&action) => Ok(reference),
        Some(_) => Err((
            "unknown_field",
            format!("{action} addresses a point, so it takes no element_ref"),
        )),
    }
}

/// A string field that means nothing when empty: absent is `None`, a non-empty
/// string is itself, and anything else names the field so the caller is told which
/// one it got wrong.
fn non_empty(value: &Value, field: &'static str) -> Result<Option<String>, &'static str> {
    match value.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if !text.is_empty() => Ok(Some(text.clone())),
        Some(_other) => Err(field),
    }
}

fn parse_control(value: &Value) -> Result<Inbound, ParseFailure> {
    let request_id = request_id(value)?;

    let name = value.get("action").and_then(Value::as_str).unwrap_or("");
    let Some(action) = ControlAction::parse(name) else {
        return Err(ParseFailure {
            error: "malformed_frame",
            detail: format!("unknown control action {name}"),
            reply: Reply::Response(request_id),
            action: None,
        });
    };

    Ok(Inbound::Control(Control {
        request_id,
        action,
        authorization_generation: value
            .get("authorization_generation")
            .and_then(Value::as_u64),
    }))
}

/// 1 to 64 printable-ASCII bytes, the same bound the Elixir side enforces. An id
/// outside it is not correlatable, so the failure carries none.
fn request_id(value: &Value) -> Result<String, ParseFailure> {
    let id = value
        .get("request_id")
        .and_then(Value::as_str)
        .unwrap_or_default();

    let printable = !id.is_empty()
        && id.len() <= MAX_REQUEST_ID_BYTES
        && id.bytes().all(|b| (0x20..=0x7E).contains(&b));

    if printable {
        Ok(id.to_string())
    } else {
        Err(ParseFailure::silent(
            "malformed_frame",
            "request_id must be 1 to 64 printable ASCII bytes".to_string(),
        ))
    }
}

// --- verb arguments ------------------------------------------------------------

/// The most wheel notches one `scroll` turns. A notch is a press and a release of
/// a wheel button on X11, and one step on the portal and on macOS; more than this
/// in one request is a mistake, not a page, so it is refused, never turned down.
pub const MAX_SCROLL_NOTCHES: i32 = 50;

/// `scroll`'s `amount`: 3 when it is absent, else a whole number from 1 to
/// [`MAX_SCROLL_NOTCHES`]. Anything else is `invalid_argument`, before any input.
pub fn scroll_notches(body: &Value) -> Result<i32, Failure> {
    let Some(amount) = body.get("amount") else {
        return Ok(3);
    };
    amount
        .as_i64()
        .filter(|notches| (1..=i64::from(MAX_SCROLL_NOTCHES)).contains(notches))
        .and_then(|notches| i32::try_from(notches).ok())
        .ok_or_else(|| {
            Failure::new(
                "invalid_argument",
                format!(
                    "a scroll turns 1 to {MAX_SCROLL_NOTCHES} notches, and {amount} is not one                      of them; nothing was sent"
                ),
            )
        })
}

// --- failures ----------------------------------------------------------------

/// What an action failed with: the wire's `error` code, and the sentence that goes
/// beside it when the code alone cannot carry the fact.
///
/// Most failures are a code and nothing else, which is why `From<String>` exists
/// and every function that only ever produces one keeps its `Result<_, String>`.
/// The ones that need more — a point and the size of the image it missed, two
/// capture dimensions that cannot both be right — carry a `detail`, because
/// "capture_geometry_mismatch" on its own tells an operator nothing and folding the
/// numbers into the code would make every failure its own code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    pub code: String,
    pub detail: Option<String>,
}

impl Failure {
    pub fn new(code: &str, detail: String) -> Failure {
        Failure {
            code: code.to_string(),
            detail: Some(detail),
        }
    }
}

impl From<String> for Failure {
    fn from(code: String) -> Failure {
        Failure { code, detail: None }
    }
}

impl From<&str> for Failure {
    fn from(code: &str) -> Failure {
        Failure {
            code: code.to_string(),
            detail: None,
        }
    }
}

// --- receipts ----------------------------------------------------------------

/// Whether synthetic input reached the screen. Derived from what the gate
/// actually let through, never inferred from the action's name.
///
/// The wire reserves a fourth value, `unknown`, and this sidecar never sends it:
/// the gate is the ONLY path from an action to the screen, so whether a call was
/// made is a fact here rather than a guess. A build that grows a second path — a
/// background backend, an out-of-process helper — is the one that would need it,
/// and it should have to add it deliberately rather than find it lying around.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dispatch {
    NotSent,
    Sent,
    Partial,
}

impl Dispatch {
    fn as_str(self) -> &'static str {
        match self {
            Dispatch::NotSent => "not_sent",
            Dispatch::Sent => "sent",
            Dispatch::Partial => "partial",
        }
    }
}

/// What is known about the effect.
///
/// `Verified` arrived at protocol 9 and is deliberately narrow: it means the
/// action READ BACK what it had just written and got the same thing. A
/// changed-pixel signal is not that, and an after-image is evidence for the model
/// to assess rather than a verdict, which is `not_observed`; no after-image at
/// all is `unknown`. A successful accessibility return is a dispatch result, not
/// an effect, so `press` is `not_observed` however cleanly it returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Verified,
    /// Protocol 12: a verb's read-back shows what was asked, and it did not before.
    Changed,
    NotObserved,
    Unknown,
}

impl Effect {
    fn as_str(self) -> &'static str {
        match self {
            Effect::Verified => "verified",
            Effect::Changed => "changed",
            Effect::NotObserved => "not_observed",
            Effect::Unknown => "unknown",
        }
    }
}

/// How the action reached the machine.
///
/// `foreground_hid` is a synthetic event posted at the input tap: it needs the
/// pointer or the focus, and whatever is in front receives it. `ax` is a message
/// to one control through the accessibility API: no pointer moves and nothing can
/// miss. A caller reads this to know which of the two it got — and a `press` that
/// reports `foreground_hid` would be exactly the silent fallback this build
/// refuses to have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InputMethod {
    #[default]
    ForegroundHid,
    Ax,
}

impl InputMethod {
    fn as_str(self) -> &'static str {
        match self {
            InputMethod::ForegroundHid => "foreground_hid",
            InputMethod::Ax => "ax",
        }
    }
}

/// Measured, never estimated. A phase that did not run is 0.
///
/// The four are disjoint and each is wall time on the process's one monotonic
/// clock: `input` is the dispatch itself, `settle` is time spent WAITING (the
/// pointer's dwell, and the poll intervals of a check's settle), `capture` is every
/// frame grabbed — a settle's polls included, because a grab costs what a grab
/// costs wherever it happens and hiding it inside `settle` would lose exactly the
/// number this exists to report — and `encode` is turning the last of those frames
/// into the bytes on the wire.
/// The ceiling on any one phase. No phase of one action can honestly take longer
/// than the caller's own deadline — 30 s in Fermix, and every blocking verb here is
/// capped at 25 s — so a minute is twice the longest honest answer and anything
/// above it is a clock that moved rather than work that happened.
pub const MAX_TIMING_MS: u64 = 60_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Timings {
    pub input_ms: u64,
    pub settle_ms: u64,
    pub capture_ms: u64,
    pub encode_ms: u64,
}

/// What a state-reading verb read before and after (protocol 12), and whether the
/// state already held so nothing was sent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StateChange {
    pub already: bool,
    pub before: Option<&'static str>,
    pub after: Option<&'static str>,
}

impl StateChange {
    /// `already` only when it held; each state only when it read.
    fn insert_into(self, object: &mut Map<String, Value>) {
        if self.already {
            object.insert("already".to_string(), json!(true));
        }
        for (key, state) in [("state_before", self.before), ("state_after", self.after)] {
            if let Some(state) = state {
                object.insert(key.to_string(), json!(state));
            }
        }
    }
}

/// A dialog, alert, menu or popup open once an action has run (protocol 12).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Surface {
    pub kind: &'static str,
    pub native_kind: String,
    pub label: Option<String>,
}

impl Surface {
    fn into_value(self) -> Value {
        let mut surface = json!({ "kind": self.kind, "native_kind": self.native_kind });
        if let (Some(object), Some(label)) = (surface.as_object_mut(), self.label) {
            object.insert("label".to_string(), json!(label));
        }
        surface
    }
}

/// What a receipt's scan for surfaces found (protocol 12), and why it stopped
/// before it finished where it did: then `open` is what it saw, and nothing more is
/// proven closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Surfaces {
    pub open: Vec<Surface>,
    pub truncated: Option<&'static str>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub dispatch: Dispatch,
    pub effect: Effect,
    pub input_method: InputMethod,
    pub timings: Timings,
    /// The image the action's coordinates were read in, and the one it handed back
    /// afterwards. Together they are the audit trail of a click: what it aimed at,
    /// and what the caller may aim at next.
    pub observation_id_before: Option<String>,
    pub observation_id_after: Option<String>,
    /// Whether the action took the foreground, when it is the kind of action that
    /// can be asked. `None` is "not applicable" — a click takes the foreground by
    /// definition — and is left off the wire rather than published as `false`.
    pub foreground_changed: Option<bool>,
    /// The evidence this action came back with. `None` means none was obtained —
    /// nothing was dispatched, or the check never ran — and it is left off the wire
    /// rather than published as an empty one.
    pub check: Option<Checked>,
    /// A state-reading verb's states, and whether it found them as asked.
    pub state: Option<StateChange>,
    /// What was open once the action ran. `None` is "not looked", never "nothing
    /// open": an action that sent nothing, or a build with no accessibility API.
    pub surfaces: Option<Surfaces>,
    /// The mode of the binding the action named (protocol 13). `None` for an
    /// action that names no bound window, or names one this helper does not hold.
    pub target_mode: Option<Mode>,
}

impl Receipt {
    /// The one derivation. `posted` is whether the gate let at least one input
    /// call through, `completed` whether the action ran to its own end, and
    /// `checked` what the check brought back, which is the only thing that can
    /// make an effect observable at all.
    pub fn derive(
        posted: bool,
        completed: bool,
        checked: Option<Checked>,
        timings: Timings,
    ) -> Receipt {
        let dispatch = match (posted, completed) {
            (false, _) => Dispatch::NotSent,
            (true, true) => Dispatch::Sent,
            (true, false) => Dispatch::Partial,
        };

        let evidence = checked.is_some_and(|checked| checked.evidence());

        Receipt {
            dispatch,
            effect: if evidence {
                Effect::NotObserved
            } else {
                Effect::Unknown
            },
            input_method: InputMethod::ForegroundHid,
            timings,
            observation_id_before: None,
            observation_id_after: None,
            foreground_changed: None,
            check: checked,
            state: None,
            surfaces: None,
            target_mode: None,
        }
    }

    /// Name the images this action read from and produced. Separate from `derive`
    /// because a refusal has a before and no after, and the derivation knows about
    /// neither.
    pub fn addressing(mut self, before: Option<String>, after: Option<String>) -> Receipt {
        self.observation_id_before = before;
        self.observation_id_after = after;
        self
    }

    /// What only the action itself could know, as the gate recorded it: which
    /// method carried it, the effect it could prove (`None` leaves the derived
    /// one), and whether the foreground moved while it ran.
    pub fn noted(
        mut self,
        method: InputMethod,
        effect: Option<Effect>,
        foreground_changed: Option<bool>,
    ) -> Receipt {
        self.input_method = method;
        if let Some(effect) = effect {
            self.effect = effect;
        }
        self.foreground_changed = foreground_changed;
        self
    }

    /// What only protocol 12 reports: a verb's states, and the surfaces open once
    /// the action ran.
    pub fn reported(mut self, state: Option<StateChange>, surfaces: Option<Surfaces>) -> Receipt {
        self.state = state;
        self.surfaces = surfaces;
        self
    }

    /// The mode of the binding the action named (protocol 13).
    pub fn target_mode(mut self, mode: Option<Mode>) -> Receipt {
        self.target_mode = mode;
        self
    }

    fn into_value(self) -> Value {
        let mut receipt = json!({
            "dispatch": self.dispatch.as_str(),
            "effect": self.effect.as_str(),
            "input_method": self.input_method.as_str(),
            "timings_ms": {
                "input": self.timings.input_ms,
                "settle": self.timings.settle_ms,
                "capture": self.timings.capture_ms,
                "encode": self.timings.encode_ms,
            }
        });

        if let Some(object) = receipt.as_object_mut() {
            for (key, id) in [
                ("observation_id_before", self.observation_id_before),
                ("observation_id_after", self.observation_id_after),
            ] {
                if let Some(id) = id {
                    object.insert(key.to_string(), json!(id));
                }
            }
            if let Some(changed) = self.foreground_changed {
                object.insert("foreground_changed".to_string(), json!(changed));
            }
            if let Some(checked) = self.check {
                object.insert("check".to_string(), checked.into_value());
            }
            if let Some(state) = self.state {
                state.insert_into(object);
            }
            if let Some(surfaces) = self.surfaces {
                let listed: Vec<Value> =
                    surfaces.open.into_iter().map(Surface::into_value).collect();
                object.insert("surfaces".to_string(), Value::Array(listed));
                if let Some(truncated) = surfaces.truncated {
                    object.insert("surfaces_truncated".to_string(), json!(truncated));
                }
            }
            if let Some(mode) = self.target_mode {
                object.insert("target_mode".to_string(), json!(mode.as_str()));
            }
        }

        receipt
    }
}

// --- outbound frames ---------------------------------------------------------

/// A successful action response: the action's own payload, unchanged, wrapped in
/// the envelope. `protocol_version` is NOT stamped here — on the Elixir side it is
/// stripped from no response and would land in every caller's payload; it belongs
/// to `hello` alone, where it is the answer.
pub fn response(
    envelope: &Envelope,
    request_id: &str,
    payload: Value,
    receipt: Option<Receipt>,
) -> Value {
    let mut frame = match payload {
        Value::Object(map) => map,
        other => {
            let mut map = Map::new();
            map.insert("payload".into(), other);
            map
        }
    };

    frame.insert("type".into(), json!("response"));
    frame.insert("request_id".into(), json!(request_id));
    frame.insert("ok".into(), json!(true));
    envelope.stamp(&mut frame);
    if let Some(receipt) = receipt {
        frame.insert("receipt".into(), receipt.into_value());
    }

    Value::Object(frame)
}

/// A failed action response. `error` is a non-empty string code the Elixir side
/// requires; `detail` carries the sentence a human needs beside it.
pub fn error_response(
    envelope: &Envelope,
    request_id: &str,
    error: &str,
    detail: Option<String>,
    receipt: Option<Receipt>,
) -> Value {
    let mut frame = Map::new();
    frame.insert("type".into(), json!("response"));
    frame.insert("request_id".into(), json!(request_id));
    frame.insert("ok".into(), json!(false));
    frame.insert("error".into(), json!(error));
    envelope.stamp(&mut frame);

    if let Some(detail) = detail.filter(|d| !d.is_empty()) {
        frame.insert("detail".into(), json!(detail));
    }
    if let Some(receipt) = receipt {
        frame.insert("receipt".into(), receipt.into_value());
    }

    Value::Object(frame)
}

/// The answer to a control. `in_flight_request_id` is the truthful half: a pause
/// installs at once, but an OS call already under way still finishes, and this
/// names it.
pub fn control_ack(
    envelope: &Envelope,
    request_id: &str,
    action: ControlAction,
    ok: bool,
    authorization_generation: u64,
    in_flight_request_id: Option<String>,
) -> Value {
    let mut frame = Map::new();
    frame.insert("type".into(), json!("control_ack"));
    frame.insert("request_id".into(), json!(request_id));
    frame.insert("action".into(), json!(action.as_str()));
    frame.insert("ok".into(), json!(ok));
    frame.insert(
        "authorization_generation".into(),
        json!(authorization_generation),
    );
    frame.insert(
        "in_flight_request_id".into(),
        match in_flight_request_id {
            Some(id) => json!(id),
            None => Value::Null,
        },
    );
    envelope.stamp(&mut frame);

    Value::Object(frame)
}

/// The sidecar speaking unasked.
///
/// `kind` is the family — today only `indicator`, the ownership badge — and `event`
/// is which one. The authority is on it because a session event can CHANGE it: the
/// badge's Pause is applied to the gate before this is written, and the gate revokes
/// the caller's authority when it installs a barrier. A consumer that did not learn
/// the new generation here would have every later request refused `stale_generation`
/// with no way to find out why.
pub fn session_event(
    envelope: &Envelope,
    kind: &str,
    event: &str,
    authorization_generation: u64,
) -> Value {
    let mut frame = Map::new();
    frame.insert("type".into(), json!("session_event"));
    frame.insert("kind".into(), json!(kind));
    frame.insert("event".into(), json!(event));
    frame.insert(
        "authorization_generation".into(),
        json!(authorization_generation),
    );
    envelope.stamp(&mut frame);

    Value::Object(frame)
}

#[cfg(test)]
mod tests {
    use super::*;

    // An amount is turned in full or refused: never wrapped into another number,
    // never cut down to the cap without saying so.
    #[test]
    fn a_scroll_turns_one_to_fifty_notches_and_any_other_amount_is_refused_naming_the_cap() {
        assert_eq!(scroll_notches(&json!({})), Ok(3));
        assert_eq!(scroll_notches(&json!({"amount": 1})), Ok(1));
        assert_eq!(scroll_notches(&json!({"amount": 50})), Ok(50));
        let wrong = [
            json!(51),
            json!(0),
            json!(-3),
            json!(4_294_967_297_i64),
            json!(2.5),
            json!("3"),
            Value::Null,
        ];
        for amount in wrong {
            let refused = scroll_notches(&json!({ "amount": amount }))
                .expect_err(&format!("{amount} is no amount"));
            assert_eq!(refused.code, "invalid_argument", "{amount}");
            let detail = refused.detail.unwrap_or_default();
            assert!(detail.contains("50"), "{amount}: {detail}");
        }
    }

    fn envelope() -> Envelope {
        Envelope {
            sidecar_generation: "boot-1".to_string(),
            session_generation: 1,
        }
    }

    /// A check that brought a settled image back, and one that was asked for
    /// nothing — the two ends of what a receipt can carry.
    fn image_check() -> Checked {
        Checked {
            kind: Check::Image,
            settle: Some(Settle::Stable),
            changed: Some(true),
            until: None,
        }
    }

    fn no_check() -> Checked {
        Checked {
            kind: Check::None,
            settle: None,
            changed: None,
            until: None,
        }
    }

    /// The parsed request for one line, or a panic naming what came back instead.
    fn request(line: &str) -> Request {
        match parse(line) {
            Ok(Inbound::Request(request)) => request,
            other => panic!("not a request: {other:?}"),
        }
    }

    #[test]
    fn a_request_keeps_its_own_arguments_in_the_body() {
        let line = r#"{"type":"request","request_id":"r7","action":"left_click","x":4,"y":9,
            "observation_id":"7c1e-12","deadline_ms":30000,"sidecar_generation":"boot-1",
            "session_generation":1,"authorization_generation":3,"mutation_seq":12}"#;

        let Ok(Inbound::Request(request)) = parse(line) else {
            panic!("not a request");
        };
        assert_eq!(request.request_id, "r7");
        assert_eq!(request.action, "left_click");
        assert_eq!(request.mutation_seq, Some(12));
        assert_eq!(request.authorization_generation, Some(3));
        assert_eq!(request.sidecar_generation.as_deref(), Some("boot-1"));
        assert_eq!(request.observation_id.as_deref(), Some("7c1e-12"));
        // The action functions read their arguments straight off the body.
        assert_eq!(request.body["x"], json!(4));
    }

    // Every coordinate names the image it was read in. An action that addresses a
    // point without one is refused BEFORE the worker sees it, because there is no
    // safe thing to do with a coordinate whose space is unknown.
    #[test]
    fn an_addressed_action_must_name_its_image() {
        for action in ADDRESSED_ACTIONS {
            let line = format!(
                r#"{{"type":"request","request_id":"r1","action":"{action}","x":4,"y":9}}"#
            );
            let failure = parse(&line).expect_err("no image named");
            assert_eq!(failure.error, "observation_required");
            assert_eq!(failure.reply, Reply::Response("r1".to_string()));
            assert_eq!(failure.action.as_deref(), Some(action));
            assert!(failure.detail.contains(action), "{}", failure.detail);
        }
    }

    // A rectangle on a click is the defect this protocol replaces: one copied from
    // a previous reply, applied to a transform that has since moved. It is refused
    // by name rather than ignored, so a caller that still sends one learns why.
    #[test]
    fn an_addressed_action_refuses_a_region() {
        for action in ADDRESSED_ACTIONS {
            let line = format!(
                r#"{{"type":"request","request_id":"r1","action":"{action}","x":4,"y":9,
                   "observation_id":"7c1e-1","region":{{"x":0,"y":0,"w":10,"h":10}}}}"#
            );
            let failure = parse(&line).expect_err("a region is not accepted here");
            assert_eq!(failure.error, "unknown_field");
            assert!(failure.detail.contains("region"), "{}", failure.detail);
        }
    }

    #[test]
    fn a_viewing_action_takes_a_region_with_or_without_an_image() {
        for action in VIEWING_ACTIONS {
            // `wait_for` needs its condition, whatever it is addressed by.
            let until = if action == "wait_for" {
                r#","until":{"kind":"menu_open"}"#
            } else {
                ""
            };
            let with = format!(
                r#"{{"type":"request","request_id":"r1","action":"{action}"{until},
                   "observation_id":"7c1e-1","region":{{"x":0,"y":0,"w":10,"h":10}}}}"#
            );
            let Ok(Inbound::Request(request)) = parse(&with) else {
                panic!("{action} must take both");
            };
            assert_eq!(request.observation_id.as_deref(), Some("7c1e-1"));

            let without =
                format!(r#"{{"type":"request","request_id":"r1","action":"{action}"{until}}}"#);
            let Ok(Inbound::Request(request)) = parse(&without) else {
                panic!("{action} must take neither");
            };
            assert_eq!(request.observation_id, None);
        }
    }

    // `windows` answers in the full-display space and reads nothing, so an image id
    // on it is a request this build cannot honour — refused, not ignored.
    #[test]
    fn an_action_that_reads_no_coordinates_refuses_an_image() {
        let line = r#"{"type":"request","request_id":"r1","action":"windows",
            "observation_id":"7c1e-1"}"#;
        let failure = parse(line).expect_err("windows names no image");
        assert_eq!(failure.error, "unknown_field");

        let empty = r#"{"type":"request","request_id":"r1","action":"left_click","x":1,"y":2,
            "observation_id":""}"#;
        assert_eq!(
            parse(empty).expect_err("an empty id names nothing").error,
            "observation_required"
        );
    }

    #[test]
    fn hello_carries_a_protocol_version_and_no_generations() {
        let line = r#"{"type":"request","request_id":"r1","action":"hello",
            "protocol_version":8,"deadline_ms":10000}"#;

        let Ok(Inbound::Request(request)) = parse(line) else {
            panic!("not a request");
        };
        assert_eq!(request.sidecar_generation, None);
        assert_eq!(request.mutation_seq, None);
    }

    #[test]
    fn a_control_parses_its_three_verbs_and_nothing_else() {
        for (name, expected) in [
            ("pause", ControlAction::Pause),
            ("resume", ControlAction::Resume),
            ("release", ControlAction::Release),
        ] {
            let line = format!(r#"{{"type":"control","request_id":"c1","action":"{name}"}}"#);
            let Ok(Inbound::Control(control)) = parse(&line) else {
                panic!("not a control");
            };
            assert_eq!(control.action, expected);
        }

        let line = r#"{"type":"control","request_id":"c1","action":"stop"}"#;
        let failure = parse(line).expect_err("stop is not a control verb");
        assert_eq!(failure.reply, Reply::Response("c1".to_string()));
        assert_eq!(failure.error, "malformed_frame");
    }

    // A reserved field means the caller is asking for targeting this build cannot
    // do. Running the action anyway would act on the wrong thing while looking
    // like it obeyed.
    // Nothing is reserved any more. The mechanism stays because the next
    // reservation belongs in it, and a field that has GRADUATED must not still be
    // in the list — a request that names its image, its control or its window would
    // then be refused for asking for exactly what this build does.
    #[test]
    fn no_field_this_build_implements_is_still_reserved() {
        for field in ["observation_id", "element_ref", "target_id"] {
            assert!(
                !RESERVED_FIELDS.contains(&field),
                "{field} is an addressing field now, not a reservation"
            );
        }
    }

    // --- protocol 11: one window, bound --------------------------------------

    // Everything that looks at, or acts inside, one window takes a target — written
    // as the whole set, so an action added later joins this invariant or fails it.
    #[test]
    fn every_action_that_acts_inside_a_window_carries_its_target() {
        for action in TARGETABLE_ACTIONS {
            let fields = match action {
                "press" | "set_value" => {
                    r#","observation_id":"7c1e-1","element_ref":"e3","value":"v","target_id":"t1""#
                }
                "focus" | "select" | "toggle" | "expand" | "collapse" | "scroll_to" => {
                    r#","observation_id":"7c1e-1","element_ref":"e3","on":true,"target_id":"t1""#
                }
                "wait_for" => r#","until":{"kind":"menu_open"},"target_id":"t1""#,
                "inspect" | "left_click_drag" => r#","observation_id":"7c1e-1","target_id":"t1""#,
                "screenshot" | "elements" | "type" | "key" | "paste" => r#","target_id":"t1""#,
                _pointer => r#","observation_id":"7c1e-1","x":4,"y":9,"target_id":"t1""#,
            };

            let Ok(Inbound::Request(request)) = parse(&line(action, fields)) else {
                panic!("{action} must take a target");
            };
            assert_eq!(request.target_id.as_deref(), Some("t1"), "{action}");
        }
    }

    // `windows` enumerates the DESKTOP, which is how a target is found in the first
    // place; the rest have no window to name. Refused, not ignored: a caller that
    // believes it named a window and got the display is the failure this prevents.
    #[test]
    fn an_action_with_no_window_to_name_refuses_a_target_by_name() {
        for action in [
            "windows",
            "wait",
            "wait_for_change",
            "select_target",
            "release_target",
        ] {
            let failure = parse(&line(action, r#","target_id":"t1""#))
                .expect_err("that action has no window to name");
            assert_eq!(failure.error, "unknown_field", "{action}");
            assert!(failure.detail.contains("target_id"), "{}", failure.detail);
            assert_eq!(failure.reply, Reply::Response("r1".to_string()));
        }

        let empty = parse(&line("screenshot", r#","target_id":"""#))
            .expect_err("an empty id names nothing");
        assert_eq!(empty.error, "unknown_field");
    }

    // Neither target verb touches the screen, so neither carries a sequence number
    // or earns a receipt — and a pause does not refuse them.
    #[test]
    fn binding_a_window_dispatches_nothing() {
        for action in ["select_target", "release_target"] {
            assert!(!touches_input(action), "{action}");
            assert!(!carries_mutation_seq(action), "{action}");
            assert!(!takes_a_check(action), "{action}");
            assert!(!takes_a_target(action), "{action}");
        }
    }

    // Protocol 13: what may be done in somebody's window is decided where it is
    // bound, so `select_target` names its mode every time, and nothing reads a
    // missing or unknown one as either. `windows` may name one; nothing else may,
    // since a request on a bound window is held to the mode it was bound in.
    #[test]
    fn a_binding_names_its_mode_and_nothing_else_does() {
        for (mode, expected) in [("semantic", Mode::Semantic), ("visual", Mode::Visual)] {
            for action in ["select_target", "windows"] {
                let fields = format!(r#","window_id":20,"mode":"{mode}""#);
                let Ok(Inbound::Request(request)) = parse(&line(action, &fields)) else {
                    panic!("{action} takes mode {mode}");
                };
                assert_eq!(request.mode, Some(expected), "{action}");
            }
        }

        let unnamed = parse(&line("select_target", r#","window_id":20"#))
            .expect_err("a binding with no mode");
        assert_eq!(unnamed.error, "invalid_argument");
        assert!(unnamed.detail.contains("needs mode"), "{}", unnamed.detail);
        let Ok(Inbound::Request(listing)) = parse(&line("windows", "")) else {
            panic!("a listing needs no mode");
        };
        assert_eq!(listing.mode, None);

        for unknown in [r#""pixels""#, r#""Semantic""#, "true", "null"] {
            let fields = format!(r#","window_id":20,"mode":{unknown}"#);
            let refused = parse(&line("select_target", &fields)).expect_err(unknown);
            assert_eq!(refused.error, "invalid_argument", "{unknown}");
            assert!(refused.detail.contains("neither"), "{}", refused.detail);
        }

        for action in ["elements", "screenshot", "key", "release_target"] {
            for named in [r#""semantic""#, r#""pixels""#, "true"] {
                let fields = format!(r#","mode":{named}"#);
                let refused = parse(&line(action, &fields)).expect_err(action);
                assert_eq!(refused.error, "unknown_field", "{action} {named}");
                assert!(
                    refused.detail.contains("takes no mode"),
                    "{}",
                    refused.detail
                );
            }
        }
    }

    // The receipt of an action on a bound window says which mode it was bound in,
    // and the receipt of one that names none says nothing of a mode.
    #[test]
    fn a_receipt_names_the_mode_of_the_binding_it_acted_in() {
        for mode in [Mode::Semantic, Mode::Visual] {
            let receipt =
                Receipt::derive(true, true, None, Timings::default()).target_mode(Some(mode));
            let frame = response(&envelope(), "r1", json!({"ok": true}), Some(receipt));
            assert_eq!(frame["receipt"]["target_mode"], json!(mode.as_str()));
        }

        let display = Receipt::derive(true, true, None, Timings::default()).target_mode(None);
        let frame = response(&envelope(), "r1", json!({"ok": true}), Some(display));
        assert!(frame["receipt"].get("target_mode").is_none(), "{frame}");
    }

    #[test]
    fn a_session_event_carries_the_authority_it_was_minted_under() {
        let frame = session_event(&envelope(), "indicator", "operator_pause", 4);

        assert_eq!(frame["type"], json!("session_event"));
        assert_eq!(frame["kind"], json!("indicator"));
        assert_eq!(frame["event"], json!("operator_pause"));
        assert_eq!(frame["authorization_generation"], json!(4));
        assert_eq!(frame["sidecar_generation"], json!("boot-1"));
        assert_eq!(frame["session_generation"], json!(1));
    }

    // --- protocol 9: a control has a name ------------------------------------

    /// A request line with the fields a test cares about, so each case below is
    /// the one thing it is about.
    fn line(action: &str, fields: &str) -> String {
        format!(r#"{{"type":"request","request_id":"r1","action":"{action}"{fields}}}"#)
    }

    // `press` and `set_value` name a control, in an observation, and nothing else.
    #[test]
    fn an_element_action_names_its_observation_and_its_control() {
        for action in ELEMENT_ACTIONS {
            let Ok(Inbound::Request(request)) = parse(&line(
                action,
                r#","observation_id":"7c1e-1","element_ref":"e3""#,
            )) else {
                panic!("{action} must take both");
            };
            assert_eq!(request.observation_id.as_deref(), Some("7c1e-1"));
            assert_eq!(request.element_ref.as_deref(), Some("e3"));

            let no_image = parse(&line(action, r#","element_ref":"e3""#))
                .expect_err("a reference alone means nothing");
            assert_eq!(no_image.error, "observation_required");

            let no_control = parse(&line(action, r#","observation_id":"7c1e-1""#))
                .expect_err("it must say WHICH control");
            assert_eq!(no_control.error, "element_required");
            assert!(no_control.detail.contains("element_ref"));
            assert_eq!(no_control.reply, Reply::Response("r1".to_string()));
            assert_eq!(no_control.action.as_deref(), Some(action));
        }
    }

    // A point beside a reference is two answers to one question, and nothing may
    // choose between them: the control might have moved since the point was read,
    // and clicking the point would then be the wrong thing done confidently.
    #[test]
    fn a_point_and_a_control_on_one_request_is_a_conflict() {
        let conflicting = [
            ("left_click", r#","x":4,"y":9"#),
            ("right_click", r#","x":4,"y":9"#),
            ("double_click", r#","x":4,"y":9"#),
            ("mouse_move", r#","x":4,"y":9"#),
            ("scroll", r#","x":4,"y":9,"direction":"down""#),
            ("press", r#","x":4,"y":9"#),
            ("set_value", r#","x":4,"y":9,"value":"hi""#),
        ];

        for (action, point) in conflicting {
            let fields = format!(r#","observation_id":"7c1e-1","element_ref":"e3"{point}"#);
            let failure = parse(&line(action, &fields)).expect_err("two ways at once");
            assert_eq!(failure.error, "addressing_conflict", "{action}");
            assert!(
                failure.detail.contains("never by both"),
                "{}",
                failure.detail
            );
        }
    }

    // A pointer action takes either form, and the parse layer keeps them apart so
    // no action function has to.
    #[test]
    fn a_pointer_action_takes_a_point_or_a_control() {
        for action in POINT_OR_ELEMENT_ACTIONS {
            let by_point = line(action, r#","observation_id":"7c1e-1","x":4,"y":9"#);
            let Ok(Inbound::Request(request)) = parse(&by_point) else {
                panic!("{action} by point");
            };
            assert_eq!(request.element_ref, None);

            let by_control = line(action, r#","observation_id":"7c1e-1","element_ref":"e3""#);
            let Ok(Inbound::Request(request)) = parse(&by_control) else {
                panic!("{action} by control");
            };
            assert_eq!(request.element_ref.as_deref(), Some("e3"));
        }
    }

    // A drag names two points and `inspect` reports what is under one, so a
    // reference on either is refused rather than quietly ignored — and so is one
    // on an action that produces references or reads nothing at all.
    #[test]
    fn an_action_with_no_meaning_for_a_control_refuses_a_reference() {
        let cases = [
            ("left_click_drag", r#","observation_id":"7c1e-1""#),
            ("inspect", r#","observation_id":"7c1e-1""#),
            ("elements", ""),
            ("screenshot", ""),
            ("windows", ""),
            ("wait", ""),
            ("key", ""),
        ];

        for (action, extra) in cases {
            let fields = format!(r#"{extra},"element_ref":"e3""#);
            let failure =
                parse(&line(action, &fields)).expect_err("a reference means nothing here");
            assert_eq!(failure.error, "unknown_field", "{action}");
            assert!(failure.detail.contains("element_ref"), "{}", failure.detail);
        }

        let empty = line("press", r#","observation_id":"7c1e-1","element_ref":"""#);
        assert_eq!(
            parse(&empty)
                .expect_err("an empty reference names nothing")
                .error,
            "element_required"
        );
    }

    // A pause has to stop an accessibility action too. It posts no synthetic
    // event, but it acts on the machine in front of the person, and a pause that
    // stopped the clicks and let these through would be a pause in name only.
    #[test]
    fn an_accessibility_action_is_input_and_earns_a_receipt() {
        for action in ELEMENT_ACTIONS {
            assert!(touches_input(action), "{action} acts on the machine");
            assert!(carries_mutation_seq(action), "{action} is not read-only");
            assert!(addresses_an_element(action));
            assert!(addresses_an_image(action), "{action} names its observation");
        }

        assert!(!addresses_an_element("left_click"));
    }

    #[test]
    fn an_unknown_tag_is_refused_and_cannot_be_correlated() {
        let failure = parse(r#"{"type":"response","request_id":"r1","ok":true}"#)
            .expect_err("a response is not an inbound frame");
        assert_eq!(failure.error, "unknown_frame_type");
        assert_eq!(
            failure.reply,
            Reply::Silence,
            "a reply must never be guessed"
        );
    }

    #[test]
    fn a_malformed_line_carries_no_request_id() {
        for line in [
            "{not json",
            "[1,2,3]",
            r#"{"type":"request","action":"wait"}"#,
        ] {
            let failure = parse(line).expect_err("must not parse");
            assert_eq!(failure.reply, Reply::Silence, "{line}");
        }
    }

    #[test]
    fn a_request_id_outside_the_bound_is_not_correlatable() {
        for id in ["", &"x".repeat(65), "no\ttabs"] {
            let line = format!(r#"{{"type":"request","request_id":"{id}","action":"wait"}}"#);
            let failure = parse(&line).expect_err("an id outside the bound");
            assert_eq!(failure.reply, Reply::Silence);
        }
        let ok = format!(
            r#"{{"type":"request","request_id":"{}","action":"wait"}}"#,
            "x".repeat(64)
        );
        assert!(parse(&ok).is_ok(), "64 bytes is the boundary, not past it");
    }

    #[test]
    fn an_over_long_line_is_refused_before_it_is_parsed() {
        let line = format!(
            r#"{{"type":"request","request_id":"r1","action":"type","text":"{}"}}"#,
            "x".repeat(MAX_REQUEST_BYTES)
        );
        let failure = parse(&line).expect_err("over the cap");
        assert_eq!(failure.error, "request_too_large");
    }

    // Computer history sends a TAGGED request like everything else; only its reply
    // family differs, and it carries no generations because it never says hello.
    #[test]
    fn a_capture_verb_is_an_ordinary_request_that_answers_with_an_ack() {
        let line = r#"{"type":"request","request_id":"o1","action":"observe_start",
            "params":{"apps":["com.apple.Notes"]}}"#;

        let Ok(Inbound::Request(request)) = parse(line) else {
            panic!("not a request");
        };
        assert_eq!(request.action, "observe_start");
        assert_eq!(request.sidecar_generation, None);
        assert_eq!(request.mutation_seq, None);
        assert!(answers_with_ack(&request.action));
        assert!(answers_with_ack("observe_stop"));
        assert!(!answers_with_ack("left_click"));
        assert!(UNGATED_ACTIONS.contains(&"observe_start"));
    }

    // A typeless line is the protocol-6 shape, and there is no legacy mode. It is
    // refused in the ONE vocabulary its only sender can read: an ack carrying this
    // sidecar's version, which lands in that client's version-mismatch branch.
    #[test]
    fn a_typeless_line_is_refused_in_the_ack_family_its_sender_reads() {
        let failure = parse(r#"{"action":"observe_start","params":{}}"#)
            .expect_err("a protocol-6 line is not served");
        assert_eq!(failure.error, "untagged_frame");
        assert_eq!(
            failure.reply,
            Reply::CaptureAck("observe_start".to_string())
        );

        let nameless =
            parse(r#"{"params":{}}"#).expect_err("nothing to answer and nothing to name");
        assert_eq!(nameless.reply, Reply::Silence);
    }

    // The two lists answer different questions and a reader will assume they are
    // the same one. `mouse_move` is the case that proves they are not.
    #[test]
    fn a_pause_bars_binding_a_window_and_never_bars_giving_one_back() {
        // Binding dispatches nothing and is still barred: it opens a capture of
        // somebody's window and puts a badge on their screen.
        assert!(!touches_input("select_target"));
        assert!(barred_by_a_pause("select_target"));

        // Releasing is always allowed, or a pause would trap a target with a badge
        // on screen and no way to take it off.
        assert!(!barred_by_a_pause("release_target"));

        // And everything else is exactly the input list.
        for action in INPUT_ACTIONS {
            assert!(barred_by_a_pause(action), "{action}");
        }
        for action in ["screenshot", "elements", "inspect", "windows", "hello"] {
            assert!(!barred_by_a_pause(action), "{action}");
        }
    }

    #[test]
    fn mouse_move_is_read_only_on_the_wire_and_still_input() {
        assert!(carries_mutation_seq("left_click"));
        assert!(touches_input("left_click"));

        // Read-only to the wire — no sequence number, no receipt — and still the
        // human's pointer, so a pause has to stop it.
        assert!(!carries_mutation_seq("mouse_move"));
        assert!(touches_input("mouse_move"));

        // The mirror image: a mutation on the wire that dispatches no input.
        assert!(carries_mutation_seq("request_permissions"));
        assert!(!touches_input("request_permissions"));

        assert!(!carries_mutation_seq("screenshot"));
        assert!(!touches_input("screenshot"));
    }

    #[test]
    fn a_response_carries_the_envelope_and_the_payload_unchanged() {
        let frame = response(
            &envelope(),
            "r7",
            json!({"ok": true, "width": 1366, "data": "abc"}),
            None,
        );

        assert_eq!(frame["type"], json!("response"));
        assert_eq!(frame["request_id"], json!("r7"));
        assert_eq!(frame["ok"], json!(true));
        assert_eq!(frame["sidecar_generation"], json!("boot-1"));
        assert_eq!(frame["session_generation"], json!(1));
        assert_eq!(frame["width"], json!(1366));
        assert_eq!(frame["data"], json!("abc"));
        assert!(frame.get("receipt").is_none());
        assert!(
            frame.get("protocol_version").is_none(),
            "only hello answers with a version"
        );
    }

    #[test]
    fn a_failure_carries_a_code_and_may_carry_a_receipt() {
        let receipt = Receipt::derive(false, false, None, Timings::default());
        let frame = error_response(
            &envelope(),
            "r7",
            "paused",
            Some("a pause is installed".to_string()),
            Some(receipt),
        );

        assert_eq!(frame["ok"], json!(false));
        assert_eq!(frame["error"], json!("paused"));
        assert_eq!(frame["detail"], json!("a pause is installed"));
        assert_eq!(frame["receipt"]["dispatch"], json!("not_sent"));
        assert_eq!(frame["receipt"]["input_method"], json!("foreground_hid"));
    }

    #[test]
    fn a_control_ack_names_what_is_still_running() {
        let frame = control_ack(
            &envelope(),
            "c3",
            ControlAction::Pause,
            true,
            4,
            Some("r9".to_string()),
        );

        assert_eq!(frame["type"], json!("control_ack"));
        assert_eq!(frame["action"], json!("pause"));
        assert_eq!(frame["authorization_generation"], json!(4));
        assert_eq!(frame["in_flight_request_id"], json!("r9"));

        let idle = control_ack(&envelope(), "c4", ControlAction::Resume, true, 5, None);
        assert_eq!(idle["in_flight_request_id"], Value::Null);
    }

    // The derivation is the whole receipt. Every combination, stated once.
    #[test]
    fn a_receipt_reports_what_the_gate_let_through() {
        let t = Timings::default();
        assert_eq!(
            Receipt::derive(false, false, None, t).dispatch,
            Dispatch::NotSent
        );
        assert_eq!(
            Receipt::derive(false, true, None, t).dispatch,
            Dispatch::NotSent,
            "a completed action that posted nothing still sent nothing"
        );
        assert_eq!(
            Receipt::derive(true, true, None, t).dispatch,
            Dispatch::Sent
        );
        assert_eq!(
            Receipt::derive(true, false, None, t).dispatch,
            Dispatch::Partial
        );
        assert_eq!(
            Receipt::derive(true, true, Some(image_check()), t).effect,
            Effect::NotObserved
        );
        assert_eq!(
            Receipt::derive(true, true, Some(no_check()), t).effect,
            Effect::Unknown,
            "a check that was asked for nothing brought nothing back"
        );
        assert_eq!(Receipt::derive(true, true, None, t).effect, Effect::Unknown);
    }

    // What a click aimed at and what it handed back. Present only when there is
    // one: a keystroke names no image, and a refusal has no after.
    #[test]
    fn a_receipt_names_the_images_on_both_sides_of_the_action() {
        let receipt = Receipt::derive(true, true, Some(image_check()), Timings::default())
            .addressing(Some("7c1e-12".to_string()), Some("7c1e-13".to_string()));
        let frame = response(&envelope(), "r1", json!({"ok": true}), Some(receipt));

        assert_eq!(frame["receipt"]["observation_id_before"], json!("7c1e-12"));
        assert_eq!(frame["receipt"]["observation_id_after"], json!("7c1e-13"));

        let refused = Receipt::derive(false, false, None, Timings::default())
            .addressing(Some("7c1e-12".to_string()), None);
        let frame = error_response(&envelope(), "r1", "paused", None, Some(refused));

        assert_eq!(frame["receipt"]["observation_id_before"], json!("7c1e-12"));
        assert!(frame["receipt"].get("observation_id_after").is_none());

        let plain = Receipt::derive(true, true, None, Timings::default());
        let frame = response(&envelope(), "r1", json!({"ok": true}), Some(plain));
        assert!(frame["receipt"].get("observation_id_before").is_none());
    }

    // What only the action knows. Said, never inferred: an accessibility action
    // reports its own method, the effect its read-back proved, and whether the
    // foreground moved — and a pointer action reports none of the last.
    #[test]
    fn a_receipt_reports_the_method_the_effect_and_the_foreground() {
        let ax = Receipt::derive(true, true, None, Timings::default()).noted(
            InputMethod::Ax,
            Some(Effect::Verified),
            Some(false),
        );
        let frame = response(&envelope(), "r1", json!({"ok": true}), Some(ax));

        assert_eq!(frame["receipt"]["input_method"], json!("ax"));
        assert_eq!(frame["receipt"]["effect"], json!("verified"));
        assert_eq!(frame["receipt"]["foreground_changed"], json!(false));

        // An after-image would have derived `not_observed`; a proven effect wins,
        // because it is the stronger claim and the only one that was measured.
        let verified = Receipt::derive(true, true, Some(image_check()), Timings::default()).noted(
            InputMethod::Ax,
            Some(Effect::Verified),
            Some(true),
        );
        let frame = response(&envelope(), "r1", json!({"ok": true}), Some(verified));
        assert_eq!(frame["receipt"]["effect"], json!("verified"));
        assert_eq!(frame["receipt"]["foreground_changed"], json!(true));

        // A click says nothing about the foreground: it takes it by definition, so
        // the field is absent rather than published as a meaningless false.
        let click = Receipt::derive(true, true, Some(image_check()), Timings::default()).noted(
            InputMethod::default(),
            None,
            None,
        );
        let frame = response(&envelope(), "r1", json!({"ok": true}), Some(click));
        assert_eq!(frame["receipt"]["input_method"], json!("foreground_hid"));
        assert_eq!(frame["receipt"]["effect"], json!("not_observed"));
        assert!(frame["receipt"].get("foreground_changed").is_none());
    }

    #[test]
    fn timings_reach_the_frame_as_measured() {
        let receipt = Receipt::derive(
            true,
            true,
            Some(image_check()),
            Timings {
                input_ms: 12,
                settle_ms: 80,
                capture_ms: 140,
                encode_ms: 35,
            },
        );
        let frame = response(&envelope(), "r1", json!({"ok": true}), Some(receipt));

        assert_eq!(frame["receipt"]["timings_ms"]["input"], json!(12));
        assert_eq!(frame["receipt"]["timings_ms"]["settle"], json!(80));
        assert_eq!(frame["receipt"]["timings_ms"]["capture"], json!(140));
        assert_eq!(frame["receipt"]["timings_ms"]["encode"], json!(35));
    }

    // --- protocol 10: the check a request asks for, and the one a receipt carries

    #[test]
    fn an_action_that_dispatches_input_takes_all_three_kinds() {
        for action in INPUT_ACTIONS.iter().filter(|a| takes_a_check(a)) {
            for (asked, expected) in [("image", Check::Image), ("none", Check::None)] {
                let line = format!(
                    r#"{{"type":"request","request_id":"r1","action":"{action}",{}"check":"{asked}"}}"#,
                    addressing_for(action)
                );
                assert_eq!(request(&line).check, expected, "{action} check {asked}");
            }
        }
    }

    #[test]
    fn a_request_that_asks_for_no_check_brings_nothing_back() {
        let line = r#"{"type":"request","request_id":"r1","action":"type","text":"hi"}"#;
        assert_eq!(request(line).check, Check::None);
    }

    // A semantic check re-reads the control the action named, so an action that
    // named a POINT has nothing to re-read. Quietly taking an image instead would
    // be this build choosing the evidence.
    #[test]
    fn a_semantic_check_needs_the_control_the_action_named() {
        let point = r#"{"type":"request","request_id":"r1","action":"left_click","x":4,"y":9,
            "observation_id":"7c1e-12","check":"semantic"}"#;
        let failure = parse(point).expect_err("a point has no control to re-read");
        assert_eq!(failure.error, "check_unsupported");
        assert!(failure.detail.contains("element_ref"), "{}", failure.detail);
        assert_eq!(failure.action.as_deref(), Some("left_click"));

        let named = r#"{"type":"request","request_id":"r1","action":"left_click",
            "observation_id":"7c1e-12","element_ref":"e3","check":"semantic"}"#;
        assert_eq!(request(named).check, Check::Semantic);
    }

    #[test]
    fn a_kind_this_build_does_not_have_is_refused_by_name() {
        for asked in ["\"bogus\"", "\"IMAGE\"", "true", "7"] {
            let line = format!(
                r#"{{"type":"request","request_id":"r1","action":"type","text":"hi","check":{asked}}}"#
            );
            let failure = parse(&line).expect_err("not a kind");
            assert_eq!(failure.error, "check_unsupported");
            assert!(failure.detail.contains("image, semantic, none"));
        }
    }

    // An action that dispatches nothing has nothing to show afterwards. `mouse_move`
    // is the one worth pinning: it touches input and is still read-only on the wire.
    #[test]
    fn an_action_that_dispatches_no_input_takes_no_check() {
        for action in READ_ONLY_ACTIONS {
            let line = format!(
                r#"{{"type":"request","request_id":"r1","action":"{action}",{}"check":"image"}}"#,
                addressing_for(action)
            );
            let failure = parse(&line).expect_err("{action} dispatches nothing");
            assert_eq!(failure.error, "check_unsupported", "{action}");
            assert!(failure.detail.contains("takes no check"), "{action}");
        }
        assert!(!takes_a_check("mouse_move"), "read-only on the wire");
        assert!(!takes_a_check("request_permissions"), "dispatches nothing");
    }

    // `screenshot_after` was replaced, not kept beside `check`. Running the action
    // without it would leave a build that still sends it with no check at all and
    // nothing said about it.
    #[test]
    fn the_field_check_replaced_is_refused_and_says_what_replaced_it() {
        let line = r#"{"type":"request","request_id":"r1","action":"left_click","x":4,"y":9,
            "observation_id":"7c1e-12","screenshot_after":true}"#;
        let failure = parse(line).expect_err("a retired field");
        assert_eq!(failure.error, "unknown_field");
        assert!(failure.detail.contains("check"), "{}", failure.detail);
        // Still a mutation, so the refusal earns the receipt that says nothing went.
        assert_eq!(failure.action.as_deref(), Some("left_click"));
    }

    // The evidence a receipt carries, and the two halves that ride an image check
    // only. A listing has no picture, so `changed` is absent rather than false.
    #[test]
    fn a_receipt_says_which_evidence_it_carries() {
        let frame = |checked| {
            response(
                &envelope(),
                "r1",
                json!({"ok": true}),
                Some(Receipt::derive(true, true, checked, Timings::default())),
            )
        };

        let image = frame(Some(image_check()));
        assert_eq!(image["receipt"]["check"]["kind"], json!("image"));
        assert_eq!(image["receipt"]["check"]["settle"], json!("stable"));
        assert_eq!(image["receipt"]["check"]["changed"], json!(true));

        let semantic = frame(Some(Checked {
            kind: Check::Semantic,
            settle: None,
            changed: None,
            until: None,
        }));
        assert_eq!(semantic["receipt"]["check"]["kind"], json!("semantic"));
        assert!(semantic["receipt"]["check"].get("settle").is_none());
        assert!(semantic["receipt"]["check"].get("changed").is_none());

        let unlisted = frame(Some(Checked {
            kind: Check::Image,
            settle: Some(Settle::Timeout),
            changed: None,
            until: None,
        }));
        assert_eq!(unlisted["receipt"]["check"]["settle"], json!("timeout"));
        assert!(
            unlisted["receipt"]["check"].get("changed").is_none(),
            "a view with nothing to compare against claims nothing"
        );

        // No check ran at all: the receipt still reports what was dispatched.
        let none = frame(None);
        assert!(none["receipt"].get("check").is_none());
        assert_eq!(none["receipt"]["dispatch"], json!("sent"));
    }

    /// The addressing a given action needs before anything else about it can be
    /// tested — the image its target was read in, and the control when it takes one.
    fn addressing_for(action: &str) -> &'static str {
        if addresses_an_element(action) {
            r#""observation_id":"7c1e-12","element_ref":"e3","#
        } else if addresses_an_image(action) {
            r#""observation_id":"7c1e-12","x":4,"y":9,"#
        } else {
            ""
        }
    }

    // --- protocol 12 ----------------------------------------------------------------

    const VERBS: [&str; 6] = [
        "focus",
        "select",
        "toggle",
        "expand",
        "collapse",
        "scroll_to",
    ];

    /// The parse failure for one line, or a panic naming what came back instead.
    fn refused(line: &str) -> ParseFailure {
        parse(line).expect_err(line)
    }

    // The library and the helper read one list each, and they are the same list.
    #[test]
    fn the_action_lists_are_the_librarys() {
        let sorted = |mut list: Vec<String>| {
            list.sort();
            list
        };
        let ours = |list: &[&str]| sorted(list.iter().map(|name| name.to_string()).collect());
        let theirs = |attribute: &str| sorted(crate::roles::elixir_list(attribute));

        assert_eq!(ours(&READ_ONLY_ACTIONS), theirs("@read_only"));
        assert_eq!(ours(&TARGETABLE_ACTIONS), theirs("@targetable"));
        assert_eq!(ours(&ADDRESSED_ACTIONS), theirs("@addressed"));
        assert_eq!(ours(&ELEMENT_ACTIONS), theirs("@element"));
        assert_eq!(ours(&VIEWING_ACTIONS), theirs("@viewing"));
    }

    // Each verb on a reference is input addressed at a control: it names the
    // listing and the control, never a point, may name a window, is stopped by a
    // pause, carries a sequence number and takes a check.
    #[test]
    fn every_verb_on_a_reference_is_input_addressed_at_a_control() {
        for verb in VERBS {
            assert!(addresses_an_element(verb), "{verb}");
            assert!(takes_a_target(verb), "{verb}");
            assert!(barred_by_a_pause(verb), "{verb}");
            assert!(carries_mutation_seq(verb), "{verb}");
            assert!(takes_a_check(verb), "{verb}");

            let named = request(&format!(
                r#"{{"type":"request","request_id":"r1","action":"{verb}",
                   "observation_id":"o-1","element_ref":"e3","on":true,"mutation_seq":1}}"#
            ));
            assert_eq!(named.element_ref.as_deref(), Some("e3"), "{verb}");

            let bare = refused(&format!(
                r#"{{"type":"request","request_id":"r1","action":"{verb}","observation_id":"o-1"}}"#
            ));
            assert_eq!(bare.error, "element_required", "{verb}");

            let both = refused(&format!(
                r#"{{"type":"request","request_id":"r1","action":"{verb}","observation_id":"o-1",
                   "element_ref":"e3","x":4,"y":9}}"#
            ));
            assert_eq!(both.error, "addressing_conflict", "{verb}");

            let unnamed = refused(&format!(
                r#"{{"type":"request","request_id":"r1","action":"{verb}","element_ref":"e3"}}"#
            ));
            assert_eq!(unnamed.error, "observation_required", "{verb}");
        }
    }

    // `wait_for` waits on the tree and sends nothing: read-only, no sequence and no
    // check, and it needs its condition.
    #[test]
    fn wait_for_is_read_only_and_needs_its_condition() {
        assert!(!carries_mutation_seq("wait_for"));
        assert!(!touches_input("wait_for"));
        assert!(takes_a_target("wait_for"));
        assert!(takes_an_observation("wait_for"));

        let waiting = request(
            r#"{"type":"request","request_id":"r1","action":"wait_for","observation_id":"o-1",
               "until":{"kind":"enabled","element_ref":"e7","timeout_ms":2000}}"#,
        );
        let until = waiting.until.expect("its condition");
        assert_eq!(
            until.condition,
            crate::semantic::Condition::Enabled("e7".to_string())
        );
        assert_eq!(until.timeout_ms, 2000);

        let missing = refused(r#"{"type":"request","request_id":"r1","action":"wait_for"}"#);
        assert_eq!(missing.error, "invalid_argument");
        assert!(missing.detail.contains("until"), "{}", missing.detail);

        let bad = refused(
            r#"{"type":"request","request_id":"r1","action":"wait_for","until":{"kind":"flashes"}}"#,
        );
        assert_eq!(bad.error, "invalid_argument");

        let unlisted = refused(
            r#"{"type":"request","request_id":"r1","action":"wait_for",
               "until":{"kind":"enabled","element_ref":"e7"}}"#,
        );
        assert_eq!(unlisted.error, "invalid_argument");
        assert!(
            unlisted.detail.contains("observation_id"),
            "{}",
            unlisted.detail
        );

        let checked = refused(
            r#"{"type":"request","request_id":"r1","action":"wait_for","check":"none",
               "until":{"kind":"menu_open"}}"#,
        );
        assert_eq!(checked.error, "check_unsupported");

        let elsewhere = refused(
            r#"{"type":"request","request_id":"r1","action":"key","chord":"a",
               "until":{"kind":"menu_open"}}"#,
        );
        assert_eq!(
            elsewhere.error, "unknown_field",
            "until rides a check, not an action"
        );
    }

    // `type` types at the focus as before, or into a control by reference beside the
    // listing that named it.
    #[test]
    fn type_takes_a_reference_only_beside_its_listing() {
        let focus = request(r#"{"type":"request","request_id":"r1","action":"type","text":"hi"}"#);
        assert_eq!(focus.element_ref, None);
        assert_eq!(focus.observation_id, None);

        let named = request(
            r#"{"type":"request","request_id":"r1","action":"type","text":"hi",
               "observation_id":"o-1","element_ref":"e2","check":"semantic"}"#,
        );
        assert_eq!(named.element_ref.as_deref(), Some("e2"));
        assert_eq!(named.observation_id.as_deref(), Some("o-1"));
        assert_eq!(named.check, Check::Semantic);

        let unlisted = refused(
            r#"{"type":"request","request_id":"r1","action":"type","text":"hi","element_ref":"e2"}"#,
        );
        assert_eq!(unlisted.error, "observation_required");

        let image = refused(
            r#"{"type":"request","request_id":"r1","action":"type","text":"hi","observation_id":"o-1"}"#,
        );
        assert_eq!(image.error, "unknown_field");

        let both = refused(
            r#"{"type":"request","request_id":"r1","action":"type","text":"hi",
               "observation_id":"o-1","element_ref":"e2","x":4,"y":9}"#,
        );
        assert_eq!(both.error, "addressing_conflict");
    }

    // The object form of a check waits on the tree after the input, on any action
    // that takes a check, in the same request.
    #[test]
    fn a_semantic_check_may_wait_on_the_tree_after_any_input() {
        let saved = request(
            r#"{"type":"request","request_id":"r1","action":"key","chord":"cmd+s","mutation_seq":3,
               "check":{"kind":"semantic","until":{"kind":"appears","role":"dialog"}}}"#,
        );
        assert_eq!(saved.check, Check::Semantic);
        assert!(matches!(
            saved.until.map(|until| until.condition),
            Some(crate::semantic::Condition::Appears { .. })
        ));

        let pressed = request(
            r#"{"type":"request","request_id":"r1","action":"press","observation_id":"o-1",
               "element_ref":"e3","mutation_seq":4,
               "check":{"kind":"semantic","until":{"kind":"disappears","element_ref":"e3"}}}"#,
        );
        assert_eq!(pressed.check, Check::Semantic);
        assert!(pressed.until.is_some());

        for (check, error) in [
            (
                r#"{"kind":"image","until":{"kind":"menu_open"}}"#,
                "check_unsupported",
            ),
            (r#"{"kind":"semantic"}"#, "check_unsupported"),
            (
                r#"{"kind":"semantic","until":{"kind":"menu_open"},"extra":1}"#,
                "check_unsupported",
            ),
            (
                r#"{"kind":"semantic","until":{"kind":"flashes"}}"#,
                "invalid_argument",
            ),
            (
                r#"{"kind":"semantic","until":{"kind":"enabled","element_ref":"e1"}}"#,
                "invalid_argument",
            ),
        ] {
            let line = format!(
                r#"{{"type":"request","request_id":"r1","action":"key","chord":"a","check":{check}}}"#
            );
            assert_eq!(refused(&line).error, error, "{check}");
        }
    }

    // A verb's states, the surfaces open after it, the new effect and a wait's
    // outcome, each spelled as the contract spells it.
    #[test]
    fn a_protocol_twelve_receipt_says_what_its_verb_read_and_what_opened() {
        let waited = Checked {
            kind: Check::Semantic,
            settle: None,
            changed: None,
            until: Some(UntilSeen {
                outcome: UntilOutcome::Met,
                looks: 3,
                waited_ms: 212,
                deadline_cut: false,
                truncated: None,
            }),
        };
        let receipt = Receipt::derive(true, true, Some(waited), Timings::default())
            .noted(InputMethod::Ax, Some(Effect::Changed), Some(false))
            .reported(
                Some(StateChange {
                    already: false,
                    before: Some("off"),
                    after: Some("on"),
                }),
                Some(Surfaces {
                    open: vec![Surface {
                        kind: "dialog",
                        native_kind: "AXSheet".to_string(),
                        label: Some("Clear all items?".to_string()),
                    }],
                    truncated: None,
                }),
            );
        let value = response(&envelope(), "r1", json!({}), Some(receipt));

        assert_eq!(value["receipt"]["effect"], json!("changed"));
        assert_eq!(value["receipt"]["state_before"], json!("off"));
        assert_eq!(value["receipt"]["state_after"], json!("on"));
        assert!(
            value["receipt"].get("already").is_none(),
            "said only when it held"
        );
        assert_eq!(
            value["receipt"]["check"],
            json!({"kind": "semantic", "until": "met", "looks": 3, "waited_ms": 212})
        );
        assert_eq!(
            value["receipt"]["surfaces"],
            json!([{"kind": "dialog", "native_kind": "AXSheet", "label": "Clear all items?"}])
        );
        assert!(
            value["receipt"].get("surfaces_truncated").is_none(),
            "said only of a scan that stopped short"
        );

        let held = Receipt::derive(false, false, None, Timings::default())
            .noted(InputMethod::Ax, Some(Effect::NotObserved), None)
            .reported(
                Some(StateChange {
                    already: true,
                    before: Some("on"),
                    after: Some("on"),
                }),
                None,
            );
        let value = response(&envelope(), "r2", json!({}), Some(held));
        assert_eq!(value["receipt"]["already"], json!(true));
        assert_eq!(value["receipt"]["dispatch"], json!("not_sent"));
        assert!(
            value["receipt"].get("surfaces").is_none(),
            "not looked is absent"
        );

        let none_open = Receipt::derive(true, true, None, Timings::default()).reported(
            None,
            Some(Surfaces {
                open: Vec::new(),
                truncated: None,
            }),
        );
        let value = response(&envelope(), "r3", json!({}), Some(none_open));
        assert_eq!(
            value["receipt"]["surfaces"],
            json!([]),
            "looked, and nothing open"
        );

        let cut = Receipt::derive(true, true, None, Timings::default()).reported(
            None,
            Some(Surfaces {
                open: Vec::new(),
                truncated: Some("time"),
            }),
        );
        let value = response(&envelope(), "r4", json!({}), Some(cut));
        assert_eq!(value["receipt"]["surfaces"], json!([]));
        assert_eq!(
            value["receipt"]["surfaces_truncated"],
            json!("time"),
            "looked, and stopped before it finished"
        );
    }

    // A wait the request's own deadline cut short says so beside its outcome, and
    // one that ran its whole timeout says nothing extra.
    #[test]
    fn a_wait_cut_short_by_the_deadline_says_so() {
        let cut = Checked {
            kind: Check::Semantic,
            settle: None,
            changed: None,
            until: Some(UntilSeen {
                outcome: UntilOutcome::NotMet,
                looks: 4,
                waited_ms: 300,
                deadline_cut: true,
                truncated: None,
            }),
        };
        let receipt = Receipt::derive(true, true, Some(cut), Timings::default());
        let value = response(&envelope(), "r1", json!({}), Some(receipt));

        assert_eq!(
            value["receipt"]["check"],
            json!({"kind": "semantic", "until": "not_met", "looks": 4, "waited_ms": 300,
                   "deadline_cut": true})
        );
    }

    // A wait for an absence that ended unproven says why its last look stopped,
    // beside its outcome, in the walk's own word.
    #[test]
    fn a_wait_whose_last_look_was_cut_says_why() {
        let cut = Checked {
            kind: Check::Semantic,
            settle: None,
            changed: None,
            until: Some(UntilSeen {
                outcome: UntilOutcome::NotMet,
                looks: 2,
                waited_ms: 1_600,
                deadline_cut: false,
                truncated: Some("nodes"),
            }),
        };
        let receipt = Receipt::derive(true, true, Some(cut), Timings::default());
        let value = response(&envelope(), "r1", json!({}), Some(receipt));

        assert_eq!(
            value["receipt"]["check"],
            json!({"kind": "semantic", "until": "not_met", "looks": 2, "waited_ms": 1600,
                   "truncated": "nodes"})
        );
    }
}
