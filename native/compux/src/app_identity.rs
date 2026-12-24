//! Which application owns a window, as its code signature proves it (protocol 13).
//!
//! An application's name is its own text: any process can call itself
//! "Calendar". What a caller can hold a policy to is what the owning process's
//! code signature proves: the bundle id the signature seals, the team that signed
//! it, and whether Apple signed it as its own. All three are read from the
//! PROCESS, by its pid, and only from a signature the system validates against
//! the code that process is running; never from a title, a name or a path.
//!
//! **One seam.** [`Signatures`] answers what one process's signature says, or
//! nothing where it cannot be read or is not valid. The macOS implementation is
//! the only code that touches the Security framework. X11 proves nothing:
//! `_NET_WM_PID` and `WM_CLASS` are properties a client writes on its own window,
//! so [`Unproven`] answers nothing for every process. Above the seam,
//! [`AppIdentity::proved_by`] decides what a signature proves, the same for every
//! platform: only what Apple's anchor or a team Apple vouches for
//! ([`team_requirement`]) backs. [`Reader`] sits there:
//! each distinct process read once, all at the same time, and none waited on
//! past its budget or the request's deadline; a Stop ends the wait. It is tested
//! against [`Scripted`].
//!
//! **Nothing is kept.** A pid is reused, so every request that reports an
//! identity reads it again.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::gate::{Gate, Refusal, CHECKPOINT_MS};

/// How long one request waits for the identities it reports. A read checks the
/// process's code directory on disk against what the kernel holds, a few
/// milliseconds a process; one that has not answered in this long is stuck (a
/// disk that does not answer), and its window is reported with no identity
/// rather than holding the reply.
const READ_BUDGET_MS: u64 = 500;

/// The most reads running at once, across every request. A process is read by
/// one read at a time, so a stuck process holds one thread however many requests
/// list it; this cap is what holds when many processes are stuck at once. A
/// process that finds the cap reached is reported with no identity, unread.
const MAX_RUNNING_READS: usize = 64;

/// The longest bundle or team id taken, in bytes.
const MAX_ID_BYTES: usize = 255;

/// A team id's length: Apple's are ten characters, A–Z and 0–9.
const TEAM_ID_LEN: usize = 10;

/// What a valid code signature says about the process running it, as the OS
/// reads it. Whether that proves who the process is, [`AppIdentity::proved_by`]
/// decides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// The bundle identifier in the Info.plist the signature seals; `None` for
    /// code that is no bundle (a command-line tool).
    pub bundle_id: Option<String>,
    /// The signing team, only where Apple vouches for it ([`team_requirement`]);
    /// `None` for Apple's own code, for an ad-hoc signature, and for any team a
    /// certificate claims that Apple did not issue it to.
    pub team_id: Option<String>,
    /// The code satisfies `anchor apple`: Apple signed it as its own, as it signs
    /// the system's applications. A Mac App Store or Developer ID signature does
    /// not.
    pub apple: bool,
}

/// What a valid code signature proves about the process running it: a
/// [`Signature`] that passed [`AppIdentity::proved_by`], the only way one is made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppIdentity {
    signature: Signature,
}

impl AppIdentity {
    /// The identity a signature proves, or `None` where it proves none.
    ///
    /// Apple's anchor or a team must vouch for it. An ad-hoc signature is valid
    /// and seals whatever bundle id its author typed, so with neither the bundle
    /// id is that author's word and nothing is proved. A [`Signature`] carries a
    /// team only where Apple vouches for it ([`vouched_team`]), so any identity's
    /// bundle id was sealed by Apple or by a team Apple issued a certificate to.
    ///
    /// An id must be one an identifier can be: not empty, at most
    /// [`MAX_ID_BYTES`], and printable ASCII only (no space, newline or control).
    /// The ids are compared by a policy and read in a reply, so one is never
    /// altered to fit, and never sent without the rest: the whole identity is
    /// then unproved.
    pub fn proved_by(signature: Signature) -> Option<AppIdentity> {
        let vouched = signature.apple || signature.team_id.is_some();
        let well_formed = |id: &Option<String>| id.as_deref().is_none_or(identifier);
        (vouched && well_formed(&signature.bundle_id) && well_formed(&signature.team_id))
            .then_some(AppIdentity { signature })
    }
}

fn identifier(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID_BYTES && id.bytes().all(|byte| byte.is_ascii_graphic())
}

/// The code requirement under which Apple vouches for `team_id`, or `None` for
/// an id that is no team id: exactly [`TEAM_ID_LEN`] characters, A–Z and 0–9
/// only, so nothing else ever reaches the requirement language.
///
/// The code must chain to Apple's root (`anchor apple generic`), and its leaf
/// certificate must be either one Apple issued to that team, whose subject OU
/// names it (Developer ID, and Apple's development and distribution
/// certificates), or Apple's own Mac App Store signing certificate (marker
/// 1.2.840.113635.100.6.1.9), which signs the app Apple published under the
/// team id it seals. A certificate anyone can make for themselves, whatever its
/// OU claims, chains to no Apple root; an ad-hoc signature has no certificate
/// at all, so it satisfies neither and needs no check of its own.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn team_requirement(team_id: &str) -> Option<String> {
    let team = team_id.len() == TEAM_ID_LEN
        && team_id
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
    team.then(|| {
        format!(
            "anchor apple generic and (certificate leaf[field.1.2.840.113635.100.6.1.9] or \
             certificate leaf[subject.OU] = \"{team_id}\")"
        )
    })
}

/// The team a signature names, as far as Apple vouches for it: kept where the
/// code satisfies [`team_requirement`], dropped where it does not or the id is no
/// team id, and `None`, nothing proved, where `satisfies` could not say. A failed
/// check is never read as vouched.
///
/// `satisfies` answers whether the code meets a requirement: `Some(false)` for
/// valid code that does not (`errSecCSReqFailed`), `None` for any other failure.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn vouched_team(
    team_id: Option<String>,
    satisfies: impl FnOnce(&str) -> Option<bool>,
) -> Option<Option<String>> {
    let Some(requirement) = team_id.as_deref().and_then(team_requirement) else {
        return Some(None);
    };
    Some(satisfies(&requirement)?.then_some(team_id).flatten())
}

/// The wire's `identity` (PROTOCOL.md §10): all three fields, or `null` where
/// nothing was proved.
pub fn wire(identity: Option<&AppIdentity>) -> Value {
    match identity {
        Some(AppIdentity { signature }) => json!({
            "bundle_id": signature.bundle_id,
            "team_id": signature.team_id,
            "apple": signature.apple,
        }),
        None => Value::Null,
    }
}

/// The OS's word on a process's code signature.
///
/// `Send + Sync` because each read runs on a thread of its own, so a stuck one
/// holds nobody else up.
pub trait Signatures: Send + Sync {
    /// What process `pid`'s signature says, or `None` where it cannot be read or
    /// is not valid. May block on the OS: [`Reader`] bounds it. What it proves is
    /// decided above the seam, the same on every platform.
    fn signature(&self, pid: i32) -> Option<Signature>;
}

/// The identities one request reports, read through [`Signatures`].
pub struct Reader {
    signatures: Arc<dyn Signatures>,
    budget: Duration,
    /// The processes whose read is still running, across every request, a stuck
    /// one among them.
    reading: Arc<Mutex<HashSet<i32>>>,
}

impl Reader {
    pub fn new(signatures: Arc<dyn Signatures>) -> Reader {
        Reader::within(signatures, Duration::from_millis(READ_BUDGET_MS))
    }

    /// A reader that waits at most `budget` for a request's identities.
    pub fn within(signatures: Arc<dyn Signatures>, budget: Duration) -> Reader {
        Reader {
            signatures,
            budget,
            reading: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    /// One process's identity: a bound window's.
    pub fn one(
        &self,
        pid: i32,
        gate: &Gate,
        cutoff_ms: Option<u64>,
    ) -> Result<Option<AppIdentity>, Refusal> {
        Ok(self.each([pid], gate, cutoff_ms)?.remove(&pid).flatten())
    }

    /// Each distinct process's identity, read once, all at the same time. A
    /// process whose read has not answered within the budget, or by the request's
    /// `cutoff_ms` (on the gate's clock), has none; so has one whose earlier read
    /// is still running, or that found [`MAX_RUNNING_READS`] reads running, and
    /// it is not read again. A Stop ends the wait: `Err(Cancelled)`.
    pub fn each(
        &self,
        pids: impl IntoIterator<Item = i32>,
        gate: &Gate,
        cutoff_ms: Option<u64>,
    ) -> Result<HashMap<i32, Option<AppIdentity>>, Refusal> {
        let left = cutoff_ms.map_or(self.budget, |cutoff| {
            Duration::from_millis(cutoff.saturating_sub(gate.now_ms()))
        });
        let deadline = Instant::now() + self.budget.min(left);
        let (sender, answers) = mpsc::channel();
        let mut identities = HashMap::new();

        for pid in pids {
            if identities.insert(pid, None).is_none() {
                self.start(pid, &sender);
            }
        }
        // Every read holds a sender of its own, so the channel says when the last
        // one has answered.
        drop(sender);

        // Waited on in slices no longer than the gate's checkpoint, so a Stop ends
        // this wait as it ends a sleep.
        loop {
            gate.checkpoint()?;
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(identities);
            }
            match answers.recv_timeout(left.min(Duration::from_millis(CHECKPOINT_MS))) {
                Ok((pid, identity)) => {
                    identities.insert(pid, identity);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(identities),
            }
        }
    }

    fn start(&self, pid: i32, answers: &Sender<(i32, Option<AppIdentity>)>) {
        let Some(running) = Running::take(pid, &self.reading, answers) else {
            return;
        };
        let signatures = self.signatures.clone();
        let spawned = thread::Builder::new()
            .name("compux-identity".to_string())
            .spawn(move || {
                let identity = signatures
                    .signature(running.pid)
                    .and_then(AppIdentity::proved_by);
                running.answer(identity);
            });

        // The read that would not start is dropped with its place.
        if let Err(error) = spawned {
            eprintln!("compux: identity: the read of process {pid} would not start: {error}");
        }
    }
}

/// One process's read while it runs: its place among the reads running, given
/// back however the read ends, a panic included.
struct Running {
    pid: i32,
    reading: Arc<Mutex<HashSet<i32>>>,
    answers: Sender<(i32, Option<AppIdentity>)>,
}

impl Running {
    /// A place for a read of `pid`, or none: a read of it is already running, or
    /// [`MAX_RUNNING_READS`] are.
    fn take(
        pid: i32,
        reading: &Arc<Mutex<HashSet<i32>>>,
        answers: &Sender<(i32, Option<AppIdentity>)>,
    ) -> Option<Running> {
        let mut held = locked(reading);
        if held.len() >= MAX_RUNNING_READS || !held.insert(pid) {
            return None;
        }
        Some(Running {
            pid,
            reading: reading.clone(),
            answers: answers.clone(),
        })
    }

    /// Give the place back, then answer: a request that has this answer can read
    /// the process again.
    fn answer(self, identity: Option<AppIdentity>) {
        let (pid, answers) = (self.pid, self.answers.clone());
        drop(self);
        // The receiver is gone only once the request stopped waiting, and then
        // this window was already reported with no identity.
        let _ = answers.send((pid, identity));
    }
}

impl Drop for Running {
    // Before the fields drop, so the place is free by the time the channel says
    // this read is over, even when it panicked.
    fn drop(&mut self) {
        locked(&self.reading).remove(&self.pid);
    }
}

// Nothing panics while holding it (an insert or a remove), so a poisoned set is
// still the right set.
fn locked(reading: &Mutex<HashSet<i32>>) -> MutexGuard<'_, HashSet<i32>> {
    reading.lock().unwrap_or_else(|e| e.into_inner())
}

// --- macOS --------------------------------------------------------------------

/// The real signatures, through the Security framework.
///
/// The process's code is found by its pid (its guest of the kernel) and checked
/// valid DYNAMICALLY: the code directory on disk is checked, Info.plist
/// included, and its hash is compared with the one the kernel loaded the process
/// under, so a binary replaced on disk since the process started is not valid.
/// Every check is told to use no network: the helper makes no network request,
/// and a revocation check that waits on one would hold the reply for seconds.
/// The team the signing information names is reported only once the code also
/// satisfies the requirement under which Apple vouches for it
/// ([`super::team_requirement`]): validity alone accepts a certificate anyone made,
/// whatever team its OU claims.
#[cfg(target_os = "macos")]
pub mod mac {
    use super::{Signature, Signatures};
    use core_foundation::base::{CFType, CFTypeRef, TCFType};
    use core_foundation::dictionary::CFDictionary;
    use core_foundation::number::CFNumber;
    use core_foundation::string::{CFString, CFStringRef};
    use std::ptr;

    type OSStatus = i32;

    /// `kSecCSDefaultFlags`.
    const DEFAULT_FLAGS: u32 = 0;
    /// `kSecCSNoNetworkAccess`.
    const NO_NETWORK: u32 = 1 << 29;
    /// `kSecCSSigningInformation`: the team, beside what is always there.
    const SIGNING_INFORMATION: u32 = 1 << 1;
    /// `errSecCSReqFailed`: valid code that does not satisfy the requirement.
    const REQUIREMENT_FAILED: OSStatus = -67050;
    /// Code Apple signed as its own (the requirement language's `anchor apple`).
    const APPLE: &str = "anchor apple";

    #[link(name = "Security", kind = "framework")]
    extern "C" {
        static kSecGuestAttributePid: CFStringRef;
        static kSecCodeInfoTeamIdentifier: CFStringRef;
        static kSecCodeInfoPList: CFStringRef;
        fn SecCodeCopyGuestWithAttributes(
            host: CFTypeRef,
            attributes: CFTypeRef,
            flags: u32,
            guest: *mut CFTypeRef,
        ) -> OSStatus;
        fn SecCodeCheckValidity(code: CFTypeRef, flags: u32, requirement: CFTypeRef) -> OSStatus;
        fn SecRequirementCreateWithString(
            text: CFStringRef,
            flags: u32,
            requirement: *mut CFTypeRef,
        ) -> OSStatus;
        fn SecCodeCopySigningInformation(
            code: CFTypeRef,
            flags: u32,
            information: *mut CFTypeRef,
        ) -> OSStatus;
    }

    pub struct Real;

    impl Signatures for Real {
        fn signature(&self, pid: i32) -> Option<Signature> {
            unsafe {
                let code = guest(pid)?;
                if SecCodeCheckValidity(code.as_CFTypeRef(), NO_NETWORK, ptr::null()) != 0 {
                    return None;
                }
                let apple = satisfies(&code, APPLE)?;
                let information = signing_information(&code)?;
                let team_id = super::vouched_team(team_id(&information), |requirement| {
                    satisfies(&code, requirement)
                })?;
                Some(Signature {
                    bundle_id: bundle_id(&information),
                    team_id,
                    apple,
                })
            }
        }
    }

    /// The process's code, found by its pid. `None` for a pid no process has.
    unsafe fn guest(pid: i32) -> Option<CFType> {
        let key = CFString::wrap_under_get_rule(kSecGuestAttributePid);
        let attributes =
            CFDictionary::from_CFType_pairs(&[(key.as_CFType(), CFNumber::from(pid).as_CFType())]);
        let mut code: CFTypeRef = ptr::null();
        let status = SecCodeCopyGuestWithAttributes(
            ptr::null(),
            attributes.as_CFTypeRef(),
            DEFAULT_FLAGS,
            &mut code,
        );
        (status == 0 && !code.is_null()).then(|| CFType::wrap_under_create_rule(code))
    }

    /// Whether valid code satisfies a requirement; `None` where the check failed
    /// for another reason, which proves nothing either way.
    unsafe fn satisfies(code: &CFType, requirement: &str) -> Option<bool> {
        let mut compiled: CFTypeRef = ptr::null();
        let text = CFString::new(requirement);
        if SecRequirementCreateWithString(text.as_concrete_TypeRef(), DEFAULT_FLAGS, &mut compiled)
            != 0
            || compiled.is_null()
        {
            return None;
        }
        let compiled = CFType::wrap_under_create_rule(compiled);
        match SecCodeCheckValidity(code.as_CFTypeRef(), NO_NETWORK, compiled.as_CFTypeRef()) {
            0 => Some(true),
            REQUIREMENT_FAILED => Some(false),
            _other => None,
        }
    }

    unsafe fn signing_information(code: &CFType) -> Option<CFDictionary> {
        let mut information: CFTypeRef = ptr::null();
        let status = SecCodeCopySigningInformation(
            code.as_CFTypeRef(),
            SIGNING_INFORMATION,
            &mut information,
        );
        (status == 0 && !information.is_null())
            .then(|| CFType::wrap_under_create_rule(information).downcast_into::<CFDictionary>())
            .flatten()
    }

    unsafe fn team_id(information: &CFDictionary) -> Option<String> {
        text(
            information,
            &CFString::wrap_under_get_rule(kSecCodeInfoTeamIdentifier),
        )
    }

    unsafe fn bundle_id(information: &CFDictionary) -> Option<String> {
        let plist = value(
            information,
            &CFString::wrap_under_get_rule(kSecCodeInfoPList),
        )?
        .downcast_into::<CFDictionary>()?;
        text(&plist, &CFString::new("CFBundleIdentifier"))
    }

    unsafe fn text(dictionary: &CFDictionary, key: &CFString) -> Option<String> {
        value(dictionary, key)?
            .downcast_into::<CFString>()
            .map(|text| text.to_string())
    }

    // A dictionary's value is borrowed (Get rule): retained here, released on drop.
    unsafe fn value(dictionary: &CFDictionary, key: &CFString) -> Option<CFType> {
        dictionary
            .find(key.as_CFTypeRef())
            .map(|value| CFType::wrap_under_get_rule(*value))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        // The one real process a test may read without flaking: this one. A test
        // binary is linker-signed, ad hoc, on Apple silicon (where all code is
        // signed): valid, no bundle, no team, and not Apple's, so it proves no
        // identity. A pid no process has has no signature at all.
        #[cfg(target_arch = "aarch64")]
        #[test]
        fn this_processs_own_signature_is_read_and_proves_nothing() {
            let me = std::process::id() as i32;
            let mine = Real.signature(me);

            assert_eq!(
                mine,
                Some(Signature {
                    bundle_id: None,
                    team_id: None,
                    apple: false,
                })
            );
            assert_eq!(
                mine.and_then(crate::app_identity::AppIdentity::proved_by),
                None,
                "ad hoc"
            );
            assert_eq!(Real.signature(-1), None);
        }

        // The process every Mac runs, signed by Apple as its own: launchd. Apple's
        // anchor vouches for it, with no team, so it proves an identity.
        #[test]
        fn launchd_is_read_as_apples_own() {
            let launchd = Real.signature(1).expect("launchd's signature is read");

            assert!(launchd.apple, "{launchd:?}");
            assert_eq!(launchd.team_id, None, "{launchd:?}");
            assert!(crate::app_identity::AppIdentity::proved_by(launchd).is_some());
        }

        // The team requirement compiles, and code no team signed fails it as unmet,
        // never as an error: launchd, Apple's own, and on Apple silicon this
        // linker-signed test binary, which has no certificate at all.
        #[test]
        fn code_no_team_signed_does_not_meet_a_teams_requirement() {
            let requirement =
                crate::app_identity::team_requirement("A1B2C3D4E5").expect("a team id");
            let mut pids = vec![1];
            if cfg!(target_arch = "aarch64") {
                pids.push(std::process::id() as i32);
            }

            for pid in pids {
                let code = unsafe { guest(pid) }.expect("its code is found");
                assert_eq!(
                    unsafe { satisfies(&code, &requirement) },
                    Some(false),
                    "pid {pid}"
                );
            }
        }
    }
}

#[cfg(target_os = "macos")]
pub use mac::Real;

// --- everywhere else ----------------------------------------------------------

/// The signatures of a build whose window server proves no identity: X11's.
/// `_NET_WM_PID` and `WM_CLASS` say what a client claims about itself, so an
/// identity read from them would be the name again.
#[cfg(not(target_os = "macos"))]
pub struct Unproven;

#[cfg(not(target_os = "macos"))]
impl Signatures for Unproven {
    fn signature(&self, _pid: i32) -> Option<Signature> {
        None
    }
}

// --- the scripted signatures (tests only) -------------------------------------

/// Signatures a test writes down: an answer per process, processes whose read
/// does not return until the test lets it, processes whose read panics, and every
/// process asked.
#[cfg(test)]
pub struct Scripted {
    answers: HashMap<i32, Signature>,
    stuck: Vec<i32>,
    panicking: Vec<i32>,
    released: std::sync::Mutex<bool>,
    release: std::sync::Condvar,
    asked: std::sync::Mutex<Vec<i32>>,
}

#[cfg(test)]
impl Scripted {
    /// Each listed process answers its identity; any other answers none.
    pub fn new(answers: Vec<(i32, Signature)>) -> Arc<Scripted> {
        Scripted::with(answers, Vec::new(), Vec::new())
    }

    /// The same, with the reads of `stuck` waiting until [`Scripted::release`].
    pub fn stuck_on(answers: Vec<(i32, Signature)>, stuck: Vec<i32>) -> Arc<Scripted> {
        Scripted::with(answers, stuck, Vec::new())
    }

    /// The same, with the reads of `panicking` panicking.
    pub fn panics_on(answers: Vec<(i32, Signature)>, panicking: Vec<i32>) -> Arc<Scripted> {
        Scripted::with(answers, Vec::new(), panicking)
    }

    fn with(answers: Vec<(i32, Signature)>, stuck: Vec<i32>, panicking: Vec<i32>) -> Arc<Scripted> {
        Arc::new(Scripted {
            answers: answers.into_iter().collect(),
            stuck,
            panicking,
            released: std::sync::Mutex::new(false),
            release: std::sync::Condvar::new(),
            asked: std::sync::Mutex::new(Vec::new()),
        })
    }

    /// Let every stuck read return, so no test leaves a thread waiting.
    pub fn release(&self) {
        *self.released.lock().unwrap_or_else(|e| e.into_inner()) = true;
        self.release.notify_all();
    }

    /// The processes asked, in the order asked.
    pub fn asked(&self) -> Vec<i32> {
        self.asked.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[cfg(test)]
impl Signatures for Scripted {
    fn signature(&self, pid: i32) -> Option<Signature> {
        self.asked
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(pid);
        if self.panicking.contains(&pid) {
            panic!("the scripted read of process {pid} panics");
        }
        if self.stuck.contains(&pid) {
            let released = self.released.lock().unwrap_or_else(|e| e.into_inner());
            let _released = self
                .release
                .wait_while(released, |released| !*released)
                .unwrap_or_else(|e| e.into_inner());
            return None;
        }
        self.answers.get(&pid).cloned()
    }
}

/// A team's signature, which a test cares about only by its bundle id.
#[cfg(test)]
pub fn signed(bundle_id: &str) -> Signature {
    Signature {
        bundle_id: Some(bundle_id.to_string()),
        team_id: Some("A1B2C3D4E5".to_string()),
        apple: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Long enough that a read that answers at once is never cut short on a busy
    /// machine; a test that waits it out is one about a read that never answers.
    const ARRIVAL: Duration = Duration::from_secs(10);

    /// Short, because the read it bounds never answers: the wait is the test.
    const STUCK: Duration = Duration::from_millis(20);

    fn gate() -> Gate {
        Gate::new(
            "boot-test".to_string(),
            Arc::new(crate::gate::SystemClock::new()),
        )
    }

    fn signature(bundle_id: Option<&str>, team_id: Option<&str>, apple: bool) -> Signature {
        Signature {
            bundle_id: bundle_id.map(str::to_string),
            team_id: team_id.map(str::to_string),
            apple,
        }
    }

    /// The identity a team's signature of this bundle id proves.
    fn proved(bundle_id: &str) -> Option<AppIdentity> {
        AppIdentity::proved_by(signed(bundle_id))
    }

    // Each process once, however many of its windows are listed, and each its own
    // answer: one with no valid signature has none.
    #[test]
    fn each_distinct_process_is_read_once_and_answers_its_own() {
        let scripted = Scripted::new(vec![
            (100, signed("com.example.notes")),
            (200, signed("com.example.mail")),
        ]);
        let reader = Reader::within(scripted.clone(), ARRIVAL);

        let identities = reader
            .each([100, 200, 100, 300, 200], &gate(), None)
            .expect("nothing stopped it");

        assert_eq!(identities.len(), 3);
        assert_eq!(identities[&100], proved("com.example.notes"));
        assert_eq!(identities[&200], proved("com.example.mail"));
        assert_eq!(identities[&300], None, "no valid signature");
        let mut asked = scripted.asked();
        asked.sort_unstable();
        assert_eq!(asked, vec![100, 200, 300]);
    }

    // A read that does not come back costs its own process an identity, and holds
    // the request no longer than the budget.
    #[test]
    fn a_read_that_never_returns_has_no_identity_once_the_budget_is_spent() {
        let scripted = Scripted::stuck_on(vec![(7, signed("com.example.stuck"))], vec![7]);
        let reader = Reader::within(scripted.clone(), STUCK);

        assert_eq!(reader.one(7, &gate(), None), Ok(None));

        scripted.release();
    }

    // The request's own deadline ends the wait however much of the budget is left.
    #[test]
    fn a_wait_for_identities_ends_at_the_requests_deadline() {
        let scripted = Scripted::stuck_on(Vec::new(), vec![7]);
        let reader = Reader::within(scripted.clone(), ARRIVAL);
        let gate = gate();
        let started = Instant::now();

        assert_eq!(reader.one(7, &gate, Some(gate.now_ms() + 20)), Ok(None));
        assert!(started.elapsed() < ARRIVAL, "it waited out the budget");

        scripted.release();
    }

    // A Stop during the wait ends it, as it ends a sleep: refused, never answered
    // once the read comes back.
    #[test]
    fn a_stop_ends_the_wait_for_identities() {
        let scripted = Scripted::stuck_on(Vec::new(), vec![7]);
        let reader = Reader::within(scripted.clone(), ARRIVAL);
        let gate = gate();
        let stopper = {
            let (gate, scripted) = (gate.clone(), scripted.clone());
            thread::spawn(move || {
                let asked = Instant::now() + ARRIVAL;
                while !scripted.asked().contains(&7) && Instant::now() < asked {
                    thread::sleep(Duration::from_millis(1));
                }
                gate.control(crate::wire::ControlAction::Pause, None);
            })
        };

        assert_eq!(reader.one(7, &gate, None), Err(Refusal::Cancelled));

        stopper.join().expect("the stop was sent");
        scripted.release();
    }

    // A process whose read never returns is read once while that read runs: every
    // later request answers it with no identity and starts nothing, so however many
    // requests list it, the other processes are still read.
    #[test]
    fn a_stuck_process_is_read_once_and_never_costs_another_its_identity() {
        let scripted = Scripted::stuck_on(vec![(8, signed("com.example.fine"))], vec![7]);
        let reader = Reader::within(scripted.clone(), ARRIVAL);
        let gate = gate();

        for _ in 0..=MAX_RUNNING_READS {
            assert_eq!(reader.one(7, &gate, Some(gate.now_ms() + 20)), Ok(None));
        }
        assert_eq!(reader.one(8, &gate, None), Ok(proved("com.example.fine")));
        let sevens = scripted.asked().iter().filter(|pid| **pid == 7).count();
        assert_eq!(sevens, 1, "{:?}", scripted.asked());

        scripted.release();
    }

    // A read that panics gives its place back as it unwinds, so panics never fill
    // the reads running.
    #[test]
    fn a_read_that_panics_gives_its_place_back() {
        let scripted = Scripted::panics_on(vec![(8, signed("com.example.fine"))], vec![9]);
        let reader = Reader::within(scripted.clone(), ARRIVAL);
        let gate = gate();

        for _ in 0..MAX_RUNNING_READS {
            assert_eq!(reader.one(9, &gate, None), Ok(None));
        }
        assert_eq!(reader.one(8, &gate, None), Ok(proved("com.example.fine")));
        assert_eq!(scripted.asked().len(), MAX_RUNNING_READS + 1);
    }

    // Stuck reads keep their threads, so as many stuck processes as the cap hold
    // every place: past it a process is reported with no identity, and nothing is
    // asked of the OS for it.
    #[test]
    fn stuck_reads_hold_at_most_the_cap_and_a_read_past_it_is_never_started() {
        let stuck: Vec<i32> = (1..=MAX_RUNNING_READS as i32).collect();
        let scripted = Scripted::stuck_on(vec![(100, signed("com.example.fine"))], stuck.clone());
        let reader = Reader::within(scripted.clone(), STUCK);

        let identities = reader
            .each(stuck, &gate(), None)
            .expect("nothing stopped it");
        assert!(identities.values().all(Option::is_none));
        assert_eq!(
            reader.one(100, &gate(), None),
            Ok(None),
            "the cap is reached"
        );
        assert!(!scripted.asked().contains(&100), "{:?}", scripted.asked());

        scripted.release();
    }

    // An id is compared by a policy and read in a reply: one no identifier could be
    // proves nothing, and takes the whole identity with it.
    #[test]
    fn an_id_no_identifier_could_be_leaves_no_identity() {
        let proves = |bundle_id: &str, team_id: &str| {
            AppIdentity::proved_by(signature(Some(bundle_id), Some(team_id), false)).is_some()
        };

        assert!(proves("com.example.x_y-z", "A1B2C3D4E5"));
        for bad in [
            "",
            "com.example\nforged",
            "com example",
            "com.\u{1b}x",
            "com.é",
        ] {
            assert!(!proves(bad, "A1B2C3D4E5"), "{bad:?}");
            assert!(!proves("com.example", bad), "team {bad:?}");
        }
        assert!(!proves(&"a".repeat(MAX_ID_BYTES + 1), "A1B2C3D4E5"));
        assert!(proves(&"a".repeat(MAX_ID_BYTES), "A1B2C3D4E5"));
    }

    // An ad-hoc signature is valid and seals whatever bundle id its author typed.
    // Only Apple's anchor or a team vouches for one, so with neither nothing is
    // proved, and any identity's bundle id was sealed by Apple or by a team.
    #[test]
    fn a_signature_neither_apple_nor_a_team_vouches_for_proves_nothing() {
        let calendar = Some("com.apple.iCal");

        assert_eq!(
            AppIdentity::proved_by(signature(calendar, None, false)),
            None
        );
        assert_eq!(AppIdentity::proved_by(signature(None, None, false)), None);
        assert!(AppIdentity::proved_by(signature(calendar, None, true)).is_some());
        assert!(AppIdentity::proved_by(signature(None, Some("A1B2C3D4E5"), false)).is_some());
    }

    // The rule holds above the seam, for whatever reads the signatures: an ad-hoc
    // one a reader is handed is reported as no identity.
    #[test]
    fn an_ad_hoc_signature_is_read_as_no_identity() {
        let ad_hoc = signature(Some("com.apple.iCal"), None, false);
        let scripted = Scripted::new(vec![(7, ad_hoc), (8, signed("com.example.notes"))]);
        let reader = Reader::within(scripted, ARRIVAL);

        let identities = reader
            .each([7, 8], &gate(), None)
            .expect("nothing stopped it");

        assert_eq!(identities[&7], None);
        assert_eq!(identities[&8], proved("com.example.notes"));
    }

    // Only a team id reaches the requirement language: ten characters, A-Z and
    // 0-9. Anything that could close the quote or start another clause is
    // refused, and a team id is quoted exactly as read.
    #[test]
    fn only_a_team_id_reaches_the_requirement_language() {
        assert_eq!(
            team_requirement("EQHXZ8M8AV").as_deref(),
            Some(
                "anchor apple generic and (certificate leaf[field.1.2.840.113635.100.6.1.9] \
                 or certificate leaf[subject.OU] = \"EQHXZ8M8AV\")"
            )
        );
        for refused in [
            "",
            "EQHXZ8M8A",
            "EQHXZ8M8AVX",
            "eqhxz8m8av",
            "EQHXZ8M8A\"",
            "EQHXZ8 8AV",
            "EQHXZ8\\8AV",
            "EQHXZ8M8\u{c9}",
            "\") or tr",
        ] {
            assert_eq!(team_requirement(refused), None, "{refused:?}");
        }
    }

    // A team is kept only where the code meets Apple's requirement for it, and
    // dropped where it does not or the id is no team id (the requirement is then
    // never asked); where the check could not say, nothing is proved. A
    // signature whose team was dropped proves nothing.
    #[test]
    fn a_team_apple_does_not_vouch_for_proves_nothing() {
        let team = || Some("A1B2C3D4E5".to_string());
        let never = |_: &str| -> Option<bool> { panic!("no team id, so nothing is asked") };

        assert_eq!(vouched_team(team(), |_| Some(true)), Some(team()));
        assert_eq!(vouched_team(team(), |_| Some(false)), Some(None));
        assert_eq!(vouched_team(team(), |_| None), None, "never vouched");
        assert_eq!(vouched_team(None, never), Some(None));
        assert_eq!(
            vouched_team(Some("A1B2C3D4E\"".to_string()), never),
            Some(None)
        );

        let unmet = vouched_team(team(), |requirement| {
            assert!(requirement.ends_with("= \"A1B2C3D4E5\")"), "{requirement}");
            Some(false)
        });
        let claimed = Signature {
            bundle_id: Some("com.example.notes".to_string()),
            team_id: unmet.flatten(),
            apple: false,
        };
        assert_eq!(AppIdentity::proved_by(claimed), None);
    }

    #[test]
    fn the_wire_names_all_three_fields_or_null() {
        let calendar = AppIdentity::proved_by(signature(Some("com.apple.iCal"), None, true));

        assert_eq!(
            wire(calendar.as_ref()),
            json!({ "bundle_id": "com.apple.iCal", "team_id": null, "apple": true })
        );
        assert_eq!(wire(None), Value::Null);
    }
}
