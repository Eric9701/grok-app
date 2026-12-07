//! Keep the machine from idle-sleeping while a local task is actually running.
//!
//! The screen may still turn off. Closing the lid is not covered. A terminal
//! CLI started outside this app does not take the lock.

use std::collections::HashMap;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use parking_lot::Mutex;

use crate::session_fsm::SessionState;

fn gate() -> &'static Mutex<Gate<PlatformLock>> {
    static GATE: OnceLock<Mutex<Gate<PlatformLock>>> = OnceLock::new();
    GATE.get_or_init(|| {
        Mutex::new(Gate {
            sessions: 0,
            extras: HashMap::new(),
            enabled: true,
            held: false,
            platform: PlatformLock::new(),
        })
    })
}
#[cfg(any(target_os = "macos", target_os = "linux"))]
static MISSING_LOGGED: AtomicBool = AtomicBool::new(false);

/// Streaming, and not paused for a plan or ask-user prompt.
/// `AwaitingPermission` is its own state and does not hold.
pub fn session_holds_wake(state: SessionState, waiting_on_user: bool) -> bool {
    state == SessionState::Streaming && !waiting_on_user
}

/// Replace the session contribution. Fleet holds are left alone.
pub fn sync_sessions(streaming: u32) {
    let mut gate = gate().lock();
    if gate.sessions == streaming && gate.held == gate.want() {
        return;
    }
    gate.sessions = streaming;
    gate.reconcile();
}

/// One extra hold, reference-counted by `reason` (`fleet-local`).
pub fn retain(reason: &str) {
    let mut gate = gate().lock();
    *gate.extras.entry(reason.to_string()).or_insert(0) += 1;
    gate.reconcile();
}

/// Drop one hold for `reason`. Extra releases are ignored.
pub fn release(reason: &str) {
    let mut gate = gate().lock();
    let gone = match gate.extras.get_mut(reason) {
        Some(n) if *n > 1 => {
            *n -= 1;
            false
        }
        Some(_) => true,
        None => false,
    };
    if gone {
        gate.extras.remove(reason);
    }
    gate.reconcile();
}

/// Apply the settings switch without clearing holds.
pub fn set_enabled(enabled: bool) {
    let mut gate = gate().lock();
    if gate.enabled == enabled && gate.held == gate.want() {
        gate.enabled = enabled;
        return;
    }
    gate.enabled = enabled;
    gate.reconcile();
}

/// Drop every hold. Used on process exit.
pub fn clear() {
    let mut gate = gate().lock();
    gate.sessions = 0;
    gate.extras.clear();
    gate.reconcile();
}

/// Holds until dropped. One `Drop` releases one `retain`.
pub struct WakeHold(&'static str);

impl Drop for WakeHold {
    fn drop(&mut self) {
        release(self.0);
    }
}

pub fn retain_hold(reason: &'static str) -> WakeHold {
    retain(reason);
    WakeHold(reason)
}

struct Gate<P: Platform> {
    sessions: u32,
    extras: HashMap<String, u32>,
    enabled: bool,
    held: bool,
    platform: P,
}

impl<P: Platform> Gate<P> {
    fn want(&self) -> bool {
        self.enabled && (self.sessions > 0 || self.extras.values().any(|n| *n > 0))
    }

    fn reconcile(&mut self) {
        let want = self.want();
        if want == self.held {
            return;
        }
        if want {
            if self.platform.acquire() {
                self.held = true;
            }
        } else {
            self.platform.release();
            self.held = false;
        }
    }
}

trait Platform {
    fn acquire(&mut self) -> bool;
    fn release(&mut self);
}

struct PlatformLock {
    #[cfg(windows)]
    keeper: Option<WinKeeper>,
    #[cfg(target_os = "macos")]
    assertion: u32,
    #[cfg(target_os = "linux")]
    child: Option<std::process::Child>,
}

impl PlatformLock {
    const fn new() -> Self {
        Self {
            #[cfg(windows)]
            keeper: None,
            #[cfg(target_os = "macos")]
            assertion: 0,
            #[cfg(target_os = "linux")]
            child: None,
        }
    }
}

impl Platform for PlatformLock {
    fn acquire(&mut self) -> bool {
        #[cfg(windows)]
        {
            if self.keeper.is_some() {
                return true;
            }
            match WinKeeper::start() {
                Some(keeper) => {
                    self.keeper = Some(keeper);
                    true
                }
                None => false,
            }
        }
        #[cfg(target_os = "macos")]
        {
            if self.assertion != 0 {
                return true;
            }
            match macos_assert() {
                Some(id) => {
                    self.assertion = id;
                    true
                }
                None => false,
            }
        }
        #[cfg(target_os = "linux")]
        {
            if linux_child_alive(&mut self.child) {
                return true;
            }
            match linux_inhibit() {
                Some(child) => {
                    self.child = Some(child);
                    true
                }
                None => false,
            }
        }
        #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
        {
            let _ = self;
            false
        }
    }

    fn release(&mut self) {
        #[cfg(windows)]
        {
            if let Some(keeper) = self.keeper.take() {
                keeper.stop();
            }
        }
        #[cfg(target_os = "macos")]
        {
            if self.assertion != 0 {
                macos_release(self.assertion);
                self.assertion = 0;
            }
        }
        #[cfg(target_os = "linux")]
        {
            if let Some(mut child) = self.child.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
}

#[cfg(windows)]
struct WinKeeper {
    stop: std::sync::mpsc::Sender<()>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(windows)]
impl WinKeeper {
    fn start() -> Option<Self> {
        let (stop, rx) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("wake-lock".into())
            .spawn(move || {
                // The execution state belongs to this thread and dies with it.
                unsafe {
                    use windows::Win32::System::Power::{
                        SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
                    };
                    let _ = SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
                }
                let _ = rx.recv();
                unsafe {
                    use windows::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS};
                    let _ = SetThreadExecutionState(ES_CONTINUOUS);
                }
            })
            .ok()?;
        Some(Self {
            stop,
            thread: Some(thread),
        })
    }

    fn stop(mut self) {
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(target_os = "macos")]
fn macos_assert() -> Option<u32> {
    use std::ffi::{c_char, c_void, CString};
    const UTF8: u32 = 0x0800_0100;
    const LEVEL_ON: u32 = 255;

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            cstr: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPMAssertionCreateWithName(
            assertion_type: *const c_void,
            assertion_level: u32,
            assertion_name: *const c_void,
            assertion_id: *mut u32,
        ) -> i32;
        fn IOPMAssertionRelease(assertion_id: u32) -> i32;
    }

    fn cf(text: &str) -> Option<*const c_void> {
        let c = CString::new(text).ok()?;
        let s = unsafe { CFStringCreateWithCString(std::ptr::null(), c.as_ptr(), UTF8) };
        if s.is_null() {
            None
        } else {
            Some(s)
        }
    }

    let kind = cf("NoIdleSleep")?;
    let name = match cf("AtlasBuddy") {
        Some(name) => name,
        None => {
            unsafe { CFRelease(kind) };
            return None;
        }
    };
    let mut id = 0u32;
    let rc = unsafe { IOPMAssertionCreateWithName(kind, LEVEL_ON, name, &mut id) };
    unsafe {
        CFRelease(kind);
        CFRelease(name);
    }
    if rc == 0 && id != 0 {
        Some(id)
    } else {
        if id != 0 {
            unsafe { IOPMAssertionRelease(id) };
        }
        log_once("macOS idle-sleep assertion was refused");
        None
    }
}

#[cfg(target_os = "macos")]
fn macos_release(id: u32) {
    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOPMAssertionRelease(assertion_id: u32) -> i32;
    }
    unsafe {
        let _ = IOPMAssertionRelease(id);
    }
}

#[cfg(target_os = "linux")]
fn linux_inhibit() -> Option<std::process::Child> {
    let child = std::process::Command::new("systemd-inhibit")
        .args([
            "--what=sleep",
            "--who=AtlasBuddy",
            "--why=Agent task is running",
            "--mode=block",
            "tail",
            "-f",
            "/dev/null",
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match child {
        Ok(child) => Some(child),
        Err(err) => {
            log_once(&format!("systemd-inhibit unavailable: {err}"));
            None
        }
    }
}

#[cfg(target_os = "linux")]
fn linux_child_alive(child: &mut Option<std::process::Child>) -> bool {
    let Some(proc) = child.as_mut() else {
        return false;
    };
    match proc.try_wait() {
        Ok(None) => true,
        _ => {
            *child = None;
            false
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn log_once(message: &str) {
    if !MISSING_LOGGED.swap(true, Ordering::Relaxed) {
        tracing::warn!(target: "wake_lock", "{message}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        acquires: u32,
        releases: u32,
        fail: bool,
    }

    impl Platform for Fake {
        fn acquire(&mut self) -> bool {
            self.acquires += 1;
            !self.fail
        }
        fn release(&mut self) {
            self.releases += 1;
        }
    }

    fn gate(fail: bool) -> Gate<Fake> {
        Gate {
            sessions: 0,
            extras: HashMap::new(),
            enabled: true,
            held: false,
            platform: Fake {
                acquires: 0,
                releases: 0,
                fail,
            },
        }
    }

    fn bump(gate: &mut Gate<Fake>, reason: &str) {
        *gate.extras.entry(reason.to_string()).or_insert(0) += 1;
        gate.reconcile();
    }

    fn drop_one(gate: &mut Gate<Fake>, reason: &str) {
        let gone = match gate.extras.get_mut(reason) {
            Some(n) if *n > 1 => {
                *n -= 1;
                false
            }
            Some(_) => true,
            None => false,
        };
        if gone {
            gate.extras.remove(reason);
        }
        gate.reconcile();
    }

    #[test]
    fn overlapping_holds_release_only_at_zero() {
        let mut g = gate(false);
        g.sessions = 1;
        g.reconcile();
        bump(&mut g, "fleet-local");
        assert_eq!(g.platform.acquires, 1);
        assert!(g.held);
        g.sessions = 0;
        g.reconcile();
        assert_eq!(g.platform.releases, 0);
        assert!(g.held);
        drop_one(&mut g, "fleet-local");
        assert_eq!(g.platform.releases, 1);
        assert!(!g.held);
    }

    #[test]
    fn disabled_switch_does_not_acquire() {
        let mut g = gate(false);
        g.enabled = false;
        g.sessions = 2;
        g.reconcile();
        assert_eq!(g.platform.acquires, 0);
        assert!(!g.held);
        g.enabled = true;
        g.reconcile();
        assert_eq!(g.platform.acquires, 1);
        assert!(g.held);
    }

    #[test]
    fn failed_acquire_is_not_marked_held() {
        let mut g = gate(true);
        g.sessions = 1;
        g.reconcile();
        assert_eq!(g.platform.acquires, 1);
        assert!(!g.held);
    }

    #[test]
    fn only_streaming_without_a_user_wait_holds() {
        let states = [
            (SessionState::Streaming, false, true),
            (SessionState::Streaming, true, false),
            (SessionState::AwaitingPermission, false, false),
            (SessionState::Ready, false, false),
            (SessionState::Connecting, false, false),
            (SessionState::Idle, false, false),
            (SessionState::Disconnected, false, false),
        ];
        for (state, waiting, want) in states {
            assert_eq!(session_holds_wake(state, waiting), want, "{state:?}");
        }
        // Focused chat waiting on permission, background chat still streaming.
        let count = [
            session_holds_wake(SessionState::AwaitingPermission, false),
            session_holds_wake(SessionState::Streaming, false),
        ]
        .into_iter()
        .filter(|hold| *hold)
        .count();
        assert_eq!(count, 1);
    }
}
