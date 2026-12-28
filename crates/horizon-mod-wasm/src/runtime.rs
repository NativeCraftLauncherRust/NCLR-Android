//! Sandboxed core-wasm transport. One lock, memory and poison flag per dependency group.
//! Ordinary refusals leave the group running. Faults, native unwinds and a failed
//! prepared release poison it, since the guest may still own retained state.
//! The preallocated call path adds an Arc increment/decrement per call, without
//! allocating on success. Diagnostic keys are built and checked only on refusal.
#[cfg(all(test, feature = "test-copy-probe"))]
#[path = "equip_scope_tests.rs"]
mod equip_scope_tests;
#[cfg(test)]
#[path = "runtime_tests.rs"]
mod runtime_tests;
#[cfg(test)]
#[path = "threads_tests.rs"]
mod threads_tests;
use crate::{
    Refusal,
    boundary::{Cx, Frame, serve},
    link::{Group, Member},
};
use mod_api::{
    HookId,
    wire::{Id, Reader, WireError, Writer},
};
use std::{
    cell::Cell,
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use wasmtime::{
    AsContextMut, Caller, Engine, Extern, Func, Memory, Store, StoreContextMut, TypedFunc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallClass {
    Load,
    Hook,
    Worker,
    Callback,
}

/// A group's linear memory when none of its mods declares one (`wasm_memory_mib`): 2 GiB.
pub(crate) const DEFAULT_GROUP_MEMORY_MIB: u32 = 2048;
/// What the host copies of a guest's log line, length prefix included: the rest is dropped, so a
/// guest cannot make the host copy and log its whole memory.
const MAX_LOG_INPUT: usize = 4 + 4096;
/// The function table's ceiling: references, a pointer each.
const TABLE_ELEMENTS: usize = 1 << 20;

/// A group's ceilings. The memory limit is a ceiling, not committed memory: past it, or past what
/// the system gives, `memory.grow` answers -1 inside the guest and the call goes on.
pub(crate) struct Limits {
    /// The group's mods, for the log.
    group: Arc<str>,
    memory: usize,
    /// The size the last allowed `memory.grow` asked for, until the system grants or refuses it.
    allowed_growth: usize,
    /// The size the last refused `memory.grow` asked for, and whether the system (not the limit)
    /// refused it, for the reason of a call that then failed.
    refused_growth: Option<(usize, bool)>,
    /// Whether the log already named this group's limit, so a guest at its limit logs once.
    warned: bool,
    /// The group's budget for one non-load call, in epoch ticks (about 1 ms each);
    /// 0 keeps the engine default.
    call_budget_ms: u64,
}
impl Limits {
    #[cfg(test)]
    pub(crate) fn new(group: Arc<str>, memory_mib: u32) -> Self {
        Self::with_call_budget(group, memory_mib, 0)
    }
    pub(crate) fn with_call_budget(group: Arc<str>, memory_mib: u32, call_budget_ms: u64) -> Self {
        Self {
            group,
            memory: usize::try_from(u64::from(memory_mib) << 20).unwrap_or(usize::MAX),
            allowed_growth: 0,
            refused_growth: None,
            warned: false,
            call_budget_ms,
        }
    }
}
impl wasmtime::ResourceLimiter for Limits {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        if desired <= self.memory && maximum.is_none_or(|maximum| desired <= maximum) {
            self.allowed_growth = desired;
            return Ok(true);
        }
        self.refused_growth = Some((desired, false));
        if !std::mem::replace(&mut self.warned, true) {
            log::warn!(
                "wasm group {}: memory.grow to {} MiB refused at the group's limit of {} MiB",
                self.group,
                desired >> 20,
                self.memory >> 20
            );
        }
        Ok(false)
    }
    fn memory_grow_failed(&mut self, error: wasmtime::Error) -> wasmtime::Result<()> {
        self.refused_growth = Some((self.allowed_growth, true));
        log::warn!(
            "wasm group {}: the system refused memory.grow below the group's limit of {} MiB: {error:#}",
            self.group,
            self.memory >> 20
        );
        Ok(())
    }
    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(desired <= TABLE_ELEMENTS && maximum.is_none_or(|maximum| desired <= maximum))
    }
}

pub(crate) struct State {
    limits: Limits,
    cx: Box<Cx>,
    memory: Option<Memory>,
    replies: Vec<Writer>,
    inputs: Vec<Writer>,
    outputs: Vec<Vec<u8>>,
    imports: Vec<Vec<u8>>,
    depth: usize,
    path: Vec<(Arc<str>, u32)>,
    refusals: std::collections::HashSet<String>,
    epoch_budget: u64,
    /// Per-module test override for non-load calls. Unit tests that need a tiny budget set this
    /// on their own module rather than the process-wide `CALL_BUDGET`, where `with_load_budget`
    /// and a concurrent test could see each other's setting.
    call_budget_override: Option<u64>,
    group: usize,
    lending: Arc<AtomicUsize>,
}
// SAFETY: frames contain borrowed native objects only while the group mutex is held.
// They are pushed and popped synchronously on that thread; callbacks borrow the same
// locked store through a thread-local loan. The module pointer borrows call()'s self
// under the same scope. Between threads the frame stack is empty and module is null.
unsafe impl Send for State {}
impl State {
    pub(crate) fn new(limits: Limits) -> Self {
        Self {
            limits,
            cx: Box::default(),
            memory: None,
            replies: Vec::new(),
            inputs: Vec::new(),
            outputs: Vec::new(),
            imports: Vec::new(),
            depth: 0,
            path: Vec::with_capacity(64),
            refusals: Default::default(),
            epoch_budget: 0,
            call_budget_override: None,
            group: 0,
            lending: Arc::default(),
        }
    }
}

/// Explicit engine settings; the remaining defaults are covered by Wasmtime compatibility.
pub(crate) const ENGINE_CONFIG: (&str, bool) = ("epoch_interruption", true);

/// Wasm threads stay off: Wasmtime's `threads` feature is compiled in, which turns the proposal on
/// by default, but no mod may define or import shared memory or run an atomic instruction. Pulley
/// has no shared memory either way.
pub(crate) const THREADS: [(&str, bool); 2] = [("wasm_threads", false), ("shared_memory", false)];

/// Every engine that compiles or runs mod code, tests included, takes [`THREADS`] from here.
pub(crate) fn without_threads(config: &mut wasmtime::Config) -> &mut wasmtime::Config {
    config
        .wasm_threads(THREADS[0].1)
        .shared_memory(THREADS[1].1)
}

/// Wasmtime's other defaults with [`THREADS`]: for tests that need no epoch deadlines.
#[cfg(test)]
pub(crate) fn test_engine() -> Engine {
    Engine::new(without_threads(&mut wasmtime::Config::new())).unwrap()
}

/// The settings of the engine mods run on, without its epoch ticker.
pub(crate) fn engine_config() -> wasmtime::Config {
    let mut config = wasmtime::Config::new();
    // iOS forbids JIT code pages. Pulley is Wasmtime's portable interpreter and
    // needs no executable memory, so the same modules run on device.
    #[cfg(any(target_os = "ios", target_os = "android", feature = "release-verifier"))]
    config
        .target("pulley64")
        .expect("wasmtime supports the pulley64 interpreter target");
    #[cfg(any(target_os = "ios", target_os = "android", feature = "release-verifier"))]
    config.parallel_compilation(false);
    // Wasmtime reserves 4 GiB of address space per linear memory by default, a 32 MiB
    // guard on each side of it, and 2 GiB more when growth relocates it. iOS caps how
    // much a process may map, so a second wasm group refuses to instantiate with
    // `mmap failed to reserve 0x100000000 bytes: Cannot allocate memory (os error 12)`.
    // Reserve nothing up front: the group's declared maximum (wasm-memory.patch) stays
    // the only limit, and memory grows by relocating. Pulley bounds-checks every access
    // anyway, so the guard regions buy nothing here.
    #[cfg(any(target_os = "ios", target_os = "android", feature = "release-verifier"))]
    config
        .memory_reservation(0)
        .memory_reservation_for_growth(0)
        .memory_guard_size(0)
        .guard_before_linear_memory(false);
    without_threads(&mut config);
    config.epoch_interruption(ENGINE_CONFIG.1);
    config.max_wasm_stack(horizon_guest_stack::guest_bytes());
    // Wasmtime validates this bound even for synchronous engines. No async
    // support or fiber execution is enabled by setting its size.
    config.async_stack_size(horizon_guest_stack::thread_bytes());
    config
}

// Register once at engine creation. Only group construction performs a lookup.
#[derive(Default)]
struct EpochClock {
    active: AtomicUsize,
    parked: AtomicBool,
    ticker: std::sync::OnceLock<std::thread::Thread>,
}

type EngineMatch = Box<dyn Fn(&Engine) -> bool + Send + Sync>;
static CLOCKS: Mutex<Vec<(EngineMatch, Weak<EpochClock>)>> = Mutex::new(Vec::new());

fn clock_for(engine: &Engine) -> Option<Arc<EpochClock>> {
    if !cfg!(target_os = "ios") { return None; }
    CLOCKS.lock().unwrap_or_else(|e| e.into_inner()).iter()
        .find(|(matches, _)| matches(engine))
        .and_then(|(_, clock)| clock.upgrade())
}

struct GuestActivity<'a>(&'a EpochClock);
impl EpochClock {
    fn begin(&self) -> GuestActivity<'_> {
        if self.active.fetch_add(1, Ordering::SeqCst) == 0
            && self.parked.load(Ordering::SeqCst)
            && let Some(ticker) = self.ticker.get()
        {
            ticker.unpark();
        }
        GuestActivity(self)
    }

    fn wait(&self) {
        self.parked.store(true, Ordering::SeqCst);
        // Registration before this recheck pairs with begin. An early unpark
        // leaves a token, so a guest cannot sleep through a missed wake.
        if self.active.load(Ordering::SeqCst) == 0 {
            std::thread::park_timeout(Duration::from_secs(1));
        }
        self.parked.store(false, Ordering::SeqCst);
    }
}
impl Drop for GuestActivity<'_> {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::SeqCst);
    }
}

#[test]
fn epoch_wakes_only_its_owner() {
    let clock = EpochClock::default();
    let other = EpochClock::default();
    std::thread::scope(|s| {
        let worker = s.spawn(|| {
            clock.ticker.set(std::thread::current()).unwrap();
            while clock.active.load(Ordering::SeqCst) == 0 { clock.wait(); }
        });
        while !clock.parked.load(Ordering::SeqCst) { std::thread::yield_now(); }
        let _active = clock.begin();
        assert_eq!(other.active.load(Ordering::SeqCst), 0);
        worker.join().unwrap();
    });
    assert_eq!(clock.active.load(Ordering::SeqCst), 0);
}

pub(crate) fn engine() -> wasmtime::Result<Engine> {
    let config = engine_config();
    let engine = Engine::new(&config)?;
    let clock = Arc::new(EpochClock::default());
    if cfg!(target_os = "ios") {
        let weak = engine.weak();
        let mut clocks = CLOCKS.lock().unwrap_or_else(|e| e.into_inner());
        clocks.retain(|(_, c)| c.strong_count() != 0);
        clocks.push((Box::new(move |candidate| {
            weak.upgrade().is_some_and(|e| Engine::same(&e, candidate))
        }), Arc::downgrade(&clock)));
    }
    let weak = engine.weak();
    std::thread::Builder::new()
        .name("wasm epoch".into())
        .spawn(move || {
            let _ = clock.ticker.set(std::thread::current());
            let mut idle = 0u8;
            loop {
                if cfg!(target_os = "ios") && clock.active.load(Ordering::SeqCst) == 0 {
                    // Bridge ordinary 20–60 FPS gaps, then park until this engine runs.
                    idle = idle.saturating_add(1);
                    if idle >= 64 {
                        clock.wait();
                        idle = 0;
                        if weak.upgrade().is_none() { break; }
                        if clock.active.load(Ordering::SeqCst) == 0 { continue; }
                    }
                } else {
                    idle = 0;
                }
                std::thread::sleep(Duration::from_millis(1));
                let Some(engine) = weak.upgrade() else { break };
                engine.increment_epoch();
            }
        })?;
    Ok(engine)
}

struct Releases<T> {
    pending: AtomicBool,
    entries: Mutex<Vec<T>>,
}
impl<T> Default for Releases<T> {
    fn default() -> Self {
        Self {
            pending: AtomicBool::new(false),
            entries: Mutex::new(Vec::new()),
        }
    }
}
impl<T> Releases<T> {
    fn push(&self, entry: T) {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.push(entry);
        self.pending.store(true, Ordering::Release);
    }
    fn take(&self) -> Vec<T> {
        // A plain load first: the uncontended call path stays read-only.
        if !self.pending.load(Ordering::Acquire) || !self.pending.swap(false, Ordering::AcqRel) {
            return Vec::new();
        }
        // A racing push either joins this drain or leaves pending set for the next
        // call. At worst the next call locks an empty queue; no release is lost.
        std::mem::take(&mut *self.entries.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

enum Busy {
    Refused,
    Payload(mod_api::PayloadBusy),
}

enum CallMode {
    Ordinary(CallClass),
    Payload,
}

// Names are resolved once, outside dispatch. A contended payload only clones Arcs.
static EXPORT_NAMES: std::sync::LazyLock<std::collections::HashMap<u32, Arc<str>>> =
    std::sync::LazyLock::new(|| {
        crate::boundary::EXPORT_NAMES
            .iter()
            .map(|&(id, name)| (id, Arc::from(name)))
            .collect()
    });
static OUTSIDE_GUEST: std::sync::LazyLock<mod_api::PayloadBusy> =
    std::sync::LazyLock::new(|| mod_api::PayloadBusy {
        owner: Arc::from("<outside guest>"),
        export: Arc::from("<unknown export>"),
        thread: Arc::from("<unknown thread>"),
        held_millis: 0,
    });

struct Running {
    group: Mutex<Group<State>>,
    poisoned: AtomicBool,
    lending: Arc<AtomicUsize>,
    /// The last top-level call to take `group`: who a refused caller waited on.
    holder: Mutex<Option<Holder>>,
    available: std::sync::Condvar,
    waiters: AtomicUsize,
    clock: Option<Arc<EpochClock>>,
}

/// A top-level call holding a group: its mod, export, thread and when it took the lock.
struct Holder {
    module: Arc<str>,
    export: u32,
    name: Arc<str>,
    thread: Arc<str>,
    since: Instant,
}

impl Holder {
    fn snapshot(&self) -> mod_api::PayloadBusy {
        mod_api::PayloadBusy {
            owner: self.module.clone(),
            export: self.name.clone(),
            thread: self.thread.clone(),
            held_millis: self.since.elapsed().as_millis().min(u128::from(u64::MAX)) as u64,
        }
    }
}

impl Running {
    /// Why a caller that waited `waited` for this group is refused, naming the call holding it.
    fn busy(holder: Option<&Holder>, waited: Duration) -> String {
        match holder {
            Some(h) => format!(
                "{}: held by mod {} export {} on thread {} for {} ms; this call waited {} ms",
                Refusal::Busy,
                h.module,
                h.export,
                h.thread,
                h.since.elapsed().as_millis(),
                waited.as_millis()
            ),
            None => format!(
                "{}: held outside a guest call; this call waited {} ms",
                Refusal::Busy,
                waited.as_millis()
            ),
        }
    }
}
thread_local! {
    /// Why this thread's last guest call answered nothing, for the caller's typed error.
    static LAST_REFUSAL: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
    /// Cache the printable identity once per calling thread, not once per retry or entry.
    static THREAD_NAME: Arc<str> = {
        let thread = std::thread::current();
        thread.name().map_or_else(
            || format!("{:?}", thread.id()),
            |name| format!("'{name}'"),
        ).into()
    };
}
/// A test's budget for non-load calls in this process, in epoch ticks (about 1 ms each); 0 keeps
/// the configured group budget. Process-wide: the calls it covers run on the game's own threads.
pub(crate) static CALL_BUDGET: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn note(reason: String) {
    LAST_REFUSAL.with(|last| *last.borrow_mut() = Some(reason));
}
/// Why this thread's last guest call answered nothing: an epoch deadline, a trap with its
/// code, a refusal by the stack guard, the group's state or the guest's own refusal.
pub(crate) fn take_refusal() -> String {
    LAST_REFUSAL
        .with(|last| last.borrow_mut().take())
        .unwrap_or_else(|| "refused".into())
}
fn fault_reason(error: &wasmtime::Error, budget: u64, limits: &mut Limits) -> String {
    let reason = match error.downcast_ref::<wasmtime::Trap>() {
        Some(wasmtime::Trap::Interrupt) => {
            format!(
                "epoch deadline: the call ran past its budget of {budget} ticks (about {budget} ms)"
            )
        }
        Some(trap) => format!("{trap}"),
        None => format!("fault: {error:#}"),
    };
    match limits.refused_growth.take() {
        Some((desired, by_system)) => format!(
            "{reason}, after memory.grow to {} MiB was refused {} group {}'s limit of {} MiB",
            desired >> 20,
            if by_system {
                "by the system below"
            } else {
                "at"
            },
            limits.group,
            limits.memory >> 20
        ),
        None => reason,
    }
}
/// Only faults may leave guest state half-updated. Refusals returned normally.
#[derive(Debug)]
enum CallError {
    Refused(wasmtime::Error),
    Fault(wasmtime::Error),
    /// The call ran and answered, but its answer could not be decoded as the
    /// type the caller asked for. Kept apart from a refused call so a load
    /// refusal can describe the answer as broken, not the call as failed.
    Undecodable(WireError),
}
impl CallError {
    fn into_error(self) -> wasmtime::Error {
        match self {
            Self::Refused(error) | Self::Fault(error) => error,
            Self::Undecodable(error) => error.into(),
        }
    }
}
impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(error) | Self::Fault(error) => write!(f, "{error:#}"),
            Self::Undecodable(error) => write!(f, "{error}"),
        }
    }
}

/// Why a load-time call produced no answer, for the refusal that names it.
/// `call` flattens both into `None` for runtime dispatch; loading keeps the
/// category so it does not tell a broken mod to rebuild as if it were outdated.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LoadCallFailure {
    /// The call itself trapped, was refused, busy or absent. The message is why.
    Failed(String),
    /// The call answered, but the answer failed to decode. The message is the decode error.
    Undecodable(String),
}

/// How a call ended, before `call` flattens every failure to `None`.
enum CallOutcome<R> {
    Answered(R),
    Failed(String),
    Undecodable(String),
}
impl<R> CallOutcome<R> {
    fn into_option(self) -> Option<R> {
        match self {
            Self::Answered(value) => Some(value),
            Self::Failed(_) | Self::Undecodable(_) => None,
        }
    }
}
impl From<WireError> for CallError {
    fn from(error: WireError) -> Self {
        Self::Refused(error.into())
    }
}
/// Clears the thread's hook-budget clock when the outermost guest call ends,
/// however it ends (a return, a refusal or an epoch deadline).
struct BudgetClock;
impl Drop for BudgetClock {
    fn drop(&mut self) {
        mod_api::hook_budget::clear_hook_budget();
    }
}

struct PoisonOnPanic<'a>(&'a AtomicBool);
impl Drop for PoisonOnPanic<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}
struct FrameScope {
    state: *mut State,
    previous_module: *const WasmMod,
    running: Arc<Running>,
}
impl Drop for FrameScope {
    fn drop(&mut self) {
        // SAFETY: the store is exclusively locked or lent on this thread, and its
        // boxed state remains in place until this synchronous call scope ends.
        let state = unsafe { &mut *self.state };
        state.cx.frames.pop();
        state.path.pop();
        state.cx.module = self.previous_module;
        state.depth -= 1;
        if std::thread::panicking() {
            self.running.poisoned.store(true, Ordering::Relaxed);
        }
        if state.depth == 0 && self.running.poisoned.load(Ordering::Relaxed) {
            // Detach before dropping: native destructors may call a proxy again.
            drop(std::mem::take(&mut state.cx.held));
        }
    }
}
#[derive(Clone)]
pub struct WasmMod {
    id: Arc<str>,
    pub(crate) layout_mismatch: bool,
    wire_layout: u64,
    legacy_profile: Option<crate::legacy_abi1::LegacyProfile>,
    running: Arc<Running>,
    input: TypedFunc<u32, u32>,
    hook: TypedFunc<u32, u64>,
    pub subscribed: &'static [Option<HookId>],
    pub(crate) listeners: &'static [mod_api::Listener],
    released: Arc<Releases<Id>>,
    prepared_releases: Arc<Releases<(u32, u32)>>,
    prepared: Arc<Mutex<crate::prepared::Slots>>,
    prepared_entries: Arc<std::collections::HashMap<u32, TypedFunc<(), u64>>>,
    subscriptions: Arc<Mutex<std::collections::HashMap<(Id, u32), &'static [Option<HookId>]>>>,
    /// The game's exports added after the mod was built, sorted: a call of one is answered
    /// as the mod not having it. Read only once the mod refused a call.
    missing: Arc<[u32]>,
}
impl WasmMod {
    /// Project callbacks to the exact frozen guest codec, retaining the full native API.
    pub(crate) fn legacy_wire(&self) -> bool {
        self.legacy_profile.is_some()
    }
    /// The mod id of the guest whose import is executing, for host calls that
    /// must check ownership of a declaration.
    pub(crate) fn id(&self) -> &str {
        &self.id
    }
}
/// A guest object never owns the store that may itself retain that object.
#[derive(Clone)]
pub(crate) struct WeakWasmMod {
    id: Arc<str>,
    pub(crate) layout_mismatch: bool,
    wire_layout: u64,
    legacy_profile: Option<crate::legacy_abi1::LegacyProfile>,
    running: Weak<Running>,
    input: TypedFunc<u32, u32>,
    hook: TypedFunc<u32, u64>,
    subscribed: &'static [Option<HookId>],
    pub(crate) listeners: &'static [mod_api::Listener],
    released: Arc<Releases<Id>>,
    prepared_releases: Arc<Releases<(u32, u32)>>,
    prepared: Arc<Mutex<crate::prepared::Slots>>,
    prepared_entries: Arc<std::collections::HashMap<u32, TypedFunc<(), u64>>>,
    subscriptions: Arc<Mutex<std::collections::HashMap<(Id, u32), &'static [Option<HookId>]>>>,
    missing: Arc<[u32]>,
}
impl WeakWasmMod {
    pub(crate) fn equip_instance(&self) -> usize {
        Arc::as_ptr(&self.prepared) as usize
    }
    pub(crate) fn prepare(&self, bytes: &[u8]) -> Option<(u32, u32)> {
        if self
            .running
            .upgrade()
            .is_none_or(|running| running.poisoned.load(Ordering::Relaxed))
        {
            note("its group has stopped or was unloaded".into());
            return None;
        }
        if self.prepared_entries.len() != 3 {
            note(
                "can_equip requires prepare_can_equip, ask_can_equip and release_can_equip exports"
                    .into(),
            );
            return None;
        }
        let token = self
            .prepared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .prepare()?;
        struct Pending<'a> {
            module: &'a WeakWasmMod,
            token: (u32, u32),
            committed: bool,
        }
        impl Drop for Pending<'_> {
            fn drop(&mut self) {
                if !self.committed {
                    self.module.release(self.token.0, self.token.1);
                }
            }
        }
        let mut pending = Pending {
            module: self,
            token,
            committed: false,
        };
        let module = self.upgrade()?;
        let result = module.try_call(
            CallMode::Ordinary(CallClass::Hook),
            Frame::default(),
            crate::prepared::PREPARE,
            None,
            |w| {
                w.put(&token.0);
                w.put(&token.1);
                w.put_bytes(bytes);
            },
            |r| {
                let echoed: (u32, u32) = r.take()?;
                if echoed != token {
                    return Err(WireError::Invalid("prepared token mismatch"));
                }
                Ok(())
            },
        );
        match result {
            Ok(CallOutcome::Answered(())) => {}
            Err(_) => {
                // The guest never received the preparation.
                let mut slots = self.prepared.lock().unwrap_or_else(|e| e.into_inner());
                slots.release(token.0, token.1);
                slots.finish_release(token.0);
                pending.committed = true;
                return None;
            }
            Ok(CallOutcome::Failed(_) | CallOutcome::Undecodable(_)) => return None,
        }
        pending.committed = true;
        Some(token)
    }
    pub(crate) fn check(&self, slot: u32, generation: u32) -> bool {
        self.running
            .upgrade()
            .is_some_and(|r| !r.poisoned.load(Ordering::Relaxed))
            && self
                .prepared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .check(slot, generation)
    }
    pub(crate) fn release(&self, slot: u32, generation: u32) {
        let released = self
            .prepared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .release(slot, generation);
        if !released {
            return;
        }
        let Some(module) = self.upgrade() else {
            return;
        };
        if std::thread::panicking() {
            module.disable();
            return;
        }
        match module.try_call(
            CallMode::Ordinary(CallClass::Hook),
            Frame::default(),
            crate::prepared::RELEASE,
            None,
            |w| {
                w.put(&slot);
                w.put(&generation);
            },
            |r| r.take::<()>(),
        ) {
            Ok(CallOutcome::Answered(())) => module.finish_prepared_release(slot),
            Err(_) => self.prepared_releases.push((slot, generation)),
            Ok(CallOutcome::Failed(_) | CallOutcome::Undecodable(_)) => module.disable(),
        }
    }
    /// Refusals answer unavailable without stopping the group; faults stop all members.
    pub(crate) fn call<R>(
        &self,
        class: CallClass,
        frame: Frame,
        id: u32,
        handler: Option<Id>,
        args: impl FnOnce(&mut Writer),
        reply: impl FnOnce(&mut Reader<'_>) -> Result<R, WireError>,
    ) -> Option<R> {
        self.upgrade()?.call(class, frame, id, handler, args, reply)
    }
    /// Payload ingress must retain ownership instead of waiting for a busy group.
    pub(crate) fn call_payload<R>(
        &self,
        frame: Frame,
        id: u32,
        handler: Option<Id>,
        args: impl FnOnce(&mut Writer),
        reply: impl FnOnce(&mut Reader<'_>) -> Result<R, WireError>,
    ) -> Result<Option<R>, mod_api::PayloadBusy> {
        let Some(module) = self.upgrade() else {
            return Ok(None);
        };
        match module.try_call(CallMode::Payload, frame, id, handler, args, reply) {
            Err(Busy::Payload(holder)) => Err(holder),
            Err(Busy::Refused) => Ok(None),
            Ok(outcome) => Ok(outcome.into_option()),
        }
    }

    fn upgrade(&self) -> Option<WasmMod> {
        let Some(running) = self.running.upgrade() else {
            note("the module was dropped".into());
            return None;
        };
        Some(WasmMod {
            id: self.id.clone(),
            layout_mismatch: self.layout_mismatch,
            wire_layout: self.wire_layout,
            legacy_profile: self.legacy_profile,
            running,
            input: self.input.clone(),
            hook: self.hook.clone(),
            subscribed: self.subscribed,
            listeners: self.listeners,
            released: self.released.clone(),
            prepared_releases: self.prepared_releases.clone(),
            prepared: self.prepared.clone(),
            prepared_entries: self.prepared_entries.clone(),
            subscriptions: self.subscriptions.clone(),
            missing: self.missing.clone(),
        })
    }
}
pub struct WasmHandler {
    pub index: Id,
    pub(crate) module: WeakWasmMod,
}
impl std::fmt::Debug for WasmHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WasmHandler")
            .field("index", &self.index)
            .finish_non_exhaustive()
    }
}
impl WasmHandler {
    pub fn new(module: &WasmMod, index: Id) -> Self {
        Self {
            index,
            module: module.downgrade(),
        }
    }
    pub fn belongs_to(&self, module: &WasmMod) -> bool {
        self.module.running.ptr_eq(&Arc::downgrade(&module.running))
    }
    pub fn subscriptions(&self, owner: &'static str, export_id: u32) -> &'static [Option<HookId>] {
        if let Some(value) = self
            .module
            .subscriptions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&(self.index, export_id))
            .copied()
        {
            return value;
        }
        let Some(names) = self.module.call(
            CallClass::Callback,
            Frame::default(),
            export_id,
            Some(self.index),
            |_| {},
            |r| r.take(),
        ) else {
            return &[];
        };
        let value = crate::boundary::subscriptions_of(owner, names);
        self.module
            .subscriptions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert((self.index, export_id), value);
        value
    }
}
impl Drop for WasmHandler {
    fn drop(&mut self) {
        self.module
            .subscriptions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(id, _), _| *id != self.index);
        self.module.released.push(self.index);
    }
}

// An import lends its context only while native code runs. Removing the pointer while
// guest code executes prevents double borrowing; a nested import installs a fresh node.
thread_local! { static LENT: Cell<*const Loan> = const { Cell::new(std::ptr::null()) }; }
struct Loan {
    group: usize,
    lending: Arc<AtomicUsize>,
    context: Cell<*mut StoreContextMut<'static, State>>,
    previous: *const Loan,
}
impl Drop for Loan {
    fn drop(&mut self) {
        self.lending.fetch_sub(1, Ordering::Relaxed);
        LENT.set(self.previous);
    }
}
struct Resumed {
    loan: *const Loan,
    context: *mut StoreContextMut<'static, State>,
}
impl Resumed {
    fn take(group: usize) -> Option<Self> {
        let mut ptr = LENT.get();
        while !ptr.is_null() {
            // SAFETY: nodes live on synchronous import stacks on this thread.
            let loan = unsafe { &*ptr };
            if loan.group == group {
                let context = loan.context.replace(std::ptr::null_mut());
                return (!context.is_null()).then_some(Self { loan: ptr, context });
            }
            ptr = loan.previous;
        }
        None
    }
    fn context(&mut self) -> StoreContextMut<'_, State> {
        // SAFETY: this loan removed the context exclusively until Drop restores it.
        unsafe { &mut *self.context }.as_context_mut()
    }
}
impl Drop for Resumed {
    fn drop(&mut self) {
        unsafe { &*self.loan }.context.set(self.context);
    }
}

/// `horizon::host`: the transport's own calls, by their reserved ids. Every API call has its
/// own import, linked by name.
fn control(
    caller: Caller<'_, State>,
    id: u32,
    ptr: u32,
    len: u32,
    out: u32,
    cap: u32,
) -> wasmtime::Result<u32> {
    // The frozen 69ab572 profile's SDK routed every host call through this generic transport,
    // with the old numeric ids from `legacy_abi1.json`. Let that exact layout use them; `host`
    // maps each old id to the current call by name before serving. Every other guest keeps the
    // reserved-ids-only rule.
    let legacy_profile = {
        // SAFETY: during a guest call `module` borrows the live WasmMod, as in the generated
        // boundary; between calls it is null.
        unsafe { caller.data().cx.module.as_ref() }
            .and_then(|module| module.legacy_profile)
    };
    if id != mod_api::wire::HOST_RELEASE
        && id != mod_api::wire::HOST_LOG
        && legacy_profile.is_none()
    {
        return Err(wasmtime::Error::msg(format!(
            "horizon.host carries the reserved ids only, not {id}"
        )));
    }
    host(caller, id, ptr, len, out, cap)
}

/// A mod's table of the calls it was built with (`CALLS`), asked before anything else runs in it.
fn calls_of(
    store: &mut Store<State>,
    memory: Memory,
    input: &TypedFunc<u32, u32>,
    hook: &TypedFunc<u32, u64>,
) -> wasmtime::Result<crate::calls::Table> {
    input.call(&mut *store, 0)?;
    let answer = hook.call(&mut *store, mod_api::wire::CALLS)?;
    let ptr = (answer >> 32) as usize;
    let len = answer as u32;
    let data = memory.data(&*store);
    if len == mod_api::wire::REFUSED {
        let reason: String = Reader::new(data.get(ptr..).unwrap_or_default()).take()?;
        return Err(wasmtime::Error::msg(reason));
    }
    let bytes = ptr
        .checked_add(len as usize)
        .and_then(|end| data.get(ptr..end))
        .ok_or_else(|| wasmtime::Error::msg("reply outside memory"))?;
    Ok(Reader::decode(bytes)?)
}

fn host(
    mut caller: Caller<'_, State>,
    id: u32,
    ptr: u32,
    len: u32,
    out: u32,
    cap: u32,
) -> wasmtime::Result<u32> {
    let memory = caller
        .data()
        .memory
        .ok_or_else(|| wasmtime::Error::msg("host import during instantiation"))?;
    let end = (ptr as usize)
        .checked_add(len as usize)
        .ok_or_else(|| wasmtime::Error::msg("input range overflow"))?;
    let depth = caller.data().depth;
    if depth == 0 {
        return Err(wasmtime::Error::msg("host import outside a call"));
    }
    let mut input = std::mem::take(&mut caller.data_mut().imports[depth]);
    input.clear();
    let whole = memory
        .data(&caller)
        .get(ptr as usize..end)
        .ok_or_else(|| wasmtime::Error::msg("input outside memory"))?;
    let truncated = id == mod_api::wire::HOST_LOG && whole.len() > MAX_LOG_INPUT;
    input.extend_from_slice(if truncated {
        &whole[..MAX_LOG_INPUT]
    } else {
        whole
    });
    #[cfg(feature = "test-copy-probe")]
    crate::copy_probe::record(false, input.len());
    let mut reply = std::mem::take(&mut caller.data_mut().replies[depth]);
    reply.clear();
    let cx = &mut *caller.data_mut().cx as *mut Cx;
    // SAFETY: this import holds the locked/lent store; Cx stays boxed until the
    // synchronous native dispatch and any nested callbacks have returned.
    let resources = unsafe { crate::boundary::resource_scope(cx, false) };
    let mut context = caller.as_context_mut();
    let lending = context.data().lending.clone();
    lending.fetch_add(1, Ordering::Relaxed);
    let loan = Loan {
        lending,
        group: context.data().group,
        context: Cell::new((&mut context as *mut StoreContextMut<'_, State>).cast()),
        previous: LENT.get(),
    };
    LENT.set(&loan);
    let result = if id == mod_api::wire::HOST_RELEASE {
        let mut reader = Reader::new(&input);
        let id = reader.take::<Id>()?;
        if !reader.rest().is_empty() {
            return Err(WireError::Trailing.into());
        }
        unsafe { &mut *cx }
            .held
            .remove(id)
            .map(|_| ())
            .map_err(|e| wasmtime::Error::msg(format!("{e:?}")))
    } else if id == mod_api::wire::HOST_LOG {
        let message = if truncated {
            // Only the head was copied: keep what of it is text, as the line is best-effort.
            let text = input.get(4..).unwrap_or_default();
            let text = String::from_utf8_lossy(text);
            format!("{} ... (truncated)", text.trim_end_matches('\u{FFFD}'))
        } else {
            let mut reader = Reader::new(&input);
            let message: String = reader.take()?;
            if !reader.rest().is_empty() {
                return Err(WireError::Trailing.into());
            }
            message
        };
        // Release the Cx borrow before entering a possibly reentrant logger.
        let module = unsafe { (&*cx).module.as_ref().map(|module| module.id.clone()) }
            .ok_or_else(|| wasmtime::Error::msg("no calling module"))?;
        log::error!("wasm mod {module}: {message}");
        Ok(())
    } else {
        // SAFETY: Cx is boxed and stable; serve must release its frame borrows before
        // invoking native code that can synchronously reenter the guest.
        let profile = unsafe { (&*cx).module.as_ref() }.and_then(|module| module.legacy_profile);
        let mapped = match profile {
            Some(profile) => crate::legacy_abi1::import(profile, id)
                .map_err(wasmtime::Error::msg)?,
            None => id,
        };
        // Older numeric-ID SDKs also predate payload shapes that the 87f37a legacy
        // adapters select for this layout. Project those few changed host-call
        // payloads before the generated host boundary touches them.
        let adapted = profile.and_then(|profile| {
            crate::legacy_abi1::adapt_host_call(profile, id, mapped, &input)
        });
        let serve_input = adapted.as_deref().unwrap_or(&input);
        unsafe { serve(mapped, cx, serve_input, &mut reply) }
            .map_err(|e| wasmtime::Error::msg(format!("{e:?}")))
    };
    drop(loan);
    drop(resources);
    caller.data_mut().imports[depth] = input;
    result?;
    if let Some(error) = reply.error() {
        return Err(error.into());
    }
    let size = u32::try_from(reply.bytes().len())?;
    if size != 0 && size <= cap {
        memory.write(&mut caller, out as usize, reply.bytes())?;
        #[cfg(feature = "test-copy-probe")]
        crate::copy_probe::record(true, reply.bytes().len());
    }
    caller.data_mut().replies[depth] = reply;
    Ok(size)
}
fn host_reply(mut caller: Caller<'_, State>, ptr: u32) -> wasmtime::Result<()> {
    let state = caller.data();
    let memory = state
        .memory
        .ok_or_else(|| wasmtime::Error::msg("no group memory"))?;
    let depth = state.depth;
    if depth == 0 {
        return Err(wasmtime::Error::msg("host reply outside a call"));
    }
    let reply = std::mem::take(&mut caller.data_mut().replies[depth]);
    let result = memory.write(&mut caller, ptr as usize, reply.bytes());
    caller.data_mut().replies[depth] = reply;
    result?;
    #[cfg(feature = "test-copy-probe")]
    crate::copy_probe::record(true, caller.data().replies[depth].bytes().len());
    Ok(())
}

impl WasmMod {
    pub(crate) fn check_prepared_hooks(&self, hooks: &[Option<HookId>]) -> Result<(), String> {
        for (hook, entries) in crate::boundary::PREPARED_EXPORTS {
            if !hooks.iter().flatten().any(|id| {
                crate::boundary::hook_id(hook).is_some_and(|wanted| wanted as usize == *id as usize)
            }) {
                continue;
            }
            for (name, id) in entries {
                if !self.prepared_entries.contains_key(id) {
                    return Err(format!(
                        "{hook} requires prepared wasm export {name}; no fallback is available"
                    ));
                }
            }
        }
        Ok(())
    }
    pub(crate) fn downgrade(&self) -> WeakWasmMod {
        WeakWasmMod {
            id: self.id.clone(),
            layout_mismatch: self.layout_mismatch,
            wire_layout: self.wire_layout,
            legacy_profile: self.legacy_profile,
            running: Arc::downgrade(&self.running),
            input: self.input.clone(),
            hook: self.hook.clone(),
            subscribed: self.subscribed,
            listeners: self.listeners,
            released: self.released.clone(),
            prepared_releases: self.prepared_releases.clone(),
            prepared: self.prepared.clone(),
            prepared_entries: self.prepared_entries.clone(),
            subscriptions: self.subscriptions.clone(),
            missing: self.missing.clone(),
        }
    }
    pub(crate) fn mod_id(&self) -> &str {
        &self.id
    }
    pub(crate) fn is_stopped(&self) -> bool {
        self.running.poisoned.load(Ordering::Relaxed)
    }
    pub(crate) fn disable(&self) {
        // Publish stop before destroying native resources. Never wait on a store
        // loaned to native code: the outermost FrameScope clears it on return.
        self.running.poisoned.store(true, Ordering::Relaxed);
        if let Some(mut resumed) = Resumed::take(Arc::as_ptr(&self.running) as usize) {
            let mut store = resumed.context();
            if store.data().depth == 0 {
                drop(std::mem::take(&mut store.data_mut().cx.held));
            }
        } else if let Ok(mut group) = self.running.group.try_lock() {
            drop(std::mem::take(&mut group.store.data_mut().cx.held));
        }
    }
    #[allow(dead_code)] // direct WAT/unit-test path; production callers use instantiate_profiled
    pub(crate) fn instantiate(
        engine: &Engine,
        memory_mib: u32,
        members: &[Member<'_>],
        cache: Option<&crate::module_cache::ModuleCache>,
    ) -> Result<Vec<Self>, Refusal> {
        Self::instantiate_with_layout_policy(
            engine,
            memory_mib,
            members,
            cache,
            cfg!(target_os = "ios"),
        )
    }


    /// Production uses generated SDK methods and the guest layout. Direct WAT
    /// tests without generated methods use the synthetic fixture path.
    pub(crate) fn instantiate_profiled(
        engine: &Engine,
        memory_mib: u32,
        members: &[Member<'_>],
        cache: Option<&crate::module_cache::ModuleCache>,
        profiles: &std::collections::HashMap<String, crate::legacy_abi1::LegacyProfile>,
        call_budget_ms: u64,
    ) -> Result<Vec<Self>, Refusal> {
        Self::instantiate_with_profiles(
            engine,
            memory_mib,
            members,
            cache,
            cfg!(target_os = "ios"),
            Some(profiles),
            call_budget_ms,
        )
    }

    #[allow(dead_code)] // direct WAT/unit-test path; production callers use instantiate_profiled
    fn instantiate_with_layout_policy(
        engine: &Engine,
        memory_mib: u32,
        members: &[Member<'_>],
        cache: Option<&crate::module_cache::ModuleCache>,
        allow_mismatch: bool,
    ) -> Result<Vec<Self>, Refusal> {
        Self::instantiate_with_profiles(
            engine,
            memory_mib,
            members,
            cache,
            allow_mismatch,
            None,
            0,
        )
    }

    fn instantiate_with_profiles(
        engine: &Engine,
        memory_mib: u32,
        members: &[Member<'_>],
        cache: Option<&crate::module_cache::ModuleCache>,
        allow_mismatch: bool,
        profiles: Option<&std::collections::HashMap<String, crate::legacy_abi1::LegacyProfile>>,
        call_budget_ms: u64,
    ) -> Result<Vec<Self>, Refusal> {
        horizon_guest_stack::check_current().map_err(|error| Refusal::Runtime(error.into()))?;
        std::sync::LazyLock::force(&EXPORT_NAMES);
        std::sync::LazyLock::force(&OUTSIDE_GUEST);
        let group: Vec<_> = members
            .iter()
            .filter(|member| member.name != "libstd.so")
            .map(|member| {
                let name = member.name.strip_suffix(".so").unwrap_or(member.name);
                name.strip_prefix("lib").unwrap_or(name)
            })
            .collect();
        let limits = Limits::with_call_budget(group.join("+").into(), memory_mib, call_budget_ms);
        let mut store = Store::new(engine, State::new(limits));
        store.limiter(|state| &mut state.limits);
        let clock = clock_for(engine);
        let _activity = clock.as_deref().map(EpochClock::begin);
        store.set_epoch_deadline(horizon_mod_runtime::MAX_GUEST_CALL_BUDGET_MILLIS);
        let mut armed = false;
        // Historical pre-87f37a stds lack horizon_group_words; link.rs accepts exactly
        // those files, and only a numeric legacy-profile guest may use one (checked per mod below).
        let legacy_std = members
            .iter()
            .any(|member| crate::link::is_legacy_std(member.module));
        // Each API call is its own import, linked by name: what the group imports, and the
        // first import this game changed or doesn't have.
        let mut imported = std::collections::BTreeSet::new();
        let mut unlinked = None;
        let mut group =
            Group::link_cached_with(store, members, memory_mib, cache, |store, module, name| {
                // Compilation is not guest execution and must not consume its load deadline.
                if !armed {
                    store.set_epoch_deadline(horizon_mod_runtime::MAX_GUEST_CALL_BUDGET_MILLIS);
                    armed = true;
                }
                if module != "horizon" {
                    return None;
                }
                match name {
                    "host" => Some(Extern::Func(Func::wrap(store, control))),
                    "host_reply" => Some(Extern::Func(Func::wrap(store, host_reply))),
                    name => {
                        let key = crate::calls::key(name);
                        if matches!(
                            key,
                            "ClientHost::clipboard_text" | "ClientHost::set_clipboard_text"
                        ) {
                            // Refuse Wasm binaries that import the clipboard calls (older SDK widgets'
                            // Cut ignores `set_clipboard_text`'s result and deletes the selection).
                            // The current SDK has neither call on wasm, so a rebuild drops them.
                            unlinked.get_or_insert(Refusal::Denied {
                                call: key.to_owned(),
                            });
                            return None;
                        }
                        match crate::boundary::import_by_name(name) {
                            Ok(id) => {
                                imported.insert(key.to_owned());
                                Some(Extern::Func(Func::wrap(
                                    store,
                                    move |caller: Caller<'_, State>, ptr, len, out, cap| {
                                        host(caller, id, ptr, len, out, cap)
                                    },
                                )))
                            }
                            Err(changed) => {
                                unlinked.get_or_insert(Refusal::Call {
                                    call: key.to_owned(),
                                    changed,
                                });
                                None
                            }
                        }
                    }
                }
            })
            .map_err(|error| unlinked.take().unwrap_or_else(|| Refusal::from_link(error)))?;
        group.store.data_mut().memory = Some(group.memory);
        let mut exports = Vec::new();
        // Every mod of a group shares its memory and std: they must agree exactly.
        let mut first: Option<(String, crate::calls::Table)> = None;
        for (name, instance) in group.members.clone() {
            // The std member is a library, not a mod.
            if instance
                .get_func(&mut group.store, "horizon_layout")
                .is_none()
            {
                continue;
            }
            let load = |e: wasmtime::Error| Refusal::Runtime(format!("{e:#}"));
            // A mod built for the same mod ABI may carry an older layout
            // fingerprint: engine updates that keep the API stable must not
            // invalidate it. Missing export means a legacy mod (ABI 1).
            let mod_abi = instance
                .get_typed_func::<(), u32>(&mut group.store, "horizon_mod_abi")
                .ok()
                .and_then(|abi| abi.call(&mut group.store, ()).ok())
                .unwrap_or(1);
            let abi_compatible = mod_abi == mod_api::MOD_ABI;
            let layout = instance
                .get_typed_func::<(), u64>(&mut group.store, "horizon_layout")
                .map_err(load)?
                .call(&mut group.store, ())
                .map_err(load)?;
            let legacy_profile = match profiles {
                // Current standard libraries use named CALLS, even for a shared layout.
                Some(profiles) if legacy_std && mod_abi == 1 => profiles.get(&name).copied(),
                Some(_) => None,
                // Synthetic WAT tests lack generated Guest method exports.
                None => crate::legacy_abi1::profile_by_layout(layout),
            };
            if let Some(profile) = legacy_profile {
                if profile.layout() != layout {
                    return Err(Refusal::Runtime(format!(
                        "{name}: SDK profile {profile:?} expects layout {}, but this module has layout {layout}; rebuild with the current SDK",
                        profile.layout()
                    )));
                }
            }
            // An old numeric layout that has no matching dispatch table must
            // fail closed before initialization/registration can run guest code with the
            // wrong import table. (A same-layout current-std 87f37a guest has CALLS and
            // does not take this branch.)
            if profiles.is_some()
                && legacy_std
                && legacy_profile.is_none()
                && crate::legacy_abi1::is_numeric_layout(layout)
            {
                return Err(Refusal::Runtime(format!(
                    "{name}: this historical pre-87f37a std only serves the old numeric-ID profiles; \
                     this mod has layout {layout} but its SDK call IDs are unknown or ambiguous; \
                     rebuild with the current SDK"
                )));
            }
            if legacy_std && legacy_profile.is_none() {
                return Err(Refusal::Runtime(format!(
                    "{name}: this historical pre-87f37a std only serves the old numeric-ID profiles; \
                     this mod has layout {layout} and needs the current std"
                )));
            }
            let layout_mismatch = layout != *mod_api::wire::LAYOUT;
            if layout_mismatch {
                if abi_compatible || allow_mismatch {
                    log::warn!(
                        "wasm mod {name}: layout {layout} differs from this game ({mod_abi}); \
                         accepted because the mod ABI matches"
                    );
                } else {
                    if layout == mod_api::wire_core_layout() {
                        return Err(Refusal::Runtime("prepared can_equip ABI layout mismatch: guest carries the old unprepared layout; rebuild the wasm mod".into()));
                    }
                    return Err(Refusal::Layout {
                        built: layout,
                        game: *mod_api::wire::LAYOUT,
                    });
                }
            }
            // Injection points and their `horizon_layout_ext` fingerprint were removed
            // upstream (#19576). A legacy NclRf guest may still export it; `link.rs`
            // tolerates that export, and there is no point layout left to compare it with.
            let input = instance
                .get_typed_func(&mut group.store, "horizon_in")
                .map_err(load)?;
            let hook = instance
                .get_typed_func(&mut group.store, "horizon_hook")
                .map_err(load)?;
            // Historical numeric-ID profiles predate the CALLS query: their horizon_hook has
            // no case for that reserved id. Their export ids are numeric and name-mapped by
            // legacy_abi1, so there is no per-name call table to compare anyway; do not
            // ask, and let each generated wrapper call its mapped legacy export.
            let mut table = if legacy_profile.is_some() {
                Vec::new()
            } else {
                calls_of(&mut group.store, group.memory, &input, &hook)
                    .map_err(|e| Refusal::Runtime(format!("{name}: its calls: {e:#}")))?
            };
            table.sort();
            let missing = if legacy_profile.is_some() {
                Vec::new()
            } else {
                crate::calls::check(&table, &imported)?
            };
            match &first {
                Some((other, calls)) if *calls != table => {
                    return Err(Refusal::MixedGroup {
                        first: other.clone(),
                        second: name.clone(),
                    });
                }
                Some(_) => {}
                None => first = Some((name.clone(), table)),
            }
            let mut prepared_entries = std::collections::HashMap::new();
            for (_, entries) in crate::boundary::PREPARED_EXPORTS {
                for (name, id) in entries {
                    if let Ok(entry) = instance.get_typed_func::<(), u64>(&mut group.store, name) {
                        prepared_entries.insert(*id, entry);
                    }
                }
            }
            exports.push((
                name,
                input,
                hook,
                Arc::new(prepared_entries),
                missing,
                layout_mismatch,
                layout,
                legacy_profile,
            ));
        }
        let lending = group.store.data().lending.clone();
        let running = Arc::new(Running {
            lending,
            group: Mutex::new(group),
            poisoned: AtomicBool::new(false),
            holder: Mutex::new(None),
            available: std::sync::Condvar::new(),
            waiters: AtomicUsize::new(0),
            clock: clock.clone(),
        });
        running
            .group
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .store
            .data_mut()
            .group = Arc::as_ptr(&running) as usize;
        Ok(exports
            .into_iter()
            .map(
                |(name, input, hook, prepared_entries, missing, layout_mismatch, wire_layout, legacy_profile)| {
                    Self {
                        id: name.into(),
                        layout_mismatch,
                        wire_layout,
                        legacy_profile,
                        running: running.clone(),
                        input,
                        hook,
                        subscribed: &[],
                        listeners: &[],
                        released: Arc::default(),
                        prepared_releases: Arc::default(),
                        prepared: Arc::default(),
                        prepared_entries,
                        subscriptions: Arc::default(),
                        missing: missing.into(),
                    }
                },
            )
            .collect())
    }
    /// Refusals answer unavailable without stopping the group; faults stop all members.
    pub(crate) fn call<R>(
        &self,
        class: CallClass,
        frame: Frame,
        id: u32,
        handler: Option<Id>,
        args: impl FnOnce(&mut Writer),
        reply: impl FnOnce(&mut Reader<'_>) -> Result<R, WireError>,
    ) -> Option<R> {
        self.try_call(CallMode::Ordinary(class), frame, id, handler, args, reply)
            .ok()
            .and_then(CallOutcome::into_option)
    }

    /// A load-time call (`CallClass::Load`) that keeps why it produced no answer:
    /// a trapped or refused call apart from an answer that fails to decode.
    pub(crate) fn call_at_load<R>(
        &self,
        frame: Frame,
        id: u32,
        args: impl FnOnce(&mut Writer),
        reply: impl FnOnce(&mut Reader<'_>) -> Result<R, WireError>,
    ) -> Result<R, LoadCallFailure> {
        match self.try_call(
            CallMode::Ordinary(CallClass::Load),
            frame,
            id,
            None,
            args,
            reply,
        ) {
            Ok(CallOutcome::Answered(value)) => Ok(value),
            Ok(CallOutcome::Failed(why)) => Err(LoadCallFailure::Failed(why)),
            Ok(CallOutcome::Undecodable(why)) => Err(LoadCallFailure::Undecodable(why)),
            Err(Busy::Refused) => Err(LoadCallFailure::Failed(take_refusal())),
            Err(Busy::Payload(holder)) => Err(LoadCallFailure::Failed(format!(
                "its group is busy: held by mod {} export {} on thread {} for {} ms",
                holder.owner, holder.export, holder.thread, holder.held_millis
            ))),
        }
    }

    fn try_call<R>(
        &self,
        mode: CallMode,
        frame: Frame,
        id: u32,
        handler: Option<Id>,
        args: impl FnOnce(&mut Writer),
        reply: impl FnOnce(&mut Reader<'_>) -> Result<R, WireError>,
    ) -> Result<CallOutcome<R>, Busy> {
        let (class, payload) = match mode {
            CallMode::Ordinary(class) => (class, false),
            CallMode::Payload => (CallClass::Callback, true),
        };
        // Dispatch-owned native receivers can unwind before our outer call
        // guards. Their destructors must not reenter the still-lent guest.
        if std::thread::panicking() {
            self.disable();
            let why = "called while the thread unwinds".to_owned();
            note(why.clone());
            return Ok(CallOutcome::Failed(why));
        }
        if let Err(error) = horizon_guest_stack::check_current() {
            log::error!("wasm mod {}: {error}", self.mod_id());
            let why: String = error.into();
            note(why.clone());
            return Ok(CallOutcome::Failed(why));
        }
        if self.running.poisoned.load(Ordering::Relaxed) {
            let why = "its group has stopped after an earlier fault".to_owned();
            note(why.clone());
            return Ok(CallOutcome::Failed(why));
        }
        let key = Arc::as_ptr(&self.running) as usize;
        // A synchronous import can call any provider/handler, not just a named
        // callback trait. Such reentry shares the enclosing call's remaining budget.
        let mut resumed = Resumed::take(key);
        // Declare before the group guard so every exit unlocks before signalling.
        // Nested loans do not release the outer lock.
        struct Wake<'a>(&'a Running);
        impl Drop for Wake<'_> {
            fn drop(&mut self) {
                if self.0.waiters.load(Ordering::SeqCst) != 0 {
                    // Pair with the waiter's atomic unlock-and-wait after dropping group.
                    let _guard = self.0.holder.lock().unwrap_or_else(|e| e.into_inner());
                    self.0.available.notify_one();
                }
            }
        }
        let mut wake = None;
        let mut locked = None;
        if resumed.is_none() {
            // Start the busy timeout on contention, not on the uncontended hot path.
            let mut start: Option<Instant> = None;
            loop {
                // Publish the holder under the same mutex used by contention snapshots.
                // This closes the gap between taking the group and naming its current call.
                let mut holder = self
                    .running
                    .holder
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                match self.running.group.try_lock() {
                    Ok(group) => locked = Some(group),
                    Err(std::sync::TryLockError::Poisoned(e)) => {
                        locked = Some(e.into_inner());
                    }
                    Err(std::sync::TryLockError::WouldBlock) => {
                        // A nested cross-group caller may never wait or become retryable:
                        // doing either can retain the enclosing group's loan indefinitely.
                        let nested = !LENT.get().is_null();
                        if payload && !nested {
                            return Err(Busy::Payload(
                                holder
                                    .as_ref()
                                    .map_or_else(|| OUTSIDE_GUEST.clone(), Holder::snapshot),
                            ));
                        }
                        if (nested
                            && (payload || self.running.lending.load(Ordering::Relaxed) != 0))
                            || (class != CallClass::Worker
                                && (id == crate::prepared::RELEASE
                                    || start.get_or_insert_with(Instant::now).elapsed()
                                        >= Duration::from_secs(5)))
                        {
                            if id != crate::prepared::RELEASE {
                                let why = Running::busy(
                                    holder.as_ref(),
                                    start.map_or(Duration::ZERO, |start| start.elapsed()),
                                );
                                drop(holder);
                                log::warn!("wasm mod {} export {id}: {why}", self.id);
                                note(why);
                            }
                            return Err(Busy::Refused);
                        }
                    }
                }
                if locked.is_some() {
                    wake = Some(Wake(&self.running));
                    *holder = Some(Holder {
                        module: self.id.clone(),
                        export: id,
                        name: EXPORT_NAMES
                            .get(&id)
                            .unwrap_or(&OUTSIDE_GUEST.export)
                            .clone(),
                        thread: THREAD_NAME.with(Arc::clone),
                        since: Instant::now(),
                    });
                    break;
                }
                // A release racing waiter registration can miss the signal.
                // Keep the old retry interval as a bound and recheck lending.
                self.running.waiters.fetch_add(1, Ordering::SeqCst);
                // Recheck after registration in case the owner already released.
                if matches!(self.running.group.try_lock(), Err(std::sync::TryLockError::WouldBlock)) {
                    drop(self.running.available.wait_timeout(holder, Duration::from_millis(1))
                        .unwrap_or_else(|e| e.into_inner()));
                }
                self.running.waiters.fetch_sub(1, Ordering::SeqCst);
            }
        }
        // Deferred releases run only on a top-level call: a resumed nested call is still
        // inside another export of the guest.
        let top = resumed.is_none();
        let _activity = self.running.clock.as_deref().filter(|_| top).map(EpochClock::begin);
        let mut store = match resumed.as_mut() {
            Some(resumed) => resumed.context(),
            None => {
                let store = &mut locked.as_mut().expect("group locked without a loan").store;
                let budget = if class == CallClass::Load {
                    horizon_mod_runtime::MAX_GUEST_CALL_BUDGET_MILLIS
                } else {
                    let group_budget = store.data().limits.call_budget_ms;
                    match store.data().call_budget_override.unwrap_or_else(|| {
                        CALL_BUDGET.load(Ordering::Relaxed)
                    }) {
                        0 if group_budget != 0 => group_budget,
                        0 => 500,
                        budget => budget,
                    }
                };
                store.set_epoch_deadline(budget);
                store.data_mut().epoch_budget = budget;
                store.as_context_mut()
            }
        };
        if self.running.poisoned.load(Ordering::Relaxed) {
            if store.data().depth == 0 {
                drop(std::mem::take(&mut store.data_mut().cx.held));
            }
            let why = "its group has stopped after an earlier fault".to_owned();
            note(why.clone());
            return Ok(CallOutcome::Failed(why));
        }
        let budget = store.data().epoch_budget;
        // The hook's own budget clock, read by `ClientHost::hook_budget_remaining`.
        // Only the outermost call sets it; nested calls run inside the same budget.
        let _budget_clock = top.then(|| {
            mod_api::hook_budget::set_hook_budget(Duration::from_millis(budget));
            BudgetClock
        });
        let depth = store.data().depth + 1;
        if depth > 128 {
            let path = format!("{:?} -> ({}, {id}), limit 128", store.data().path, self.id);
            if store.data_mut().refusals.insert(path.clone()) {
                log::warn!("wasm depth refusal: {path}");
            }
            let why = format!("nested past depth 128: {path}");
            note(why.clone());
            return Ok(CallOutcome::Failed(why));
        }
        store.data_mut().depth = depth;
        if store.data().replies.len() <= depth {
            store.data_mut().replies.resize_with(depth + 1, Writer::new);
            store.data_mut().inputs.resize_with(depth + 1, Writer::new);
            store
                .data_mut()
                .outputs
                .resize_with(depth + 1, || Vec::with_capacity(64));
            store.data_mut().imports.resize_with(depth + 1, Vec::new);
        }
        store.data_mut().cx.frames.push(Frame::default());
        store.data_mut().path.push((self.id.clone(), id));
        // self remains borrowed until this call returns. FrameScope restores the
        // enclosing module before this borrow ends, including on error or unwind.
        let previous_module =
            std::mem::replace(&mut store.data_mut().cx.module, self as *const Self);
        let scope = FrameScope {
            previous_module,
            state: store.data_mut(),
            running: self.running.clone(),
        };
        // SAFETY: FrameScope keeps the active module installed and the group
        // remains exclusively locked/lent until this resource scope is dropped.
        let resources = unsafe { crate::boundary::resource_scope(&mut *store.data_mut().cx, true) };
        let mut w = std::mem::take(&mut store.data_mut().inputs[depth]);
        let mut output = std::mem::take(&mut store.data_mut().outputs[depth]);
        // This guard unwinds before the resource scope, whose native destructors
        // must already see the group stopped.
        let panic_stop = PoisonOnPanic(&self.running.poisoned);
        // A host import, argument encoder or reply decoder can panic during
        // this call. Convert that unwind into a group fault so cleanup follows
        // the same poisoned-group path as a guest trap.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Result<R, CallError> {
            if top {
                for (slot, generation) in self.prepared_releases.take() {
                    w.clear();
                    w.put(&slot);
                    w.put(&generation);
                    self.invoke(&mut store, crate::prepared::RELEASE, &w, &mut output)
                        .map_err(|error| {
                            CallError::Fault(
                                error.into_error().context("deferred prepared release"),
                            )
                        })?;
                    if !output.is_empty() {
                        return Err(CallError::Fault(
                            wasmtime::Error::from(WireError::Trailing)
                                .context("deferred prepared release"),
                        ));
                    }
                    self.finish_prepared_release(slot);
                }
            }
            // Deferred releases have the same empty frame as a direct release.
            *store.data_mut().cx.frames.last_mut().unwrap() = frame;
            let released = self.released.take();
            if !released.is_empty() {
                w.clear();
                w.put(&released);
                self.invoke(&mut store, mod_api::wire::RELEASE, &w, &mut output)?;
                if !output.is_empty() {
                    return Err(WireError::Trailing.into());
                }
            }
            w.clear();
            if let Some(handler) = handler {
                w.put(&handler);
            }
            args(&mut w);
            self.invoke(&mut store, id, &w, &mut output)?;
            let mut r = Reader::new(&output);
            let value = reply(&mut r).map_err(CallError::Undecodable)?;
            if !r.rest().is_empty() {
                return Err(CallError::Undecodable(WireError::Trailing));
            }
            Ok(value)
        }))
        .unwrap_or_else(|payload| {
            let message = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "no message".to_owned());
            Err(CallError::Fault(wasmtime::Error::msg(format!(
                "the game panicked while serving it: {message}"
            ))))
        });
        store.data_mut().inputs[depth] = w;
        store.data_mut().outputs[depth] = output;
        // A failed guest release may leave retained state in the slot.
        let result = if id == crate::prepared::RELEASE {
            result.map_err(|error| CallError::Fault(error.into_error()))
        } else {
            result
        };
        let budget_trap = matches!(
            &result,
            Err(CallError::Fault(error))
                if matches!(error.downcast_ref::<wasmtime::Trap>(), Some(wasmtime::Trap::Interrupt))
        );
        let fault = match &result {
            Err(CallError::Fault(e)) => Some(fault_reason(e, budget, &mut store.data_mut().limits)),
            // A top-level call that ended without a fault handled any refused growth itself: a
            // later, unrelated fault must not be blamed on it.
            _ if depth == 1 => {
                store.data_mut().limits.refused_growth = None;
                None
            }
            _ => None,
        };
        // An export added after the mod was built: the mod has none, which is no failure.
        let absent =
            matches!(result, Err(CallError::Refused(_))) && self.missing.binary_search(&id).is_ok();
        if absent {
            drop(panic_stop);
            drop(resources);
            drop(scope);
            drop(locked);
            drop(wake);
            let why = format!("{} was built before export {id}", self.id);
            note(why.clone());
            return Ok(CallOutcome::Failed(why));
        }
        if result.is_err() && !budget_trap {
            horizon_mod_runtime::dispatch_failures::record_dispatch_failure();
        }
        let first_failure = !budget_trap
            && matches!(result, Err(CallError::Fault(_)))
            && !self.running.poisoned.swap(true, Ordering::Relaxed);
        let refused = match &result {
            Err(CallError::Refused(error)) => Some(format!("{error:#}")),
            Err(CallError::Undecodable(error)) => Some(error.to_string()),
            _ => None,
        };
        if let Some(error) = refused {
            let reason = format!("{} hook {id}: {error}", self.id);
            if store
                .data_mut()
                .refusals
                .insert(format!("{} hook {id}", self.id))
            {
                log::warn!("wasm refusal: {reason}");
            }
        }
        drop(panic_stop);
        drop(resources);
        drop(scope);
        // No further store access: release the group before formatting diagnostics.
        drop(locked);
        drop(wake);
        match result {
            Ok(value) => Ok(CallOutcome::Answered(value)),
            Err(CallError::Refused(e)) => {
                let why = format!("refused: {e:#}");
                note(why.clone());
                Ok(CallOutcome::Failed(why))
            }
            Err(CallError::Undecodable(e)) => {
                note(format!("refused: {e}"));
                Ok(CallOutcome::Undecodable(e.to_string()))
            }
            Err(CallError::Fault(e)) => {
                let reason = fault.unwrap_or_default();
                if budget_trap {
                    log::warn!(
                        "wasm mod {} ran past its {budget}-tick budget in {class:?} hook {id}: {reason}; the group stays loaded",
                        self.id
                    );
                } else if first_failure {
                    log::error!(
                        "wasm mod {} stopped its group: {class:?}, depth {depth}, active epoch budget {budget}: {reason}: {e:#}",
                        self.id
                    );
                }
                note(reason.clone());
                Ok(CallOutcome::Failed(reason))
            }
        }
    }
    fn finish_prepared_release(&self, slot: u32) {
        self.prepared
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .finish_release(slot);
    }

    fn invoke(
        &self,
        store: &mut StoreContextMut<'_, State>,
        id: u32,
        input: &Writer,
        output: &mut Vec<u8>,
    ) -> Result<(), CallError> {
        if let Some(error) = input.error() {
            return Err(error.into());
        }
        let len = u32::try_from(input.bytes().len()).map_err(|e| CallError::Refused(e.into()))?;
        let ptr = self
            .input
            .call(&mut *store, len)
            .map_err(CallError::Fault)?;
        let memory = store
            .data()
            .memory
            .ok_or_else(|| CallError::Fault(wasmtime::Error::msg("no memory")))?;
        // Empty callbacks still call the guest allocator and validate its pointer.
        if len != 0 || ptr as usize > memory.data_size(&*store) {
            memory.write(&mut *store, ptr as usize, input.bytes())
                .map_err(|e| CallError::Fault(e.into()))?;
        }
        #[cfg(feature = "test-copy-probe")]
        crate::copy_probe::record(true, input.bytes().len());
        let result = if let Some(entry) = self.prepared_entries.get(&id) {
            entry.call(&mut *store, ()).map_err(CallError::Fault)?
        } else {
            let mapped = match self.legacy_profile {
                Some(profile) => crate::legacy_abi1::export(profile, id)
                    .map_err(|why| CallError::Refused(wasmtime::Error::msg(why)))?,
                None => id,
            };
            self.hook.call(&mut *store, mapped).map_err(CallError::Fault)?
        };
        let ptr = (result >> 32) as usize;
        let len = result as u32;
        if len == mod_api::wire::REFUSED {
            let bytes = memory.data(&*store).get(ptr..).ok_or_else(|| {
                CallError::Refused(wasmtime::Error::msg("error reply outside memory"))
            })?;
            let message: String = Reader::new(bytes).take()?;
            return Err(CallError::Refused(wasmtime::Error::msg(message)));
        }
        let end = ptr
            .checked_add(len as usize)
            .ok_or_else(|| CallError::Refused(wasmtime::Error::msg("reply overflow")))?;
        output.clear();
        output.extend_from_slice(
            memory
                .data(&*store)
                .get(ptr..end)
                .ok_or_else(|| CallError::Refused(wasmtime::Error::msg("reply outside memory")))?,
        );
        #[cfg(feature = "test-copy-probe")]
        crate::copy_probe::record(false, output.len());
        Ok(())
    }
}
